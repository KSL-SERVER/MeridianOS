#ifndef OS_BOOT_H
#define OS_BOOT_H

#include <stdint.h>

// Pixel order in memory, four bytes per pixel. Pitch is bytes, not pixels.
// Row padding is not visible and must be skipped by a compositor.
enum os_pixel_format {
    OS_PIXEL_RGBX,
    OS_PIXEL_BGRX
};

struct os_framebuffer {
    uint64_t base;
    uint64_t size;
    uint32_t width;
    uint32_t height;
    uint32_t pitch;
    enum os_pixel_format format;
};

enum os_firmware { OS_FIRMWARE_UEFI, OS_FIRMWARE_BIOS };

struct os_serial {
    uint64_t base; // Address interpretation is platform-specific.
    uint32_t baud;
};

// Whole pages only. An overlapping reservation always takes priority.
enum os_memory_type { OS_MEMORY_RESERVED, OS_MEMORY_AVAILABLE };
struct os_memory_descriptor {
    uint64_t physical_start;
    uint64_t pages;
    enum os_memory_type type;
};

// Internal loader/kernel ABI, not an application ABI. All ranges use physical
// addresses and byte lengths, except for whole pages in the normalized map.
// V1 reserves the resident image (including this record, immutable map and
// private stack) and the scanout aperture, regardless of available RAM rows.
// No pointers into firmware protocols or transient real-mode buffers survive.
#define OS_BOOT_INFO_VERSION 1u
struct os_boot_info {
    uint32_t version, size;
    enum os_firmware firmware;
    uint32_t descriptor_size;
    struct os_serial serial;
    struct os_framebuffer framebuffer;
    uint64_t image_base;
    uint64_t image_size; // Loaded extent, not the PE file length on disk.
    uint64_t stack_base;
    uint64_t stack_size;
    const struct os_memory_descriptor *memory_map;
    uint64_t descriptor_count;
};

// Derived at validation, not a change to the firmware handoff record.
// The two page-aligned, half-open intervals are ordered; the remainder
// of the resident image is read-only. Stack guards are still excluded.
struct os_boot_sections_v1 {
    uint64_t code_start, code_end;
    uint64_t data_start, data_end;
};
const struct os_boot_sections_v1 *os_boot_get_sections_v1(const struct os_boot_info *info);

// NULL on success. Validate before using even the serial or scanout fields.
const char *os_boot_validate_v1(const struct os_boot_info *info);
_Noreturn void os_kernel_main(const struct os_boot_info *info);

#endif
