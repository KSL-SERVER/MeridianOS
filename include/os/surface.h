#ifndef OS_SURFACE_H
#define OS_SURFACE_H

#include <stdbool.h>
#include <os/boot.h>

// Statically allocated software or scanout surface. Colors use 0x00RRGGBB;
// layout is independent of the owning window and clipping happens at the edge.
struct os_surface {
    volatile uint8_t *pixels;
    uint32_t width, height, pitch;
    enum os_pixel_format format;
};

bool os_surface_init(struct os_surface *s, const struct os_framebuffer *fb);
void os_surface_fill(const struct os_surface *s, uint32_t x, uint32_t y,
                     uint32_t width, uint32_t height, uint32_t rgb);
// Opaque copy, for non-overlapping backing stores; supports format conversion.
void os_surface_blit(const struct os_surface *dst, uint32_t dst_x, uint32_t dst_y,
                     const struct os_surface *src, uint32_t src_x, uint32_t src_y,
                     uint32_t width, uint32_t height);
#endif
