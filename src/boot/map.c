#include "loader.h"
#include "uefi.h"
#include <os/memory.h>

static struct os_memory_descriptor map[UEFI_MAP_BYTES / sizeof(struct efi_memory_descriptor)];
static size_t map_count;
static enum os_firmware map_source;
_Static_assert(BIOS_MAX_ENTRIES <= sizeof map / sizeof *map, "E820 map capacity");

static bool publish(struct os_boot_info *boot, enum os_firmware source, size_t count) {
    map_source = source;
    map_count = count;
    boot->memory_map = map;
    boot->descriptor_count = count;
    boot->descriptor_size = sizeof *map;
    return count != 0;
}

bool os_uefi_map(struct os_boot_info *boot, const void *raw, size_t size,
                 size_t stride, uint32_t version) {
    map_count = 0; // Even a failed retry invalidates the previous snapshot.
    if (!boot || !raw || version != 1 || stride < sizeof(struct efi_memory_descriptor) ||
        stride % _Alignof(struct efi_memory_descriptor) || !size ||
        size > UEFI_MAP_BYTES || size % stride)
        return false;
    for (size_t i = 0; i < size / stride; ++i) {
        struct efi_memory_descriptor d;
        __builtin_memcpy(&d, (const uint8_t *)raw + i * stride, sizeof d);
        if (!d.pages || d.physical_start % OS_PAGE_SIZE ||
            d.pages > (UINT64_MAX - d.physical_start) / OS_PAGE_SIZE)
            return false;
        // Do not reclaim loader, runtime, boot-services or ACPI pages.
        bool ram = d.type == EFI_CONVENTIONAL_MEMORY && !(d.attributes & EFI_MEMORY_RUNTIME);
        map[i] = (struct os_memory_descriptor){
            d.physical_start, d.pages, ram ? OS_MEMORY_AVAILABLE : OS_MEMORY_RESERVED
        };
    }
    return publish(boot, OS_FIRMWARE_UEFI, size / stride);
}

bool os_e820_map(struct os_boot_info *boot, const struct bios_e820_entry *raw,
                 uint32_t count) {
    map_count = 0;
    if (!boot || !raw || !count || count > BIOS_MAX_ENTRIES)
        return false;
    size_t used = 0;
    for (uint32_t i = 0; i < count; ++i) {
        const struct bios_e820_entry *d = &raw[i];
        if (!(d->attributes & 1) || !d->length)
            continue;
        if (d->length > UINT64_MAX - d->base)
            return false;

        // Type 1 is ordinary RAM unless marked nonvolatile. Round RAM
        // inward and all exclusions outward, even a single reserved byte.
        bool ram = d->type == 1 && !(d->attributes & 2);
        uint64_t end = d->base + d->length;
        uint64_t first = d->base / OS_PAGE_SIZE, limit = end / OS_PAGE_SIZE;
        if (ram && d->base % OS_PAGE_SIZE) ++first;
        if (!ram && end % OS_PAGE_SIZE) ++limit;
        if (limit > UINT64_MAX / OS_PAGE_SIZE)
            return false;
        if (first >= limit)
            continue;
        map[used++] = (struct os_memory_descriptor){
            first * OS_PAGE_SIZE, limit - first, ram ? OS_MEMORY_AVAILABLE : OS_MEMORY_RESERVED
        };
    }
    return publish(boot, OS_FIRMWARE_BIOS, used);
}

bool os_boot_map_valid_v1(const struct os_boot_info *boot) {
    if (!map_count || map_count > sizeof map / sizeof *map ||
        boot->memory_map != map || boot->descriptor_size != sizeof *map ||
        boot->descriptor_count != map_count || boot->firmware != map_source)
        return false;

    // The EFI loader has already reserved the image; Legacy placed it in
    // usable E820 RAM and the allocator must exclude it explicitly. Firmware
    // may split the image across descriptors and need not deliver them sorted.
    const enum os_memory_type expected = map_source == OS_FIRMWARE_UEFI
        ? OS_MEMORY_RESERVED : OS_MEMORY_AVAILABLE;
    const uint64_t end = boot->image_base + boot->image_size;
    uint64_t covered = boot->image_base;
    do {
        const uint64_t before = covered;
        for (size_t i = 0; i < map_count; ++i) {
            const struct os_memory_descriptor *d = &map[i];
            const uint64_t start = d->physical_start;
            if (start % OS_PAGE_SIZE || !d->pages ||
                d->pages > (UINT64_MAX - start) / OS_PAGE_SIZE ||
                (d->type != OS_MEMORY_RESERVED && d->type != OS_MEMORY_AVAILABLE))
                return false;
            const uint64_t limit = start + d->pages * OS_PAGE_SIZE;
            if (start >= end || limit <= boot->image_base) continue;
            if (d->type != expected) return false;
            if (start <= covered && limit > covered) covered = limit;
        }
        if (covered == before) return false;
    } while (covered < end);
    return true;
}
