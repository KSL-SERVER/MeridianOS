#include "uefi.h"
#include <os/boot.h>
#include <os/log.h>

static const struct efi_guid loaded_image_id = {
    0x5b1b31a1, 0x9562, 0x11d2, {0x8e, 0x3f, 0x00, 0xa0, 0xc9, 0x69, 0x72, 0x3b}
};
static const struct efi_guid graphics_output_id = {
    0x9042a9de, 0x23dc, 0x4a38, {0x96, 0xfb, 0x7a, 0xde, 0xd0, 0x80, 0x51, 0x6a}
};

static struct os_boot_info boot;
_Alignas(16) static uint8_t kernel_stack[64 * 1024];
_Alignas(16) static uint8_t map_buffer[256 * 1024];

_Noreturn void os_boot_handoff(const struct os_boot_info *info, void *stack_top);

static efi_status get_image(struct efi_boot_services *services, void *handle) {
    void *protocol = NULL;
    efi_status status = services->handle_protocol(handle, &loaded_image_id, &protocol);
    if (status != 0) return status;

    const struct efi_loaded_image *image = protocol;
    if (!image || !image->base || !image->size ||
        image->size > UINT64_MAX - (uintptr_t)image->base)
        return EFI_LOAD_ERROR;
    boot.image_base = (uintptr_t)image->base;
    boot.image_size = image->size;
    return 0;
}

static efi_status get_framebuffer(struct efi_boot_services *services) {
    void *protocol = NULL;
    efi_status status = services->locate_protocol(&graphics_output_id, NULL, &protocol);
    if (status != 0) return status;

    const struct efi_gop *gop = protocol;
    if (!gop || !gop->mode) return EFI_UNSUPPORTED;
    const struct efi_mode *mode = gop->mode;
    const struct efi_mode_info *info = mode->info;
    if (!info || mode->info_size < sizeof(*info) || !info->width || !info->height ||
        info->pixels_per_scanline < info->width || info->pixels_per_scanline > UINT32_MAX / 4)
        return EFI_UNSUPPORTED;

    // UEFI formats 0 and 1 have a CPU-addressable, fixed 32-bit layout.
    // PixelBitMask and PixelBltOnly cannot use this direct scanout path.
    uint32_t pitch = info->pixels_per_scanline * 4;
    if (info->pixel_format > 1 || !mode->framebuffer_base || (mode->framebuffer_base & 3) ||
        mode->framebuffer_size > UINT64_MAX - mode->framebuffer_base ||
        mode->framebuffer_size < (uint64_t)pitch * info->height)
        return EFI_UNSUPPORTED;
    boot.framebuffer = (struct os_framebuffer){
        .base = mode->framebuffer_base,
        .size = mode->framebuffer_size,
        .width = info->width,
        .height = info->height,
        .pitch = pitch,
        .format = info->pixel_format == 0 ? OS_PIXEL_RGBX : OS_PIXEL_BGRX
    };
    return 0;
}

static efi_status exit_firmware(struct efi_boot_services *services, void *image) {
    // UEFI 2.11 §7.4.6: the first attempt may partially shut firmware down.
    // After that, only refresh the map and retry. No console, allocations,
    // return to the boot manager, or protocol calls on this path.
    for (unsigned attempt = 0; attempt < 4; ++attempt) {
        size_t map_size = sizeof(map_buffer), key = 0, stride = 0;
        uint32_t version = 0;
        efi_status status = services->get_memory_map(&map_size, map_buffer, &key,
                                                    &stride, &version);
        if (status == 0 && (version != 1 || stride < sizeof(struct os_memory_descriptor) ||
                            stride % _Alignof(struct os_memory_descriptor) ||
                            !map_size || map_size > sizeof(map_buffer) || map_size % stride))
            status = EFI_UNSUPPORTED;
        if (status != 0) {
            if (!attempt) return status;
            os_panic("UEFI memory map refresh failed");
        }
        boot.memory_map = map_buffer;
        boot.descriptor_count = map_size / stride;
        boot.descriptor_size = stride;
        status = services->exit_boot_services(image, key);
        if (status == 0) os_boot_handoff(&boot, kernel_stack + sizeof(kernel_stack));
        if (status != EFI_INVALID_PARAMETER) os_panic("UEFI ExitBootServices failed");
    }
    os_panic("UEFI memory map key unstable");
}

efi_status efi_main(void *image, struct efi_system_table *table) {
    os_serial_init();
    os_log("UEFI: booting x86-64\n");
    if (!table || table->header.signature != UINT64_C(0x5453595320494249) ||
        table->header.size < sizeof(*table) || !table->boot_services)
        return EFI_LOAD_ERROR;
    struct efi_boot_services *services = table->boot_services;
    if (services->header.signature != UINT64_C(0x56524553544f4f42) ||
        services->header.size < sizeof(*services))
        return EFI_UNSUPPORTED;

    efi_status status = get_image(services, image);
    if (status == 0) status = get_framebuffer(services);
    if (status == 0) status = exit_firmware(services, image);
    os_log("UEFI: failed before handoff, status=");
    os_log_hex(status);
    os_log("\n");
    return status;
}
