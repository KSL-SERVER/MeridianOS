#include <os/install.h>
#include <os/install_io.h>
#include <stddef.h>

/* Linked twice: the installed system and regular test images have no
 * embedded copy of themselves. Only the Live ISO has the source payload. */
#ifndef OS_LIVE_INSTALLER
bool os_install_bind_v1(const struct os_install_io_v1 *provider) {
    (void)provider;
    return false;
}
bool os_install_available_v1(void) { return false; }
bool os_install_run_v1(bool uefi, void (*progress)(void *, unsigned), void *context) {
    (void)uefi; (void)progress; (void)context;
    return false;
}
#else
static const struct os_install_io_v1 *target;
static bool running;

bool os_install_bind_v1(const struct os_install_io_v1 *provider) {
    if (running) return false;
    target = NULL;
    if (!provider || provider->abi != OS_INSTALL_IO_ABI ||
        provider->size < sizeof *provider || !provider->stamp || !provider->available ||
        !provider->begin || !provider->write || !provider->commit || !provider->cancel)
        return false;
    target = provider;
    return true;
}

/* Disk format: one 62 MiB FAT32 partition at 1 MiB. The verified blank
 * target supplies all zero padding, unallocated FAT entries and empty data
 * sectors. Legacy stage 2 loads the fixed contiguous KERNEL.BIN extent
 * directly, not a second copy outside the partition. Do not defragment it. */
enum {
    SECTOR = OS_INSTALL_SECTOR_BYTES, LAST = OS_INSTALL_SECTORS - 1,
    PART = 2048, PART_SIZE = OS_INSTALL_SECTORS - 2 * PART,
    RESERVED = 32, FAT_SECTORS = 1024, FIRST_FAT = PART + RESERVED,
    ROOT = FIRST_FAT + 2 * FAT_SECTORS, FILE_CLUSTER = 5,
    FILE_LBA = ROOT + FILE_CLUSTER - 2,
    CLUSTERS = PART_SIZE - RESERVED - 2 * FAT_SECTORS,
    PE_LIMIT = 0x70000, GPT_SECTORS = 32
};
_Static_assert(FILE_LBA == OS_INSTALL_LBA, "stage 2 must read the FAT payload");
_Static_assert(CLUSTERS >= 65525 && (CLUSTERS + 2) * 4 <= SECTOR * FAT_SECTORS,
               "FAT32 geometry");

extern const uint8_t os_install_pe[];
extern const uint32_t os_install_pe_size;
extern const uint8_t os_install_mbr[SECTOR], os_install_stage2[32 * SECTOR];

static void copy(uint8_t *p, const void *src, size_t n) {
    const uint8_t *s = src;
    while (n--) *p++ = *s++;
}

static void put16(uint8_t *p, uint16_t x) {
    p[0] = x; p[1] = x >> 8;
}

static void put32(uint8_t *p, uint32_t x) {
    put16(p, (uint16_t)x); put16(p + 2, (uint16_t)(x >> 16));
}

static uint32_t crc32(const uint8_t *p, size_t n) {
    uint32_t value = UINT32_MAX;
    while (n--) {
        value ^= *p++;
        for (unsigned b = 0; b < 8; ++b)
            value = (value >> 1) ^ (value & 1 ? 0xedb88320u : 0u);
    }
    return ~value;
}

static void partition_record(uint8_t *mbr, bool uefi) {
    if (!uefi) copy(mbr, os_install_mbr, 440);
    copy(mbr + 440, "MRDN", 4);
    uint8_t *part = mbr + 446;
    part[0] = uefi ? 0 : 0x80;
    part[1] = uefi ? 0 : 32;
    part[2] = uefi ? 2 : 33;
    part[4] = uefi ? 0xee : 0x0c;
    part[5] = 0xfe; part[6] = 0xff; part[7] = 0xff;
    put32(part + 8, uefi ? 1 : PART);
    put32(part + 12, uefi ? LAST : PART_SIZE);
    put16(mbr + 510, 0xaa55);
}

static bool gpt(void) {
    /* UEFI §5.3: one 128-byte ESP entry, then 127 unused entries.
     * Generate per-install IDs from the timestamp counter, not for security. */
    static const uint8_t esp_type[16] = {
        0x28,0x73,0x2a,0xc1,0x1f,0xf8,0xd2,0x11,
        0xba,0x4b,0x00,0xa0,0xc9,0x3e,0xc9,0x3b
    };
    uint8_t guid[16] = {0,0,0,0,0,0,0x12,0x4a,0x9e,0x80,0,0,0,0,0,0};
    const uint64_t stamp = target->stamp();
    put32(guid, (uint32_t)stamp); put32(guid + 12, (uint32_t)(stamp >> 32));
    uint8_t entries[GPT_SECTORS * SECTOR] = {0};
    copy(entries, esp_type, 16);
    copy(entries + 16, guid, 16);
    entries[16 + 5] = 1; // Distinguish the partition GUID from the disk GUID.
    put32(entries + 32, PART);
    put32(entries + 40, PART + PART_SIZE - 1);
    const char name[] = "Meridian OS";
    for (unsigned i = 0; name[i]; ++i) entries[56 + 2 * i] = name[i];
    const uint32_t checksum = crc32(entries, sizeof entries);
    for (unsigned pass = 0; pass < 2; ++pass) {
        const bool backup = pass == 0;
        const uint32_t table = backup ? LAST - GPT_SECTORS : 2;
        uint8_t header[SECTOR] = {0};
        copy(header, "EFI PART", 8);
        put32(header + 8, 0x10000);
        put32(header + 12, 92);
        put32(header + 24, backup ? LAST : 1);
        put32(header + 32, backup ? 1 : LAST);
        put32(header + 40, PART); // Keep the marker and language outside usable LBAs.
        put32(header + 48, LAST - GPT_SECTORS - 1);
        copy(header + 56, guid, 16);
        put32(header + 72, table);
        put32(header + 80, 128);
        put32(header + 84, 128);
        put32(header + 88, checksum);
        put32(header + 16, crc32(header, 92));
        // Only entry zero is non-empty; the entire array was checked blank.
        if (!target->write(table, entries) ||
            !target->write(backup ? LAST : 1, header)) return false;
    }
    return true;
}

