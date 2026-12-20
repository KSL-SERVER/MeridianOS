#include <assert.h>
#include "loader.h"
#include "uefi.h"
#include <os/memory.h>

static void test_uefi(void) {
    struct os_boot_info info = {0};
    struct padded {
        struct efi_memory_descriptor d;
        uint64_t extra;
    } input[] = {
        {{.type = EFI_CONVENTIONAL_MEMORY, .physical_start = 0x100000, .pages = 3}, 1},
        {{.type = EFI_CONVENTIONAL_MEMORY, .physical_start = 0x103000,
          .pages = 1, .attributes = EFI_MEMORY_RUNTIME}, 2},
        {{.type = 9, .physical_start = 0x104000, .pages = 1}, 3}
    };
    size_t size = sizeof input, stride = sizeof *input;
    assert(os_uefi_map(&info, input, size, stride, 1));
    assert(info.descriptor_count == 3);
    assert(info.memory_map[0].type == OS_MEMORY_AVAILABLE && info.memory_map[0].pages == 3);
    assert(info.memory_map[1].type == OS_MEMORY_RESERVED);
    assert(info.memory_map[2].type == OS_MEMORY_RESERVED);
    input[0].d.physical_start = 0x800000;
    assert(info.memory_map[0].physical_start == 0x100000);
    assert(os_uefi_map(&info, input, size, stride, 1)); // ExitBootServices retry
    assert(info.memory_map[0].physical_start == 0x800000);
    assert(!os_uefi_map(&info, input, size, stride, 2));
    assert(!os_uefi_map(&info, input, size, 0, 1));
    assert(!os_uefi_map(&info, input, size - 1, stride, 1));
    assert(!os_uefi_map(&info, input, UEFI_MAP_BYTES + 1, stride, 1));
    input[1].d.pages = UINT64_MAX;
    assert(!os_uefi_map(&info, input, size, stride, 1));
}

static void test_e820(void) {
    struct os_boot_info info = {
        .image_base = 0x108000, .image_size = 1,
        .framebuffer = {.base = 0x109000, .size = OS_PAGE_SIZE}
    };
    struct bios_e820_entry invalid = {UINT64_MAX - 32, 64, 2, 1};
    assert(!os_e820_map(&info, &invalid, 1));
    assert(!os_e820_map(&info, &invalid, BIOS_MAX_ENTRIES + 1));
    assert(!os_e820_map(&info, NULL, 0));

    struct bios_e820_entry input[] = {
        {0x102fff, 2, 2, 1},       // Intersects two pages, before RAM in the map
        {0x100001, 0xafff, 1, 1},  // Only 0x101000 through 0x10afff are whole pages
        {0x104000, 1, 1, 3},       // Nonvolatile
        {0x105000, 1, 99, 1},      // Unknown type
        {0x106000, 1, 2, 0},       // Disabled
        {0x106000, 0, 2, 1},       // Empty
        {0x10b000, 1, 1, 1}        // No whole RAM page
    };
    assert(os_e820_map(&info, input, sizeof input / sizeof *input));
    input[0].base = 0;
    assert(info.descriptor_count == 4);
    assert(info.memory_map[0].physical_start == 0x102000 && info.memory_map[0].pages == 2);
    assert(info.memory_map[1].physical_start == 0x101000 && info.memory_map[1].pages == 10);
    assert(os_memory_init(&info));
    assert(os_pages_total() == 4);
    assert(os_page_alloc() == 0x101000);
    assert(os_page_alloc() == 0x106000);
    assert(os_page_alloc() == 0x107000);
    assert(os_page_alloc() == 0x10a000);
    assert(!os_page_alloc());
}

int main(void) {
    test_uefi();
    test_e820();
    return 0;
}
