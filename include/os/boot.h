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

// Internal boot handoff, not an exported application ABI. Normalized map,
// boot info and kernel stack all live inside the loaded image. No pointers
// into firmware protocols or transient real-mode buffers are retained.
struct os_boot_info {
    enum os_firmware firmware;
    struct os_serial serial;
    struct os_framebuffer framebuffer;
    uint64_t image_base;
    uint64_t image_size;
    const struct os_memory_descriptor *memory_map;
    uint64_t descriptor_count;
};

_Noreturn void os_kernel_main(const struct os_boot_info *info);

#endif
