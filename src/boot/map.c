#include "loader.h"
#include "uefi.h"
#include <os/memory.h>

static struct os_memory_descriptor map[UEFI_MAP_BYTES / sizeof(struct efi_memory_descriptor)];
_Static_assert(BIOS_MAX_ENTRIES <= sizeof map / sizeof *map, "E820 map capacity");

bool os_uefi_map(struct os_boot_info *boot, const void *raw, size_t size,
                 size_t stride, uint32_t version) {
    if (!raw || version != 1 || stride < sizeof(struct efi_memory_descriptor) ||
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
    boot->memory_map = map;
    boot->descriptor_count = size / stride;
    return true;
}

bool os_e820_map(struct os_boot_info *boot, const struct bios_e820_entry *raw,
                 uint32_t count) {
    if (!raw || !count || count > BIOS_MAX_ENTRIES)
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
    boot->memory_map = map;
    boot->descriptor_count = used;
    return used != 0;
}
