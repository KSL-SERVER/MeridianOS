#ifndef OS_X86_NVME_PROBE_H
#define OS_X86_NVME_PROBE_H
#include <os/pci_io.h>

/* Private PCI resource and page-table admission hooks. Neither binds
 * a PCI function nor makes its device page permanently writable. */
struct os_pci_window_v1 os_x86_nvme_window_v1(const struct os_pci_function *, uint32_t raw);
bool os_x86_nvme_mmio_admit_v1(const void *owner, uint64_t physical);
#endif
