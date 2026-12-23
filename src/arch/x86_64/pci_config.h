#ifndef OS_X86_PCI_CONFIG_H
#define OS_X86_PCI_CONFIG_H
#include <os/arch.h>
#include <stdbool.h>
#include <stdint.h>

// Legacy configuration mechanism 1, segment 0 only. The boot CPU is the only
// caller; interrupt handlers must not access the shared address/data ports.
static inline void select_register(uint8_t bus, uint8_t dev, uint8_t fn, uint8_t reg) {
    const uint32_t address = 0x80000000u | ((uint32_t)bus << 16) |
                             ((uint32_t)dev << 11) | ((uint32_t)fn << 8) | (reg & 0xfcu);
    os_out32(0xcf8, address);
}

/* Never assign the ECAM region to a device BAR. */
bool os_x86_pci_bar_allowed_v1(uint32_t first, uint32_t limit);

/* Require a live, admitted Q35 host and a range disjoint from its ECAM. */
bool os_x86_q35_window_v1(uint32_t base, uint32_t size);

/* Require firmware permission for direct MSI and a disjoint, admitted Q35 window. */
bool os_x86_q35_msi_allowed_v1(uint32_t base, uint32_t size);
#endif
