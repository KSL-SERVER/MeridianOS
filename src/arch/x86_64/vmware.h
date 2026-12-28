#ifndef OS_X86_VMWARE_H
#define OS_X86_VMWARE_H
#include <stdbool.h>
#include <stdint.h>

/* Select a device profile only. CPUID is not a trust boundary. */
static inline bool vmware_guest(void) {
    uint32_t a = 1, b, c, d;
    __asm__ volatile("cpuid" : "+a"(a), "=b"(b), "=c"(c), "=d"(d));
    if (!(c & (1u << 31))) return false;
    a = 0x40000000;
    __asm__ volatile("cpuid" : "+a"(a), "=b"(b), "=c"(c), "=d"(d));
    return a >= 0x40000000 && b == 0x61774d56 && c == 0x4d566572 &&
           d == 0x65726177; // VMwareVMware
}
#endif
