#ifndef MERIDIAN_SDK_BYTES_H
#define MERIDIAN_SDK_BYTES_H

#include <stddef.h>
#include <stdint.h>
#include <meridian/abi.h>

#ifdef __cplusplus
extern "C" {
#endif

/* If count is nonzero, src/dst must provide readable/writable spans of
 * count bytes and they must not overlap. No checking or allocation.
 * For count zero no access is made; NULL is allowed. Returns dst. */
void *meridian_memcpy_v1(void *dst, const void *src, size_t count);

/* Writes count bytes, each (unsigned char)value, to writable dst.
 * For count zero no access is made; NULL is allowed. Returns dst. */
void *meridian_memset_v1(void *dst, int value, size_t count);

/* Each nonzero argument span must provide count readable bytes. Spans
 * may overlap. Compares as unsigned bytes; returns exactly -1, 0, or +1,
 * using the first different byte. Count zero returns 0 even with NULL.
 * The comparison stops at a difference; it is not constant-time. */
int meridian_memcmp_v1(const void *lhs, const void *rhs, size_t count);

/* Returns the offset of the first NUL, or limit if none within the
 * first limit bytes. The caller must provide readable bytes through the
 * first NUL if it occurs there, otherwise a readable span of limit bytes.
 * With limit zero, returns 0 without accessing str; NULL is allowed. */
size_t meridian_strnlen_v1(const char *str, size_t limit);

/* Additive byte-library extension. The original four functions and SDK
 * feature mask are unchanged. Use a header and archive from the same SDK. */
#define MERIDIAN_BYTES_TEXT_ABI_V1 1u

/* Copy as if via a temporary buffer. Valid spans of count bytes may
 * overlap. Return dst. At count zero no access is made; NULL is allowed. */
void *meridian_memmove_v1(void *dst, const void *src, size_t count);

enum {
    MERIDIAN_STRCOPY_OK_V1 = 0,
    MERIDIAN_STRCOPY_INVALID_V1,
    MERIDIAN_STRCOPY_UNTERMINATED_V1,
    MERIDIAN_STRCOPY_SHORT_V1,
};
struct meridian_strcopy_result_v1 {
    size_t length;   /* Excludes NUL; valid for OK and SHORT, zero otherwise. */
    uint32_t status;
    uint32_t reserved; /* Always zero. */
};

/* Copy one bounded string including the first NUL. Spans may overlap.
 * Nonzero bounds with NULL are INVALID. Source must be readable through
 * the first NUL or limit. No NUL within limit (even zero) is UNTERMINATED.
 * Otherwise the destination must have room for length + 1 or the result
 * is SHORT (including a NULL, zero-capacity size query). Supply writable
 * storage for the copy. No destination writes on any error; no padding. */
struct meridian_strcopy_result_v1 meridian_strcopy_v1(
    char *dst, size_t capacity, const char *src, size_t limit);

#ifdef __cplusplus
}
#endif

#endif
