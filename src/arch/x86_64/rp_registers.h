#ifndef OS_X86_RP_REGISTERS_H
#define OS_X86_RP_REGISTERS_H
#include "rp_profile.h"

/* Only this fixed root port, IF clear in service context. Keep adjacent
 * status (W1C) separate from control. IRQ handlers never use CF8/CFC. */
static void rp_config(uint8_t offset, uint16_t value) {
    const uint32_t previous = os_in32(0xcf8);
    select_register(0, 6, 0, offset);
    os_out16(0xcfc + (offset & 2), value);
    os_out32(0xcf8, previous);
}

static uint32_t rp_read(uint32_t page, uint32_t offset) {
    return *(const volatile uint32_t *)(uintptr_t)(page + offset);
}

static void rp_write(uint32_t page, uint32_t offset, uint32_t value) {
    *(volatile uint32_t *)(uintptr_t)(page + offset) = value;
}
#endif
