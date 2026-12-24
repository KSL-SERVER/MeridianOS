#ifndef EXAMPLE_LINES_H
#define EXAMPLE_LINES_H

#include <meridian/scope.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Example-private x86-64 SysV ABI; not an OS or SDK entry point. */
enum { EXAMPLE_LINES_NUL_V1 = 3, EXAMPLE_LINES_SHORT_V1 = 4 };
struct example_lines_result_v1 {
    struct meridian_scope_result_v1 scope;
    size_t written;
};

/* Normalize CRLF and CR to LF. Counted, no terminator. Source, destination
 * and scratch are live disjoint spans. Only zero-length input/output spans
 * may be null. Scratch is caller-owned, 1..65536 bytes. See README.md. */
struct example_lines_result_v1 example_lines_v1(
    const uint8_t *src, size_t length, uint8_t *dst, size_t capacity,
    uint8_t *scratch, size_t scratch_size);

/* Same disjoint spans, but data is an explicit start_data.h block.
 * Accept one text argument, or LINES_TEXT in that block if no arguments. */
struct example_lines_result_v1 example_lines_input_v1(
    const uint8_t *data, size_t size, uint8_t *dst, size_t capacity,
    uint8_t *scratch, size_t scratch_size);

/* Internal handoff. A single synchronous call owns all these fields. */
struct example_lines_work_v1 {
    const uint8_t *src;
    size_t length;
    uint8_t *dst;
    size_t capacity;
    uint8_t *stage;
    size_t written;
};
struct meridian_scope_result_v1 example_lines_run_v1(
    struct example_lines_work_v1 *work, uint8_t *scratch, size_t scratch_size);
int32_t example_lines_fold_v1(void *context);

#ifdef __cplusplus
}
#endif
#endif
