#include <stddef.h>
#include <stdint.h>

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

void *memmove(void *dst, const void *src, size_t size) {
    unsigned char *d = dst;
    const unsigned char *s = src;
    if ((uintptr_t)d <= (uintptr_t)s) {
        for (size_t i = 0; i < size; ++i) d[i] = s[i];
    } else {
        while (size) { --size; d[size] = s[size]; }
    }
    return dst;
}
