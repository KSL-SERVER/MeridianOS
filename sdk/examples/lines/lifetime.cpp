#include "lines.h"
#include <meridian/arena.h>
#include <meridian/bytes.h>

static_assert(MERIDIAN_SCOPE_ABI_V1 == 1 && MERIDIAN_ARENA_ABI_V1 == 1);
static_assert(MERIDIAN_SDK_BYTES_ABI_V1 == 1);
static_assert(sizeof(example_lines_work_v1) == 48 && offsetof(example_lines_work_v1, written) == 40);

namespace {
struct Storage {
    example_lines_work_v1 *work;
    uint8_t *scratch;
    size_t capacity;
    meridian_arena_v1 arena;
};
}

extern "C" {
static int32_t start_arena(void *opaque)
{
    auto &s = *static_cast<Storage *>(opaque);
    return meridian_arena_init_v1(&s.arena, s.scratch, s.capacity);
}

static int32_t reset_arena(void *opaque)
{
    auto &s = *static_cast<Storage *>(opaque);
    return meridian_arena_reset_v1(&s.arena);
}

static int32_t reserve_stage(void *opaque)
{
    auto &s = *static_cast<Storage *>(opaque);
    // Folding never expands the input. The arena rejects zero-size requests.
    if (!s.work->length) return 0;
    auto block = meridian_arena_alloc_v1(&s.arena, s.work->length, 1);
    if (block.status) return block.status;
    s.work->stage = static_cast<uint8_t *>(block.address);
    return 0;
}

static int32_t release_stage(void *opaque)
{
    auto &work = *static_cast<Storage *>(opaque)->work;
    // Discard even a partial fold before reset invalidates the allocation.
    meridian_memset_v1(work.stage, 0, work.length);
    work.stage = nullptr;
    return 0;
}

meridian_scope_result_v1 example_lines_run_v1(
    example_lines_work_v1 *work, uint8_t *scratch, size_t scratch_size)
{
    Storage state{work, scratch, scratch_size, {}};
    const meridian_scope_step_v1 plan[] = {
        {start_arena, reset_arena, &state},
        {reserve_stage, release_stage, &state},
    };
    return meridian_scope_run_v1(plan, 2, example_lines_fold_v1, work);
}
}
