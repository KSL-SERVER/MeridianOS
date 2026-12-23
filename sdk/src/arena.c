#include <meridian/arena.h>

_Static_assert(sizeof(struct meridian_arena_v1) == 24, "scope of SDK ABI");
_Static_assert(sizeof(struct meridian_arena_result_v1) == 16, "scope of SDK ABI");

static int span_ok(const struct meridian_arena_v1 *arena, const void *storage, size_t cap)
{
    if (!arena || !storage || !cap || cap > MERIDIAN_ARENA_CAPACITY_V1) return 0;
    const uintptr_t start = (uintptr_t)storage, state = (uintptr_t)arena;
    if (cap > UINTPTR_MAX - start || sizeof *arena > UINTPTR_MAX - state) return 0;
    return start + cap <= state || state + sizeof *arena <= start;
}

static int state_ok(const struct meridian_arena_v1 *arena)
{
    return arena && span_ok(arena, arena->base, arena->capacity) && arena->used <= arena->capacity;
}

uint32_t meridian_arena_init_v1(struct meridian_arena_v1 *arena, void *storage, size_t capacity)
{
    if (!span_ok(arena, storage, capacity)) return MERIDIAN_ARENA_INVALID_V1;
    arena->base = storage;
    arena->capacity = capacity;
    arena->used = 0;
    return MERIDIAN_ARENA_OK_V1;
}

struct meridian_arena_result_v1 meridian_arena_alloc_v1(
    struct meridian_arena_v1 *arena, size_t bytes, size_t alignment)
{
    if (!state_ok(arena) || !bytes || !alignment || alignment > MERIDIAN_ARENA_ALIGNMENT_V1 ||
        (alignment & (alignment - 1))) {
        return (struct meridian_arena_result_v1){ .status = MERIDIAN_ARENA_INVALID_V1 };
    }
    // span_ok bounds base+capacity; state_ok bounds used. Use unsigned
    // modulo only to obtain the padding, not to construct an address.
    const uintptr_t at = (uintptr_t)arena->base + arena->used;
    const size_t pad = ((uintptr_t)0 - at) & (alignment - 1);
    const size_t left = arena->capacity - arena->used;
    if (pad > left || bytes > left - pad) {
        return (struct meridian_arena_result_v1){ .status = MERIDIAN_ARENA_FULL_V1 };
    }
    const size_t offset = arena->used + pad;
    // The successful result is derived from the original pointer in its
    // own buffer, and nonzero bytes means offset strictly below capacity.
    arena->used = offset + bytes;
    return (struct meridian_arena_result_v1){ .address = arena->base + offset };
}

uint32_t meridian_arena_reset_v1(struct meridian_arena_v1 *arena)
{
    if (!state_ok(arena)) return MERIDIAN_ARENA_INVALID_V1;
    arena->used = 0;
    return MERIDIAN_ARENA_OK_V1;
}
