#ifndef OS_KERNEL_SLAB_H
#define OS_KERNEL_SLAB_H

#include <os/memory.h>

/* Private BSP ABI. Only the scheduler (IRQs masked) and slab.c (exclusive
 * boot or preemption held) may enter the locked Rust cache operations. */
_Static_assert(OS_PAGE_SIZE == 4096 && OS_ALLOC_MAX == 4064 &&
               sizeof(struct os_slab_info_v1) == 40, "slab v1 layout");
void *os_slab_alloc_locked_v1(size_t size);
bool os_slab_free_locked_v1(void *ptr);
struct os_slab_info_v1 os_slab_query_locked_v1(size_t size);

/* Physical frame owner. These callbacks never block, yield or reenter. */
uintptr_t os_slab_frame_alloc_v1(void);
bool os_slab_frame_owned_v1(uintptr_t base);
bool os_slab_frame_free_v1(uintptr_t base);

bool os_frame_test_v1(void);
void os_slab_end_boot_v1(void);
#endif
