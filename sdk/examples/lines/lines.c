#include "lines.h"
#include <meridian/arena.h>

_Static_assert(sizeof(struct example_lines_result_v1) == 32, "example result ABI");
_Static_assert(sizeof(struct example_lines_work_v1) == 48, "example work ABI");
_Static_assert(offsetof(struct example_lines_work_v1, written) == 40, "example work ABI");

struct example_lines_result_v1 example_lines_v1(
    const uint8_t *src, size_t length, uint8_t *dst, size_t capacity,
    uint8_t *scratch, size_t scratch_size)
{
    if ((!src && length) || (!dst && capacity) || length > MERIDIAN_ARENA_CAPACITY_V1) {
        return (struct example_lines_result_v1){
            .scope = { .status = MERIDIAN_SCOPE_INVALID_V1,
                       .init_step = MERIDIAN_SCOPE_NO_STEP_V1,
                       .cleanup_step = MERIDIAN_SCOPE_NO_STEP_V1 }
        };
    }

    struct example_lines_work_v1 work = {src, length, dst, capacity, NULL, 0};
    struct example_lines_result_v1 result;
    result.scope = example_lines_run_v1(&work, scratch, scratch_size);
    result.written = work.written;
    return result;
}
