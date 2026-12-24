#include "lines.h"
#include <meridian/start_data.h>

/* An explicit argument (even empty) overrides the supplied default.
 * Look up the default only for a well-formed block with no arguments. */
struct example_lines_result_v1 example_lines_input_v1(
    const uint8_t *data, size_t size, uint8_t *dst, size_t capacity,
    uint8_t *scratch, size_t scratch_size)
{
    static const uint8_t name[] = "LINES_TEXT";
    struct meridian_start_result_v1 value = meridian_start_arg_v1(data, size, 0);
    if (value.status == MERIDIAN_START_MISSING_V1)
        value = meridian_start_env_v1(data, size, name, sizeof name - 1);
    if (value.status != MERIDIAN_START_OK_V1 || value.argc > 1) {
        return (struct example_lines_result_v1){
            .scope = { .status = MERIDIAN_SCOPE_INVALID_V1,
                       .init_step = MERIDIAN_SCOPE_NO_STEP_V1,
                       .cleanup_step = MERIDIAN_SCOPE_NO_STEP_V1 }
        };
    }
    return example_lines_v1(data + value.offset, value.length, dst, capacity, scratch, scratch_size);
}
