/* Included only in the Live installer translation unit. Use the same
 * geometry and encoders as install, never the destructive install path.
 * Original A stays intact. B and C each have dedicated FAT sectors, PE
 * space and (on BIOS) an EDD stage 2. The authoritative selector is one
 * sector: EFI/BOOT on UEFI, or the MBR on BIOS. */
#include <os_build_version.h>

enum { SLOT_A, SLOT_B, SLOT_C, SLOT_COUNT };
static const uint32_t cluster[SLOT_COUNT] = {FILE_CLUSTER, OS_UP_CLUSTER_B, OS_UP_CLUSTER_C};
_Static_assert((unsigned)OS_UP_ROOT == ROOT && OS_UP_SLOT_BLOCKS * SECTOR == PE_LIMIT &&
               OS_UP_CLUSTER_B % 128 == 0 && OS_UP_CLUSTER_C % 128 == 0 &&
               OS_UP_CLUSTER_B > FILE_CLUSTER + OS_UP_SLOT_BLOCKS &&
               OS_UP_CLUSTER_C + OS_UP_SLOT_BLOCKS <= CLUSTERS &&
               ROOT + OS_UP_CLUSTER_B - 2 == 8222 && ROOT + OS_UP_CLUSTER_C - 2 == 10270 &&
               OS_UP_STAGE_B == 128 && OS_UP_STAGE_C == 160, "upgrade layout");

extern const uint8_t os_upgrade_mbr[2][SECTOR], os_upgrade_stage2[2][32 * SECTOR];
extern const uint32_t os_upgrade_checksums[5];

struct boot_snapshot {
    uint8_t mbr[SECTOR], dir[SECTOR];
    uint32_t bytes[SLOT_COUNT];
    unsigned active, next;
    bool uefi;
};

/* No dynamic allocations or large kernel stack frames. Serialized by
 * the same running flag and BSP transaction as installation. */
static uint8_t old_image[PE_LIMIT];

static bool eq(const void *a, const void *b, size_t n) {
    const uint8_t *x = a, *y = b;
    while (n--) if (*x++ != *y++) return false;
    return true;
}

static uint16_t word(const uint8_t *p) {
    return p[0] | (uint16_t)p[1] << 8;
}

static uint32_t dword(const uint8_t *p) {
    return word(p) | (uint32_t)word(p + 2) << 16;
}

/* POSIX cksum of packaged boot files. Detect accidental corruption; this
 * is NOT authentication, a trusted Live medium remains a prerequisite. */
static uint32_t media_sum(const uint8_t *p, unsigned n) {
    uint32_t c = 0;
    unsigned length = n;
    while (n || length) {
        if (n) { c ^= (uint32_t)*p++ << 24; --n; }
        else { c ^= (uint32_t)length << 24; length >>= 8; }
        for (unsigned i = 0; i < 8; ++i)
            c = c << 1 ^ (c >> 31 ? 0x04c11db7u : 0);
    }
    return ~c;
}

static bool digit(char c) { return c >= '0' && c <= '9'; }

static bool valid_version(const char *s) {
    if (*s++ != 'v') return false;
    for (unsigned i = 0; i < 3; ++i) {
        if (!digit(*s)) return false;
        while (digit(*s)) ++s;
        if (i < 2 && *s++ != '.') return false;
    }
    return !*s;
}

/* Numeric ordering without converting the build's up-to-48-byte tag to
 * integers. Leading zeroes do not turn an equal release into a newer one. */
static bool newer(const char *a, const char *b) {
    for (unsigned i = 0; i < 3; ++i) {
        ++a; ++b; // v or .
        while (*a == '0') ++a;
        while (*b == '0') ++b;
        unsigned left = 0, right = 0;
        while (digit(a[left])) ++left;
        while (digit(b[right])) ++right;
        if (left != right) return left > right;
        for (unsigned j = 0; j < left; ++j)
            if (a[j] != b[j]) return a[j] > b[j];
        a += left; b += right;
    }
    return false;
}

/* Existing v0.1.8 installations carry no separate version sector. Read
 * the exact kernel banner from the PE's read-only initialized data, not a
 * guessed substring on the disk or a version written before cutover. */
