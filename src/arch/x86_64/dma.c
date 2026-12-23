#include <os/dma.h>
#include <os/iommu.h>
#include <os/pci.h>

/* Segment zero, coherent x86 PC, no enabled remapping backend. The trusted
 * transport must have reset its queue or stopped all engines first. Re-read
 * hardware identity rather than trusting a cached PCI snapshot. */
uint32_t os_arch_dma_requester_v1(const struct os_pci_function *f) {
    if (!os_iommu_query_v1()->direct || !f || (uintptr_t)f % _Alignof(struct os_pci_function) ||
        f->device >= 32 || f->function >= 8 || f->class_code != 1 ||
        !f->vendor_id || f->vendor_id == UINT16_MAX || f->device_id == UINT16_MAX ||
        os_pci_read32(f, 0) != ((uint32_t)f->device_id << 16 | f->vendor_id) ||
        os_pci_read32(f, 8) >> 8 != ((uint32_t)f->class_code << 16 |
                                      (uint32_t)f->subclass << 8 | f->prog_if))
        return UINT32_MAX;
    const uint32_t command = os_pci_read32(f, 4);
    if (command & 4u) return UINT32_MAX;
    if (f->vendor_id == 0x1af4) {
        if (f->device_id != 0x1001) return UINT32_MAX;
    } else {
#if OS_AHCI
        /* Type 0, AHCI 1.0 interface, memory decode on, INTx disabled.
         * The driver checks the mapped ABAR and CAP.S64A before binding. */
        if (f->subclass != 6 || f->prog_if != 1 || (command & 0x402) != 0x402 ||
            (os_pci_read32(f, 0x0c) & 0x007f0000u)) return UINT32_MAX;
        const uint32_t abar = os_pci_read32(f, 0x24);
        if (!abar || (abar & 0x3ff)) return UINT32_MAX;
#else
        return UINT32_MAX;
#endif
    }
    return (uint32_t)f->bus << 8 | (uint32_t)f->device << 3 | f->function;
}

/* Coherent WB RAM only. This is not non-coherent cache maintenance, and
 * these barriers cannot substitute for the transport completion protocol. */
void os_arch_dma_publish_v1(void) { __atomic_thread_fence(__ATOMIC_RELEASE); }
void os_arch_dma_collect_v1(void) { __atomic_thread_fence(__ATOMIC_ACQUIRE); }
