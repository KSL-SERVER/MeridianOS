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

/* BSP only. Keep enumeration read-only; only a driver claiming a function
 * should change its command word. */
uint32_t os_pci_read32(const struct os_pci_function *f, uint8_t reg);
void os_pci_set_command(const struct os_pci_function *f, uint16_t command);
#endif
