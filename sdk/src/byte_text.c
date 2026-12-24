#include <meridian/bytes.h>

_Static_assert(sizeof(struct meridian_strcopy_result_v1) == 16, "strcopy result ABI");
_Static_assert(offsetof(struct meridian_strcopy_result_v1, status) == 8, "strcopy result ABI");

void *meridian_memmove_v1(void *dst, const void *src, size_t count) {
    if (!count || dst == src) return dst;
    unsigned char *out = dst;
    const unsigned char *in = src;
    /* The SDK targets a flat address space. Don't order unrelated pointers
     * in C or form a potentially wrapping end address. */
    const uintptr_t d = (uintptr_t)out, s = (uintptr_t)in;
    if (d > s && d - s < count) {
        for (size_t i = count; i; --i) out[i - 1] = in[i - 1];
    } else {
        for (size_t i = 0; i < count; ++i) out[i] = in[i];
    }
    return dst;
}

struct meridian_strcopy_result_v1 meridian_strcopy_v1(
    char *dst, size_t capacity, const char *src, size_t limit) {
    if ((!src && limit) || (!dst && capacity))
        return (struct meridian_strcopy_result_v1){ .status = MERIDIAN_STRCOPY_INVALID_V1 };

    const size_t n = meridian_strnlen_v1(src, limit);
    if (n == limit)
        return (struct meridian_strcopy_result_v1){ .status = MERIDIAN_STRCOPY_UNTERMINATED_V1 };
    if (n >= capacity)
        return (struct meridian_strcopy_result_v1){ .length = n, .status = MERIDIAN_STRCOPY_SHORT_V1 };

    /* n < limit, so the terminator fits in the count even at SIZE_MAX. */
    meridian_memmove_v1(dst, src, n + 1);
    return (struct meridian_strcopy_result_v1){ .length = n, .status = MERIDIAN_STRCOPY_OK_V1 };
}
