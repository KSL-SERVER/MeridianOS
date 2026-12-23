#ifndef OS_BOOT_CKSUM_H
#define OS_BOOT_CKSUM_H

#include <stdint.h>

/* POSIX cksum of packaged boot files. Detect accidental corruption; this
 * is NOT authentication, a trusted boot medium remains a prerequisite. */
static inline uint32_t media_sum(const uint8_t *p, unsigned n) {
    uint32_t c = 0;
    unsigned length = n;
    while (n || length) {
        if (n) { c ^= (uint32_t)*p++ << 24; --n; }
        else { c ^= (uint32_t)length << 24; length >>= 8; }
        for (unsigned i = 0; i < 8; ++i)
            c = c << 1 ^ (c >> 31 ? 0x04c11db7u : 0);
    }
    return ~c;
}

#endif
