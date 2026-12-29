#include <os/arch.h>
#include <os/boot.h>
#include <os/memory.h>
#include <os/kvmem.h>
#include <os/log.h>
#include <os/x86_power.h>
#include "apic.h"
#include "mmio.h"
#if OS_AHCI
#include "vmware.h"
#endif
#if OS_NVME_PROBE
#include "nvme_probe.h"
#endif

#define PRESENT  UINT64_C(1)
#define WRITABLE UINT64_C(2)
#define UNCACHED UINT64_C(0x18) // PCD | PWT: PAT entry 3, checked before use
#define ACCESSED UINT64_C(0x20)
#define PS       UINT64_C(0x80) // page-size bit in a directory entry, not a PTE
#define SIZE_2M  (UINT64_C(1) << 21)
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
       STACK_PAGES = 1024, STACK_TABLES = STACK_PAGES / PTE_COUNT };
_Static_assert((VM_BASE & ((UINT64_C(1) << 39) - 1)) == 0 && VM_TABLES < PTE_COUNT,
               "virtual window must fit the first page directory");
_Static_assert(STACK_PAGES % PTE_COUNT == 0 && STACK_TABLES < VM_TABLES,
               "stack and general blocks must not share a leaf table");
static uint64_t *vm_directory, *vm_tables[VM_TABLES];
static uint16_t vm_live[VM_TABLES];
static uint64_t vm_flags, boot_guard_low, boot_guard_high;

// Separate directory slot after the RAM window. Only PTE 1 is ever used,
// with an unmapped page on either side. No aliases in the general allocator.
#define OBSERVATION (VM_BASE + VM_TABLES * SIZE_2M + OS_PAGE_SIZE)
static uint64_t *kernel_root, *observation_entry, *observation_table;
_Static_assert(OS_PAGE_SIZE == 4096 && sizeof(struct os_mmio_lease_v1) == 16 &&
               sizeof(struct os_mmio_info_v1) == 24 &&
               offsetof(struct os_mmio_info_v1, flags) == 16, "MMIO v1 ABI");

static void invalidate(uintptr_t address) {
    __asm__ volatile("invlpg (%0)" :: "r"(address) : "memory");
}

// Snapshot only. Do not change firmware MTRRs or try to merge ranges
// with different memory types (Intel SDM Vol. 3A, Large Page Size
// Considerations). Metadata is local to os_paging_init, before IRQs.
enum {
    CPUID_PSE = 1u << 3, CPUID_MTRR = 1u << 12,
    MTRR_CAP = 0xfe, MTRR_DEF = 0x2ff, MTRR_BASE = 0x200,
    MTRR_ENABLE = 1u << 11, MTRR_VALID = 1u << 11, MTRR_WB = 6, MAX_VARIABLE = 32
};
struct cache_range { uint64_t start, end; bool wb; };
struct boot_large_pages {
    struct cache_range range[MAX_VARIABLE];
    size_t count;
    bool default_wb;
    uint64_t limit, leaves, splits;
};

static bool known_cache_type(uint64_t msr) {
    const unsigned type = msr & 255;
    return type == 0 || type == 1 || type == 4 || type == 5 || type == MTRR_WB;
}

static bool large_page_policy(struct boot_large_pages *p, uint32_t features, unsigned bits,
                              uint64_t (*read)(uint32_t)) {
    if (!(features & CPUID_PSE) || !(features & CPUID_MTRR) || bits < 36 || bits > 52)
        return false;
    const unsigned count = read(MTRR_CAP) & 255;
    const uint64_t def = read(MTRR_DEF);
    if (!count || count > MAX_VARIABLE || !(def & MTRR_ENABLE) || !known_cache_type(def))
        return false;
    p->limit = UINT64_C(1) << bits;
    p->default_wb = (def & 255) == MTRR_WB;
    const uint64_t address = (p->limit - 1) & ADDRESS;
    for (unsigned i = 0; i < count; ++i) {
        const uint64_t mask = read(MTRR_BASE + 2*i + 1);
        if (!(mask & MTRR_VALID)) continue;
        const uint64_t base = read(MTRR_BASE + 2*i);
        const uint64_t size = p->limit - (mask & address);
        if (!known_cache_type(base) || (mask & ~(address | MTRR_VALID)) ||
            (base & ~(address | UINT64_C(255))) ||
            (size & (size - 1)) || ((base & ADDRESS) & (size - 1)))
            return false;
        p->range[p->count++] = (struct cache_range){
            base & ADDRESS, (base & ADDRESS) + size, (base & 255) == MTRR_WB
        };
    }
    return true;
}

