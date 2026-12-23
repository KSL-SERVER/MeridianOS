#ifndef OS_ARCH_H
#define OS_ARCH_H

#include <stdbool.h>
#include <stdint.h>

#if !defined(__x86_64__)
#error "No HAL implementation for this target"
#endif
/* BSP initialization only, after os_paging_init. Add one 32-bit
 * device page permanently; above the PCI area only the fixed APIC pages
 * are accepted. Never alias RAM, scanout or another mapping. */
bool os_x86_map_mmio_page_v1(uint32_t physical);

static inline uint8_t os_in8(uint16_t port) {
    uint8_t value;
    __asm__ volatile("inb %1, %0" : "=a"(value) : "Nd"(port) : "memory");
    return value;
}
static inline void os_out8(uint16_t port, uint8_t value) {
    __asm__ volatile("outb %0, %1" :: "a"(value), "Nd"(port) : "memory");
}
static inline uint16_t os_in16(uint16_t port) {
    uint16_t value;
    __asm__ volatile("inw %1, %0" : "=a"(value) : "Nd"(port) : "memory");
    return value;
}
static inline void os_out16(uint16_t port, uint16_t value) {
    __asm__ volatile("outw %0, %1" :: "a"(value), "Nd"(port) : "memory");
}
static inline uint32_t os_in32(uint16_t port) {
    uint32_t value;
    __asm__ volatile("inl %1, %0" : "=a"(value) : "Nd"(port) : "memory");
    return value;
}
static inline void os_out32(uint16_t port, uint32_t value) {
    __asm__ volatile("outl %0, %1" :: "a"(value), "Nd"(port) : "memory");
}
static inline void os_cpu_idle(void) {
    __asm__ volatile("hlt" ::: "memory");
}

#endif
