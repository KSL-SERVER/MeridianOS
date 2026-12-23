#ifndef OS_PCI_H
#define OS_PCI_H
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

struct os_pci_function {
    uint8_t bus, device, function, class_code, subclass, prog_if;
    uint16_t vendor_id, device_id;
};
typedef void (*os_pci_visit)(const struct os_pci_function *f, void *context);

/* Segment 0, immutable boot inventory. Initialize on the BSP before starting
 * drivers. If the limit is exceeded, every walk streams all functions from
 * hardware; no partial inventory may be mistaken for the whole machine. */
#define OS_PCI_SNAPSHOT_LIMIT_V1 256u
struct os_pci_inventory_v1 {
    size_t count;
    bool cached;
};
const struct os_pci_inventory_v1 *os_pci_inventory_init_v1(void);

/* Boot topology only: one segment-zero root at bus 0, type-1 bridges
 * with strictly increasing, nested bus numbers. An incomplete snapshot
 * or inconsistent routing yields UNKNOWN, never an inferred parent.
 * This is not authority to access an address behind a bridge. */
enum { OS_PCI_UNKNOWN_V1 = 0, OS_PCI_ROOT_V1 = 1, OS_PCI_BRIDGE_V1 = 2 };
struct os_pci_path_v1 {
    struct os_pci_function parent; // valid only for BRIDGE
    uint8_t kind, depth;
};
struct os_pci_path_v1 os_pci_parent_v1(const struct os_pci_function *f);

/* Read-only enumeration in BDF order. Function pointers passed to visitors
 * are borrowed for the duration of that call only. */
size_t os_pci_walk(os_pci_visit visit, void *context);

enum os_pci_match_fields_v1 {
    OS_PCI_MATCH_BDF      = 1u << 0,
    OS_PCI_MATCH_VENDOR   = 1u << 1,
    OS_PCI_MATCH_DEVICE   = 1u << 2,
    OS_PCI_MATCH_CLASS    = 1u << 3,
    OS_PCI_MATCH_SUBCLASS = 1u << 4,
    OS_PCI_MATCH_PROG_IF  = 1u << 5
};
struct os_pci_match_v1 {
    uint32_t fields;
    struct os_pci_function value;
};

/* Match all selected fields, including zero values. Empty or unknown masks
 * match nothing. Recheck hardware identity before calling a driver; drivers
 * must still validate their BARs, device ownership and I/O preconditions. */
size_t os_pci_probe_v1(const struct os_pci_match_v1 *match, os_pci_visit visit, void *context);

/* Read-only driver discovery, segment 0, header types 0 and 1. The
 * 48 aligned dwords from 0x40 through 0xfc are an absolute bound. */
#define OS_PCI_CAP_LIMIT_V1 48u
struct os_pci_cap_v1 {
    uint8_t id, offset;
};
struct os_pci_caps_v1 {
    uint8_t count, pcie_offset, msi_offset, msix_offset; // Zero offset: absent.
    uint16_t msi_control, msix_control;
    uint16_t msi_messages, msix_vectors; // Advertised maxima, not allocations.
    uint32_t msix_table, msix_pba;       // Raw offset | BIR, NOT addresses.
    struct os_pci_cap_v1 entries[OS_PCI_CAP_LIMIT_V1]; // Linked-list order.
};
enum os_pci_caps_status_v1 {
    OS_PCI_CAPS_OK, OS_PCI_CAPS_INVALID, OS_PCI_CAPS_UNAVAILABLE,
    OS_PCI_CAPS_UNSUPPORTED, OS_PCI_CAPS_MALFORMED
};

/* Serialized BSP service context only, never IRQ. Use distinct kernel
 * objects for input and output. OK with count=0 means
 * no list. Failures clear a valid output; no partial list is published.
 * Rechecks hardware identity, not ownership. Only headers and selected
 * layouts are checked; never program a device, map BARs or enable MSI
 * based solely on this snapshot. */
enum os_pci_caps_status_v1 os_pci_capabilities_v1(const struct os_pci_function *f,
                                                   struct os_pci_caps_v1 *out);

/* Boot only, after paging and the conventional inventory. No fallback
 * from an unsupported extended offset to a truncated legacy register. */
struct os_boot_info;
void os_pci_init_extended_v1(const struct os_boot_info *boot);

#define OS_PCIE_CAP_LIMIT_V1 960u // Aligned dwords 0x100..0xffc.
struct os_pcie_cap_v1 { uint16_t id, offset, version; };
struct os_pcie_caps_v1 {
    uint16_t count;
    struct os_pcie_cap_v1 entries[OS_PCIE_CAP_LIMIT_V1];
};

/* Same calling rules as os_pci_capabilities_v1. Only admitted PCIe
 * functions; UNSUPPORTED is not an empty list. Header discovery does
 * not validate capability-specific payloads. For trusted built-ins only:
 * the driver must check ownership and its register semantics before
 * reading payloads. One aligned extended dword, never a write. */
enum os_pci_caps_status_v1 os_pcie_capabilities_v1(const struct os_pci_function *f,
                                                    struct os_pcie_caps_v1 *out);
enum os_pci_caps_status_v1 os_pcie_read32_v1(const struct os_pci_function *f,
                                               uint32_t offset, uint32_t *value);

/* BSP only. Keep enumeration read-only; only a driver claiming a function
 * should change its command word. */
uint32_t os_pci_read32(const struct os_pci_function *f, uint8_t reg);
void os_pci_set_command(const struct os_pci_function *f, uint16_t command);
#endif
