#ifndef OS_KVMEM_H
#define OS_KVMEM_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

/* Kernel-private, BSP v1. Contiguous virtual pages backed by individually
 * owned, zeroed RAM frames. Not physically contiguous or suitable for DMA.
 * The complete handle is required to free; base==0 denotes failure. Call
 * only from a thread after scheduler startup. Keep all accesses within the
 * handle's lifetime. A handle is not a capability for untrusted callers.
 * Each occupied 2 MiB of the x86-64 general arena also needs a shared
 * low table frame, reclaimed on last unmap (including rollback). */
struct os_kvmem_v1 {
    uintptr_t base;
    size_t pages;
    uint64_t generation;
};
struct os_kvmem_v1 os_kvmem_alloc_v1(size_t pages);
bool os_kvmem_free_v1(struct os_kvmem_v1 block);

/* Scheduler and one-shot early privilege stack only, IRQs masked. The two
 * inaccessible guards are not counted. Never release a stack while active
 * or still installed as a hardware interrupt target. */
struct os_kvmem_v1 os_kstack_alloc_locked_v1(size_t pages);
bool os_kstack_free_locked_v1(struct os_kvmem_v1 stack);

/* Private allocator/HAL ABI. Bind once to a vacant virtual window, after
 * installing the kernel page tables. The HAL owns its backing and local TLB.
 * Only the allocator may map or unmap a page in this window. */
bool os_kvmem_init_v1(uintptr_t base, size_t page_size, size_t stack_pages, size_t total_pages);
bool os_kvmem_map_page_v1(uintptr_t address);
void os_kvmem_unmap_page_v1(uintptr_t address);

#endif
