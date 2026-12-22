#include <os/arch.h>
#include <os/boot.h>
#include <os/memory.h>
#include <os/kvmem.h>
#include <os/log.h>
#include <os/x86_power.h>

#define PRESENT  UINT64_C(1)
#define WRITABLE UINT64_C(2)
#define UNCACHED UINT64_C(0x18) // PCD | PWT: PAT entry 3, checked before use
#define ADDRESS  UINT64_C(0x000ffffffffff000)
#define NO_EXEC  (UINT64_C(1) << 63)
#define WP       (UINT64_C(1) << 16)
#define EFER     UINT32_C(0xc0000080)
#define NXE      (1u << 11)
#define PGE      (UINT64_C(1) << 7)
#define LA57     (UINT64_C(1) << 12)
#define PCIDE    (UINT64_C(1) << 17)

// Dedicated 32 MiB kernel aperture at the start of a high-half PML4 slot.
// Neither RAM identity aliases nor firmware/device mappings may enter it.
#define VM_BASE UINT64_C(0xffff900000000000)
enum { PTE_COUNT = 512, VM_TABLES = 16, VM_PAGES = VM_TABLES * PTE_COUNT,
       STACK_PAGES = 1024 };
_Static_assert((VM_BASE & ((UINT64_C(1) << 39) - 1)) == 0 && VM_TABLES <= PTE_COUNT,
               "virtual window must fit the first page directory");
static uint64_t *vm_tables[VM_TABLES];
static uint64_t vm_flags, boot_guard_low, boot_guard_high;

static uint64_t *new_table(void) {
    uint64_t *table = (uint64_t *)(uintptr_t)os_page_table_alloc();
    if (table) {
        for (size_t i = 0; i < 512; ++i)
            table[i] = 0;
    }
    return table;
}

// The 18 table frames remain pinned. Mapping a block at runtime thus
// requires only its data pages, and rollback never leaves extra tables.
static bool prepare_window(uint64_t *root, uint64_t data) {
    uint64_t *parent = &root[(VM_BASE >> 39) & 511];
    if (*parent) return false;
    uint64_t *pdpt = new_table(), *directory = new_table();
    if (!pdpt || !directory) return false;
    *parent = (uintptr_t)pdpt | PRESENT | WRITABLE;
    pdpt[0] = (uintptr_t)directory | PRESENT | WRITABLE;
    for (size_t i = 0; i < VM_TABLES; ++i) {
        vm_tables[i] = new_table();
        if (!vm_tables[i]) return false;
        directory[i] = (uintptr_t)vm_tables[i] | PRESENT | WRITABLE;
    }
    vm_flags = PRESENT | WRITABLE | data; // supervisor, WB like the RAM alias
    return true;
}

static uint64_t *window_leaf(uintptr_t address) {
    if (address < VM_BASE || address % OS_PAGE_SIZE) return NULL;
    size_t index = (address - VM_BASE) / OS_PAGE_SIZE;
    if (index >= VM_PAGES || !vm_tables[index / PTE_COUNT]) return NULL;
    return &vm_tables[index / PTE_COUNT][index % PTE_COUNT];
}

bool os_kvmem_map_page_v1(uintptr_t address) {
    uint64_t *leaf = window_leaf(address);
    if (!leaf || *leaf) return false;
    uint64_t physical = os_kvmem_frame_alloc_v1();
    if (!physical) return false;
    *leaf = physical | vm_flags;
    __asm__ volatile("invlpg (%0)" :: "r"(address) : "memory");
    return true;
}

void os_kvmem_unmap_page_v1(uintptr_t address) {
    uint64_t *leaf = window_leaf(address);
    if (!leaf || !(*leaf & PRESENT)) os_panic("missing kernel virtual page");
    uint64_t physical = *leaf & ADDRESS;
    *leaf = 0;
    __asm__ volatile("invlpg (%0)" :: "r"(address) : "memory");
    if (!os_kvmem_frame_free_v1(physical)) os_panic("invalid kernel virtual page owner");
}

// Leaf writes are opt-in. Non-leaf entries allow writes; each leaf
// independently limits access. Round scanout and EFI tail out to pages.
static bool identity_map(uint64_t *root, uint64_t start, uint64_t end, uint64_t flags) {
    if (start < OS_PAGE_SIZE || start >= end || end > (UINT64_C(1) << 47))
        return false;
    start &= ADDRESS;
    // A later firmware or PCI mapping must not fill the console guards.
    if ((start <= boot_guard_low && boot_guard_low < end) ||
        (start <= boot_guard_high && boot_guard_high < end))
        return false;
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
        *leaf = pa | PRESENT | flags;
    }
    return true;
}

