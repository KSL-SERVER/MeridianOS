#ifndef EXAMPLE_ARGUMENTS_H
#define EXAMPLE_ARGUMENTS_H

#include "lines.h"
#include <meridian/start_pack.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Optional example only. Parse the argument tail of an already selected
 * tool. A target describes bytes in the original tail, never an open file. */
enum {
    EXAMPLE_ARGS_OK_V1 = 0,
    EXAMPLE_ARGS_INVALID_V1,
    EXAMPLE_ARGS_SYNTAX_V1,
    EXAMPLE_ARGS_LIMIT_V1,
    EXAMPLE_ARGS_VARIABLES_V1,
};
enum {
    EXAMPLE_TARGET_NONE_V1 = 0,
    EXAMPLE_TARGET_REPLACE_V1,
    EXAMPLE_TARGET_APPEND_V1,
};
struct example_target_v1 {
    uint32_t mode, offset, length;
};
struct example_args_result_v1 {
    uint32_t status, size;
    struct example_target_v1 target;
};
struct example_args_workspace_v1 {
    uint8_t block[MERIDIAN_START_BYTES_V1];
    uint8_t words[MERIDIAN_START_BYTES_V1];
};

/* Tail and sorted NAME=value inputs follow start_pack.h's span rules.
 * Workspace is dedicated writable memory, disjoint from every input.
 * Only OK publishes block[0..size] or a target. Failure clears workspace.
 * The block carries the resulting arguments AND the supplied variables. */
struct example_args_result_v1 example_args_v1(
    const uint8_t *tail, size_t length,
    const struct meridian_start_field_v1 *vars, size_t envc,
    struct example_args_workspace_v1 *workspace);

struct example_lines_tail_result_v1 {
    struct example_lines_result_v1 text;
    uint32_t parse_status;
    struct example_target_v1 target;
};

/* Normalize the parsed input using example_lines_input_v1. Output must
 * also be disjoint. No target on failure. Workspace is cleared on return. */
struct example_lines_tail_result_v1 example_lines_tail_v1(
    const uint8_t *tail, size_t length,
    const struct meridian_start_field_v1 *vars, size_t envc,
    uint8_t *dst, size_t capacity, struct example_args_workspace_v1 *workspace);

#ifdef __cplusplus
}
#endif
#endif
