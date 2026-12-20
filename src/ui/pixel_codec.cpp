#include <os/pixel_codec.h>

uint32_t os_pixel_encode_v1(uint32_t rgb, uint32_t blue_first) {
    rgb &= 0x00ffffffu;
    if (blue_first) return rgb;
    const uint32_t red = (rgb >> 16) & 0xffu;
    const uint32_t green = rgb & 0xff00u;
    const uint32_t blue = (rgb & 0xffu) << 16;
    return red | green | blue;
}
