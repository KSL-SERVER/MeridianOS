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

// UEFI descriptor v1 prefix. DescriptorSize may include trailing padding.
#define OS_MEMORY_CONVENTIONAL 7u
struct os_memory_descriptor {
    uint32_t type;
    uint32_t reserved;
    uint64_t physical_start;
    uint64_t virtual_start;
    uint64_t pages;
    uint64_t attributes;
};

// Internal boot handoff, not an exported application ABI. Map storage, the
// boot_info itself and the kernel stack all live inside the loaded PE image.
// No firmware-owned protocol pointers survive ExitBootServices.
struct os_boot_info {
    struct os_framebuffer framebuffer;
    uint64_t image_base;
    uint64_t image_size;
    const void *memory_map;
    uint64_t descriptor_count;
    uint64_t descriptor_size;
};

static inline const struct os_memory_descriptor *
os_memory_descriptor_at(const struct os_boot_info *info, uint64_t index) {
    const uint8_t *base = info->memory_map;
    return (const struct os_memory_descriptor *)(base + index * info->descriptor_size);
}

_Noreturn void os_kernel_main(const struct os_boot_info *info);

#endif
