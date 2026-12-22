#ifndef OS_X86_EDU_REGISTERS_H
#define OS_X86_EDU_REGISTERS_H

#include "pci_config.h"
#include <os/pci.h>

/* A PCI ID alone cannot distinguish EDU from a real COMBO6 device.
 * This narrows the opt-in profile; CPUID is not an isolation boundary. */
static bool edu_tcg(void) {
    uint32_t a = 1, b, c, d;
    __asm__ volatile("cpuid" : "+a"(a), "=b"(b), "=c"(c), "=d"(d));
    if (!(c & (1u << 31))) return false;
    a = 0x40000000;
    __asm__ volatile("cpuid" : "+a"(a), "=b"(b), "=c"(c), "=d"(d));
    return b == 0x54474354 && c == 0x43544743 && d == 0x47435447; // TCGTCGTCGTCG
}

static uint32_t edu_read(uint32_t page, uint32_t offset) {
    return *(const volatile uint32_t *)(uintptr_t)(page + offset);
}
static void edu_write(uint32_t page, uint32_t offset, uint32_t value) {
    *(volatile uint32_t *)(uintptr_t)(page + offset) = value;
}

enum { EDU_CONTROL = 0x42, EDU_ADDRESS = 0x44, EDU_DATA = 0x4c };
/* Sole client: the verified 64-bit MSI layout of 00:05.0 with IF clear.
 * Do not overwrite the adjacent capability header or reserved fields. */
static void edu_config(uint8_t offset, uint32_t value) {
    const uint32_t previous = os_in32(0xcf8);
    select_register(0, 5, 0, offset);
    if (offset == EDU_ADDRESS) os_out32(0xcfc, value);
    else os_out16(0xcfc + (offset & 2), (uint16_t)value);
    os_out32(0xcf8, previous);
}

#endif
