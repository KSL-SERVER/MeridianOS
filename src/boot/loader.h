#ifndef OS_BOOT_LOADER_H
#define OS_BOOT_LOADER_H

#include <stdbool.h>
#include <stddef.h>
#include <os/boot.h>

#define UEFI_MAP_BYTES (256u * 1024)
#define BIOS_MAX_ENTRIES 128u

// Stage 2 expands older 20-byte E820 replies with attributes = 1.
struct bios_e820_entry {
    uint64_t base, length;
    uint32_t type, attributes;
};

// Both decoders write into the same in-image scratch space. Only the
// final map survives into the kernel; retries replace earlier snapshots.
bool os_uefi_map(struct os_boot_info *boot, const void *raw, size_t size,
                 size_t stride, uint32_t version);
bool os_e820_map(struct os_boot_info *boot, const struct bios_e820_entry *raw,
                 uint32_t count);
// Check the final decoder snapshot, not arbitrary memory from a boot record.
bool os_boot_map_valid_v1(const struct os_boot_info *boot);
// header must point to the trusted, readable first page of our image.
bool os_boot_pe_sections_v1(const uint8_t *header, const struct os_boot_info *info,
                            struct os_boot_sections_v1 *out);
_Noreturn void os_boot_enter(const struct os_boot_info *info);

#endif
