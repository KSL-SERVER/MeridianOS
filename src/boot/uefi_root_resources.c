#include "uefi_root_resources.h"

/* UEFI 2.11 §14.2.18: fixed QWord resource layout and EndTag. The
 * Granularity field here is memory width, not an ACPI alignment mask. */
static uint64_t le64(const uint8_t *p) {
    uint64_t value = 0;
    for (unsigned i = 0; i < 8; ++i) value |= (uint64_t)p[i] << (8 * i);
    return value;
}

static bool decode(const uint8_t *p, uint64_t phys_limit, struct os_root_resource_range_v1 *r) {
    const unsigned type = p[3], general = p[4], specific = p[5];
    const uint64_t width = le64(p + 6), first = le64(p + 14), last = le64(p + 22),
                   translation = le64(p + 30), len = le64(p + 38);
    // Accept positive-decoding producers only; the two Fixed bits may vary.
    if (p[0] != 0x8a || p[1] != 0x2b || p[2] || (general & ~0x0cu) ||
        translation || !len || len > UINT64_MAX - first || last != first + len - 1)
        return false;
    const uint64_t limit = first + len;
    switch (type) {
    case OS_ROOT_MEM_V1:
        if ((width != 32 && width != 64) || (specific & ~7u) ||
            (width == 32 && limit > (UINT64_C(1) << 32)) || limit > phys_limit) return false;
        break;
    case OS_ROOT_IO_V1:
        if (width || (specific & ~3u) || limit > 65536) return false;
        break;
    case OS_ROOT_BUS_V1:
        if (width || specific || first != 0 || limit > 256) return false;
        break;
    default:
        return false;
    }
    *r = (struct os_root_resource_range_v1){
        .first = first, .limit = limit, .type = type, .width = width, .attributes = specific
    };
    return true;
}

bool os_uefi_root_parse_v1(const uint8_t *p, size_t bytes, uint32_t segment, uint32_t pa_bits,
                            struct os_root_resource_report_v1 *out) {
    if (!out || (uintptr_t)out % _Alignof(struct os_root_resource_report_v1)) return false;
    *out = (struct os_root_resource_report_v1){0};
    if (!p || segment != 0 || pa_bits < 32 || pa_bits > 52 ||
        bytes < OS_ROOT_RESOURCE_QWORD_V1 + 2 || bytes > OS_ROOT_RESOURCE_BYTES_MAX_V1 ||
        bytes > UINTPTR_MAX - (uintptr_t)p ||
        (bytes - 2) % OS_ROOT_RESOURCE_QWORD_V1 || p[bytes - 2] != 0x79) return false;
    if (p[bytes - 1]) {
        uint8_t sum = 0;
        for (size_t i = 0; i < bytes; ++i) sum += p[i];
        if (sum) return false;
    }

    struct os_root_resource_report_v1 report = {.segment = segment};
    bool saw_bus = false;
    for (size_t pos = 0; pos < bytes - 2; pos += OS_ROOT_RESOURCE_QWORD_V1) {
        struct os_root_resource_range_v1 r;
        if (!decode(p + pos, UINT64_C(1) << pa_bits, &r)) return false;
        if (r.type == OS_ROOT_BUS_V1) {
            if (saw_bus) return false;
            saw_bus = true;
        }
        for (uint32_t i = 0; i < report.count; ++i) {
            const struct os_root_resource_range_v1 *other = &report.ranges[i];
            if (other->type == r.type && other->first < r.limit && r.first < other->limit) return false;
        }
        report.ranges[report.count++] = r;
    }
    if (!saw_bus) return false;
    *out = report;
    return true;
}
