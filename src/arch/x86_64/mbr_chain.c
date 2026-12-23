#include "mbr_chain.h"

/* DOS LBA partition records, not boot code or a filesystem. The two
 * relative bases differ: logical data is relative to this EBR, the next
 * EBR link to the original primary extended container. */
enum { ENTRY = 446, STRIDE = 16, MAGIC = 510, SECTOR = 512 };

static bool zero(const uint8_t *p, unsigned n) {
    for (unsigned i = 0; i < n; ++i)
        if (p[i]) return false;
    return true;
}

static uint32_t le32(const uint8_t *p) {
    return p[0] | (uint32_t)p[1] << 8 | (uint32_t)p[2] << 16 | (uint32_t)p[3] << 24;
}

static bool extended(uint8_t type) {
    return type == 0x05 || type == 0x0f || type == 0x85;
}

static bool signature(const uint8_t *s) {
    return s[MAGIC] == 0x55 && s[MAGIC + 1] == 0xaa;
}

static bool record(const uint8_t *p) {
    return p[4] && (p[0] == 0 || p[0] == 0x80);
}

static bool span(uint64_t first, uint32_t n, uint64_t low, uint64_t high) {
    return n && first >= low && first < high && n <= high - first;
}

static bool covers(const struct os_mbr_row_v1 *p, uint32_t lba) {
    return lba >= p->first && lba - p->first < p->sectors;
}

static bool overlaps(const struct os_mbr_row_v1 *a, uint32_t first, uint32_t n) {
    return (uint64_t)first < (uint64_t)a->first + a->sectors &&
           (uint64_t)a->first < (uint64_t)first + n;
}

static struct os_mbr_row_v1 row(const uint8_t *p, uint32_t first, uint32_t n,
                                 uint32_t lba, uint8_t number, uint8_t kind) {
    return (struct os_mbr_row_v1){first, n, lba, number, p[4], p[0] == 0x80, kind};
}

static enum os_mbr_status_v1 chain(os_mbr_read_v1 read, void *ctx, uint32_t base,
                                    uint64_t high, struct os_mbr_report_v1 *r) {
    const unsigned primary = r->count;
    uint32_t at = base;
    for (unsigned i = 0; i < OS_MBR_EBR_LIMIT_V1; ++i) {
        for (unsigned j = primary; j < r->count; ++j)
            if (r->rows[j].table_lba == at || covers(&r->rows[j], at))
                return OS_MBR_BAD_TABLE_V1;

        const uint8_t *s = read(ctx, at);
        if (!s) return OS_MBR_IO_V1;
        if (!signature(s)) return OS_MBR_BAD_TABLE_V1;
        const uint8_t *data = s + ENTRY, *link = data + STRIDE;
        if (!zero(link + STRIDE, 2 * STRIDE) || data[4] == 0xee || link[4] == 0xee)
            return OS_MBR_UNSUPPORTED_V1;
        if (!record(data) || extended(data[4])) return OS_MBR_BAD_TABLE_V1;
        const uint32_t n = le32(data + 12);
        const uint64_t first = (uint64_t)at + le32(data + 8);
        if (!span(first, n, (uint64_t)at + 1, high)) return OS_MBR_BAD_TABLE_V1;
        for (unsigned j = primary; j < r->count; ++j) {
            const struct os_mbr_row_v1 *old = &r->rows[j];
            if (overlaps(old, (uint32_t)first, n) ||
                (old->table_lba >= first && old->table_lba - first < n))
                return OS_MBR_BAD_TABLE_V1;
        }
        r->rows[r->count++] = row(data, (uint32_t)first, n, at, i + 5, OS_MBR_LOGICAL_V1);
        if (zero(link, STRIDE)) return OS_MBR_OK_V1;
        const uint64_t next = (uint64_t)base + le32(link + 8);
        if (link[0] || !extended(link[4]) || !span(next, le32(link + 12), base, high))
            return OS_MBR_BAD_TABLE_V1;
        at = (uint32_t)next;
    }
    for (unsigned j = primary; j < r->count; ++j)
        if (r->rows[j].table_lba == at || covers(&r->rows[j], at))
            return OS_MBR_BAD_TABLE_V1;
    return OS_MBR_LIMIT_V1;
}

static enum os_mbr_status_v1 scan(os_mbr_read_v1 read, void *ctx, struct os_mbr_report_v1 *r) {
    const uint8_t *s = read(ctx, 0);
    if (!s) return OS_MBR_IO_V1;
    if (zero(s, SECTOR)) return OS_MBR_NO_TABLE_V1;
    if (!signature(s)) return OS_MBR_BAD_TABLE_V1;
    // Includes both protective and hybrid MBRs, regardless of the EE slot.
    for (unsigned i = 0; i < 4; ++i)
        if (s[ENTRY + i * STRIDE + 4] == 0xee) return OS_MBR_UNSUPPORTED_V1;
    uint32_t base = 0;
    uint64_t high = 0;
    for (unsigned i = 0; i < 4; ++i) {
        const uint8_t *p = s + ENTRY + i * STRIDE;
        if (zero(p, STRIDE)) continue;
        const uint32_t first = le32(p + 8), n = le32(p + 12);
        if (!record(p) || !span(first, n, 1, r->sectors)) return OS_MBR_BAD_TABLE_V1;
        for (unsigned j = 0; j < r->count; ++j)
            if (overlaps(&r->rows[j], first, n)) return OS_MBR_BAD_TABLE_V1;
        const bool container = extended(p[4]);
        if (container) {
            if (base || p[0]) return OS_MBR_UNSUPPORTED_V1;
            base = first;
            high = (uint64_t)first + n;
        }
        r->rows[r->count++] = row(p, first, n, 0, i + 1,
                                   container ? OS_MBR_CONTAINER_V1 : OS_MBR_PRIMARY_V1);
    }
    if (base) return chain(read, ctx, base, high, r);
    return r->count ? OS_MBR_OK_V1 : OS_MBR_NO_TABLE_V1;
}

enum os_mbr_status_v1 os_mbr_scan_v1(uint32_t sectors, os_mbr_read_v1 read, void *ctx,
                                     struct os_mbr_report_v1 *out) {
    if (!out || (uintptr_t)out % _Alignof(struct os_mbr_report_v1)) return OS_MBR_INVALID_V1;
    *out = (struct os_mbr_report_v1){0};
    if (sectors < 2 || !read) return OS_MBR_INVALID_V1;
    struct os_mbr_report_v1 report = {.sectors = sectors};
    const enum os_mbr_status_v1 result = scan(read, ctx, &report);
    if (result == OS_MBR_OK_V1) *out = report;
    return result;
}
