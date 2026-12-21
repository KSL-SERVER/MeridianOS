#ifndef OS_DATA_LAYOUT_H
#define OS_DATA_LAYOUT_H

#include <os/data_io.h>

/* Installer and data-only manager share on-disk encoding. The caller must
 * supply zeroed sectors and clear any pre-existing FAT and root contents.
 * All multi-byte numbers are little endian, including on non-x86 hosts. */
enum { OS_DATA_FAT_SECTORS = 1024, OS_DATA_ROOT = OS_DATA_RESERVED_SECTORS + 2 * OS_DATA_FAT_SECTORS };

static inline void os_layout_put32_v1(uint8_t *p, uint32_t v) {
    for (unsigned i = 0; i < 4; ++i) p[i] = (uint8_t)(v >> (8 * i));
}

static inline void os_data_headers_v1(uint8_t *b, uint8_t *info, uint32_t start) {
    static const uint8_t prefix[] = {0xeb, 0x58, 0x90, 'M','E','R','I','D','I','A','N'};
    static const uint8_t label[] = "MRDDNO NAME    FAT32   ";
    for (unsigned i = 0; i < sizeof prefix; ++i) b[i] = prefix[i];
    b[12] = 2; // 512 bytes/sector
    b[13] = 1;
    b[14] = OS_DATA_RESERVED_SECTORS;
    b[16] = 2;
    b[21] = 0xf8;
    b[24] = 63;
    b[26] = 255;
    os_layout_put32_v1(b + 28, start);
    os_layout_put32_v1(b + 32, OS_DATA_PARTITION_SECTORS);
    os_layout_put32_v1(b + 36, OS_DATA_FAT_SECTORS);
    os_layout_put32_v1(b + 44, 2); // root cluster
    b[48] = 1; b[50] = 6;
    b[64] = 0x80; b[66] = 0x29;
    for (unsigned i = 0; i < sizeof label - 1; ++i) b[67 + i] = label[i];
    b[90] = 0xcd; b[91] = 0x18;
    b[510] = 0x55; b[511] = 0xaa;
    os_layout_put32_v1(info, 0x41615252);
    os_layout_put32_v1(info + 484, 0x61417272);
    // DATA never writes reserved sectors: don't leave stale free-space hints.
    os_layout_put32_v1(info + 488, UINT32_MAX);
    os_layout_put32_v1(info + 492, UINT32_MAX);
    os_layout_put32_v1(info + 508, 0xaa550000);
}

static inline void os_data_first_fat_v1(uint8_t *fat) {
    os_layout_put32_v1(fat, 0x0ffffff8);
    os_layout_put32_v1(fat + 4, 0x0fffffff);
    os_layout_put32_v1(fat + 8, 0x0fffffff);
}
#endif
