import errno
import io
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import Mock, call, patch

from scripts import qemu, virtio_test_image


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

    def make_fixture(self):
        disk = self.build / qemu.TEST_DISK
        disk.write_bytes(virtio_test_image.build_image())
        return disk

    def test_bios_uses_private_ide_and_virtio_disks_without_ovmf(self):
        fixture = self.make_fixture()
        disk = self.build / "meridian-bios.img"
        disk.write_bytes(b"original")

        def run(cmd, check):
            self.assertTrue(check)
            self.assertIn("q35,accel=tcg", cmd)
            self.assertIn("stdio,id=tty,signal=off", cmd)
            self.assertIn(f"file:{self.build}/qemu-bios-interactive-kernel.log", cmd)
            self.assertEqual(cmd.count("-drive"), 2)
            drive = cmd[cmd.index("-drive") + 1]
            self.assertIn("if=none,id=meridianboot", drive)
            self.assertIn("ide-hd,bus=ide.0,drive=meridianboot,bootindex=1", cmd)
            self.assertIn("strict=on", cmd)
            self.assertIn("format=raw", drive)
            guest = Path(drive.split("file=")[1])
            self.assertNotEqual(disk, guest)
            self.assertEqual(guest.read_bytes(), b"original")
            guest.write_bytes(b"changed")
            test_drive = next(arg for arg in cmd if arg.startswith(f"if=none,id={qemu.TEST_DRIVE},"))
            self.assertIn("format=raw", test_drive)
            guest_test = Path(test_drive.split("file=")[1])
            self.assertEqual(guest_test.parent, guest.parent)
            self.assertNotEqual(guest_test, fixture)
            self.assertEqual(guest_test.read_bytes(), fixture.read_bytes())
            guest_test.write_bytes(b"changed")

        with patch.object(qemu, "choose_accelerator", return_value=("tcg", "test")), \
                patch.object(qemu, "ovmf_files") as ovmf, \
                patch.object(qemu.subprocess, "run", side_effect=run) as launch:
            qemu.main(self.args + ["--firmware", "bios", "run"])
            launch.assert_called_once()
            ovmf.assert_not_called()
        self.assertEqual(disk.read_bytes(), b"original")
        self.assertEqual(fixture.read_bytes(), virtio_test_image.build_image())

    def test_default_still_boots_private_esp_and_ovmf_variables(self):
        fixture = self.make_fixture()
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
        cmd, build, accelerator, _, firmware, disk = smoke.call_args.args
        self.assertNotEqual(disk, fixture)
        self.assertIn("ide-hd,bus=ide.0,drive=meridianboot,bootindex=1", cmd)
        self.assertIn("strict=on", cmd)
        self.assertIn(f"if=none,id={qemu.TEST_DRIVE},format=raw,file={disk}", cmd)
        self.assertIn(f"virtio-blk-pci,drive={qemu.TEST_DRIVE},disable-modern=on,"
                      "disable-legacy=off,queue-size=128,vectors=0", cmd)
        self.assertEqual((build, accelerator, firmware), (self.build, "kvm", "uefi"))
        self.assertIn("q35,accel=kvm", cmd)
        self.assertIn(f"if=pflash,format=raw,unit=0,readonly=on,file={code}", cmd)
        self.assertTrue(any("unit=1,file=" in v and str(variables) not in v for v in cmd))
        self.assertTrue(any("fat:rw:" in v and str(self.build / "esp") not in v for v in cmd))

    def test_fixture_rejects_missing_linked_unmarked_or_unrestored_image(self):
        disk = self.build / qemu.TEST_DISK
        with self.assertRaises(RuntimeError):
            qemu.checked_test_image(disk)
        original = virtio_test_image.build_image()
        linked = self.build / "other.img"
        linked.write_bytes(original)
        disk.symlink_to(linked)
        with self.assertRaises(RuntimeError):
            qemu.checked_test_image(disk)
        disk.unlink()
        for offset in (512, 1024, len(original) - 1):
            altered = bytearray(original)
            altered[offset] ^= 1
            disk.write_bytes(altered)
            with self.subTest(offset=offset), self.assertRaises(RuntimeError):
                qemu.checked_test_image(disk)

    def test_console_requires_alternation_and_independent_io_counters(self):
        serial = self.build / "serial.log"
        process = Mock()
        process.poll.return_value = 0
        transcript = ("MEM total_pages=40\nOS> 00:02.0 1af4:1001 class=010000\nOS> "
                      "SCHED trace=ABABAB reclaimed=2 idle=1 ticks=2\nSCHED demo PASS\nOS> "
                      "SCHED trace=ABABAB reclaimed=2 idle=1 ticks=2\nSCHED demo PASS\nOS> "
                      "THREAD console state=running\nTHREAD idle state=ready\n"
                      "SCHED cooperative reclaimed=4\nOS> "
                      "VIRTIO-BLK: PASS lba=2 bytes=512 write/read/compare/restore\nOS> ")
        with patch.object(qemu, "type_keys"), patch.object(qemu, "disk_stats") as counters:
            serial.write_text(transcript)
            counters.side_effect = [(512, 0), (2560, 1024)]
            self.assertEqual(qemu.exercise_console(None, serial, process, 0), len(transcript))
            counters.side_effect = [(512, 0), (512, 0)]
            with self.assertRaisesRegex(RuntimeError, "virtio"):
                qemu.exercise_console(None, serial, process, 0)
            serial.write_text(transcript.replace("ABABAB", "AAABBB"))
            with self.assertRaisesRegex(RuntimeError, "SCHED trace"):
                qemu.exercise_console(None, serial, process, 0)

    def test_tty_requires_hidden_input_and_matching_restored_pixels(self):
        serial = self.build / "serial.log"
        process = Mock()
        process.poll.return_value = 0
        transcript = ("raw\nRAW ready: type one byte\nRAW byte=0x03\nTTY1 OS> "
                      "tty\nTTY1 canonical echo=on intr=on\nTTY1 OS> me\n"
                      "[VT2]\nTTY2 OS> cancel^C\nInterrupted\nTTY2 OS> "
                      "echo off\nECHO off\nType echo on to restore input echo.\n"
                      "TTY2 OS> \nTTY2 canonical echo=off intr=on\n"
                      "TTY2 OS> \nECHO on\nTTY2 OS> tix\b \bc\n"
                      "[VT1]\nTTY1 OS> mem\nMEM total_pages=40 free_pages=12 cr3=0x1000\n"
                      "TTY1 OS> \n[VT2]\nTTY2 OS> ticks\nTICKS 45\nTTY2 OS> \n[VT1]\nTTY1 OS> ")

        def replay(data, frames):
            serial.write_text(data)
            uart = io.BytesIO()
            images = iter(frames)

            def capture(stream, action, args):
                self.assertEqual(action, "screendump")
                Path(args["filename"]).write_bytes(next(images))

            with patch.object(qemu, "check_screen"), patch.object(qemu, "press"), \
                    patch.object(qemu, "qmp_command", side_effect=capture):
                result = qemu.exercise_terminals(None, serial, process, 0, uart, self.build / "qemu-screen.ppm")
            self.assertEqual(result, len(data))
            self.assertTrue(uart.getvalue().startswith(b"raw\r\n"))
            self.assertIn(b"\x1d1", uart.getvalue())

        screens = [b"menu1", b"menu2", b"menu1", b"menu2"]
        replay(transcript, screens)
        with self.assertRaisesRegex(RuntimeError, "did not see"):
            replay(transcript.replace("TTY2 canonical", "tty\nTTY2 canonical"), screens)
        with self.assertRaisesRegex(RuntimeError, "TTY2 did not restore"):
            replay(transcript, [*screens[:3], b"menu1"])

    def test_diagnostics_do_not_share_the_shell_channel(self):
        serial, kernel = self.build / "serial.log", self.build / "kernel.log"
        serial.write_text("TTY1 OS> tty\nTTY1 canonical echo=on intr=on\n")
        kernel.write_text(qemu.KERNEL_READY + "\nEXCEPTION vector=0x6\nPANIC: test")
        qemu.verify_channels(serial, kernel)
        with self.assertRaisesRegex(RuntimeError, "Kernel diagnostics"):
            qemu.verify_channels(kernel, kernel)
        with self.assertRaisesRegex(RuntimeError, "TTY output"):
            qemu.verify_channels(serial, serial)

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
                        "PS/2 keyboard ready\nPCI functions=5\n"
                        "VIRTIO-BLK: ready sectors=4096 queue=128\nOS> ")
                serial.write_text(boot.replace("queue=128", "queue=127"))
                with self.assertRaises(RuntimeError):
                    qemu.expect_boot(serial, process, mode)
                serial.write_text(boot + boot.replace("queue=128", "queue=1024"))
                offset, size, base = qemu.expect_boot(serial, process, mode)
                self.assertEqual((offset, size, base), (len(boot), (1024, 768), 0x200000))
                self.assertEqual(qemu.expect_boot(serial, process, mode, after=offset)[0], len(serial.read_text()))
                with self.assertRaises(RuntimeError):
                    qemu.expect_boot(serial, process, other, after=offset)
                with self.assertRaises(RuntimeError):
                    qemu.expect_boot(serial, process, mode, after=2 * offset)


if __name__ == "__main__":
    unittest.main()
