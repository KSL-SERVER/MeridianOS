#include <os/arch.h>
#include <os/boot.h>
#include <os/memory.h>
#include <os/x86_power.h>

#define PRESENT  UINT64_C(1)
#define WRITABLE UINT64_C(2)
#define UNCACHED UINT64_C(0x18) // PCD | PWT: PAT entry 3, checked before use
#define ADDRESS  UINT64_C(0x000ffffffffff000)
#define PGE      (UINT64_C(1) << 7)
#define LA57     (UINT64_C(1) << 12)
#define PCIDE    (UINT64_C(1) << 17)

static uint64_t *new_table(void) {
    uint64_t *table = (uint64_t *)(uintptr_t)os_page_table_alloc();
    if (table) {
        for (size_t i = 0; i < 512; ++i)
            table[i] = 0;
    }
    return table;
}

// No implicit mapping of holes or other MMIO. The only potentially
// unaligned interval is a scanout aperture, rounded out to whole pages.
static bool identity_map(uint64_t *root, uint64_t start, uint64_t end, uint64_t flags) {
    if (start < OS_PAGE_SIZE || start >= end || end > (UINT64_C(1) << 47))
        return false;
    start &= ADDRESS;
    for (uint64_t pa = start; pa < end; pa += OS_PAGE_SIZE) {
        uint64_t *table = root;
        for (unsigned shift = 39; shift > 12; shift -= 9) {
            uint64_t *entry = &table[(pa >> shift) & 511];
            if (!(*entry & PRESENT)) {
                uint64_t *child = new_table();
                if (!child)
                    return false;
                *entry = (uintptr_t)child | PRESENT | WRITABLE;
            }
            table = (uint64_t *)(uintptr_t)(*entry & ADDRESS);
        }
        uint64_t *leaf = &table[(pa >> 12) & 511];
        if (*leaf) // A RAM/device conflict must not silently change cache type.
            return false;
        *leaf = pa | PRESENT | WRITABLE | flags;
    }
    return true;
}

uint64_t os_page_root(void) {
    uint64_t cr3;
    __asm__ volatile("mov %%cr3, %0" : "=r"(cr3));
    return cr3 & ADDRESS;
}

static uint64_t read_msr(uint32_t id) {
    uint32_t low, high;
    __asm__ volatile("rdmsr" : "=a"(low), "=d"(high) : "c"(id));
    return low | ((uint64_t)high << 32);
}

#if OS_SHELL_TOOLS
static bool map_runtime(uint64_t *root, uint64_t start, uint64_t end,
                        bool code, bool uncached) {
    const uint64_t nx = (read_msr(0xc0000080) & (1u << 11)) ? UINT64_C(1) << 63 : 0;
    return identity_map(root, start, end, (code ? 0 : nx) | (uncached ? UNCACHED : 0));
}
#endif

bool os_x86_map_mmio_page_v1(uint32_t physical) {
    if (physical < 0x100000 || physical % OS_PAGE_SIZE) return false;
    uint64_t *root = (uint64_t *)(uintptr_t)os_page_root();
    const uint64_t nx = (read_msr(0xc0000080) & (1u << 11)) ? UINT64_C(1) << 63 : 0;
    if (!identity_map(root, physical, (uint64_t)physical + OS_PAGE_SIZE, UNCACHED | nx))
        return false;
    __asm__ volatile("invlpg (%0)" :: "r"((uintptr_t)physical) : "memory");
    return true;
}

bool os_paging_init(const struct os_boot_info *boot) {
    // Both loaders provide a flat mapping. Keep the image (including our stack,
    // GDT/IDT and boot map), allocator frames and scanout, but not page zero.
    uint64_t cr4;
    __asm__ volatile("mov %%cr4, %0" : "=r"(cr4));
    if (cr4 & (LA57 | PCIDE))
        return false;
    uint32_t features, leaf = 1;
    __asm__ volatile("cpuid" : "+a"(leaf), "=d"(features) :: "rbx", "rcx");
    if (!(features & (1u << 16))) // PAT
        return false;
    uint64_t pat = read_msr(0x277);
    if ((pat & 255) != 6 || ((pat >> 24) & 255) != 0) // RAM WB, scanout UC
        return false;

    // Use NX on data and devices when firmware already enabled EFER.NXE.
    // The unsplit PE image still needs execution and write access in phase 1.
    const uint64_t data = (read_msr(0xc0000080) & (1u << 11)) ? UINT64_C(1) << 63 : 0;
    const struct os_framebuffer *fb = &boot->framebuffer;
    uint64_t *root = new_table();
    if (!root || !identity_map(root, boot->image_base, boot->image_base + boot->image_size, 0) ||
        !identity_map(root, fb->base, fb->base + fb->size, data | UNCACHED))
        return false;

    uint64_t start = 0, end;
    while (os_next_ram_range(&start, &end)) {
        if (!identity_map(root, start, end, data))
            return false;
        start = end;
    }

#if OS_SHELL_TOOLS
    if (boot->firmware == OS_FIRMWARE_UEFI) os_uefi_map_power_v1(root, map_runtime);
#endif

    // CR3 alone need not invalidate firmware's global translations.
    if (cr4 & PGE)
        __asm__ volatile("mov %0, %%cr4" :: "r"(cr4 & ~PGE) : "memory");
    __asm__ volatile("mov %0, %%cr3" :: "r"((uintptr_t)root) : "memory");
    if (cr4 & PGE)
        __asm__ volatile("mov %0, %%cr4" :: "r"(cr4) : "memory");
    if (os_page_root() != (uintptr_t)root)
        return false;
    os_memory_identity_ready_v1();
    return true;
}
