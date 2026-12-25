#include "arguments.h"
#include <meridian/bytes.h>

_Static_assert(sizeof(struct example_args_result_v1) == 20, "argument plan ABI");
_Static_assert(offsetof(struct example_args_result_v1, target) == 8, "argument plan ABI");
_Static_assert(sizeof(struct example_args_workspace_v1) == 2 * MERIDIAN_START_BYTES_V1,
               "argument workspace ABI");

struct example_lines_tail_result_v1 example_lines_tail_v1(
    const uint8_t *tail, size_t length,
    const struct meridian_start_field_v1 *vars, size_t envc,
    uint8_t *dst, size_t capacity, struct example_args_workspace_v1 *workspace)
{
    const struct example_args_result_v1 plan =
        example_args_v1(tail, length, vars, envc, workspace);
    struct example_lines_tail_result_v1 result = {
        .text.scope = { .status = MERIDIAN_SCOPE_INVALID_V1,
                        .init_step = MERIDIAN_SCOPE_NO_STEP_V1,
                        .cleanup_step = MERIDIAN_SCOPE_NO_STEP_V1 },
        .parse_status = plan.status,
    };
    if (plan.status != EXAMPLE_ARGS_OK_V1) return result;

    /* Argument bytes now live in block, so reuse words as folding space. */
    result.text = example_lines_input_v1(workspace->block, plan.size, dst, capacity,
                                         workspace->words, sizeof workspace->words);
    if (result.text.scope.status == MERIDIAN_SCOPE_OK_V1) result.target = plan.target;
    meridian_memset_v1(workspace, 0, sizeof *workspace);
    return result;
}
