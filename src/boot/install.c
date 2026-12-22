#include <os/data_layout.h>
#include <os/install.h>
#include <os/install_io.h>
#include <os/locale.h>
#include <stddef.h>

/* Linked twice: the installed system and regular test images have no
 * embedded copy of themselves. Only the Live media contains the source payload. */
#ifndef OS_LIVE_INSTALLER
bool os_install_payload_present_v1(void) { return false; }
bool os_install_bind_v1(const struct os_install_io_v1 *provider) {
    (void)provider;
    return false;
}
bool os_install_available_v1(void) { return false; }
uint32_t os_install_list_v1(struct os_install_disk_v1 *disks, uint32_t limit) {
    (void)disks; (void)limit;
    return 0;
}
bool os_install_run_selected_v1(const struct os_install_disk_v1 *disk, bool uefi,
                                void (*progress)(void *, unsigned), void *context) {
    (void)disk; (void)uefi; (void)progress; (void)context;
    return false;
}
bool os_install_run_v1(bool uefi, void (*progress)(void *, unsigned), void *context) {
    (void)uefi; (void)progress; (void)context;
    return false;
}
bool os_install_run_localized_v1(const struct os_install_disk_v1 *disk, bool uefi, unsigned language,
                                 void (*progress)(void *, unsigned), void *context) {
    (void)disk; (void)uefi; (void)language; (void)progress; (void)context;
    return false;
}
enum os_install_result_v1 os_install_run_confirmed_v1(
    const struct os_install_disk_v1 *disk, bool uefi, unsigned language,
    void (*progress)(void *, unsigned), void *context) {
    (void)disk; (void)uefi; (void)language; (void)progress; (void)context;
    return OS_INSTALL_FAILED;
}
enum os_install_result_v1 os_upgrade_probe_v1(
    const struct os_install_disk_v1 *disk, struct os_upgrade_plan_v1 *plan) {
    (void)disk; (void)plan;
    return OS_INSTALL_FAILED;
}
enum os_install_result_v1 os_upgrade_run_v1(
    const struct os_upgrade_plan_v1 *plan, void (*progress)(void *, unsigned), void *context) {
    (void)plan; (void)progress; (void)context;
    return OS_INSTALL_FAILED;
}
#else
static const struct os_install_io_v1 *target;
static bool running;

bool os_install_bind_v1(const struct os_install_io_v1 *provider) {
    if (running) return false;
    target = NULL;
    if (!provider || provider->abi != OS_INSTALL_IO_ABI ||
        provider->size < offsetof(struct os_install_io_v1, sectors) || !provider->stamp || !provider->available ||
        !provider->begin || !provider->write || !provider->commit || !provider->cancel)
        return false;
    target = provider;
    return true;
}

/* Disk format: one 62 MiB FAT32 boot partition at 1 MiB. The provider
 * verifies blank media for legacy callers or clears all format metadata
 * for a confirmed replacement. Never rely on unallocated file data being
 * zero. Legacy stage 2 loads the fixed contiguous KERNEL.BIN extent
 * directly, not a second copy outside the partition. Do not defragment it. */
enum {
    SECTOR = OS_INSTALL_SECTOR_BYTES,
    PART = 2048, PART_SIZE = OS_INSTALL_SECTORS - 2 * PART,
    RESERVED = OS_DATA_RESERVED_SECTORS, FAT_SECTORS = OS_DATA_FAT_SECTORS, FIRST_FAT = PART + RESERVED,
    ROOT = FIRST_FAT + 2 * FAT_SECTORS, FILE_CLUSTER = 5,
    FILE_LBA = ROOT + FILE_CLUSTER - 2,
    CLUSTERS = PART_SIZE - RESERVED - 2 * FAT_SECTORS,
    // Stage 2 now stages the payload between 1 MiB and the 2 MiB PE base.
    // The image builder also enforces the narrower Live USB prefix limit.
    PE_LIMIT = 0x200000 - 0x100000, GPT_SECTORS = 32
};
_Static_assert(OS_DATA_PARTITION_START >= PART + PART_SIZE &&
               OS_DATA_PARTITION_START + OS_DATA_PARTITION_SECTORS + GPT_SECTORS < OS_INSTALL_DATA_SECTORS,
               "data and boot partitions must not overlap each other or GPT");
_Static_assert((unsigned)OS_DATA_PARTITION_SECTORS == PART_SIZE &&
               (unsigned)OS_DATA_RESERVED_SECTORS == RESERVED, "matching FAT32 geometry");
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

