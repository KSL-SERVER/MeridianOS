import errno
import os
import unittest
from unittest.mock import call, patch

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


if __name__ == "__main__":
    unittest.main()
