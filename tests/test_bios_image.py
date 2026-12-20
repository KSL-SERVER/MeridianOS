import struct
import unittest

from scripts import bios_image as bios


def fake_pe():
    """最小 PE32+：一个代码节和一个包含导出目录的只读节。"""
    pe = bytearray(0x600)
    pe[:2] = b"MZ"
    struct.pack_into("<I", pe, 0x3C, 0x80)
    pe[0x80:0x84] = b"PE\0\0"
    struct.pack_into("<HHIIIHH", pe, 0x84, 0x8664, 2, 0, 0, 0, 0xF0, 0x22)
    opt = 0x98
    struct.pack_into("<H", pe, opt, 0x20B)
    struct.pack_into("<Q", pe, opt + 24, bios.IMAGE_BASE)
    struct.pack_into("<II", pe, opt + 56, 0x3000, 0x200)
    struct.pack_into("<H", pe, opt + 68, 10)
    struct.pack_into("<III", pe, opt + 108, 16, 0x2000, 0x80)
    for index, (rva, raw, flags) in enumerate(((0x1000, 0x200, 0x60000020),
                                               (0x2000, 0x400, 0x40000040))):
        s = opt + 0xF0 + 40 * index
        struct.pack_into("<IIII", pe, s + 8, 0x200, rva, 0x200, raw)
        struct.pack_into("<I", pe, s + 36, flags)
    struct.pack_into("<IIIII", pe, 0x414, 1, 1, 0x2040, 0x2044, 0x2048)
    struct.pack_into("<IIH", pe, 0x440, 0x1000, 0x2050, 0)
    pe[0x450:0x450 + len(bios.BIOS_EXPORT)] = bios.BIOS_EXPORT
    return pe


class BiosImageTest(unittest.TestCase):
    def test_layout_and_raw_payload(self):
        pe = fake_pe()
        size, entry, copies = bios.describe(pe)
        self.assertEqual((size, entry, copies), (0x3000, 0x1000, [
            (0, 0, 0x200), (0x1000, 0x200, 0x200), (0x2000, 0x400, 0x200)]))
        include = bios.layout(pe)
        self.assertIn("%define KERNEL_LBA 33", include)
        self.assertIn("%define KERNEL_ENTRY 0x201000", include)
        self.assertIn("mov esi, 0x10200", include)
        mbr = b"\0" * 510 + b"\x55\xaa"
        disk = bios.image(pe, mbr, b"stage2")
        self.assertEqual(disk[:512], mbr)
        self.assertEqual(disk[512:518], b"stage2")
        self.assertEqual(disk[33 * 512:33 * 512 + len(pe)], pe)
        self.assertFalse(any(disk[518:33 * 512]))
        self.assertEqual(len(disk) % bios.SECTOR, 0)

    def test_rejects_outside_bounds_and_wrong_abi(self):
        pe = fake_pe()
        for offset, value in ((0x3C, 0xFFFFFF00), (0x98 + 24, 0x100000),
                              (0x98 + 56, 0xFFFFFFFF), (0x98 + 0xF0 + 12, 0x2000),
                              (0x440, 0x2008), (0x444, 0x6000)):
            corrupt = pe[:]
            struct.pack_into("<I", corrupt, offset, value)
            with self.subTest(offset=offset), self.assertRaises(ValueError):
                bios.describe(corrupt)
        for corrupt in (b"", pe[:-1], pe.ljust(bios.RAW_LIMIT + 1, b"\0")):
            with self.assertRaises(ValueError):
                bios.describe(corrupt)

    def test_rejects_unbootable_stage_inputs(self):
        pe = fake_pe()
        with self.assertRaises(ValueError):
            bios.image(pe, bytes(512), b"stage2")
        with self.assertRaises(ValueError):
            bios.image(pe, b"\0" * 510 + b"\x55\xaa", bytes(32 * 512 + 1))


if __name__ == "__main__":
    unittest.main()
