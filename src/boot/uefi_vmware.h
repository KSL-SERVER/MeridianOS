#ifndef OS_UEFI_VMWARE_H
#define OS_UEFI_VMWARE_H
#include "uefi.h"
#include "../arch/x86_64/vmware.h"

/* UEFI 2.11 §14.4. Use only GetLocation and caller-sized PCI config
 * reads. No unbounded resource lists, BAR sizing or device MMIO here. */
struct efi_pci_io {
    void *poll[2], *mem[2], *io[2];
    efi_status (*read)(struct efi_pci_io *, unsigned, uint32_t, size_t, void *);
    void *write, *copy, *map, *unmap, *allocate, *free, *flush;
    efi_status (*location)(struct efi_pci_io *, size_t *, size_t *, size_t *, size_t *);
};
_Static_assert(offsetof(struct efi_pci_io, read) == 48 &&
               offsetof(struct efi_pci_io, location) == 112, "PCI I/O protocol");

static bool vmware_sata_config(struct efi_boot_services *bs) {
    static const struct efi_guid id = {
        0x4cf5b200, 0x68b8, 0x4ca5, {0x9e,0xec,0xb2,0x3e,0x3f,0x50,0x02,0x9a}
    };
    void *handles[VMWARE_MINIMAL_FUNCTIONS] = {0};
    size_t bytes = sizeof handles;
    if (!bs->locate_handle || !bs->handle_protocol ||
        bs->locate_handle(2, &id, NULL, &bytes, handles) || bytes != sizeof handles)
        return false;
    _Static_assert(VMWARE_MINIMAL_FUNCTIONS <= 8, "PCI profile bitset");
    unsigned seen = 0;
    for (size_t i = 0; i < VMWARE_MINIMAL_FUNCTIONS; ++i) {
        void *protocol = NULL;
        if (!handles[i] || bs->handle_protocol(handles[i], &id, &protocol) || !protocol ||
            (uintptr_t)protocol % _Alignof(struct efi_pci_io)) return false;
        struct efi_pci_io *pci = protocol;
        size_t segment = SIZE_MAX, bus = SIZE_MAX, dev = SIZE_MAX, fn = SIZE_MAX;
        if (!pci->location || pci->location(pci, &segment, &bus, &dev, &fn) ||
            segment || bus || dev >= 32 || fn >= 8 || !pci->read) return false;
        size_t j = 0;
        while (j < VMWARE_MINIMAL_FUNCTIONS &&
               (vmware_minimal[j].device != dev || vmware_minimal[j].function != fn)) ++j;
        if (j == VMWARE_MINIMAL_FUNCTIONS || (seen & (1u << j))) return false;
        seen |= 1u << j;
        uint32_t cfg[16] = {0};
        if (pci->read(pci, 2, 0, 16, cfg) ||
            !vmware_identifies(&vmware_minimal[j], cfg[0], cfg[2], cfg[3])) return false;
        if (dev == VMWARE_SATA_SLOT &&
            !vmware_sata_registers(cfg[1], cfg[2], cfg[3], cfg[8], cfg[9], cfg[11]))
            return false;
    }
    return seen == (1u << VMWARE_MINIMAL_FUNCTIONS) - 1;
}
#endif
