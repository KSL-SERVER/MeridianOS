#ifndef OS_EARLY_H
#define OS_EARLY_H

#include <stddef.h>
#include <stdint.h>

struct os_boot_info;

enum { OS_EARLY_MAX_BYTES = 65536, OS_EARLY_MAX_LOADS = 8 };

struct os_early_image_v1 {
    const uint8_t *data;
    size_t bytes;
};

// Optional. Call after boot validation and kernel page protections.
// NULL on success. The view borrows immutable image bytes until reboot.
const char *os_boot_get_early_v1(const struct os_boot_info *info, struct os_early_image_v1 *out);

struct os_early_load_v1 {
    uint64_t address; // Candidate user VA, never a kernel pointer.
    uint32_t offset, file_bytes, memory_bytes, flags; // ELF PF_{R,W,X}
};

struct os_early_plan_v1 {
    uint64_t entry;
    uint32_t count, pages;
    struct os_early_load_v1 loads[OS_EARLY_MAX_LOADS];
};

// Trusted caller must provide a readable, immutable span for the whole call.
// No allocation, mappings or execution. Any rejection returns an all-zero plan.
struct os_early_plan_v1 os_early_elf_plan_v1(const uint8_t *data, size_t bytes);

#endif