// No fixed MTRRs above 1 MiB. A variable range touching this
// 2 MiB candidate must cover it completely and be WB, or we use PTEs.
static bool large_page_wb(const struct boot_large_pages *p, uint64_t pa) {
    if (!pa || pa % SIZE_2M || pa >= p->limit) return false;
    bool wb = p->default_wb;
    for (size_t i = 0; i < p->count; ++i) {
        const struct cache_range *r = &p->range[i];
        if (r->end <= pa || r->start >= pa + SIZE_2M) continue;
        if (!r->wb || r->start > pa || r->end < pa + SIZE_2M) return false;
        wb = true;
    }
    return wb;
}

static uint64_t *new_table(void) {
    uint64_t *table = (uint64_t *)(uintptr_t)os_page_table_alloc();
    if (table) {
        for (size_t i = 0; i < 512; ++i)
            table[i] = 0;
    }
    return table;
}

// Keep the two parents and stack tables pinned: no extra allocation on
// thread creation. General blocks pay only for the leaf tables they use.
static bool prepare_window(uint64_t *root, uint64_t data) {
    uint64_t *parent = &root[(VM_BASE >> 39) & 511];
    if (*parent) return false;
    uint64_t *pdpt = new_table(), *directory = new_table();
    if (!pdpt || !directory) return false;
    *parent = (uintptr_t)pdpt | PRESENT | WRITABLE;
    pdpt[0] = (uintptr_t)directory | PRESENT | WRITABLE;
    for (size_t i = 0; i < STACK_TABLES; ++i) {
        vm_tables[i] = new_table();
        if (!vm_tables[i]) return false;
        directory[i] = (uintptr_t)vm_tables[i] | PRESENT | WRITABLE;
    }
    vm_directory = directory;
    observation_entry = &directory[VM_TABLES];
    vm_flags = PRESENT | WRITABLE | data; // supervisor, WB like the RAM alias
    return true;
}

// The BSP owns the window with IRQs or preemption disabled. Check the
// hardware directory against our own record, never follow a foreign entry.
static size_t window_slot(uintptr_t address) {
    if (address < VM_BASE || address % OS_PAGE_SIZE || !vm_directory)
        return VM_TABLES;
    const size_t slot = (address - VM_BASE) / SIZE_2M;
    if (slot >= VM_TABLES) return VM_TABLES;
    const uint64_t entry = vm_directory[slot];
    if (!vm_tables[slot])
        return slot >= STACK_TABLES && !entry && !vm_live[slot] ? slot : VM_TABLES;
    const uint64_t expected = (uintptr_t)vm_tables[slot] | PRESENT | WRITABLE;
    return (entry & ~ACCESSED) == expected ? slot : VM_TABLES;
}

static void return_frame(uint64_t physical) {
    if (!os_kvmem_frame_free_v1(physical)) os_panic("invalid kernel virtual page owner");
}

bool os_kvmem_map_page_v1(uintptr_t address) {
    const size_t slot = window_slot(address);
    if (slot == VM_TABLES) return false;
    const size_t index = address / OS_PAGE_SIZE % PTE_COUNT;
    uint64_t *table = vm_tables[slot];
    if (table) {
        if (table[index]) return false;
    } else {
        // Leaf tables still take low RAM only. Do not publish an empty
        // table on failure or treat a high data frame as a table.
        const uint64_t frame = os_kvmem_frame_alloc_v1();
        if (!frame) return false;
        if (frame > UINT32_MAX) {
            return_frame(frame);
            return false;
        }
        table = (uint64_t *)(uintptr_t)frame;
    }
    const uint64_t physical = slot < STACK_TABLES ? os_kvmem_frame_alloc_v1()
                                                  : os_kvmem_block_frame_alloc_v1();
    if (!physical) {
        if (!vm_tables[slot]) return_frame((uintptr_t)table);
        return false;
    }
    table[index] = physical | vm_flags;
    ++vm_live[slot];
    if (!vm_tables[slot]) {
        vm_tables[slot] = table;
        __atomic_store_n(&vm_directory[slot], (uintptr_t)table | PRESENT | WRITABLE,
                         __ATOMIC_RELEASE);
    }
    invalidate(address);
    return true;
}

