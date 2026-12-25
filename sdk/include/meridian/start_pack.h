#ifndef MERIDIAN_START_PACK_H
#define MERIDIAN_START_PACK_H

#include <meridian/start_data.h>

/* Additive byte-library extension. No process entry or host environment. */
#define MERIDIAN_START_PACK_ABI_V1 1u

struct meridian_start_field_v1 {
    const uint8_t *data;
    size_t length;
};

enum {
    MERIDIAN_START_PACK_OK_V1 = 0,
    MERIDIAN_START_PACK_INVALID_V1,   /* Null with nonzero capacity/count/length. */
    MERIDIAN_START_PACK_MALFORMED_V1, /* Count, block size, data or order. */
    MERIDIAN_START_PACK_SHORT_V1,     /* Valid inputs but not enough room. */
};

struct meridian_start_pack_result_v1 {
    uint32_t status;
    uint32_t size; /* Exact bytes for OK and SHORT, zero otherwise. */
};

#ifdef __cplusplus
extern "C" {
#endif

/* Each field is a counted argument or a complete NAME=value, without a
 * terminator. Supply variables in strict name order; see start_data.h.
 * Both descriptor arrays and all input bytes must stay readable and
 * unchanged for this call. They may share storage with each other, never
 * with writable dst. Overlap is a caller precondition, not checked here.
 * Null pointers are allowed only for empty spans. Counts are bounded
 * before reading the tables, each length before reading its payload.
 * Validate before writing; on success write exactly size bytes, no padding.
 * On failure leave dst unchanged. Use (NULL, 0) for a size query (SHORT). */
struct meridian_start_pack_result_v1 meridian_start_pack_v1(
    uint8_t *dst, size_t capacity,
    const struct meridian_start_field_v1 *args, size_t argc,
    const struct meridian_start_field_v1 *vars, size_t envc);

#ifdef __cplusplus
}
#endif
#endif
