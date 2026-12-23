#ifndef OS_X86_MMIO_H
#define OS_X86_MMIO_H

#include <os/mmio.h>

/* Private HAL hooks, only for the v1 manager under its scheduler guard.
 * Admission is device-specific. Install returns the effective attribute
 * flags or zero; view and remove recheck the selected root and leaf. */
bool os_x86_iommu_mmio_admit_v1(const void *owner, uint64_t physical);
uint32_t os_arch_mmio_install_v1(const void *owner, uint64_t physical, size_t bytes);
uintptr_t os_arch_mmio_view_v1(uint64_t physical);
bool os_arch_mmio_remove_v1(uint64_t physical);

#endif
