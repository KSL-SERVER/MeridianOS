#include <os/disk_layout.h>

/* Non-bootable, data-only MBR. A canonical table protects the installer,
 * foreign volumes and unsupported layouts from edits. This checksum detects
 * damage, not forgery; like the existing disk model we exclude hotplug and
 * malicious hardware. Never infer ownership solely from a FAT32 type ID. */
static uint32_t u32(const uint8_t *p) {
    return p[0] | (uint32_t)p[1] << 8 | (uint32_t)p[2] << 16 | (uint32_t)p[3] << 24;
}

static uint64_t u64(const uint8_t *p) {
    return u32(p) | (uint64_t)u32(p + 4) << 32;
}

static bool same(const uint8_t *a, const void *bytes, unsigned n) {
    const uint8_t *b = bytes;
    for (unsigned i = 0; i < n; ++i) if (a[i] != b[i]) return false;
    return true;
}

static uint32_t crc32(const uint8_t *p, unsigned n) {
    uint32_t c = UINT32_MAX;
    while (n--) {
        c ^= *p++;
        for (unsigned i = 0; i < 8; ++i) c = (c >> 1) ^ (c & 1 ? 0xedb88320u : 0u);
    }
    return ~c;
}

uint8_t os_disk_slots_v1(uint32_t sectors) {
    unsigned slots = sectors / OS_DISK_SLOT_STRIDE;
    if (slots > OS_DISK_PART_LIMIT) slots = OS_DISK_PART_LIMIT;
    return (uint8_t)((1u << slots) - 1);
}

void os_disk_encode_mbr_v1(const struct os_managed_layout_v1 *layout, uint32_t sectors, uint8_t mbr[512]) {
    static const uint8_t signature[] = "MERIDIAN_DATA_MBR_V1";
    for (unsigned i = 0; i < 512; ++i) mbr[i] = 0;
    mbr[0] = 0xcd; mbr[1] = 0x18; // Skip this non-boot disk on Legacy.
    for (unsigned i = 0; i < sizeof signature; ++i) mbr[384 + i] = signature[i];
    mbr[408] = layout->used;
    mbr[409] = layout->formatted;
    os_layout_put32_v1(mbr + 412, sectors);
    os_layout_put32_v1(mbr + 440, layout->serial);
    for (unsigned i = 0; i < OS_DISK_PART_LIMIT; ++i) {
        if (!(layout->used & (1u << i))) continue;
        uint8_t *p = mbr + 446 + i * 16;
        p[1] = p[5] = 0xfe;
        p[2] = p[3] = p[6] = p[7] = 0xff;
        // Non-filesystem slot until the format transaction commits.
        p[4] = layout->formatted & (1u << i) ? 0x0c : 0xda;
        os_layout_put32_v1(p + 8, os_disk_slot_v1(i));
        os_layout_put32_v1(p + 12, OS_DATA_PARTITION_SECTORS);
    }
    mbr[510] = 0x55; mbr[511] = 0xaa;
    os_layout_put32_v1(mbr + 416, crc32(mbr, 512));
}

bool os_disk_decode_mbr_v1(const uint8_t mbr[512], uint32_t sectors, struct os_managed_layout_v1 *layout) {
    struct os_managed_layout_v1 found = {mbr[408], mbr[409], u32(mbr + 440)};
    if (!found.serial || (found.used & ~os_disk_slots_v1(sectors)) ||
        (found.formatted & ~found.used)) return false;
    uint8_t expected[512];
    os_disk_encode_mbr_v1(&found, sectors, expected);
    if (!same(mbr, expected, sizeof expected)) return false;
    *layout = found;
    return true;
}

static bool append(struct os_disk_view_v1 *v, uint32_t number, uint32_t type,
                   uint64_t first, uint64_t count) {
    if (!first || !count || first >= v->disk.sectors || count > v->disk.sectors - first) return false;
    for (unsigned i = 0; i < v->count; ++i) {
        const struct os_disk_partition_v1 *p = &v->parts[i];
        if (first < p->start + p->sectors && p->start < first + count) return false;
    }
    if (v->count == OS_DISK_PART_LIMIT) {
        v->truncated = true;
        return true;
    }
    v->parts[v->count++] = (struct os_disk_partition_v1){
        .start = first, .sectors = count, .number = number, .type = type
    };
    return true;
}

