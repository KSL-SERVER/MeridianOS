#ifndef MERIDIAN_SDK_BYTES_H
#define MERIDIAN_SDK_BYTES_H

#include <stddef.h>

/* Experimental freestanding byte utilities; not the OS ABI version.
 * The suffix identifies this signature/contract within the preview. */
#define MERIDIAN_SDK_BYTES_ABI_V1 1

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

#ifdef __cplusplus
}
#endif

#endif
