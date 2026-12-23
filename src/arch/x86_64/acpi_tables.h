#ifndef OS_X86_ACPI_TABLES_H
#define OS_X86_ACPI_TABLES_H

#include <os/x86_acpi.h>

/* ACPI 6.5 §5.2. Read only checksummed tables via firmware-
 * specific bounds. No AML execution, port I/O or allocation in the loader. */
enum { HEADER = 36, TABLE_LIMIT = 1024 * 1024, ROOT_ENTRIES = 256 };

static uint64_t le(const uint8_t *p, size_t n) {
    uint64_t v = 0;
    for (size_t i = 0; i < n; ++i) v |= (uint64_t)p[i] << (8 * i);
    return v;
}

static bool signature(const uint8_t *p, const char *s) {
    while (*s) if (*p++ != (uint8_t)*s++) return false;
    return true;
}

static bool checksum(const uint8_t *p, size_t n) {
    uint8_t sum = 0;
    for (size_t i = 0; i < n; ++i) sum += p[i];
    return sum == 0;
}

static const uint8_t *table(os_acpi_view_v1 view, const void *map, uint64_t address,
                            const char *id, size_t limit, size_t *len) {
    if (!address || address > UINT64_MAX - HEADER) return NULL;
    const uint8_t *p = view(map, address, HEADER);
    // A NULL id asks for any checksummed SDT (inventory, not device access).
    if (!p || (id && !signature(p, id))) return NULL;
    const uint64_t first_signature = le(p, 4);
    size_t n = le(p + 4, 4);
    if (n < HEADER || n > limit || n > UINT64_MAX - address) return NULL;
    p = view(map, address, n);
    if (!p || le(p, 4) != first_signature || le(p + 4, 4) != n || !checksum(p, n)) return NULL;
    *len = n;
    return p;
}

struct acpi_root {
    const uint8_t *entries;
    size_t length;
    unsigned stride;
};

static bool acpi_root_read(struct acpi_root *out, os_acpi_view_v1 view,
                           const void *map, uint64_t rsdp) {
    if (!out || !view || !rsdp || rsdp > UINT64_MAX - 36) return false;
    const uint8_t *r = view(map, rsdp, 20);
    if (!r || !signature(r, "RSD PTR ") || !checksum(r, 20)) return false;
    uint64_t root = le(r + 16, 4);
    unsigned stride = 4;
    if (r[15] >= 2) {
        r = view(map, rsdp, 36);
        if (!r) return false;
        size_t n = le(r + 20, 4);
        if (n < 36 || n > 4096 || n > UINT64_MAX - rsdp ||
            !(r = view(map, rsdp, n)) || !signature(r, "RSD PTR ") ||
            r[15] < 2 || le(r + 20, 4) != n || !checksum(r, 20) || !checksum(r, n))
            return false;
        if (le(r + 24, 8)) {
            root = le(r + 24, 8);
            stride = 8;
        }
    }
    size_t len;
    const uint8_t *entries = table(view, map, root, stride == 8 ? "XSDT" : "RSDT",
                                   HEADER + stride * ROOT_ENTRIES, &len);
    if (!entries || (len - HEADER) % stride) return false;
    *out = (struct acpi_root){entries, len, stride};
    return true;
}

#endif
