#include <meridian/bytes.h>

void *meridian_memcpy_v1(void *dst, const void *src, size_t count) {
    unsigned char *out = dst;
    const unsigned char *in = src;
    for (size_t i = 0; i < count; ++i) out[i] = in[i];
    return dst;
}

void *meridian_memset_v1(void *dst, int value, size_t count) {
    unsigned char *out = dst;
    const unsigned char byte = (unsigned char)value;
    for (size_t i = 0; i < count; ++i) out[i] = byte;
    return dst;
}

int meridian_memcmp_v1(const void *lhs, const void *rhs, size_t count) {
    const unsigned char *a = lhs, *b = rhs;
    for (size_t i = 0; i < count; ++i) {
        if (a[i] != b[i]) return a[i] < b[i] ? -1 : 1;
    }
    return 0;
}

size_t meridian_strnlen_v1(const char *str, size_t limit) {
    size_t length = 0;
    while (length < limit && str[length]) ++length;
    return length;
}
