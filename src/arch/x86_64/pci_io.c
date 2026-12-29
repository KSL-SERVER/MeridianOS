#include <os/arch.h>
#include <os/memory.h>
#include <os/pci_io.h>
#include <os/x86_power.h>
#include "apic.h"
#include "pci_config.h"
#if OS_AHCI
#include "vmware.h"

/* Match the fixed, bridge-less SATA attachment witnessed by EFI. Recheck
 * at claim, binding, mapping and extension. Never grant a second page. */
bool os_x86_vmware_sata_ready_v1(void) {
    static const struct os_pci_function f = {.device = VMWARE_SATA_SLOT};
    if (!os_uefi_vmware_sata_v1() || !vmware_host()) return false;
    const struct os_pci_inventory_v1 *inventory = os_pci_inventory_init_v1();
    if (!inventory->cached || inventory->count != VMWARE_MINIMAL_FUNCTIONS ||
        !os_x86_pci_bar_allowed_v1(VMWARE_SATA_PAGE, VMWARE_SATA_PAGE + OS_PAGE_SIZE))
        return false;
    for (size_t i = 0; i < VMWARE_MINIMAL_FUNCTIONS; ++i) {
        const struct vmware_function *e = &vmware_minimal[i];
        const struct os_pci_function at = {
            .device = e->device, .function = e->function,
            .class_code = e->class_code >> 16, .subclass = e->class_code >> 8,
            .prog_if = e->class_code, .vendor_id = e->id, .device_id = e->id >> 16,
        };
        // Equal counts alone do not bind the live profile to the boot snapshot.
        if (os_pci_parent_v1(&at).kind != OS_PCI_ROOT_V1 ||
            !vmware_identifies(e, os_pci_read32(&at, 0), os_pci_read32(&at, 8),
                               os_pci_read32(&at, 0x0c))) return false;
    }
    return vmware_sata_registers(os_pci_read32(&f, 4), os_pci_read32(&f, 8),
                                  os_pci_read32(&f, 0x0c), os_pci_read32(&f, 0x20),
                                  os_pci_read32(&f, 0x24), os_pci_read32(&f, 0x2c));
}
#endif
#if OS_NVME_PROBE
#include "nvme_probe.h"
#endif
#if OS_RP_MSIX
#include "rp_profile.h"

