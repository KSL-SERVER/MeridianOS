#ifndef OS_X86_APIC_REGISTERS_H
#define OS_X86_APIC_REGISTERS_H

#include "apic.h"

/* Accessors for the conventional PC xAPIC and I/O APIC windows. */
static uint32_t read_reg(uint32_t offset) {
    return *(volatile uint32_t *)(uintptr_t)(PC_LAPIC_BASE + offset);
}

static void write_reg(uint32_t offset, uint32_t val) {
    *(volatile uint32_t *)(uintptr_t)(PC_LAPIC_BASE + offset) = val;
}

static uint32_t io_read(uint32_t index) {
    volatile uint32_t *io = (volatile uint32_t *)(uintptr_t)PC_IOAPIC_BASE;
    io[0] = index;
    return io[4];
}

static void io_write(uint32_t index, uint32_t value) {
    volatile uint32_t *io = (volatile uint32_t *)(uintptr_t)PC_IOAPIC_BASE;
    io[0] = index;
    io[4] = value;
}

static bool read_apic_base(uint8_t bsp, uint64_t *base) {
    uint32_t eax = 1, ebx, ecx, edx;
    __asm__ volatile("cpuid" : "+a"(eax), "=b"(ebx), "=c"(ecx), "=d"(edx));
    if (!(edx & (1u << 5)) || !(edx & (1u << 9)) || ebx >> 24 != bsp) return false;
    __asm__ volatile("rdmsr" : "=a"(eax), "=d"(edx) : "c"(0x1b));
    *base = ((uint64_t)edx << 32) | eax;
    return true;
}

#endif
