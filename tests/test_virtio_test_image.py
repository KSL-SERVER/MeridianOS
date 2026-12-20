import unittest

from scripts import virtio_test_image as fixture


class VirtioTestImage(unittest.TestCase):
    def test_disk_is_deterministic_unbootable_and_limited_to_test_sectors(self):
        disk = fixture.build_image()
        self.assertEqual(disk, fixture.build_image())
        self.assertEqual(len(disk), 2 * 1024 * 1024)
        sector = fixture.SECTOR_SIZE
        self.assertEqual(disk[:sector], bytes(sector))
        marker = disk[sector:2 * sector]
        self.assertEqual(marker.rstrip(b"\0"), b"MERIDIAN_VIRTIO_BLK_TEST_V1")
        original = disk[2 * sector:3 * sector]
        self.assertGreater(len(set(original)), 64)
        self.assertEqual(disk[3 * sector:], bytes(len(disk) - 3 * sector))
