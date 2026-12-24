#include "loader.h"
#ifdef OS_LIVE_RESOURCE_PRELOAD_V1
#include "../resources/live.h"
#endif
#include <os/log.h>
#include <os/surface.h>
#include <os/x86_power.h>

struct bios_tables {
    const struct bios_e820_entry *map;
    uint32_t count;
    uint32_t ebda;
};

static const uint8_t *bios_view(const void *ctx, uint64_t address, size_t n) {
    const struct bios_tables *t = ctx;
    if (address >= (UINT64_C(1) << 32) || n > (UINT64_C(1) << 32) - address) return NULL;
    const uint8_t *p = (const uint8_t *)(uintptr_t)address;
    if ((address >= 0xe0000 && address + n <= 0x100000) ||
        (t->ebda && address >= t->ebda && address + n <= t->ebda + 1024)) return p;
    if (address < 0x100000) return NULL;
    for (uint32_t i = 0; i < t->count; ++i) {
        const struct bios_e820_entry *d = &t->map[i];
        // SeaBIOS puts its ACPI blob in a small E820 reserved RAM range.
        if (!(d->attributes & 1) || address < d->base || n > d->length ||
            address - d->base > d->length - n) continue;
        if (d->type == 3 || d->type == 4 ||
            (d->type == 2 && d->length <= 0x1000000 && d->base < 0xf0000000)) return p;
    }
    return NULL;
}

// An absent E820 row may describe a PCI hole. Any overlapping row must
// explicitly reserve the whole aperture, not just part of it.
static bool bios_mmio(const void *ctx, uint64_t start, uint64_t end) {
    const struct bios_tables *t = ctx;
    for (uint32_t i = 0; i < t->count; ++i) {
        const struct bios_e820_entry *d = &t->map[i];
        if (!(d->attributes & 1) || !d->length) continue;
        if (d->length > UINT64_MAX - d->base) return false;
        const uint64_t limit = d->base + d->length;
        if (d->base < end && start < limit &&
            (d->type != 2 || (d->attributes & 2) || d->base > start || limit < end)) return false;
    }
    return true;
}

static void bios_acpi(const struct bios_e820_entry *map, uint32_t count) {
    uint32_t ebda = (uint32_t)*(const volatile uint16_t *)(uintptr_t)0x40e << 4;
    if (ebda < 0x80000 || ebda > 0xa0000 - 1024) ebda = 0;
    const struct bios_tables tables = {map, count, ebda};
    bool have_root = false;
    // ACPI 6.5 §5.2.5.1: 16-byte boundaries in EBDA, then high BIOS ROM.
    for (unsigned i = 0; i < 2; ++i) {
        uint32_t start = i ? 0xe0000 : ebda;
        uint32_t end = i ? 0x100000 : ebda + 1024;
        for (uint32_t a = start; a && a + 20 <= end; a += 16) {
            if (!have_root) {
                have_root = os_x86_capture_madt_v1(bios_view, &tables, a);
                if (have_root) {
                    os_x86_capture_mcfg_v1(bios_view, &tables, a, bios_mmio);
                    os_x86_capture_iommu_v1(bios_view, &tables, a, bios_mmio);
                }
            }
            if (!have_root) continue;
#if OS_SHELL_TOOLS
            struct os_acpi_power_v1 power;
            if (!os_x86_acpi_power_v1(&power, bios_view, &tables, a)) continue;
            os_x86_power_init_v1(&power);
#endif
            return;
        }
    }
}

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
#if OS_UEFI_ROOT_OBSERVE
    os_log("RBIO: unavailable on BIOS; no root resource window observed\n");
#endif
    if (!image_size || image_size > mapped_end - boot.image_base)
        os_panic("BIOS image range invalid");
    struct os_surface scanout;
    if (!fb || !os_surface_init(&scanout, fb) || fb->base + fb->size > mapped_end ||
        fb->base < boot.image_base + image_size)
        os_panic("BIOS framebuffer invalid");
    boot.framebuffer = *fb;
    if (!os_e820_map(&boot, map, count))
        os_panic("BIOS E820 map invalid");
#ifdef OS_LIVE_RESOURCE_PRELOAD_V1
    /* The stage's checked conventional-memory scratch, after its last
     * firmware read. It is copied now, never retained by the consumer. */
    os_live_data_preload_v1((const uint8_t *)(uintptr_t)MRD_LIVE_BOUNCE, os_live_data_size_v1());
#endif
    bios_acpi(map, count);
    os_boot_enter(&boot);
}
