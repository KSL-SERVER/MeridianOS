#include "loader.h"
#include <os/log.h>
#include <os/surface.h>

// Microsoft x64 ABI: RCX = E820, EDX = count, R8 = VBE scanout, R9 = SizeOfImage.
// The BIOS loader maps the PE at its preferred base and identity-maps [0, 4 GiB).
_Static_assert(sizeof(struct bios_e820_entry) == 24, "E820 record");
_Static_assert(sizeof(struct os_framebuffer) == 32 &&
               offsetof(struct os_framebuffer, format) == 28 &&
               OS_PIXEL_RGBX == 0 && OS_PIXEL_BGRX == 1, "VBE handoff");

_Noreturn void os_bios_entry(const struct bios_e820_entry *map, uint32_t count,
                             const struct os_framebuffer *fb, uint64_t image_size) {
    const uint64_t mapped_end = UINT64_C(1) << 32;
    struct os_boot_info boot = {
        .firmware = OS_FIRMWARE_BIOS,
        .serial = os_boot_serial,
        .image_base = 0x200000,
        .image_size = image_size,
    };
    os_serial_init(&boot.serial);
    os_log("BIOS: booting x86-64\n");
    if (!image_size || image_size > mapped_end - boot.image_base)
        os_panic("BIOS image range invalid");
    struct os_surface scanout;
    if (!fb || !os_surface_init(&scanout, fb) || fb->base + fb->size > mapped_end ||
        fb->base < boot.image_base + image_size)
        os_panic("BIOS framebuffer invalid");
    boot.framebuffer = *fb;
    if (!os_e820_map(&boot, map, count))
        os_panic("BIOS E820 map invalid");
    os_boot_enter(&boot);
}
