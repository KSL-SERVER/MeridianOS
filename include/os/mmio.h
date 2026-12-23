#ifndef OS_MMIO_H
#define OS_MMIO_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

/* Temporary observation only, not a BAR allocator. Single BSP, trusted
 * built-in, interruptible thread after scheduler startup. The HAL admits
 * one specific owner and one aligned device page, never a firmware pointer.
 * Keep the owner object alive until unmap; token zero denotes failure.
 * Handles are lifetime checks, not security capabilities. */
struct os_mmio_lease_v1 { const void *owner; uint64_t token; };
enum {
    OS_MMIO_RO_V1 = 1, OS_MMIO_UC_V1 = 2,
    OS_MMIO_NX_V1 = 4, OS_MMIO_BUSY_V1 = 8
};
struct os_mmio_info_v1 { uint64_t physical; size_t bytes; uint32_t flags; };
struct os_mmio_lease_v1 os_mmio_map_ro_v1(const void *owner, uint64_t physical, size_t bytes);
/* Snapshot, not access authority. Zero bytes on stale handle or PTE mismatch. */
struct os_mmio_info_v1 os_mmio_query_v1(struct os_mmio_lease_v1 lease);

/* The callback borrows the only view synchronously with preemption held.
 * Read only device-defined, side-effect-free registers. Never block, retain
 * the address, or start asynchronous I/O. Nested observation and unmap are
 * rejected during the call. A failed callback still ends the borrow. */
typedef bool (*os_mmio_reader_v1)(uintptr_t base, size_t bytes, void *context);
bool os_mmio_observe_v1(struct os_mmio_lease_v1 lease, os_mmio_reader_v1 read, void *context);
bool os_mmio_unmap_v1(struct os_mmio_lease_v1 lease);

#endif
