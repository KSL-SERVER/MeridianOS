#include <os/arch.h>
#include <os/boot.h>
#include <os/log.h>
#include <os/iommu.h>
#include <os/memory.h>
#include <os/pci.h>
#include "acpi_tables.h"
#include "pcie_registers.h"
#include "pci_config.h"
#include "vmware.h"

/* One segment-zero ECAM window: Q35 (256 MiB) or the fixed VMware
 * profile (128 MiB). Neither a bare address nor a chipset guess suffices. */
enum { WINDOW = 256u << 20, VMWARE_WINDOW = 128u << 20,
       MCFG_LENGTH = HEADER + 8 + 16 };
_Static_assert(OS_PAGE_SIZE == 4096, "one ECAM function per device page");
static uint32_t aperture;
static bool initialized, window_admitted, direct_msi, vmware_profile;
struct endpoint {
    struct os_pci_function function;
    uint8_t pcie;
    uint32_t page;
};
static struct endpoint admitted[OS_PCI_SNAPSHOT_LIMIT_V1];
static size_t count;

#if OS_EDU_MSI || OS_RP_MSIX
/* ACPI 6.5 §5.2.9.3: honor the FADT ban. Do not assume direct MSI in
 * the presence of a remapper. Neither condition disables read-only ECAM. */
static bool allows_direct_msi(const struct acpi_root *root, os_acpi_view_v1 view,
                              const void *map) {
    uint64_t fadt = 0;
    for (size_t i = HEADER; i < root->length; i += root->stride) {
        const uint64_t entry = le(root->entries + i, root->stride);
        if (!entry || entry > UINT64_MAX - HEADER) return false;
        const uint8_t *head = view(map, entry, HEADER);
        if (!head || signature(head, "DMAR") || signature(head, "IVRS") ||
            signature(head, "VIOT")) return false;
        if (!signature(head, "FACP")) continue;
        if (fadt) return false;
        fadt = entry;
    }
    size_t size;
    const uint8_t *p = table(view, map, fadt, "FACP", 4096, &size);
    return p && p[8] >= 3 && size >= 116 && !(le(p + 109, 2) & (1u << 3));
}
#endif

void os_x86_capture_mcfg_v1(os_acpi_view_v1 view, const void *map, uint64_t rsdp,
                            os_x86_mmio_range_v1 allowed) {
    if (initialized) return;
    aperture = 0;
    direct_msi = false;
    vmware_profile = false;
    struct acpi_root root;
    if (!allowed || !acpi_root_read(&root, view, map, rsdp)) return;
    uint64_t address = 0;
    for (size_t i = HEADER; i < root.length; i += root.stride) {
        const uint64_t entry = le(root.entries + i, root.stride);
        if (!entry || entry > UINT64_MAX - HEADER) return;
        const uint8_t *head = view(map, entry, HEADER);
        if (!head) return;
        if (!signature(head, "MCFG")) continue;
        if (address) return; // Duplicate tables: no unambiguous window.
        address = entry;
    }
    size_t length;
    const uint8_t *p = table(view, map, address, "MCFG", MCFG_LENGTH, &length);
    if (!p || length != MCFG_LENGTH || p[8] != 1 || le(p + 36, 8) ||
        le(p + 52, 2) || p[54] || le(p + 56, 4)) return;
    const uint64_t base = le(p + 44, 8);
    const bool vmware = p[55] == 127;
    if (vmware) {
        // Only these two 128 MiB windows; verify the firmware below.
        if (!vmware_guest() || (base != 0xe0000000u && base != 0xf0000000u)) return;
    } else if (p[55] != 255 || base < 0x80000000u ||
               base > 0xe0000000u || base % WINDOW) return;
    // The whole Q35 aperture must end at or below 0xf0000000. Neither
    // profile can overflow or reach the interrupt/firmware area.
    if (!allowed(map, base, base + (vmware ? VMWARE_WINDOW : WINDOW))) return;
    aperture = (uint32_t)base; // No firmware pointers survive the handoff.
    vmware_profile = vmware;
#if OS_EDU_MSI || OS_RP_MSIX
    direct_msi = allows_direct_msi(&root, view, map);
#endif
}

static const struct os_pci_function host = {
    .vendor_id = 0x8086, .device_id = 0x29c0, .class_code = 6
};

static bool identity(const struct os_pci_function *f, uint32_t id, uint32_t cls) {
    return id == ((uint32_t)f->device_id << 16 | f->vendor_id) &&
           cls >> 8 == ((uint32_t)f->class_code << 16 |
                        (uint32_t)f->subclass << 8 | f->prog_if);
}

static bool supported_host(void) {
    return identity(&host, os_pci_read32(&host, 0), os_pci_read32(&host, 8)) &&
           !(os_pci_read32(&host, 0x0c) & 0x7f0000u);
}

static uint32_t aperture_size(void) { return vmware_profile ? VMWARE_WINDOW : WINDOW; }

