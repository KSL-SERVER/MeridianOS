#!/usr/bin/env python3
"""Build the disposable disk for the controlled virtio-blk demo, not a boot disk."""

import argparse
from pathlib import Path

SECTOR_SIZE = 512
SECTOR_COUNT = 4096
MARKER_LBA = 1
TEST_LBA = 2
MARKER = b"MERIDIAN_VIRTIO_BLK_TEST_V1"


def build_image():
    image = bytearray(SECTOR_COUNT * SECTOR_SIZE)
    marker_offset = MARKER_LBA * SECTOR_SIZE
    test_offset = TEST_LBA * SECTOR_SIZE
    image[marker_offset:marker_offset + len(MARKER)] = MARKER
    # Nonempty starting data proves that the demonstration restores the sector
    # it originally read, rather than just writing all zeroes after its check.
    image[test_offset:test_offset + SECTOR_SIZE] = bytes(
        (0xA3 + index * 29 + (index >> 8) * 7) & 0xFF for index in range(SECTOR_SIZE)
    )
    return bytes(image)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    args.output.write_bytes(build_image())


if __name__ == "__main__":
    main()