static bool map_image(uint64_t *root, const struct os_boot_info *boot, uint64_t nx) {
    const struct os_boot_sections_v1 *s = os_boot_get_sections_v1(boot);
    if (!s || boot->stack_base % OS_PAGE_SIZE || !boot->stack_size ||
        boot->stack_size % OS_PAGE_SIZE || boot->stack_base < s->data_start + OS_PAGE_SIZE ||
        boot->stack_base >= s->data_end || s->data_end - boot->stack_base < OS_PAGE_SIZE ||
        boot->stack_size > s->data_end - boot->stack_base - OS_PAGE_SIZE)
        return false;
    boot_guard_low = boot->stack_base - OS_PAGE_SIZE;
    boot_guard_high = boot->stack_base + boot->stack_size;
    const struct { uint64_t start, end, flags; } ranges[] = {
        {boot->image_base, s->code_start, nx},
        {s->code_start, s->code_end, 0},
        {s->code_end, s->data_start, nx},
        {s->data_start, boot_guard_low, WRITABLE | nx},
        {boot->stack_base, boot_guard_high, WRITABLE | nx},
        {boot_guard_high + OS_PAGE_SIZE, s->data_end, WRITABLE | nx},
        {s->data_end, boot->image_base + boot->image_size, nx}
    };
    for (size_t i = 0; i < sizeof ranges / sizeof *ranges; ++i) {
        if (ranges[i].start == ranges[i].end) continue;
        if (!identity_map(root, ranges[i].start, ranges[i].end, ranges[i].flags))
            return false;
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

// The legacy loader sets only LME. Do not emit reserved NX bits on
// processors without execute-disable support, even in the new page tables.
static uint64_t enable_nx(void) {
    uint32_t leaf = 0x80000000u, features;
    __asm__ volatile("cpuid" : "+a"(leaf) :: "rbx", "rcx", "rdx");
    if (leaf < 0x80000001u) return 0;
    leaf = 0x80000001u;
    __asm__ volatile("cpuid" : "+a"(leaf), "=d"(features) :: "rbx", "rcx");
    if (!(features & (1u << 20))) return 0;
    const uint64_t efer = read_msr(EFER);
    if (!(efer & NXE))
        __asm__ volatile("wrmsr" :: "c"(EFER), "a"((uint32_t)efer | NXE),
                         "d"((uint32_t)(efer >> 32)) : "memory");
    return (read_msr(EFER) & NXE) ? NO_EXEC : 0;
}

#if OS_SHELL_TOOLS
static bool map_runtime(uint64_t *root, uint64_t start, uint64_t end,
                        bool code, bool uncached) {
    // EFI descriptors need not split firmware code and mutable data by
    // page. Preserve ResetSystem compatibility outside the kernel PE.
    const uint64_t flags = WRITABLE | (code ? 0 : (vm_flags & NO_EXEC));
    return identity_map(root, start, end, flags | (uncached ? UNCACHED : 0));
}
#endif

bool os_x86_map_mmio_page_v1(uint32_t physical) {
    if (physical < 0x100000 || physical % OS_PAGE_SIZE) return false;
    uint64_t *root = (uint64_t *)(uintptr_t)os_page_root();
    const uint64_t flags = WRITABLE | UNCACHED | (vm_flags & NO_EXEC);
    if (!identity_map(root, physical, (uint64_t)physical + OS_PAGE_SIZE, flags))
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

    const uint64_t nx = enable_nx();
    const struct os_framebuffer *fb = &boot->framebuffer;
    uint64_t *root = new_table();
    if (!root || !prepare_window(root, nx) || !map_image(root, boot, nx) ||
        !identity_map(root, fb->base, fb->base + fb->size, WRITABLE | nx | UNCACHED))
        return false;

    uint64_t start = 0, end;
    while (os_next_ram_range(&start, &end)) {
        if (!identity_map(root, start, end, WRITABLE | nx))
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
    // Enforce leaf write restrictions for supervisor accesses too. Only
    // change WP after the firmware's translations have been discarded.
    uint64_t cr0;
    __asm__ volatile("mov %%cr0, %0" : "=r"(cr0));
    __asm__ volatile("mov %0, %%cr0" :: "r"(cr0 | WP) : "memory");
    __asm__ volatile("mov %%cr0, %0" : "=r"(cr0));
    if (os_page_root() != (uintptr_t)root || !(cr0 & WP))
        return false;
    os_log(nx ? "MM: kernel PE split WP=1 NX=1\n" :
                "MM: kernel PE split WP=1 NX=0 (degraded: no hardware DEP)\n");
    os_memory_identity_ready_v1();
    return os_kvmem_init_v1(VM_BASE, OS_PAGE_SIZE, STACK_PAGES, VM_PAGES);
}