void os_kvmem_unmap_page_v1(uintptr_t address) {
    const size_t slot = window_slot(address);
    if (slot == VM_TABLES || !vm_live[slot]) os_panic("missing kernel virtual page");
    uint64_t *table = vm_tables[slot];
    uint64_t *leaf = &table[address / OS_PAGE_SIZE % PTE_COUNT];
    if (!(*leaf & PRESENT)) os_panic("missing kernel virtual page");
    const uint64_t physical = *leaf & ADDRESS;
    *leaf = 0;
    const bool detach = --vm_live[slot] == 0 && slot >= STACK_TABLES;
    if (detach) {
        __atomic_store_n(&vm_directory[slot], 0, __ATOMIC_RELEASE);
        vm_tables[slot] = NULL;
    }
    // Every earlier sibling was invalidated on removal. Invalidate the
    // last translation and paging-structure caches before reusing either frame.
    invalidate(address);
    return_frame(physical);
    if (detach) return_frame((uintptr_t)table);
}

// Only follow table pointers. In particular an MMIO request overlapping
// an existing large leaf must never treat the RAM it maps as a table.
static uint64_t *descend(uint64_t *entry, bool create) {
    if (!*entry && create) {
        uint64_t *child = new_table();
        if (!child) return NULL;
        *entry = (uintptr_t)child | PRESENT | WRITABLE;
    }
    if (!(*entry & PRESENT) || (*entry & PS)) return NULL;
    return (uint64_t *)(uintptr_t)(*entry & ADDRESS);
}

static uint64_t *directory_entry(uint64_t *root, uint64_t pa, bool create) {
    for (unsigned shift = 39; shift > 21; shift -= 9) {
        root = descend(&root[(pa >> shift) & 511], create);
        if (!root) return NULL;
    }
    return &root[(pa >> 21) & 511];
}

// A non-NULL large-page policy is for the inactive kernel root only:
// validated PE or admitted RAM, supervisor WB, no multi-range coalescing.
static bool identity_map(uint64_t *root, uint64_t start, uint64_t end, uint64_t flags,
                         struct boot_large_pages *large) {
    if (start < OS_PAGE_SIZE || start >= end || end > (UINT64_C(1) << 47))
        return false;
    if (large && (start % OS_PAGE_SIZE || (flags & ~(WRITABLE | NO_EXEC))))
        return false;
    start &= ADDRESS;
    // A later firmware or PCI mapping must not fill the console guards.
    if ((start <= boot_guard_low && boot_guard_low < end) ||
        (start <= boot_guard_high && boot_guard_high < end))
        return false;
    for (uint64_t pa = start; pa < end;) {
        uint64_t *entry = directory_entry(root, pa, true);
        if (!entry) return false;
        if (large && end - pa >= SIZE_2M && large_page_wb(large, pa)) {
            if (*entry) return false;
            *entry = pa | PRESENT | PS | flags;
            ++large->leaves;
            pa += SIZE_2M;
            continue;
        }
        uint64_t *table = descend(entry, true);
        if (!table) return false;
        uint64_t *leaf = &table[(pa >> 12) & 511];
        if (*leaf) // A RAM/device conflict must not silently change cache type.
            return false;
        *leaf = pa | PRESENT | flags;
        pa += OS_PAGE_SIZE;
    }
    return true;
}

// Restrict edits to a freshly built, inactive, read-only WB image. Exact
// matching excludes other owners, PAT, user and hardware A/D bits. Fill
// all child entries before replacing a large leaf; OOM leaves it intact.
static bool image_permissions(uint64_t *root, uint64_t start, uint64_t end,
                              uint64_t initial, uint64_t final, struct boot_large_pages *large) {
    if (start > end || start % OS_PAGE_SIZE || end % OS_PAGE_SIZE) return false;
    for (uint64_t pa = start; pa < end;) {
        uint64_t *entry = directory_entry(root, pa, false);
        if (!entry) return false;
        if (*entry & PS) {
            const uint64_t base = pa & ~(SIZE_2M - 1);
            if (!large || *entry != (base | PS | initial)) return false;
            if (pa == base && end - pa >= SIZE_2M && final) {
                *entry = pa | PS | final;
                pa += SIZE_2M;
                continue;
            }
            uint64_t *child = new_table();
            if (!child) return false;
            for (size_t i = 0; i < PTE_COUNT; ++i)
                child[i] = (base + i * OS_PAGE_SIZE) | initial;
            *entry = (uintptr_t)child | PRESENT | WRITABLE;
            --large->leaves;
            ++large->splits;
        }
        uint64_t *table = descend(entry, false);
        if (!table) return false;
        uint64_t *leaf = &table[(pa >> 12) & 511];
        if (*leaf != (pa | initial)) return false;
        *leaf = final ? pa | final : 0;
        pa += OS_PAGE_SIZE;
    }
    return true;
}

