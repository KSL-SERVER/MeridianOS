#ifndef OS_MEMORY_H
#define OS_MEMORY_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

struct os_boot_info;

#define OS_PAGE_SIZE 4096u
#define OS_ALLOC_MAX 4064u
#define OS_MEMORY_PHYSICAL_LIMIT_V1 (UINT64_C(16) << 30)

/* Early single-CPU interface. Not callable from interrupt handlers.
 * Initialize once, after boot handoff, before enabling interrupts. */
bool os_memory_init(const struct os_boot_info *boot);
bool os_paging_init(const struct os_boot_info *boot);
uint64_t os_page_root(void);
bool os_memory_test(void);

uint64_t os_pages_total(void);
uint64_t os_pages_free(void);
/* Admitted RAM pages at or above 4 GiB (includes allocated pages). */
uint64_t os_memory_high_pages_v1(void);
uint64_t os_page_alloc(void); /* Identity-mapped physical address, or 0. */
bool os_page_free(uint64_t address);

/* Physically contiguous pages within [min, max), both page-aligned.
 * align_pages is a nonzero power of two. No implicit device DMA mapping;
 * a caller must still enforce device ownership and cache/flush semantics.
 * The result is identity mapped, not zeroed. Free must match the exact
 * base and length originally returned. These calls are not IRQ-safe. */
uint64_t os_page_run_alloc_v1(size_t pages, size_t align_pages,
                              uint64_t min, uint64_t max);
bool os_page_run_free_v1(uint64_t base, size_t pages);
/* Largest free contiguous extent in the requested physical range, in pages.
 * This is an on-demand scan without alignment filtering or allocation. */
uint64_t os_page_run_largest_v1(uint64_t min, uint64_t max);

/* Single BSP, boot before IRQ startup or interruptible service threads.
 * 1..OS_ALLOC_MAX bytes, 16-byte aligned, not zeroed. NULL on failure.
 * Free only a currently live object at its exact base. NULL, interior or
 * unallocated slots fail; a stale pointer after address reuse is NOT
 * distinguishable. End all borrows and discard the pointer before reuse. */
void *os_alloc(size_t size);
bool os_free(void *ptr);

/* Snapshot for the class serving a given request. Invalid size or context
 * returns all zeroes. Internal slack = objects * slot_size - requested;
 * spare slots = pages * slots_per_page - objects. */
struct os_slab_info_v1 {
    uint64_t slot_size, slots_per_page, pages, objects, requested;
};
struct os_slab_info_v1 os_slab_query_v1(size_t size);

/* HAL only: the page table allocator pins low frames for the kernel's lifetime.
 * Notify the physical allocator only after the full RAM identity map is active.
 * To walk managed RAM, start at zero and continue from each exclusive end. */
uint64_t os_page_table_alloc(void);
/* Virtual-memory HAL only: private backing cannot be returned through the
 * ordinary page, heap or contiguous-run API. Release only after unmapping. */
uint64_t os_kvmem_frame_alloc_v1(void);
/* General block data only. Prefer high RAM so later low-only leaf tables
 * can still be allocated. Same private owner and release operation. */
uint64_t os_kvmem_block_frame_alloc_v1(void);
bool os_kvmem_frame_free_v1(uint64_t physical);
void os_memory_identity_ready_v1(void);
bool os_next_ram_range(uint64_t *start, uint64_t *end);

#endif
