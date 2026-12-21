#include <os/x86_power.h>

#if OS_SHELL_TOOLS
/* ACPI 6.5 §§5.2, 7.4, 20. Read only checksummed tables via firmware-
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
    const uint8_t *p = address ? view(map, address, HEADER) : NULL;
    if (!p || !signature(p, id)) return NULL;
    size_t n = le(p + 4, 4);
    if (n < HEADER || n > limit) return NULL;
    p = view(map, address, n);
    if (!p || !checksum(p, n)) return NULL;
    *len = n;
    return p;
}

/* Only the static Name (\_S5_, Package {...}) form used by PC firmware.
 * PkgLength includes its own encoding, not the PackageOp. Reject dynamic
 * values, truncated packages and ambiguous duplicate definitions. */
static bool sleep_type(const uint8_t **at, const uint8_t *end, uint8_t *value) {
    const uint8_t *p = *at;
    if (p == end) return false;
    uint8_t opcode = *p++;
    if (opcode <= 1) {
        *value = opcode;
    } else {
        size_t n = opcode == 0x0a ? 1 : opcode == 0x0b ? 2 :
                   opcode == 0x0c ? 4 : opcode == 0x0e ? 8 : 0;
        if (!n || (size_t)(end - p) < n || le(p, n) > 7) return false;
        *value = *p;
        p += n;
    }
    *at = p;
    return true;
}

static bool find_s5(const uint8_t *aml, size_t len, struct os_acpi_power_v1 *out) {
    const uint8_t *end = aml + len;
    bool found = false;
    for (const uint8_t *p = aml; end - p >= 9; ++p) {
        if (*p != 0x08) continue; // NameOp, optional RootChar, NameSeg
        const uint8_t *name = p + 1 + (p[1] == 0x5c);
        if (!signature(name, "_S5_")) continue;
        if (found || name[4] != 0x12) return false;
        const uint8_t *start = name + 5;
        unsigned extra = *start >> 6;
        if (end - start < 1 + extra || (extra && (*start & 0x30))) return false;
        size_t n = *start & (extra ? 15 : 63);
        for (unsigned i = 0; i < extra; ++i) n |= (size_t)start[i + 1] << (4 + i * 8);
        if (n < 4 + extra || n > (size_t)(end - start)) return false;
        const uint8_t *next = start + 1 + extra;
        if (*next++ < 2 || !sleep_type(&next, start + n, &out->type_a) ||
            !sleep_type(&next, start + n, &out->type_b)) return false;
        found = true;
    }
    return found;
}

static bool control(const uint8_t *f, size_t len, unsigned legacy, unsigned ext,
                    uint16_t *out) {
    uint64_t port = le(f + legacy, 4);
    if (len >= ext + 12 && le(f + ext + 4, 8)) {
        const uint8_t *gas = f + ext;
        // Only 16-bit SystemIO; never interpret a memory address as a port.
        if (gas[0] != 1 || gas[1] != 16 || gas[2] || (gas[3] && gas[3] != 2))
            return false;
        port = le(gas + 4, 8);
    }
    if (port && (port < 0x100 || port >= UINT16_MAX || (port & 1))) return false;
    *out = (uint16_t)port;
    return true;
}

static bool fadt(struct os_acpi_power_v1 *out, os_acpi_view_v1 view, const void *map,
                 const uint8_t *f, size_t len) {
    if (len < 116 || (le(f + 112, 4) & (1u << 20)) || f[89] != 2) return false;
    struct os_acpi_power_v1 power = {0};
    if (!control(f, len, 64, 172, &power.pm1a) || !power.pm1a ||
        !control(f, len, 68, 184, &power.pm1b) || power.pm1a == power.pm1b)
        return false;
    // PC SMI_CMD and reset port: don't write to arbitrary AML-selected ports.
    if (le(f + 48, 4) == 0xb2) power.enable = f[52];
    if (len >= 129 && (le(f + 112, 4) & (1u << 10)) &&
        f[116] == 1 && f[117] == 8 && !f[118] && le(f + 120, 8) == 0xcf9 &&
        (f[128] == 6 || f[128] == 14)) power.reset_cf9 = f[128];
    uint64_t dsdt = len >= 148 ? le(f + 140, 8) : 0;
    if (!dsdt) dsdt = le(f + 40, 4);
    size_t size;
    const uint8_t *d = table(view, map, dsdt, "DSDT", TABLE_LIMIT, &size);
    if (!d || !find_s5(d + HEADER, size - HEADER, &power)) return false;
    *out = power;
    return true;
}

bool os_x86_acpi_power_v1(struct os_acpi_power_v1 *out, os_acpi_view_v1 view,
                          const void *map, uint64_t rsdp) {
    if (!out || !view || !rsdp) return false;
    const uint8_t *r = view(map, rsdp, 20);
    if (!r || !signature(r, "RSD PTR ") || !checksum(r, 20)) return false;
    uint64_t root = le(r + 16, 4);
    unsigned stride = 4;
    if (r[15] >= 2) {
        r = view(map, rsdp, 36);
        if (!r) return false;
        size_t n = le(r + 20, 4);
        if (n < 36 || n > 4096 || !(r = view(map, rsdp, n)) || !checksum(r, n)) return false;
        if (le(r + 24, 8)) {
            root = le(r + 24, 8);
            stride = 8;
        }
    }
    size_t len;
    const uint8_t *entries = table(view, map, root, stride == 8 ? "XSDT" : "RSDT",
                                   HEADER + stride * ROOT_ENTRIES, &len);
    if (!entries || (len - HEADER) % stride) return false;
    for (size_t i = HEADER; i < len; i += stride) {
        size_t size;
        const uint8_t *f = table(view, map, le(entries + i, stride), "FACP", 4096, &size);
        if (f) return fadt(out, view, map, f, size);
    }
    return false;
}
#endif
