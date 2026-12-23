#ifndef OS_X86_RDSEED_H
#define OS_X86_RDSEED_H
#include <stdbool.h>
#include <stdint.h>

static inline bool rdseed_available(void) {
    uint32_t a = 0, b, c, d;
    __asm__ volatile("cpuid" : "+a"(a), "=b"(b), "=c"(c), "=d"(d));
    if (a < 7) return false;
    a = 7;
    c = 0;
    __asm__ volatile("cpuid" : "+a"(a), "=b"(b), "+c"(c), "=d"(d));
    return (b & (1u << 18)) != 0;
}

static inline bool rdseed_step(uint64_t *out) {
    uint64_t word;
    uint8_t ok;
    __asm__ volatile("rdseed %0; setc %1" : "=&r"(word), "=qm"(ok) :: "cc");
    if (!ok) return false;
    *out = word;
    return true;
}
#endif
