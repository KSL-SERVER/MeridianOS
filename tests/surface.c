#include <assert.h>
#include <stdint.h>
#include <string.h>
#include <os/surface.h>

int main(void) {
    uint8_t input[24], output[24];
    memset(input, 0xa5, sizeof input);
    memset(output, 0x5a, sizeof output);
    struct os_framebuffer f = {
        .base = (uintptr_t)input, .size = sizeof input, .width = 2,
        .height = 2, .pitch = 12, .format = OS_PIXEL_RGBX,
    };
    struct os_surface src, dst;
    assert(os_surface_init(&src, &f));
    f.base = (uintptr_t)output;
    f.format = OS_PIXEL_BGRX;
    assert(os_surface_init(&dst, &f));
    f.size--;
    assert(!os_surface_init(&dst, &f)); // rejects unusable scanout range
    f.size++;
    f.pitch = 7;
    assert(!os_surface_init(&dst, &f));
    os_surface_fill(&src, 1, 0, 400, 400, 0x123456);
    assert(input[0] == 0xa5 && input[8] == 0xa5);
    assert(input[4] == 0x12 && input[5] == 0x34 && input[6] == 0x56 && input[7] == 0);
    assert(input[16] == 0x12 && input[20] == 0xa5);
    os_surface_blit(&dst, 0, 1, &src, 1, 0, 200, 200);
    assert(output[12] == 0x56 && output[13] == 0x34 && output[14] == 0x12 && output[15] == 0);
    assert(output[16] == 0x5a && output[0] == 0x5a);
    os_surface_fill(&src, UINT32_MAX, 0, 1, 1, 0);
    assert(input[0] == 0xa5);
    return 0;
}
