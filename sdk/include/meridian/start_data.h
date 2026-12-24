#ifndef MERIDIAN_START_DATA_H
#define MERIDIAN_START_DATA_H

#include <stddef.h>
#include <stdint.h>

/* Byte-library extension. A caller-supplied data format, NOT a process ABI.
 * Little-endian u16: version, exact byte size, argument count, name count.
 * Each argument, then each NAME=value, is a u16 length and that many non-NUL
 * bytes. No alignment, padding or terminator. Arguments and values may be
 * empty. Names match [A-Za-z_][A-Za-z0-9_]* and are strictly increasing in
 * unsigned byte order. Only the first '=' separates the name and value. */
#define MERIDIAN_START_DATA_ABI_V1 1u
/* Inclusive limits for the whole block, both counts and each name. */
#define MERIDIAN_START_BYTES_V1 4096u
#define MERIDIAN_START_ARGS_V1 64u
#define MERIDIAN_START_VARS_V1 64u
#define MERIDIAN_START_NAME_V1 64u

enum {
    MERIDIAN_START_OK_V1 = 0,
    MERIDIAN_START_INVALID_V1,    /* Null block or invalid query name. */
    MERIDIAN_START_MALFORMED_V1,  /* Invalid size, count or record. */
    MERIDIAN_START_VERSION_V1,    /* Unsupported data version. */
    MERIDIAN_START_MISSING_V1,    /* Valid block, no such index or name. */
};

/* Only OK publishes counts and a bounded range in the original block.
 * Every other status leaves all four remaining fields zero. */
struct meridian_start_result_v1 {
    uint32_t status;
    uint16_t argc;
    uint16_t envc;
    uint32_t offset;
    uint32_t length;
};

#ifdef __cplusplus
extern "C" {
#endif

/* Supply stable readable spans; these functions never access a host
 * environment. Keep the original block unchanged while using the result.
 * Index is zero-based, with no implicit program name. The environment
 * lookup takes a counted, case-sensitive name and returns the value only. */
struct meridian_start_result_v1 meridian_start_arg_v1(
    const uint8_t *data, size_t size, size_t index);
struct meridian_start_result_v1 meridian_start_env_v1(
    const uint8_t *data, size_t size, const uint8_t *name, size_t name_length);

#ifdef __cplusplus
}
#endif
#endif
