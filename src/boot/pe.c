#include "loader.h"
#include <os/memory.h>
#include <os/early.h>

#define PE_X  UINT32_C(0x20000000)
#define PE_R  UINT32_C(0x40000000)
#define PE_W  UINT32_C(0x80000000)
#define PE_UC UINT32_C(0x04000000)

static uint32_t word(const uint8_t *p) {
    uint32_t v;
    __builtin_memcpy(&v, p, sizeof v);
    return v;
}

static bool named(const uint8_t *p, const char name[8]) {
    for (unsigned i = 0; i < 8; ++i)
        if (p[i] != (uint8_t)name[i]) return false;
    return true;
}

// Only the running kernel's PE32+ profile, not an external executable
// loader. Inspect at most the resident first page. Use RVAs, never the
// preferred ImageBase: UEFI may already have applied relocations.
static bool inspect_pe(const uint8_t *header, const struct os_boot_info *info,
                       struct os_boot_sections_v1 *out, const struct os_early_image_v1 *early) {
    if (!out) return false;
    *out = (struct os_boot_sections_v1){0};
    if (!header || !info || (info->firmware != OS_FIRMWARE_UEFI &&
                             info->firmware != OS_FIRMWARE_BIOS)) return false;
    const uint64_t base = info->image_base, size = info->image_size;
    const bool bios = info->firmware == OS_FIRMWARE_BIOS;
    const uint64_t limit = UINT64_C(1) << (bios ? 32 : 47);
    if (base < OS_PAGE_SIZE || base % OS_PAGE_SIZE || base >= limit ||
        size < OS_PAGE_SIZE || size > limit - base || size > 32u * 1024 * 1024)
        return false;
    const uint32_t pe = word(header + 0x3c);
    if ((word(header) & 0xffff) != 0x5a4d || pe < 64 || pe > OS_PAGE_SIZE - 24 ||
        word(header + pe) != 0x4550) return false;

    const uint32_t machine = word(header + pe + 4), count = machine >> 16;
    const uint32_t opt_size = word(header + pe + 20) & 0xffff;
    const uint32_t opt = pe + 24;
    if ((machine & 0xffff) != 0x8664 || !count || count > 96 ||
        opt_size < 112 || opt_size > OS_PAGE_SIZE - opt ||
        (word(header + opt) & 0xffff) != 0x20b ||
        (word(header + opt + 68) & 0xffff) != 10 ||
        word(header + opt + 32) != OS_PAGE_SIZE) return false;

    const uint32_t entry = word(header + opt + 16);
    const uint32_t span = word(header + opt + 56);
    const uint32_t headers = word(header + opt + 60);
    const uint32_t table = opt + opt_size;
    if (!span || span % OS_PAGE_SIZE || span > size || (bios && span != size) ||
        headers > OS_PAGE_SIZE || table + 40 * count > headers) return false;

    // Require consecutive page-aligned sections: only .text may execute,
    // only .data (including BSS) may be written. A raw file alignment pad
    // may extend to the last virtual page, but never into a different page.
    struct os_boot_sections_v1 result = {0};
    uint64_t next = OS_PAGE_SIZE;
    bool found_early = false;
    for (uint32_t i = 0; i < count; ++i) {
        const uint8_t *s = header + table + i * 40;
        const uint32_t bytes = word(s + 8), rva = word(s + 12), raw = word(s + 16);
        const uint32_t flags = word(s + 36);
        const uint64_t rounded = ((uint64_t)bytes + OS_PAGE_SIZE - 1) &
                                 ~(uint64_t)(OS_PAGE_SIZE - 1);
        if (!bytes || rva != next || raw > rounded || next + rounded > span ||
            !(flags & PE_R) || (flags & PE_UC)) return false;
        // Only the optional, post-paging query requires a dedicated
        // initialized, non-discardable, read-only section matching the
        // linker span exactly. Never include PE file alignment padding.
        if (early && named(s, ".early\0")) {
            if (found_early || flags != (PE_R | 0x40) || raw < bytes ||
                base + rva != (uintptr_t)early->data || bytes != early->bytes)
                return false;
            found_early = true;
        }
        next += rounded;
        if (flags & PE_X) {
            if ((flags & PE_W) || result.code_start || result.data_start ||
                !named(s, ".text\0\0") || raw < bytes ||
                entry < rva || entry - rva >= bytes) return false;
            result.code_start = base + rva;
            result.code_end = base + next;
        } else if (flags & PE_W) {
            if (result.data_start || !named(s, ".data\0\0")) return false;
            result.data_start = base + rva;
            result.data_end = base + next;
        }
    }
    if (next != span || !result.code_start || !result.data_start ||
        (early && !found_early)) return false;
    *out = result;
    return true;
}

bool os_boot_pe_sections_v1(const uint8_t *header, const struct os_boot_info *info,
                            struct os_boot_sections_v1 *out) {
    return inspect_pe(header, info, out, NULL);
}

#if OS_EARLY_ELF
#include "cksum.h"

extern const uint8_t __ImageBase[], os_early_begin[], os_early_end[];
extern const uint32_t os_early_sum;

const char *os_boot_get_early_v1(const struct os_boot_info *info, struct os_early_image_v1 *out) {
    if (!out) return "invalid output";
    *out = (struct os_early_image_v1){0};
    const uintptr_t start = (uintptr_t)os_early_begin, end = (uintptr_t)os_early_end;
    if (!os_boot_get_sections_v1(info) || info->image_base != (uintptr_t)__ImageBase ||
        end <= start || end - start > OS_EARLY_MAX_BYTES)
        return "handoff";
    const struct os_early_image_v1 candidate = {os_early_begin, end - start};
    struct os_boot_sections_v1 sections;
    if (!inspect_pe(__ImageBase, info, &sections, &candidate)) return "PE transport";
    if (media_sum(candidate.data, (unsigned)candidate.bytes) != os_early_sum)
        return "checksum";
    *out = candidate;
    return NULL;
}
#endif
