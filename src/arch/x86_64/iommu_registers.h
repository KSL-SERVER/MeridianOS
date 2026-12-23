#ifndef OS_X86_IOMMU_REGISTERS_H
#define OS_X86_IOMMU_REGISTERS_H

#include <stdint.h>

/* The only two read-only registers used on QEMU Q35 VT-d. The caller
 * must validate the fixed device page, never a firmware-chosen pointer. */
#define Q35_VTD_PAGE UINT32_C(0xfed90000)
static uint32_t vtd_version(void) {
    return *(const volatile uint32_t *)(uintptr_t)Q35_VTD_PAGE;
}
static uint32_t vtd_global_status(void) {
    return *(const volatile uint32_t *)(uintptr_t)(Q35_VTD_PAGE + 0x1c);
}

#endif
