#ifndef OS_DMA_H
#define OS_DMA_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

struct os_pci_function;

/* Internal single-BSP ABI. Trusted built-in drivers only, in interruptible
 * thread context. DIRECT is an explicit opt-in to coherent, non-isolated DMA.
 * DIRECT still requires boot admission by the platform IOMMU inventory.
 * ISOLATED currently fails closed: an ACPI table alone does not make a domain.
 * Open after reset or verified quiescence, with bus mastering off. Bindings are
 * exclusive per PCI function and must outlive all their buffers. Keep owner
 * storage valid until close; these handles are not user-mode capabilities. */
enum { OS_DMA_DIRECT_V1 = 1, OS_DMA_ISOLATED_V1 = 2 };
enum { OS_DMA_TO_DEVICE_V1 = 1, OS_DMA_FROM_DEVICE_V1 = 2,
       OS_DMA_BIDIRECTIONAL_V1 = 3 };

struct os_dma_device_v1 { const void *owner; uint64_t token; };
struct os_dma_buffer_v1 { void *cpu; size_t bytes; uint64_t token; };
struct os_dma_mapping_v1 {
    uint64_t bus, token;
    size_t bytes;
    uint32_t direction, reserved;
};
/* Zero token means failure. Address width is in bits (1..64). */
struct os_dma_device_v1 os_dma_open_v1(const struct os_pci_function *pci,
                                       const void *owner, uint32_t bits, uint32_t mode);
bool os_dma_close_v1(struct os_dma_device_v1 dev);

/* Never maps arbitrary caller memory. Allocate a private, zeroed, physically
 * contiguous, pinned bounce buffer. Alignment in bytes, power of two. The
 * entire allocation must be addressable by this device; no truncation.
 * Free matches the whole handle and requires no outstanding map. */
struct os_dma_buffer_v1 os_dma_alloc_v1(struct os_dma_device_v1 dev, size_t bytes,
                                       size_t alignment, uint32_t directions);
bool os_dma_free_v1(struct os_dma_device_v1 dev, struct os_dma_buffer_v1 buffer);

/* One active transfer per buffer. The requested subrange must be aligned
 * and its direction allowed. Map before publishing bus to the device;
 * unmap only after observing completion or positively stopping DMA. The
 * mapping token is unique per transfer even when bus addresses repeat.
 * For bidirectional coherent queues, synchronize individual entries and
 * doorbells in the driver as well. If stop/completion is uncertain, retain
 * the mapping and quarantine the buffer, never return it to the allocator. */
struct os_dma_mapping_v1 os_dma_map_v1(struct os_dma_device_v1 dev,
                                      struct os_dma_buffer_v1 buffer,
                                      size_t offset, size_t bytes, uint32_t direction);
bool os_dma_unmap_v1(struct os_dma_device_v1 dev, struct os_dma_buffer_v1 buffer,
                     struct os_dma_mapping_v1 mapping);

/* Architecture hooks. Unsupported requesters return UINT32_MAX. */
uint32_t os_arch_dma_requester_v1(const struct os_pci_function *pci);
void os_arch_dma_publish_v1(void);
void os_arch_dma_collect_v1(void);

#endif
