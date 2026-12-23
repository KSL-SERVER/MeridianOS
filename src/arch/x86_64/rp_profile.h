#ifndef OS_X86_RP_PROFILE_H
#define OS_X86_RP_PROFILE_H
#include <os/memory.h>
#include <os/pci.h>
#include "apic.h"
#include "pci_config.h"
#include "tcg.h"

/* QEMU 10 pcie-root-port, port 86, slot 93, power controller absent.
 * Dedicated 4 KiB BAR0: table [0,16), pending bits [0x800,0x808).
 * The type-1 header routes only bus 1. SSVID, MSI-X, PCIe v2 and
 * Link/Slot capabilities below are a fixed signature, not templates.
 * Only MSI-X enable/function mask and the CC/HPIE bits can vary during
 * a request; Presence Detect and Data Link Layer Active must stay clear.
 * Neither offset nor table size is supplied by an unverified function. */
enum { RP_SLOT = 0x6c, RP_IDLE = 0x03c0, RP_CC = 1u << 4,
       RP_NOTIFY = RP_CC | (1u << 5), RP_PBA = 0x800 };
_Static_assert(16 <= RP_PBA && RP_PBA + 8 <= OS_PAGE_SIZE && OS_PAGE_SIZE == 4096,
               "MSI-X entry and PBA must fit the exclusive page");

static inline bool rp_profile(const struct os_pci_function *f, uint32_t page) {
    return !f->bus && f->device == 6 && !f->function && f->vendor_id == 0x1b36 &&
           f->device_id == 0x000c && f->class_code == 6 && f->subclass == 4 && !f->prog_if &&
           page >= 0x80000000 && page <= PC_IOAPIC_BASE - OS_PAGE_SIZE &&
           !(page & (OS_PAGE_SIZE - 1)) && tcg_guest() && os_apic_active_v1() &&
           os_x86_q35_msi_allowed_v1(page, OS_PAGE_SIZE) &&
           os_pci_read32(f, 0) == 0x000c1b36 && os_pci_read32(f, 8) == 0x06040000 &&
           os_pci_read32(f, 0x0c) == 0x00010000 && os_pci_read32(f, 0x10) == page &&
           !os_pci_read32(f, 0x14) && os_pci_read32(f, 0x18) == 0x00010100 &&
           os_pci_read32(f, 0x34) == 0x54 && os_pci_read32(f, 0x40) == 0x0d &&
           os_pci_read32(f, 0x44) == 0x1b36 && (os_pci_read32(f, 0x48) & 0x3fffffff) == 0x4011 &&
           !os_pci_read32(f, 0x4c) && os_pci_read32(f, 0x50) == RP_PBA &&
           os_pci_read32(f, 0x54) == 0x01424810 && os_pci_read32(f, 0x60) == 0x56300604 &&
           os_pci_read32(f, 0x64) == 0x02040000 && os_pci_read32(f, 0x68) == 0x02ea0079 &&
           (os_pci_read32(f, RP_SLOT) & ~(RP_NOTIFY | (RP_CC << 16))) == RP_IDLE &&
           !os_pci_read32(f, 0x70);
}
#endif
