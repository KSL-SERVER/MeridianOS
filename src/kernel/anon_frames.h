#ifndef OS_KERNEL_ANON_FRAMES_H
#define OS_KERNEL_ANON_FRAMES_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

/* Private allocator ABI for the guarded anonymous-object module. No raw
 * span is lent to object clients. Reuses exact, contiguous RAM runs. */
bool os_arch_ram_alias_nx_v1(void);
bool os_anon_backing_ready_v1(void);
uint64_t os_anon_backing_alloc_v1(size_t pages);
bool os_anon_backing_free_v1(uint64_t base, size_t pages);

#endif
