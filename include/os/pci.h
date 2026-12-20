#ifndef OS_PCI_H
#define OS_PCI_H
#include <stddef.h>
#include <stdint.h>

struct os_pci_function {
    uint8_t bus, device, function, class_code, subclass, prog_if;
    uint16_t vendor_id, device_id;
};
typedef void (*os_pci_visit)(const struct os_pci_function *f, void *context);
size_t os_pci_walk(os_pci_visit visit, void *context);
#endif