static bool image_version(const uint8_t *image, uint32_t size, char out[64]) {
    static const char banner[] = "Meridian OS | x86-64 | ";
    const unsigned prefix = sizeof banner - 1;
    if (size < SECTOR || size > PE_LIMIT || word(image) != 0x5a4d) return false;
    const uint32_t pe = dword(image + 60);
    if (pe < 64 || pe > size - 24 - 240 || dword(image + pe) != 0x4550 ||
        word(image + pe + 4) != 0x8664 || word(image + pe + 20) != 240 ||
        word(image + pe + 24) != 0x20b || word(image + pe + 24 + 68) != 10)
        return false;
    const unsigned count = word(image + pe + 6), sections = pe + 24 + 240;
    if (!count || count > (size - sections) / 40) return false;
    bool found = false;
    for (unsigned i = 0; i < count; ++i) {
        const uint8_t *s = image + sections + 40 * i;
        const uint32_t start = dword(s + 20), bytes = dword(s + 16);
        if (start > size || bytes > size - start) return false;
        if (!eq(s, ".rdata\0", 8)) continue;
        if ((dword(s + 36) & 0xe0000040u) != 0x40000040u) return false;
        const uint8_t *p = image + start;
        for (unsigned j = 0; j + prefix < bytes; ++j) {
            if (p[j] != 'M' || !eq(p + j, banner, prefix)) continue;
            if (found) return false;
            unsigned pos = j + prefix, length = 0;
            while (pos < bytes && length < 48 && p[pos] != '\n' && p[pos])
                out[length++] = (char)p[pos++];
            if (pos + 1 >= bytes || p[pos] != '\n' || p[pos + 1]) return false;
            out[length] = 0;
            if (!valid_version(out)) return false;
            found = true;
        }
    }
    return found;
}

static bool valid_media(char version[64]) {
    if (!image_version(os_install_pe, os_install_pe_size, version) ||
        !eq(version, OS_BUILD_VERSION, sizeof OS_BUILD_VERSION) ||
        media_sum(os_install_pe, os_install_pe_size) != os_upgrade_checksums[0]) return false;
    for (unsigned i = 0; i < 2; ++i)
        if (media_sum(os_upgrade_mbr[i], SECTOR) != os_upgrade_checksums[1 + i] ||
            media_sum(os_upgrade_stage2[i], 32 * SECTOR) != os_upgrade_checksums[3 + i])
            return false;
    return true;
}

static const char *kernel_name(bool uefi) {
    return uefi ? "BOOTX64 EFI" : "KERNEL  BIN";
}

static unsigned slot_id(const uint8_t *p) {
    for (unsigned i = 0; i < SLOT_COUNT; ++i)
        if (word(p + 26) == cluster[i] && !word(p + 20)) return i;
    return SLOT_COUNT;
}

/* Reject third-party, modified or ambiguous boot directories. In Legacy
 * mode an interrupted publication can leave the descriptive directory one
 * generation ahead of the MBR. Keep the old PE discoverable in that case. */
static bool boot_entries(struct boot_snapshot *snap) {
    static const uint8_t zero[SECTOR];
    uint8_t expected[SECTOR] = {0}, block[SECTOR];
    const bool efi = snap->uefi;
    if (efi) {
        entry(expected, "EFI        ", 3, 0);
        if (!target->upgrade_read(ROOT, 1, block) || !eq(block, expected, SECTOR)) return false;
        copy(expected, zero, SECTOR);
        entry(expected, ".          ", 3, 0);
        entry(expected + 32, "..         ", 0, 0);
        entry(expected + 64, "BOOT       ", 4, 0);
        if (!target->upgrade_read(ROOT + 1, 1, block) || !eq(block, expected, SECTOR)) return false;
        copy(expected, zero, SECTOR);
        entry(expected, ".          ", 4, 0);
        entry(expected + 32, "..         ", 3, 0);
    }
    if (!target->upgrade_read(ROOT + (efi ? 2 : 0), 1, snap->dir)) return false;
    unsigned offset = efi ? 64 : 0;
    const unsigned named = slot_id(snap->dir + offset);
    if (named == SLOT_COUNT) return false;
    const unsigned entries = named == SLOT_A ? 1 : snap->dir[offset + 64] ? 3 : 2;
    for (unsigned i = 0; i < entries; ++i, offset += 32) {
        const uint8_t *p = snap->dir + offset;
        const unsigned id = slot_id(p);
        const uint32_t n = dword(p + 28);
        if (id == SLOT_COUNT || (i == 1 && id != SLOT_A) ||
            snap->bytes[id] || n < SECTOR || n > PE_LIMIT) return false;
        snap->bytes[id] = n;
        entry(expected + offset, !i ? kernel_name(efi) :
              i == 1 ? "ORIGINALBAK" : "PREVIOUSBAK", cluster[id], n);
    }
    if (!eq(expected, snap->dir, SECTOR)) return false;
    if (efi) snap->active = named;
    else if (eq(snap->mbr, os_install_mbr, 440)) snap->active = SLOT_A;
    else if (eq(snap->mbr, os_upgrade_mbr[0], 440)) snap->active = SLOT_B;
    else if (eq(snap->mbr, os_upgrade_mbr[1], 440)) snap->active = SLOT_C;
    else return false;
    snap->next = snap->active == SLOT_B ? SLOT_C : SLOT_B;
    return snap->bytes[snap->active] != 0;
}