static bool window_enabled(void) {
    if (vmware_profile)
        return vmware_host() && aperture &&
               (aperture == 0xe0000000u || aperture == 0xf0000000u);
    // PCIEXBAR: 64-bit, length encoding 00 (256 MiB), enabled, no other bits.
    return aperture && supported_host() && !os_pci_read32(&host, 0x64) &&
           os_pci_read32(&host, 0x60) == (aperture | 1u);
}

static bool disjoint(uint64_t start, uint64_t size) {
    return size && size <= UINT64_MAX - start &&
           (start >= (uint64_t)aperture + aperture_size() || start + size <= aperture);
}

static bool safe_window(const struct os_boot_info *boot) {
    // Recheck the whole window against the validated handoff, independently
    // of the loader's raw map filter and the per-page identity-map guard.
    if (os_boot_validate_v1(boot) ||
        !disjoint(boot->image_base, boot->image_size) ||
        !disjoint(boot->framebuffer.base, boot->framebuffer.size)) return false;
    for (uint64_t i = 0; i < boot->descriptor_count; ++i) {
        const struct os_memory_descriptor *d = &boot->memory_map[i];
        if (d->type == OS_MEMORY_AVAILABLE &&
            !disjoint(d->physical_start, d->pages * OS_PAGE_SIZE)) return false;
    }
    return true;
}

/* Exclude both the captured MCFG and any active Q35 aperture, even
 * when ECAM access was disabled by a mismatch or missing firmware data.
 * Unsupported Q35 layouts cannot authorize an MMIO claim. */
bool os_x86_pci_bar_allowed_v1(uint32_t first, uint32_t limit) {
    if (!initialized || first >= limit ||
        (aperture && !disjoint(first, limit - first))) return false;
    if (!supported_host()) return true;
    const uint32_t low = os_pci_read32(&host, 0x60);
    if (!(low & 1)) return true;
    if (os_pci_read32(&host, 0x64) || (low & (WINDOW - 1)) != 1) return false;
    const uint32_t base = low & ~(WINDOW - 1u);
    return limit <= base || first >= (uint64_t)base + WINDOW;
}

/* Optional built-in device admission: exclude the entire chipset window,
 * not only the individual ECAM pages currently mapped. */
bool os_x86_q35_window_v1(uint32_t base, uint32_t size) {
    return window_admitted && !vmware_profile && window_enabled() && disjoint(base, size);
}

bool os_x86_q35_msi_allowed_v1(uint32_t base, uint32_t size) {
    // Direct DMA permission is necessary, not sufficient: even a
    // verified disabled DMAR still vetoes direct MSI at capture time.
    return direct_msi && os_iommu_query_v1()->direct && os_x86_q35_window_v1(base, size);
}

static uint32_t page_of(const struct os_pci_function *f) {
    return aperture + ((uint32_t)f->bus << 20) + ((uint32_t)f->device << 15) +
           ((uint32_t)f->function << 12);
}

static bool vmware_root_port(const struct os_pci_function *f, uint32_t cap) {
    return f->bus == 0 && f->device >= 0x15 && f->device <= 0x18 &&
           f->vendor_id == 0x15ad && f->device_id == 0x07a0 &&
           f->class_code == 6 && f->subclass == 4 && !f->prog_if &&
           ((os_pci_read32(f, 0x0c) >> 16) & 0x7f) == 1 &&
           // PCIe Capability: [19:16] version, [23:20] device/port type.
           (cap & 0xff) == 0x10 && ((cap >> 16) & 15) && ((cap >> 20) & 15) == 4;
}

static bool present(const struct endpoint *ep) {
    const struct os_pci_function *f = &ep->function;
    if (!window_enabled() || !identity(f, os_pci_read32(f, 0), os_pci_read32(f, 8)))
        return false;
    const uint32_t cap = os_pci_read32(f, ep->pcie);
    if (vmware_profile && !vmware_root_port(f, cap)) return false;
    return (cap & 0xff) == 0x10 && ((cap >> 16) & 15) &&
           identity(f, ecam_dword(ep->page, 0), ecam_dword(ep->page, 8)) &&
           ecam_dword(ep->page, ep->pcie) == cap;
}

static void admit(const struct os_pci_function *f, void *unused) {
    (void)unused;
    struct os_pci_caps_v1 caps;
    if (count >= OS_PCI_SNAPSHOT_LIMIT_V1 ||
        os_pci_capabilities_v1(f, &caps) != OS_PCI_CAPS_OK || !caps.pcie_offset) return;
    if (vmware_profile && (count >= 32 || caps.pcie_offset != 0x50 ||
                           !vmware_root_port(f, os_pci_read32(f, caps.pcie_offset)))) return;
    const struct endpoint ep = {*f, caps.pcie_offset, page_of(f)};
    if (!window_enabled() || !os_x86_map_mmio_page_v1(ep.page)) return;
    // A failed cross-check never exposes the mapping. All mappings are
    // boot-lifetime and their number is bounded by the cached inventory.
    if (present(&ep)) admitted[count++] = ep;
}

