#ifndef MERIDIAN_SDK_ARENA_H
#define MERIDIAN_SDK_ARENA_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Standalone x86-64 SysV SDK preview, not a system or allocator ABI. */
#define MERIDIAN_ARENA_ABI_V1 1u
#define MERIDIAN_ARENA_CAPACITY_V1 65536u
#define MERIDIAN_ARENA_ALIGNMENT_V1 4096u
#define MERIDIAN_ARENA_OK_V1 0u
#define MERIDIAN_ARENA_INVALID_V1 1u
#define MERIDIAN_ARENA_FULL_V1 2u

/* Caller-owned state. Visible for ABI layout only; do not copy or edit it.
 * Keep the same storage and metadata alive while pointers are in use. */
struct meridian_arena_v1 {
    unsigned char *base;
    size_t capacity;
    size_t used;
};
struct meridian_arena_result_v1 {
    void *address;
    uint32_t status;
    uint32_t reserved;
};

/* Synchronous exclusive caller; neither thread-safe nor reentrant.
 * Non-null arena must be valid writable aligned storage for the state.
 * For valid capacity (1..65536), storage must be a live writable byte
 * span of that size, exclusively managed here and distinct from arena.
 * The library rejects overlapping metadata and address-range overflow.
 * First init accepts uninitialized state. Failed init leaves it unchanged.
 * Successful reinit invalidates all old allocations. No storage is written.
 */
uint32_t meridian_arena_init_v1(struct meridian_arena_v1 *arena, void *storage, size_t capacity);

/* Use initialized state (or a zeroed state to report INVALID).
 * Bytes must be nonzero and alignment a power of two in 1..4096.
 * Allocate a disjoint subspan at the actual requested address alignment.
 * Padding counts toward capacity. On any failure the result has a null
 * address and status INVALID or FULL, no cursor movement or byte writes.
 * Returned bytes are not initialized by the library. reserved is zero. */
struct meridian_arena_result_v1 meridian_arena_alloc_v1(
    struct meridian_arena_v1 *arena, size_t bytes, size_t alignment);

/* Invalidate every outstanding allocation, then rewind to the start.
 * End any borrowed references before reset or successful reinit.
 * This does not clear bytes, run destructors, or release backing storage. */
uint32_t meridian_arena_reset_v1(struct meridian_arena_v1 *arena);

#ifdef __cplusplus
}
#endif
#endif
