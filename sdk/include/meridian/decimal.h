#ifndef MERIDIAN_SDK_DECIMAL_H
#define MERIDIAN_SDK_DECIMAL_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Additive byte-library extension, not libc, errno or an OS ABI. */
#define MERIDIAN_DECIMAL_ABI_V1 1u
#define MERIDIAN_DECIMAL_MAX_V1 64u
enum {
    MERIDIAN_DECIMAL_OK_V1 = 0,
    MERIDIAN_DECIMAL_INVALID_V1 = 1,
    MERIDIAN_DECIMAL_SYNTAX_V1 = 2,
    MERIDIAN_DECIMAL_RANGE_V1 = 3,
};

struct meridian_decimal_u64_v1 {
    uint64_t value;
    uint32_t status;
    uint32_t reserved;
};

struct meridian_decimal_i64_v1 {
    int64_t value;
    uint32_t status;
    uint32_t reserved;
};

/* Parse the entire counted span of ASCII digits. The signed form alone
 * accepts one leading '-'. Leading zeros and signed negative zero are
 * allowed. No '+', whitespace, NUL, suffix, base prefix, or locale.
 * Null pointers and length outside 1..64 are INVALID and read no bytes.
 * Otherwise provide length stable readable bytes. Bad syntax anywhere
 * takes precedence over overflow. Every failure has value zero;
 * reserved is always zero. No allocation or global error state. */
struct meridian_decimal_u64_v1 meridian_parse_u64_dec_v1(const uint8_t *src, size_t length);
struct meridian_decimal_i64_v1 meridian_parse_i64_dec_v1(const uint8_t *src, size_t length);

#ifdef __cplusplus
}
#endif
#endif