void os_pci_init_extended_v1(const struct os_boot_info *boot) {
    if (initialized) return;
    initialized = true;
    if (!boot) {
        os_log("PCIe: missing boot information; legacy config only\n");
        return;
    }
    if (vmware_profile && boot->firmware == OS_FIRMWARE_UEFI && aperture != 0xe0000000u)
        os_log("PCIe: VMware firmware window mismatch; legacy config only\n");
    else if (vmware_profile && boot->firmware == OS_FIRMWARE_BIOS && aperture != 0xf0000000u)
        os_log("PCIe: VMware firmware window mismatch; legacy config only\n");
    else if (!supported_host() && !vmware_profile) os_log("PCIe: unsupported host; legacy config only\n");
    else if (!aperture) os_log("PCIe: no admitted MCFG; legacy config only\n");
    else if (!window_enabled()) os_log("PCIe: PCIEXBAR mismatch; legacy config only\n");
    else if (!safe_window(boot)) os_log("PCIe: memory conflict; legacy config only\n");
    else if (!os_pci_inventory_init_v1()->cached)
        os_log("PCIe: inventory too large; legacy config only\n");
    else {
        window_admitted = true;
        os_pci_walk(admit, NULL);
        if (vmware_profile && !count)
            os_log("PCIe: VMware root-port inventory empty; legacy config only\n");
        if (vmware_profile && !count) { window_admitted = false; return; }
        os_log("PCIe: segment=0 ECAM="); os_log_hex(aperture);
        os_log(" admitted="); os_log_uint(count); os_log("\n");
    }
}

static enum os_pci_caps_status_v1 lookup(const struct os_pci_function *f,
                                          const struct endpoint **out) {
    if (!f || (uintptr_t)f % _Alignof(struct os_pci_function) ||
        f->device >= 32 || f->function >= 8 || f->vendor_id == UINT16_MAX)
        return OS_PCI_CAPS_INVALID;
    const uint32_t page = page_of(f);
    for (size_t i = 0; i < count; ++i) {
        const struct endpoint *ep = &admitted[i];
        if (ep->page != page) continue;
        const struct os_pci_function *saved = &ep->function;
        if (f->vendor_id != saved->vendor_id || f->device_id != saved->device_id ||
            f->class_code != saved->class_code || f->subclass != saved->subclass ||
            f->prog_if != saved->prog_if || !present(ep)) return OS_PCI_CAPS_UNAVAILABLE;
        *out = ep;
        return OS_PCI_CAPS_OK;
    }
    return OS_PCI_CAPS_UNSUPPORTED;
}

static bool extended_offset(unsigned offset) {
    return offset >= 0x100 && offset <= 0xffc && offset % 4 == 0;
}

enum os_pci_caps_status_v1 os_pcie_read32_v1(const struct os_pci_function *f,
                                               uint32_t offset, uint32_t *value) {
    if (!value || (uintptr_t)value % _Alignof(uint32_t)) return OS_PCI_CAPS_INVALID;
    *value = 0;
    if (!extended_offset(offset)) return OS_PCI_CAPS_INVALID;
    const struct endpoint *ep;
    enum os_pci_caps_status_v1 status = lookup(f, &ep);
    if (status != OS_PCI_CAPS_OK) return status;
    const uint32_t result = ecam_dword(ep->page, (uint16_t)offset);
    if (!present(ep)) return OS_PCI_CAPS_UNAVAILABLE;
    *value = result;
    return OS_PCI_CAPS_OK;
}

static enum os_pci_caps_status_v1 read_extended(uint32_t page, struct os_pcie_caps_v1 *out) {
    uint64_t seen[16] = {0};
    unsigned pos = 0x100;
    do {
        if (!extended_offset(pos) || out->count >= OS_PCIE_CAP_LIMIT_V1)
            return OS_PCI_CAPS_MALFORMED;
        const unsigned word = pos / 4;
        const uint64_t bit = UINT64_C(1) << (word % 64);
        if (seen[word / 64] & bit) return OS_PCI_CAPS_MALFORMED;
        seen[word / 64] |= bit;
        const uint32_t h = ecam_dword(page, (uint16_t)pos);
        if (h == UINT32_MAX) return OS_PCI_CAPS_UNAVAILABLE;
        if (!h && pos == 0x100) break; // No extended capabilities.
        const uint16_t id = (uint16_t)h, version = (h >> 16) & 15;
        if (id && !version) return OS_PCI_CAPS_MALFORMED;
        out->entries[out->count++] = (struct os_pcie_cap_v1){id, (uint16_t)pos, version};
        pos = h >> 20;
    } while (pos);
    return OS_PCI_CAPS_OK;
}

enum os_pci_caps_status_v1 os_pcie_capabilities_v1(const struct os_pci_function *f,
                                                    struct os_pcie_caps_v1 *out) {
    if (!out || (uintptr_t)out % _Alignof(struct os_pcie_caps_v1)) return OS_PCI_CAPS_INVALID;
    *out = (struct os_pcie_caps_v1){0};
    const struct endpoint *ep;
    enum os_pci_caps_status_v1 status = lookup(f, &ep);
    if (status != OS_PCI_CAPS_OK) return status;
    status = read_extended(ep->page, out);
    if (!present(ep)) status = OS_PCI_CAPS_UNAVAILABLE;
    if (status != OS_PCI_CAPS_OK) *out = (struct os_pcie_caps_v1){0};
    return status;
}
