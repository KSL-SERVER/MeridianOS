import errno
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import Mock, call, patch

from scripts import qemu


class AcceleratorTests(unittest.TestCase):
    def test_open_failures_fall_back_without_ioctl(self):
        for code, reason in (
            (errno.ENOENT, "missing"),
            (errno.EACCES, "no read/write access"),
            (errno.EPERM, "no read/write access"),
        ):
            with self.subTest(code=code), \
                    patch.object(qemu.os, "open", side_effect=OSError(code, os.strerror(code))) as opening, \
                    patch.object(qemu.fcntl, "ioctl") as ioctl:
                accel, details = qemu.choose_accelerator()
                self.assertEqual(accel, "tcg")
                self.assertIn(reason, details)
                opening.assert_called_once_with("/dev/kvm", os.O_RDWR | os.O_CLOEXEC)
                ioctl.assert_not_called()

    def test_accessible_kvm_selected_and_descriptor_closed(self):
        with patch.object(qemu.os, "open", return_value=42), \
                patch.object(qemu.fcntl, "ioctl", side_effect=[12, 43]) as ioctl, \
                patch.object(qemu.os, "close") as closing:
            self.assertEqual(qemu.choose_accelerator()[0], "kvm")
            self.assertEqual(ioctl.call_args_list, [call(42, qemu.KVM_GET_API_VERSION),
                                                  call(42, qemu.KVM_CREATE_VM, 0)])
            self.assertEqual(closing.call_args_list, [call(43), call(42)])

    def test_vm_creation_denied_after_successful_open(self):
        denied = PermissionError(errno.EPERM, "VM creation denied")
        with patch.object(qemu.os, "open", return_value=42), \
                patch.object(qemu.fcntl, "ioctl", side_effect=[12, denied]), \
                patch.object(qemu.os, "close") as closing:
            self.assertEqual(qemu.choose_accelerator(), ("tcg", "/dev/kvm not usable: VM creation denied"))
            closing.assert_called_once_with(42)

    def test_unusable_kvm_api_falls_back_and_closes(self):
        for version, error in ((0, None), (None, OSError(errno.ENOTTY, "not KVM"))):
            with self.subTest(version=version, error=error), \
                    patch.object(qemu.os, "open", return_value=42), \
                    patch.object(qemu.fcntl, "ioctl", return_value=version, side_effect=error), \
                    patch.object(qemu.os, "close") as closing:
                self.assertEqual(qemu.choose_accelerator()[0], "tcg")
                closing.assert_called_once_with(42)


class FirmwareTests(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.build = Path(folder.name)
        self.args = ["--build", folder.name]

    def test_bios_uses_only_a_private_ide_disk_without_ovmf(self):
        disk = self.build / "meridian-bios.img"
        disk.write_bytes(b"original")

        def run(cmd, check):
            self.assertTrue(check)
            self.assertIn("q35,accel=tcg", cmd)
            self.assertEqual(cmd.count("-drive"), 1)
            drive = cmd[cmd.index("-drive") + 1]
            self.assertIn("if=ide", drive)
            self.assertIn("format=raw", drive)
            guest = Path(drive.split("file=")[1])
            self.assertNotEqual(disk, guest)
            self.assertEqual(guest.read_bytes(), b"original")
            guest.write_bytes(b"changed")

        with patch.object(qemu, "choose_accelerator", return_value=("tcg", "test")), \
                patch.object(qemu, "ovmf_files") as ovmf, \
                patch.object(qemu.subprocess, "run", side_effect=run) as launch:
            qemu.main(self.args + ["--firmware", "bios", "run"])
            launch.assert_called_once()
            ovmf.assert_not_called()
        self.assertEqual(disk.read_bytes(), b"original")

    def test_default_still_boots_private_esp_and_ovmf_variables(self):
        app = self.build / "esp/EFI/BOOT/BOOTX64.EFI"
        app.parent.mkdir(parents=True)
        app.touch()
        code, variables = self.build / "code", self.build / "vars"
        code.touch()
        variables.touch()
        with patch.object(qemu, "choose_accelerator", return_value=("kvm", "test")), \
                patch.object(qemu, "ovmf_files", return_value=(code, variables)), \
                patch.object(qemu, "smoke") as smoke:
            qemu.main(self.args + ["smoke"])
        cmd, build, accelerator, _, firmware = smoke.call_args.args
        self.assertEqual((build, accelerator, firmware), (self.build, "kvm", "uefi"))
        self.assertIn("q35,accel=kvm", cmd)
        self.assertIn(f"if=pflash,format=raw,unit=0,readonly=on,file={code}", cmd)
        self.assertTrue(any("unit=1,file=" in v and str(variables) not in v for v in cmd))
        self.assertTrue(any("fat:rw:" in v and str(self.build / "esp") not in v for v in cmd))

    def test_no_fallback_to_wrong_image(self):
        with patch.object(qemu, "choose_accelerator", return_value=("tcg", "test")):
            for mode in ("bios", "uefi"):
                with self.subTest(mode=mode), self.assertRaisesRegex(SystemExit, mode.upper()):
                    qemu.main(self.args + ["--firmware", mode, "smoke"])

    def test_cold_boot_and_reset_require_matching_firmware_transcripts(self):
        serial = self.build / "serial.log"
        process = Mock()
        process.poll.return_value = 0  # No more output; fail missing assertions immediately.
        for mode, handoff, display, other in (
            ("uefi", "UEFI: ExitBootServices complete", "GOP", "bios"),
            ("bios", "BIOS: long mode handoff complete", "VBE", "uefi"),
        ):
            with self.subTest(mode=mode):
                boot = ("Meridian OS | x86-64\n"
                        f"{handoff}\n{display} 1024x768 pitch=4096\n"
                        "Image base=0x200000\n"
                        f"{mode.upper()} memory map entries=8\n"
                        "MM: self-test passed\nMEM total_pages=40 free_pages=12 cr3=0x1000\n"
                        "PS/2 keyboard ready\nPCI functions=5\nOS> ")
                serial.write_text(boot * 2)
                offset, size, base = qemu.expect_boot(serial, process, mode)
                self.assertEqual((offset, size, base), (len(boot), (1024, 768), 0x200000))
                self.assertEqual(qemu.expect_boot(serial, process, mode, after=offset)[0], 2 * offset)
                with self.assertRaises(RuntimeError):
                    qemu.expect_boot(serial, process, other, after=offset)
                with self.assertRaises(RuntimeError):
                    qemu.expect_boot(serial, process, mode, after=2 * offset)


if __name__ == "__main__":
    unittest.main()
