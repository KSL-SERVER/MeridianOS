#ifndef OS_PIXEL_CODEC_H
#define OS_PIXEL_CODEC_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Internal ABI v1: input 0x00RRGGBB; return four scanout bytes packed from
 * lowest to highest address. Zero selects RGBX, one selects BGRX.
 * The high byte is zero; callers must reject unsupported framebuffer formats. */
uint32_t os_pixel_encode_v1(uint32_t rgb, uint32_t blue_first);

#ifdef __cplusplus
}
#endif

#endif
