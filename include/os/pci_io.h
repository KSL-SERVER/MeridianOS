#ifndef OS_PCI_IO_H
#define OS_PCI_IO_H

#include <os/pci.h>

/* Internal single-BSP ABI for trusted built-ins in interruptible thread
 * context. One exclusive window per PCI function. The owner object must
 * remain valid for the whole lease. Never infer BAR size by writing it. */
enum { OS_PCI_PIO_V1 = 1, OS_PCI_MMIO_V1 = 2, OS_PCI_MMIO_RO_V1 = 3 };
struct os_pci_io_lease_v1 { const void *owner; uint64_t token; };
struct os_pci_window_v1 {
    uint32_t first, limit; // half-open ports or page-rounded physical bytes
    uint32_t space, bar;
};

/* Configuration-only, pure 64-bit memory BAR normalization. The driver
 * supplies a documented power-of-two minimum aperture (not a measured
 * BAR size) and the CPU physical width (32..52). Return a half-open
 * minimum interval or all zeros for invalid input. No PCI I/O, resource
 * proof, lease, permission, power-state change or mapping is implied. */
enum { OS_PCI_MEM64_PREFETCH_V1 = 1 };
struct os_pci_mem64_extent_v1 {
    uint64_t first, limit;
    uint32_t flags, reserved;
};
struct os_pci_mem64_extent_v1 os_pci_mem64_normalize_v1(
    uint32_t mlbar, uint32_t mubar, uint64_t minimum_bytes, uint32_t physical_bits);

/* Pass the BAR index and its original unmodified register value. Reserve
 * checks identity, shape and software ownership but authorizes NO I/O.
 * Bind rechecks the device and maps one MMIO page if necessary; a RO
 * reservation cannot be bound through that writable path. Release
 * only a pending reservation (including failed bind); bound resources stay
 * exclusive until reboot, even if a subsequent reset or DMA setup fails. */
struct os_pci_io_lease_v1 os_pci_io_reserve_v1(const struct os_pci_function *pci,
                                               const void *owner, uint32_t bar, uint32_t raw);
bool os_pci_io_bind_v1(struct os_pci_io_lease_v1 lease);
bool os_pci_io_release_v1(struct os_pci_io_lease_v1 lease);
/* Recheck a pending observation reservation's identity and exact window.
 * Not a mapping or lease transfer; only a HAL observer may use the result. */
bool os_pci_io_pending_ro_v1(struct os_pci_io_lease_v1 lease, uint32_t first, uint32_t limit);
/* AHCI only: once PI is validated, cover the actual register extent from
 * BAR5, before touching any port. Failure preserves the original page. */
bool os_pci_io_extend_v1(struct os_pci_io_lease_v1 lease, uint32_t extent);
/* Snapshot of a bound window; zero space means none. Not access authority. */
struct os_pci_window_v1 os_pci_io_query_v1(const struct os_pci_function *pci);

/* Roll back a rejected mapping before returning to the probe. */
static inline struct os_pci_io_lease_v1 os_pci_io_acquire_v1(
        const struct os_pci_function *pci, const void *owner, uint32_t bar, uint32_t raw) {
    struct os_pci_io_lease_v1 lease = os_pci_io_reserve_v1(pci, owner, bar, raw);
    if (lease.token && !os_pci_io_bind_v1(lease)) {
        (void)os_pci_io_release_v1(lease);
        return (struct os_pci_io_lease_v1){0};
    }
    return lease;
}

/* HAL hooks. extent=0 selects the driver's initial window. A nonzero
 * extent must fit that same profile. Mapping is one fresh page or none. */
struct os_pci_window_v1 os_arch_pci_window_v1(const struct os_pci_function *pci,
                                              uint32_t bar, uint32_t raw, uint32_t extent);
bool os_arch_pci_map_v1(uint32_t first, uint32_t limit);

#endif
