#include <stddef.h>

// The freestanding compiler can emit these for initialization and copies.
void *memset(void *dst, int byte, size_t size) {
    unsigned char *p = dst;
    while (size--) *p++ = (unsigned char)byte;
    return dst;
}

void *memcpy(void *restrict dst, const void *restrict src, size_t size) {
    unsigned char *d = dst;
    const unsigned char *s = src;
    while (size--) *d++ = *s++;
    return dst;
}
