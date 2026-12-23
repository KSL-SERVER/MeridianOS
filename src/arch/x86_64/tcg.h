#ifndef OS_X86_TCG_H
#define OS_X86_TCG_H
#include <stdbool.h>
#include <stdint.h>

/* Opt-in QEMU profile only. CPUID is not a trust boundary. */
static inline bool tcg_guest(void) {
    uint32_t a = 1, b, c, d;
    __asm__ volatile("cpuid" : "+a"(a), "=b"(b), "=c"(c), "=d"(d));
    if (!(c & (1u << 31))) return false;
    a = 0x40000000;
    __asm__ volatile("cpuid" : "+a"(a), "=b"(b), "=c"(c), "=d"(d));
    return b == 0x54474354 && c == 0x43544743 && d == 0x47435447; // TCGTCGTCGTCG
}

#endif
