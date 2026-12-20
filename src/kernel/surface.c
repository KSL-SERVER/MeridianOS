#include <os/pixel_codec.h>
#include <os/surface.h>

bool os_surface_init(struct os_surface *s, const struct os_framebuffer *fb) {
    if (!fb->base || !fb->width || !fb->height ||
        (uint64_t)fb->width * 4 > fb->pitch ||
        (uint64_t)fb->pitch * fb->height > fb->size ||
        fb->size > UINTPTR_MAX - fb->base ||
        (fb->format != OS_PIXEL_RGBX && fb->format != OS_PIXEL_BGRX)) {
        return false;
    }
    *s = (struct os_surface){(volatile uint8_t *)(uintptr_t)fb->base,
                             fb->width, fb->height, fb->pitch, fb->format};
    return true;
}

static volatile uint8_t *pixel(const struct os_surface *s, uint32_t x, uint32_t y) {
    return s->pixels + (uint64_t)y * s->pitch + (uint64_t)x * 4;
}

static void put(volatile uint8_t *p, uint32_t packed) {
    p[0] = (uint8_t)packed;
    p[1] = (uint8_t)(packed >> 8);
    p[2] = (uint8_t)(packed >> 16);
    p[3] = 0;
}

static uint32_t min(uint32_t a, uint32_t b) { return a < b ? a : b; }

void os_surface_fill(const struct os_surface *s, uint32_t x, uint32_t y,
                     uint32_t width, uint32_t height, uint32_t rgb) {
    if (x >= s->width || y >= s->height) return;
    width = min(width, s->width - x);
    height = min(height, s->height - y);
    const uint32_t packed = os_pixel_encode_v1(rgb, s->format == OS_PIXEL_BGRX);
    for (uint32_t row = 0; row < height; ++row) {
        volatile uint8_t *p = pixel(s, x, y + row);
        for (uint32_t col = 0; col < width; ++col, p += 4) put(p, packed);
    }
}

void os_surface_blit(const struct os_surface *dst, uint32_t dst_x, uint32_t dst_y,
                     const struct os_surface *src, uint32_t src_x, uint32_t src_y,
                     uint32_t width, uint32_t height) {
    if (dst_x >= dst->width || dst_y >= dst->height ||
        src_x >= src->width || src_y >= src->height) return;
    width = min(min(width, dst->width - dst_x), src->width - src_x);
    height = min(min(height, dst->height - dst_y), src->height - src_y);
    const bool rgbx = src->format == OS_PIXEL_RGBX;
    for (uint32_t row = 0; row < height; ++row) {
        volatile uint8_t *d = pixel(dst, dst_x, dst_y + row);
        const volatile uint8_t *s = pixel(src, src_x, src_y + row);
        for (uint32_t col = 0; col < width; ++col, d += 4, s += 4) {
            const uint32_t r = s[rgbx ? 0 : 2], g = s[1], b = s[rgbx ? 2 : 0];
            put(d, os_pixel_encode_v1((r << 16) | (g << 8) | b,
                                     dst->format == OS_PIXEL_BGRX));
        }
    }
}