bool os_x86_rp_profile_v1(const struct os_pci_function *f, uint32_t page) {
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

_Static_assert(sizeof(struct os_pci_function) == 10 &&
               offsetof(struct os_pci_function, vendor_id) == 6 &&
               sizeof(struct os_pci_io_lease_v1) == 16 &&
               sizeof(struct os_pci_window_v1) == 16, "PCI I/O v1 ABI");

#define NONE ((struct os_pci_window_v1){0})

#if OS_AHCI || OS_EDU_MSI || OS_RP_MSIX
/* Validate the complete, page-rounded interval before narrowing it.
 * The mapper independently refuses existing RAM, device and guard pages. */
static struct os_pci_window_v1 mmio(uint32_t bar, uint32_t raw, uint32_t bytes) {
    uint32_t first = raw & ~(OS_PAGE_SIZE - 1u);
    uint64_t limit = ((uint64_t)raw + bytes + OS_PAGE_SIZE - 1) & ~(uint64_t)(OS_PAGE_SIZE - 1);
    if (first < 0x100000 || limit > PC_IOAPIC_BASE ||
        !os_x86_pci_bar_allowed_v1(first, (uint32_t)limit)) return NONE;
    return (struct os_pci_window_v1){first, (uint32_t)limit, OS_PCI_MMIO_V1, bar};
}
#endif

struct os_pci_window_v1 os_arch_pci_window_v1(const struct os_pci_function *f,
                                              uint32_t bar, uint32_t raw, uint32_t extent) {
    if (!f || (uintptr_t)f % _Alignof(struct os_pci_function) ||
        f->device >= 32 || f->function >= 8 || !f->vendor_id || f->vendor_id == UINT16_MAX ||
        f->device_id == UINT16_MAX || (bar != 0 && bar != 5) ||
        os_pci_read32(f, 0) != ((uint32_t)f->device_id << 16 | f->vendor_id)) return NONE;
#if OS_RP_MSIX
    // The sole type-1 window: QEMU's one-page, dedicated MSI-X BAR.
    if (!bar && !extent && os_x86_rp_profile_v1(f, raw)) return mmio(0, raw, OS_PAGE_SIZE);
#endif
    if ((os_pci_read32(f, 0x0c) & 0x007f0000u) ||
        os_pci_read32(f, 0x10 + 4 * bar) != raw) return NONE;
    const uint32_t cls = os_pci_read32(f, 8);
    if (cls >> 8 != ((uint32_t)f->class_code << 16 | (uint32_t)f->subclass << 8 | f->prog_if))
        return NONE;

#if OS_NVME_PROBE
    if (!bar && !extent && cls >> 8 == 0x010802u)
        return os_x86_nvme_window_v1(f, raw);
#endif

    if (f->vendor_id == 0x1af4) {
        /* Legacy virtio-blk: registers through CAPACITY+7. Reserve only
         * the low 32 ports, not a guessed size of the entire BAR. */
        if (f->device_id != 0x1001 || cls != 0x01000000 || bar || extent ||
            os_pci_read32(f, 0x2c) >> 16 != 2 ||
            (raw & 31) != 1 || raw < 0x1000 || raw > 0xffe1) return NONE;
        const uint32_t first = raw & ~31u;
#if OS_SHELL_TOOLS
        if (os_x86_power_io_conflict_v1(first, first + 32)) return NONE;
#endif
        return (struct os_pci_window_v1){first, first + 32, OS_PCI_PIO_V1, 0};
    }
#if OS_AHCI
    /* Type 0, non-prefetchable 32-bit ABAR; only the host header and
     * up to 32 direct port register blocks. No speculative second page. */
    if (bar == 5 && cls >> 8 == 0x010601 && !(raw & 0x3ff)) {
        /* Reject a possible high half of a 64-bit BAR4. */
        if ((os_pci_read32(f, 0x20) & 7) == 4) return NONE;
        if (extent && (extent < 0x180 || extent > 0x1100 || extent % 0x80)) return NONE;
        if (raw == VMWARE_SATA_PAGE) {
            if (f->bus || f->device != VMWARE_SATA_SLOT || f->function ||
                extent > OS_PAGE_SIZE || !os_x86_vmware_sata_ready_v1()) return NONE;
            return (struct os_pci_window_v1){raw, raw + OS_PAGE_SIZE, OS_PCI_MMIO_V1, bar};
        }
        return mmio(bar, raw, extent ? extent : 0x100);
    }
#endif
#if OS_EDU_MSI
    /* Only the first register page of the opt-in Q35 test device. */
    if (!bar && !extent && !f->bus && f->device == 5 && !f->function &&
        f->vendor_id == 0x1234 && f->device_id == 0x11e8 && cls == 0x00ff0010 &&
        os_pci_read32(f, 0x2c) == 0x11001af4 && raw >= 0x80000000 &&
        raw <= PC_IOAPIC_BASE - (1u << 20) && !(raw & 0xfffff) &&
        os_x86_q35_msi_allowed_v1(raw, 1u << 20)) return mmio(bar, raw, OS_PAGE_SIZE);
#endif
    return NONE;
}

bool os_arch_pci_map_v1(uint32_t first, uint32_t limit) {
    if (first >= limit || limit - first != OS_PAGE_SIZE) return false;
#if OS_AHCI
    if (first == VMWARE_SATA_PAGE) return os_x86_map_vmware_sata_v1();
#endif
    return os_x86_map_mmio_page_v1(first);
}