static uint32_t target_sectors(const struct os_install_disk_v1 *disk) {
    const uint32_t blocks = !target ? 0 :
        target->size >= offsetof(struct os_install_io_v1, list) && target->sectors ? target->sectors() : OS_INSTALL_SECTORS;
    return os_install_capacity_v1(disk ? disk->type : OS_INSTALL_DISK_VIRTIO, blocks) ? blocks : 0;
}

static void partition_record(uint8_t *mbr, bool uefi, uint32_t sectors) {
    if (!uefi) copy(mbr, os_install_mbr, 440);
    copy(mbr + 440, "MRDN", 4);
    uint8_t *part = mbr + 446;
    part[0] = uefi ? 0 : 0x80;
    part[1] = uefi ? 0 : 32;
    part[2] = uefi ? 2 : 33;
    part[4] = uefi ? 0xee : 0x0c;
    part[5] = 0xfe; part[6] = 0xff; part[7] = 0xff;
    put32(part + 8, uefi ? 1 : PART);
    put32(part + 12, uefi ? sectors - 1 : PART_SIZE);
    if (!uefi && sectors >= OS_INSTALL_DATA_SECTORS) {
        part += 16;
        part[1] = part[5] = 0xfe;
        part[2] = part[3] = part[6] = part[7] = 0xff;
        part[4] = 0x0c; // Inactive LBA-accessed FAT32 volume.
        put32(part + 8, OS_DATA_PARTITION_START);
        put32(part + 12, OS_DATA_PARTITION_SECTORS);
    }
    put16(mbr + 510, 0xaa55);
}