static uint32_t file_blocks(uint32_t bytes) {
    return (bytes + SECTOR - 1) / SECTOR;
}


/* Boot directories reference only the fixed cluster extents above.
 * Validate both copies, including reserved and directory entries. An
 * interrupted staging write may leave a partial contiguous chain solely
 * in the inactive slot. No foreign chain is followed, extended or freed. */
static bool boot_fat(const struct boot_snapshot *snap) {
    for (unsigned id = SLOT_A; id < SLOT_COUNT; ++id) {
        const uint32_t first = cluster[id] / 128;
        const uint32_t rows = OS_UP_SLOT_BLOCKS / 128 + (id == SLOT_A);
        const uint32_t blocks = file_blocks(snap->bytes[id]);
        for (unsigned copy_id = 0; copy_id < 2; ++copy_id) {
            const unsigned base = FIRST_FAT + copy_id * FAT_SECTORS + first;
            for (unsigned r = 0; r < rows; ++r) {
                uint8_t row[SECTOR];
                if (!target->upgrade_read(base + r, 1, row)) return false;
                for (unsigned k = 0; k < 128; ++k) {
                    const uint32_t n = (first + r) * 128 + k;
                    const uint32_t v = dword(row + 4 * k);
                    if (id == snap->next) {
                        if (v && v != 0x0fffffff && (v != n + 1 || n + 1 >= cluster[id] + OS_UP_SLOT_BLOCKS))
                            return false;
                    } else {
                        const uint32_t expected = !n ? 0x0ffffff8u :
                            n < FILE_CLUSTER ? (!snap->uefi && n > 2 ? 0 : 0x0fffffffu) :
                            n >= cluster[id] + blocks ? 0 :
                            n + 1 == cluster[id] + blocks ? 0x0fffffffu : n + 1;
                        if (v != expected) return false;
                    }
                }
            }
        }
    }
    return true;
}

static enum os_install_result_v1 inspect_boot(struct os_upgrade_plan_v1 *plan,
                                               struct boot_snapshot *snap) {
    uint8_t bpb[SECTOR] = {0}, info[SECTOR] = {0}, block[SECTOR];
    os_data_headers_v1(bpb, info, PART);
    copy(bpb + 67, "MRDN", 4);
    for (unsigned i = 0; i < 2; ++i) {
        if (!target->upgrade_read(PART + i * 6, 1, block)) return OS_INSTALL_IO_ERROR;
        if (!eq(block, bpb, SECTOR)) return OS_INSTALL_PROTECTED;
    }
    if (!target->upgrade_read(0, 1, snap->mbr)) return OS_INSTALL_IO_ERROR;
    plan->uefi = snap->uefi = snap->mbr[450] == 0xee;
    if (!boot_entries(snap) || !boot_fat(snap)) return OS_INSTALL_PROTECTED;
    const uint32_t length = snap->bytes[snap->active];
    if (!target->upgrade_read(ROOT + cluster[snap->active] - 2, file_blocks(length), old_image))
        return OS_INSTALL_IO_ERROR;
    if (!image_version(old_image, length, plan->current) || !valid_media(plan->target))
        return OS_INSTALL_UNKNOWN_VERSION;
    plan->fingerprint = crc32(old_image, length) ^ crc32(snap->dir, SECTOR) ^
                        crc32(snap->mbr, SECTOR);
    return newer(plan->target, plan->current) ? OS_INSTALL_OK : OS_INSTALL_NOT_NEWER;
}

static bool stage_payload(const struct boot_snapshot *snap) {
    const uint32_t c = cluster[snap->next], blocks = file_blocks(os_install_pe_size);
    const unsigned slot = snap->next - SLOT_B;
    for (unsigned i = 0; i < blocks; ++i) {
        uint8_t block[SECTOR] = {0};
        const unsigned left = os_install_pe_size - i * SECTOR;
        copy(block, os_install_pe + i * SECTOR, left < SECTOR ? left : SECTOR);
        if (!target->upgrade_write(ROOT + c - 2 + i, block)) return false;
    }
    if (!snap->uefi) {
        const unsigned stage = slot ? OS_UP_STAGE_C : OS_UP_STAGE_B;
        for (unsigned i = 0; i < 32; ++i)
            if (!target->upgrade_write(stage + i, os_upgrade_stage2[slot] + i * SECTOR))
                return false;
    }
    // Mark free space and next allocation unknown instead of leaving
    // stale hints after relocating the PE. This never touches DATA.
    uint8_t bpb[SECTOR] = {0}, info[SECTOR] = {0};
    os_data_headers_v1(bpb, info, PART);
    if (!target->upgrade_write(PART + 1, info) || !target->upgrade_write(PART + 7, info))
        return false;
    for (unsigned r = 0; r < OS_UP_SLOT_BLOCKS / 128; ++r) {
        uint8_t row[SECTOR] = {0};
        for (unsigned i = 0; i < 128; ++i) {
            const unsigned index = r * 128 + i;
            if (index < blocks)
                put32(row + 4 * i, index + 1 == blocks ? 0x0fffffff : c + index + 1);
        }
        const uint32_t first = FIRST_FAT + c / 128 + r;
        if (!target->upgrade_write(first, row) ||
            !target->upgrade_write(first + FAT_SECTORS, row)) return false;
    }
    return target->upgrade_flush();
}