static bool format_volume(bool uefi) {
    uint8_t b[SECTOR] = {0xeb,0x58,0x90};
    copy(b + 3, "MERIDIAN", 8);
    put16(b + 11, SECTOR);
    b[13] = 1; // sectors per cluster
    put16(b + 14, RESERVED);
    b[16] = 2; b[21] = 0xf8;
    put16(b + 24, 63); put16(b + 26, 255);
    put32(b + 28, PART);
    put32(b + 32, PART_SIZE);
    put32(b + 36, FAT_SECTORS);
    put32(b + 44, 2); // root directory
    put16(b + 48, 1); put16(b + 50, 6);
    b[64] = 0x80; b[66] = 0x29;
    copy(b + 67, "MRDN", 4);
    copy(b + 71, "NO NAME    FAT32   ", 19);
    b[90] = 0xcd; b[91] = 0x18; // No partition boot path.
    put16(b + 510, 0xaa55);
    uint8_t info[SECTOR] = {0};
    put32(info, 0x41615252);
    put32(info + 484, 0x61417272);
    const unsigned blocks = (os_install_pe_size + SECTOR - 1) / SECTOR;
    put32(info + 488, CLUSTERS - (uefi ? 3 : 1) - blocks);
    put32(info + 492, uefi ? FILE_CLUSTER + blocks : 3);
    put32(info + 508, 0xaa550000);
    return target->write(PART, b) && target->write(PART + 6, b) &&
           target->write(PART + 1, info) && target->write(PART + 7, info);
}

static void entry(uint8_t *p, const char *name, unsigned cluster, unsigned size) {
    copy(p, name, 11);
    p[11] = size ? 0x20 : 0x10;
    put16(p + 16, 33); put16(p + 18, 33); put16(p + 24, 33); // 1980-01-01
    put16(p + 26, (uint16_t)cluster);
    put32(p + 28, size);
}

static bool populate(bool uefi) {
    const uint32_t blocks = (os_install_pe_size + SECTOR - 1) / SECTOR;
    const uint32_t end = FILE_CLUSTER + blocks;
    for (uint32_t i = 0; i < (end + 127) / 128; ++i) {
        uint8_t fat[SECTOR] = {0};
        for (unsigned k = 0; k < 128; ++k) {
            const uint32_t n = i * 128 + k;
            if (n >= end) break;
            if (!uefi && (n == 3 || n == 4)) continue;
            uint32_t val = 0x0fffffff;
            if (!n) val = 0x0ffffff8;
            if (n >= FILE_CLUSTER && n + 1 < end) val = n + 1;
            put32(fat + k * 4, val);
        }
        if (!target->write(FIRST_FAT + i, fat) ||
            !target->write(FIRST_FAT + FAT_SECTORS + i, fat)) return false;
    }
    uint8_t root[SECTOR] = {0};
    if (uefi) {
        uint8_t efi[SECTOR] = {0}, boot[SECTOR] = {0};
        entry(root, "EFI        ", 3, 0);
        entry(efi, ".          ", 3, 0);
        entry(efi + 32, "..         ", 0, 0);
        entry(efi + 64, "BOOT       ", 4, 0);
        entry(boot, ".          ", 4, 0);
        entry(boot + 32, "..         ", 3, 0);
        entry(boot + 64, "BOOTX64 EFI", FILE_CLUSTER, os_install_pe_size);
        if (!target->write(ROOT + 1, efi) || !target->write(ROOT + 2, boot)) return false;
    } else {
        entry(root, "KERNEL  BIN", FILE_CLUSTER, os_install_pe_size);
    }
    if (!target->write(ROOT, root)) return false;
    for (unsigned i = 0; i < blocks; ++i) {
        uint8_t block[SECTOR] = {0};
        const unsigned left = os_install_pe_size - i * SECTOR;
        copy(block, os_install_pe + i * SECTOR, left < SECTOR ? left : SECTOR);
        if (!target->write(FILE_LBA + i, block)) return false;
    }
    return true;
}

bool os_install_available_v1(void) {
    return target && !running && os_install_pe_size >= SECTOR && os_install_pe_size <= PE_LIMIT &&
           os_install_pe[0] == 'M' && os_install_pe[1] == 'Z' && target->available();
}

bool os_install_run_v1(bool uefi, void (*progress)(void *, unsigned), void *context) {
    if (!os_install_available_v1() || !progress) return false;
    running = true;
    progress(context, 0);
    if (!target->begin()) {
        running = false;
        return false;
    }
    uint8_t mbr[SECTOR] = {0};
    partition_record(mbr, uefi);
    progress(context, 10);
    if (!format_volume(uefi)) goto failed;
    progress(context, 30);
    if (!populate(uefi)) goto failed;
    progress(context, 75);
    if (uefi) {
        if (!gpt()) goto failed;
    } else {
        for (unsigned i = 0; i < 32; ++i)
            if (!target->write(1 + i, os_install_stage2 + i * SECTOR)) goto failed;
    }
    progress(context, 95);
    if (!target->commit(mbr)) goto failed;
    progress(context, 100);
    running = false;
    return true;
failed:
    target->cancel();
    running = false;
    return false;
}
#endif
