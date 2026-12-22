#ifndef OS_X86_PCIE_REGISTERS_H
#define OS_X86_PCIE_REGISTERS_H
#include <stdint.h>

/* Only the validated, pinned page of one PCIe function. */
static uint32_t ecam_dword(uint32_t page, uint16_t offset) {
    return *(const volatile uint32_t *)((uintptr_t)page + offset);
}
#endif