static bool gpt(uint32_t sectors) {
    /* UEFI §5.3: the ESP at entry zero; optional general-purpose FAT32
     * data at entry one. Per-install IDs use a timestamp, not for security. */
    static const uint8_t esp_type[16] = {
        0x28,0x73,0x2a,0xc1,0x1f,0xf8,0xd2,0x11,
        0xba,0x4b,0x00,0xa0,0xc9,0x3e,0xc9,0x3b
    };
    static const uint8_t data_type[16] = {
        0xa2,0xa0,0xd0,0xeb,0xe5,0xb9,0x33,0x44,
        0x87,0xc0,0x68,0xb6,0xb7,0x26,0x99,0xc7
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
    if (sectors >= OS_INSTALL_DATA_SECTORS) {
        uint8_t *data = entries + 128;
        copy(data, data_type, 16);
        copy(data + 16, guid, 16);
        data[16 + 5] = 2;
        put32(data + 32, OS_DATA_PARTITION_START);
        put32(data + 40, OS_DATA_PARTITION_START + OS_DATA_PARTITION_SECTORS - 1);
        const char label[] = "Meridian Data";
        for (unsigned i = 0; label[i]; ++i) data[56 + 2 * i] = label[i];
    }
    const uint32_t checksum = crc32(entries, sizeof entries), last = sectors - 1;
    for (unsigned pass = 0; pass < 2; ++pass) {
        const bool backup = pass == 0;
        const uint32_t table = backup ? last - GPT_SECTORS : 2;
        uint8_t header[SECTOR] = {0};
        copy(header, "EFI PART", 8);
        put32(header + 8, 0x10000);
        put32(header + 12, 92);
        put32(header + 24, backup ? last : 1);
        put32(header + 32, backup ? 1 : last);
        put32(header + 40, PART); // Keep the marker and language outside usable LBAs.
        put32(header + 48, last - GPT_SECTORS - 1);
        copy(header + 56, guid, 16);
        put32(header + 72, table);
        put32(header + 80, 128);
        put32(header + 84, 128);
        put32(header + 88, checksum);
        put32(header + 16, crc32(header, 92));
        // Only the first sector has entries; the provider ensures a zeroed tail.
        if (!target->write(table, entries) ||
            !target->write(backup ? last : 1, header)) return false;
    }
    return true;
}

static bool format_volume(uint32_t start, bool uefi) {
    uint8_t b[SECTOR] = {0}, info[SECTOR] = {0};
    os_data_headers_v1(b, info, start);
    if (start == PART) {
        const unsigned blocks = (os_install_pe_size + SECTOR - 1) / SECTOR;
        copy(b + 67, "MRDN", 4);
        put32(info + 488, CLUSTERS - (uefi ? 3 : 1) - blocks);
        put32(info + 492, uefi ? FILE_CLUSTER + blocks : 3);
    }
    return target->write(start, b) && target->write(start + 6, b) &&
           target->write(start + 1, info) && target->write(start + 7, info);
}

static bool format_data(void) {
    const uint32_t start = OS_DATA_PARTITION_START;
    uint8_t fat[SECTOR] = {0};
    os_data_first_fat_v1(fat);
    return format_volume(start, false) &&
           target->write(start + RESERVED, fat) &&
           target->write(start + RESERVED + FAT_SECTORS, fat);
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

bool os_install_payload_present_v1(void) {
    return os_install_pe_size >= SECTOR && os_install_pe_size <= PE_LIMIT &&
           os_install_pe[0] == 'M' && os_install_pe[1] == 'Z';
}

static bool payload_ready(void) {
    return target && !running && os_install_payload_present_v1();
}

bool os_install_available_v1(void) {
    return payload_ready() && target->available() && target_sectors(NULL);
}

uint32_t os_install_list_v1(struct os_install_disk_v1 *disks, uint32_t limit) {
    return payload_ready() && target->size >= offsetof(struct os_install_io_v1, commit_localized) && target->list &&
           disks && limit <= OS_INSTALL_DISK_LIMIT ? target->list(disks, limit) : 0;
}

static enum os_install_result_v1 run(const struct os_install_disk_v1 *selected, uint32_t sectors,
                                     bool uefi, unsigned language, bool confirmed,
                                     void (*progress)(void *, unsigned), void *context) {
    if (language && (target->size < offsetof(struct os_install_io_v1, begin_confirmed) ||
                     !target->commit_localized)) return OS_INSTALL_FAILED;
    running = true;
    progress(context, 0);
    enum os_install_result_v1 status = OS_INSTALL_OK;
    if (confirmed) status = target->begin_confirmed(selected);
    else if (!(selected ? target->begin_selected(selected) : target->begin())) status = OS_INSTALL_FAILED;
    if (status != OS_INSTALL_OK) {
        running = false;
        return status;
    }
    if (target_sectors(selected) != sectors) {
        status = OS_INSTALL_CHANGED;
        goto failed;
    }
    uint8_t mbr[SECTOR] = {0};
    partition_record(mbr, uefi, sectors);
    progress(context, 10);
    status = OS_INSTALL_IO_ERROR;
    if (confirmed && !target->prepare_confirmed()) goto failed;
    if (!format_volume(PART, uefi) ||
        (sectors >= OS_INSTALL_DATA_SECTORS && !format_data())) goto failed;
    progress(context, 30);
    if (!populate(uefi)) goto failed;
    progress(context, 75);
    if (uefi) {
        if (!gpt(sectors)) goto failed;
    } else {
        for (unsigned i = 0; i < 32; ++i)
            if (!target->write(1 + i, os_install_stage2 + i * SECTOR)) goto failed;
    }
    progress(context, 95);
    if (!(language ? target->commit_localized(mbr, language) : target->commit(mbr))) goto failed;
    progress(context, 100);
    running = false;
    return OS_INSTALL_OK;
failed:
    target->cancel();
    running = false;
    return status;
}

bool os_install_run_v1(bool uefi, void (*progress)(void *, unsigned), void *context) {
    return progress && os_install_available_v1() &&
           run(NULL, target_sectors(NULL), uefi, 0, false, progress, context) == OS_INSTALL_OK;
}

static bool selected_ready(const struct os_install_disk_v1 *disk) {
    return payload_ready() && disk && target->size >= offsetof(struct os_install_io_v1, commit_localized) &&
           target->begin_selected && disk->state == OS_INSTALL_DISK_CANDIDATE &&
           os_install_capacity_v1(disk->type, disk->sectors);
}

bool os_install_run_selected_v1(const struct os_install_disk_v1 *disk, bool uefi,
                                void (*progress)(void *, unsigned), void *context) {
    return progress && selected_ready(disk) &&
           run(disk, (uint32_t)disk->sectors, uefi, 0, false, progress, context) == OS_INSTALL_OK;
}

bool os_install_run_localized_v1(const struct os_install_disk_v1 *disk, bool uefi, unsigned language,
                                 void (*progress)(void *, unsigned), void *context) {
    if (!progress || !os_language_valid_v1(language) ||
        !(disk ? selected_ready(disk) : os_install_available_v1())) return false;
    return run(disk, disk ? (uint32_t)disk->sectors : target_sectors(NULL), uefi, language, false,
               progress, context) == OS_INSTALL_OK;
}

enum os_install_result_v1 os_install_run_confirmed_v1(
    const struct os_install_disk_v1 *disk, bool uefi, unsigned language,
    void (*progress)(void *, unsigned), void *context) {
    if (!progress || !os_language_valid_v1(language) || !payload_ready() ||
        target->size < offsetof(struct os_install_io_v1, upgrade_open) || !target->begin_confirmed || !target->prepare_confirmed)
        return OS_INSTALL_FAILED;
    if (!selected_ready(disk)) return OS_INSTALL_PROTECTED;
    return run(disk, (uint32_t)disk->sectors, uefi, language, true, progress, context);
}
#include "upgrade.inc"
#endif