static bool map_image(uint64_t *root, const struct os_boot_info *boot, uint64_t nx,
                      struct boot_large_pages *large) {
    const struct os_boot_sections_v1 *s = os_boot_get_sections_v1(boot);
    if (!s || boot->stack_base % OS_PAGE_SIZE || !boot->stack_size ||
        boot->stack_size % OS_PAGE_SIZE || boot->stack_base < s->data_start + OS_PAGE_SIZE ||
        boot->stack_base >= s->data_end || s->data_end - boot->stack_base < OS_PAGE_SIZE ||
        boot->stack_size > s->data_end - boot->stack_base - OS_PAGE_SIZE)
        return false;
    if (!identity_map(root, boot->image_base, boot->image_base + boot->image_size, nx, large))
        return false;
    boot_guard_low = boot->stack_base - OS_PAGE_SIZE;
    boot_guard_high = boot->stack_base + boot->stack_size;
    const uint64_t data = PRESENT | WRITABLE | nx;
    const struct { uint64_t start, end, flags; } ranges[] = {
        {s->code_start, s->code_end, PRESENT},
        {s->data_start, boot_guard_low, data},
        {boot_guard_low, boot->stack_base, 0},
        {boot->stack_base, boot_guard_high, data},
        {boot_guard_high, boot_guard_high + OS_PAGE_SIZE, 0},
        {boot_guard_high + OS_PAGE_SIZE, s->data_end, data}
    };
    for (size_t i = 0; i < sizeof ranges / sizeof *ranges; ++i) {
        if (!image_permissions(root, ranges[i].start, ranges[i].end,
                               PRESENT | nx, ranges[i].flags, large))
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

#if OS_ANON_OBJECTS
/* Read-only check of the policy already used for every admitted RAM alias.
 * No page-table changes or alternate address spaces. */
bool os_arch_ram_alias_nx_v1(void) {
    return kernel_root && os_page_root() == (uintptr_t)kernel_root &&
           (vm_flags & NO_EXEC) && (read_msr(EFER) & NXE);
}
#endif

#if OS_EARLY_ELF
// Staging is allowed only under our protected kernel root. In particular,
// do not create weakly protected fallback images on CPUs without NX.
uint64_t os_arch_user_kernel_root_v1(void) {
    uint64_t cr0, cr4;
    if (!kernel_root || !(vm_flags & NO_EXEC) || os_page_root() != (uintptr_t)kernel_root)
        return 0;
    __asm__ volatile("mov %%cr0, %0" : "=r"(cr0));
    __asm__ volatile("mov %%cr4, %0" : "=r"(cr4));
    if (!(cr0 & WP) || (cr4 & (LA57 | PCIDE)) || !(read_msr(EFER) & NXE)) return 0;
    return (uintptr_t)kernel_root;
}
#endif

static uint32_t cpuid_eax(uint32_t leaf) {
    __asm__ volatile("cpuid" : "+a"(leaf) :: "rbx", "rcx", "rdx");
    return leaf;
}

// The legacy loader sets only LME. Do not emit reserved NX bits on
// processors without execute-disable support, even in the new page tables.
static uint64_t enable_nx(uint32_t max_leaf) {
    if (max_leaf < 0x80000001u) return 0;
    uint32_t leaf = 0x80000001u, features;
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
    return identity_map(root, start, end, flags | (uncached ? UNCACHED : 0), NULL);
}
#endif

// Never expose a temporary page through its physical address, even with
// matching cache attributes. Both fixed and generic paths share the checks.
static bool map_device_page(uint32_t physical) {
    if (physical < 0x100000 || physical % OS_PAGE_SIZE ||
        (observation_table && (observation_table[1] & ADDRESS) == physical)) return false;
    if (!kernel_root || os_page_root() != (uintptr_t)kernel_root) return false;
    const uint64_t flags = WRITABLE | UNCACHED | (vm_flags & NO_EXEC);
    if (!identity_map(kernel_root, physical, (uint64_t)physical + OS_PAGE_SIZE, flags, NULL))
        return false;
    invalidate(physical);
    return true;
}

bool os_x86_map_mmio_page_v1(uint32_t physical) {
    return (physical <= PC_IOAPIC_BASE || physical == PC_LAPIC_BASE) &&
           map_device_page(physical);
}

#if OS_AHCI
bool os_x86_map_vmware_sata_v1(void) {
    return os_x86_vmware_sata_ready_v1() && map_device_page(VMWARE_SATA_PAGE);
}
#endif

// RAM (including KVMEM frames), PE, scanout, firmware and permanent MMIO
// mappings all have identity entries. A missing leaf alone isn't enough:
// reject large leaves, nonempty non-present entries and image guard holes.
static bool observation_allowed(uint64_t physical) {
    if (!kernel_root || os_page_root() != (uintptr_t)kernel_root ||
        physical < 0x100000 || physical > UINT32_MAX || physical % OS_PAGE_SIZE ||
        physical == boot_guard_low || physical == boot_guard_high ||
        directory_entry(kernel_root, OBSERVATION, false) != observation_entry)
        return false;
    const uint64_t *table = kernel_root;
    for (unsigned shift = 39; ; shift -= 9) {
        uint64_t entry = table[(physical >> shift) & 511];
        if (!entry) return true;
        if (shift == 12 || !(entry & PRESENT) || (entry & PS)) return false;
        table = (const uint64_t *)(uintptr_t)(entry & ADDRESS);
    }
}

static bool observation_intact(void) {
    return observation_table &&
           (*observation_entry & ~ACCESSED) == ((uintptr_t)observation_table | PRESENT) &&
           !observation_table[0] && !observation_table[2];
}

static uint64_t observation_leaf(uint64_t physical) {
    return physical | PRESENT | UNCACHED | (vm_flags & NO_EXEC);
}

static bool observation_admit(const void *owner, uint64_t physical) {
    if (os_x86_iommu_mmio_admit_v1(owner, physical)) return true;
#if OS_NVME_PROBE
    return os_x86_nvme_mmio_admit_v1(owner, physical);
#else
    return false;
#endif
}

uint32_t os_arch_mmio_install_v1(const void *owner, uint64_t physical, size_t bytes) {
    if (bytes != OS_PAGE_SIZE || !observation_admit(owner, physical) ||
        !observation_allowed(physical)) return 0;
    // At most one extra low table frame is pinned, only on first use.
    // Failure must not affect the RAM window or require a new boot.
    if (!observation_table) {
        if (*observation_entry) return 0;
        observation_table = new_table();
        if (!observation_table) return 0;
        *observation_entry = (uintptr_t)observation_table | PRESENT;
    }
    if (!observation_intact() || observation_table[1]) return 0;
    observation_table[1] = observation_leaf(physical);
    invalidate(OBSERVATION);
    return OS_MMIO_RO_V1 | OS_MMIO_UC_V1 | (vm_flags & NO_EXEC ? OS_MMIO_NX_V1 : 0);
}

uintptr_t os_arch_mmio_view_v1(uint64_t physical) {
    // Only the processor-set Accessed bit may differ. A dirty, writable,
    // user, wrong-cache or foreign leaf is never treated as our mapping.
    if (!observation_allowed(physical) || !observation_intact() ||
        (observation_table[1] & ~ACCESSED) != observation_leaf(physical)) return 0;
    return OBSERVATION;
}

bool os_arch_mmio_remove_v1(uint64_t physical) {
    if (!os_arch_mmio_view_v1(physical)) return false;
    observation_table[1] = 0;
    invalidate(OBSERVATION);
    return true; // The device page is not an allocatable RAM frame.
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

    const uint32_t max_leaf = cpuid_eax(0x80000000u);
    const unsigned bits = max_leaf >= 0x80000008u ? cpuid_eax(0x80000008u) & 255 : 0;
    const uint64_t nx = enable_nx(max_leaf);
    struct boot_large_pages policy = {0};
    struct boot_large_pages *large = large_page_policy(&policy, features, bits, read_msr)
                                        ? &policy : NULL;
    const struct os_framebuffer *fb = &boot->framebuffer;
    uint64_t *root = new_table();
    if (!root || !prepare_window(root, nx) || !map_image(root, boot, nx, large) ||
        !identity_map(root, fb->base, fb->base + fb->size, WRITABLE | nx | UNCACHED, NULL))
        return false;

    uint64_t start = 0, end;
    while (os_next_ram_range(&start, &end)) {
        if (!identity_map(root, start, end, WRITABLE | nx, large))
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
    os_log("MM: 2 MiB identity leaves="); os_log_uint(policy.leaves);
    os_log(" PE splits="); os_log_uint(policy.splits);
    os_log(large ? "\n" : " (PSE or cache policy unavailable; 4 KiB only)\n");
    kernel_root = root;
    os_memory_identity_ready_v1();
    return os_kvmem_init_v1(VM_BASE, OS_PAGE_SIZE, STACK_PAGES, VM_PAGES);
}
