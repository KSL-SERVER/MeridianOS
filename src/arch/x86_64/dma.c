#include <os/dma.h>
#include <os/pci.h>

/* Segment zero, coherent x86 PC, no enabled remapping backend. Only the
 * legacy Virtio block transport has been admitted by this HAL so far.
 * Re-read hardware identity rather than trusting a cached PCI snapshot. */
uint32_t os_arch_dma_requester_v1(const struct os_pci_function *f) {
    if (!f || (uintptr_t)f % _Alignof(struct os_pci_function) ||
        f->device >= 32 || f->function >= 8 ||
        f->vendor_id != 0x1af4 || f->device_id != 0x1001 || f->class_code != 1 ||
        os_pci_read32(f, 0) != ((uint32_t)f->device_id << 16 | f->vendor_id) ||
        os_pci_read32(f, 8) >> 8 != ((uint32_t)f->class_code << 16 |
                                      (uint32_t)f->subclass << 8 | f->prog_if) ||
        (os_pci_read32(f, 4) & 4u))
        return UINT32_MAX;
    return (uint32_t)f->bus << 8 | (uint32_t)f->device << 3 | f->function;
}

/* Coherent WB RAM only. This is not non-coherent cache maintenance, and
 * these barriers cannot substitute for the transport completion protocol. */
void os_arch_dma_publish_v1(void) { __atomic_thread_fence(__ATOMIC_RELEASE); }
void os_arch_dma_collect_v1(void) { __atomic_thread_fence(__ATOMIC_ACQUIRE); }