/* Informational GPT only. Accept the 128 x 128-byte primary format; no
 * GPT ever authorizes manager writes. Installed DATA requires both tables
 * to separately pass the platform's exact installed_layout validation. */
static bool gpt(struct os_disk_view_v1 *v, const uint8_t *(*read)(uint32_t, unsigned)) {
    const uint8_t *p = read(1, 1);
    if (!p || !same(p, "EFI PART", 8) || u32(p + 8) != 0x10000 || u32(p + 12) != 92 ||
        u64(p + 24) != 1 || u64(p + 32) != v->disk.sectors - 1 || u64(p + 72) != 2 ||
        u32(p + 80) != 128 || u32(p + 84) != 128) return false;
    uint8_t hdr[92];
    for (unsigned i = 0; i < sizeof hdr; ++i) hdr[i] = p[i];
    os_layout_put32_v1(hdr + 16, 0);
    const uint64_t first = u64(p + 40), last = u64(p + 48);
    if (first < 34 || last < first || last > v->disk.sectors - 34 ||
        crc32(hdr, sizeof hdr) != u32(p + 16)) return false;
    const uint32_t checksum = u32(p + 88);
    p = read(2, 32);
    if (!p || crc32(p, 32 * 512) != checksum) return false;
    static const uint8_t zero[16] = {0};
    static const uint8_t esp[16] = {0x28,0x73,0x2a,0xc1,0x1f,0xf8,0xd2,0x11,
                                    0xba,0x4b,0x00,0xa0,0xc9,0x3e,0xc9,0x3b};
    static const uint8_t data[16] = {0xa2,0xa0,0xd0,0xeb,0xe5,0xb9,0x33,0x44,
                                     0x87,0xc0,0x68,0xb6,0xb7,0x26,0x99,0xc7};
    v->table = OS_DISK_TABLE_GPT;
    for (unsigned i = 0; i < 128; ++i, p += 128) {
        if (same(p, zero, 16)) continue;
        const uint64_t start = u64(p + 32), end = u64(p + 40);
        const unsigned type = same(p, esp, 16) ? 0xef : same(p, data, 16) ? 0x07 : 0;
        if (start < first || end < start || end > last ||
            !append(v, i + 1, type, start, end - start + 1)) return false;
    }
    return true;
}

bool os_disk_read_table_v1(struct os_disk_view_v1 *v, const uint8_t mbr[512],
                           const uint8_t *(*read_sectors)(uint32_t, unsigned)) {
    static const uint8_t empty[512];
    if (same(mbr, empty, 512)) {
        v->table = OS_DISK_TABLE_EMPTY;
        return true;
    }
    if (mbr[510] != 0x55 || mbr[511] != 0xaa) return false;
    if (mbr[450] == 0xee) return v->disk.sectors >= 68 && gpt(v, read_sectors);
    v->table = OS_DISK_TABLE_MBR;
    for (unsigned i = 0; i < 4; ++i) {
        const uint8_t *p = mbr + 446 + i * 16;
        if (same(p, empty, 16)) continue;
        if ((p[0] && p[0] != 0x80) || !p[4] ||
            !append(v, i + 1, p[4], u32(p + 8), u32(p + 12))) return false;
    }
    return true;
}

uint32_t os_disk_fs_signature_v1(const uint8_t b[512]) {
    static const uint8_t zero[512];
    if (same(b, zero, 512)) return OS_DISK_FS_NONE;
    if (b[510] != 0x55 || b[511] != 0xaa) return OS_DISK_FS_UNKNOWN;
    if (same(b + 3, "NTFS    ", 8)) return OS_DISK_FS_NTFS;
    if (same(b + 3, "EXFAT   ", 8)) return OS_DISK_FS_EXFAT;
    if (same(b + 82, "FAT32   ", 8) && b[12] == 2 && !b[11] && b[13] &&
        b[16] && u32(b + 36)) return OS_DISK_FS_FAT32;
    return OS_DISK_FS_UNKNOWN;
}