static enum os_install_result_v1 publish_boot(const struct boot_snapshot *snap) {
    const uint32_t lba = ROOT + (snap->uefi ? 2 : 0);
    uint8_t dir[SECTOR] = {0}, block[SECTOR];
    if (!target->upgrade_read(lba, 1, block) || !eq(block, snap->dir, SECTOR) ||
        !target->upgrade_read(0, 1, block) || !eq(block, snap->mbr, SECTOR))
        return OS_INSTALL_CHANGED;
    if (snap->uefi) copy(dir, snap->dir, 64);
    uint8_t *p = dir + (snap->uefi ? 64 : 0);
    entry(p, kernel_name(snap->uefi), cluster[snap->next], os_install_pe_size);
    entry(p + 32, "ORIGINALBAK", FILE_CLUSTER, snap->bytes[SLOT_A]);
    if (snap->active != SLOT_A)
        entry(p + 64, "PREVIOUSBAK", cluster[snap->active], snap->bytes[snap->active]);

    /* Atomic 512-byte sector writes and correct FLUSH semantics are a
     * device prerequisite. No compensating writes on ambiguous completion.
     * A BIOS stage addresses the PE by LBA, independent of the FAT name;
     * only replacing the MBR after the directory barrier activates it. */
    if (!target->upgrade_write(lba, dir) || !target->upgrade_flush())
        return snap->uefi ? OS_INSTALL_COMMIT_UNCERTAIN : OS_INSTALL_IO_ERROR;
    if (!snap->uefi) {
        copy(block, os_upgrade_mbr[snap->next - SLOT_B], 440);
        if (!target->upgrade_write(0, block) || !target->upgrade_flush())
            return OS_INSTALL_COMMIT_UNCERTAIN;
    }
    return OS_INSTALL_OK;
}

static enum os_install_result_v1 upgrade(const struct os_install_disk_v1 *disk,
                                        struct os_upgrade_plan_v1 *fresh,
                                        const struct os_upgrade_plan_v1 *approved,
                                        void (*progress)(void *, unsigned), void *context) {
    if (!payload_ready() || !disk || !fresh || target->size < sizeof *target ||
        !target->upgrade_open || !target->upgrade_read || !target->upgrade_arm ||
        !target->upgrade_write || !target->upgrade_flush || !target->upgrade_close)
        return OS_INSTALL_FAILED;
    running = true;
    *fresh = (struct os_upgrade_plan_v1){.disk = *disk};
    struct boot_snapshot snap = {0};
    enum os_install_result_v1 result = target->upgrade_open(disk);
    if (result == OS_INSTALL_OK) {
        result = inspect_boot(fresh, &snap);
        if (approved && result == OS_INSTALL_OK) {
            if (approved->fingerprint != fresh->fingerprint || approved->uefi != fresh->uefi ||
                !eq(approved->current, fresh->current, sizeof fresh->current) ||
                !eq(approved->target, fresh->target, sizeof fresh->target) ||
                !target->upgrade_arm(snap.uefi, cluster[snap.next])) {
                result = OS_INSTALL_CHANGED;
            } else {
                progress(context, 10);
                if (!stage_payload(&snap)) result = OS_INSTALL_IO_ERROR;
                else {
                    progress(context, 95);
                    result = publish_boot(&snap);
                    if (result == OS_INSTALL_OK) progress(context, 100);
                }
            }
        }
        target->upgrade_close();
    }
    running = false;
    return result;
}

enum os_install_result_v1 os_upgrade_probe_v1(
    const struct os_install_disk_v1 *disk, struct os_upgrade_plan_v1 *plan) {
    return upgrade(disk, plan, NULL, NULL, NULL);
}

enum os_install_result_v1 os_upgrade_run_v1(
    const struct os_upgrade_plan_v1 *plan, void (*progress)(void *, unsigned), void *context) {
    if (!plan || !progress) return OS_INSTALL_FAILED;
    struct os_upgrade_plan_v1 fresh;
    return upgrade(&plan->disk, &fresh, plan, progress, context);
}
