#include <os/pci.h>

/* Conventional capability list in the first 256 configuration bytes.
 * Never infer a capability's length by subtracting adjacent pointers:
 * devices can link these structures in descending or mixed order. */
enum {
    CAP_LIST = 1u << 20, // PCI Status bit 4 in the Command/Status dword
    MSI = 0x05, VENDOR = 0x09, PCIE = 0x10, MSIX = 0x11,
};

static bool same_function(const struct os_pci_function *f) {
    const uint32_t id = (uint32_t)f->device_id << 16 | f->vendor_id;
    const uint32_t cls = (uint32_t)f->class_code << 16 |
                         (uint32_t)f->subclass << 8 | f->prog_if;
    return os_pci_read32(f, 0) == id && os_pci_read32(f, 8) >> 8 == cls;
}

static bool msix_locations(const struct os_pci_function *f, unsigned bars,
                           struct os_pci_caps_v1 *caps) {
    // The caller has already admitted all three dwords in configuration space.
    const uint32_t table = os_pci_read32(f, caps->msix_offset + 4);
    const uint32_t pba = os_pci_read32(f, caps->msix_offset + 8);
    if ((table & 7) >= bars || (pba & 7) >= bars) return false;
    if ((table & 7) == (pba & 7)) {
        const uint64_t t = table & ~7u, p = pba & ~7u;
        const unsigned vectors = caps->msix_vectors;
        if (t < p + 8 * ((vectors + 63) / 64) && p < t + 16 * vectors)
            return false;
    }
    caps->msix_table = table;
    caps->msix_pba = pba;
    return true;
}

static enum os_pci_caps_status_v1 read_list(const struct os_pci_function *f,
                                             struct os_pci_caps_v1 *caps) {
    const uint32_t status = os_pci_read32(f, 4);
    if (status == UINT32_MAX) return OS_PCI_CAPS_UNAVAILABLE;
    if (!(status & CAP_LIST)) return OS_PCI_CAPS_OK;
    const unsigned type = (os_pci_read32(f, 0x0c) >> 16) & 0x7f;
    if (type > 1) return OS_PCI_CAPS_UNSUPPORTED; // CardBus uses another layout.
    uint8_t pos = (uint8_t)os_pci_read32(f, 0x34);
    if (!pos) return OS_PCI_CAPS_MALFORMED;

    uint64_t occupied = 0;
    do {
        if (pos < 0x40 || pos % 4 || caps->count == OS_PCI_CAP_LIMIT_V1)
            return OS_PCI_CAPS_MALFORMED;
        const uint64_t first = UINT64_C(1) << (pos / 4);
        if (occupied & first) return OS_PCI_CAPS_MALFORMED;
        const uint32_t h = os_pci_read32(f, pos);
        if (h == UINT32_MAX) return OS_PCI_CAPS_UNAVAILABLE;
        const uint8_t id = (uint8_t)h;
        const uint16_t control = h >> 16;
        unsigned bytes = 4; // Unrecognized or Null: validate just the header.
        switch (id) {
        case MSI: {
            const unsigned mmc = (control >> 1) & 7, mme = (control >> 4) & 7;
            if (caps->msi_offset || mmc > 5 || mme > mmc)
                return OS_PCI_CAPS_MALFORMED;
            bytes = (control & 0x80 ? 16 : 12) + (control & 0x100 ? 8 : 0);
            caps->msi_offset = pos;
            caps->msi_control = control;
            caps->msi_messages = 1u << mmc;
            break;
        }
        case MSIX:
            if (caps->msix_offset) return OS_PCI_CAPS_MALFORMED;
            bytes = 12;
            caps->msix_offset = pos;
            caps->msix_control = control;
            caps->msix_vectors = (control & 0x7ff) + 1;
            break;
        case PCIE:
            if (caps->pcie_offset || !(control & 15)) return OS_PCI_CAPS_MALFORMED;
            bytes = 12; // Through Device Control/Status, independent of port type.
            caps->pcie_offset = pos;
            break;
        case VENDOR:
            bytes = control & 0xff;
            if (bytes < 3) return OS_PCI_CAPS_MALFORMED;
            break;
        }
        if (bytes > 256u - pos) return OS_PCI_CAPS_MALFORMED;
        const uint64_t mask = ((UINT64_C(1) << ((bytes + 3) / 4)) - 1) * first;
        if (occupied & mask) return OS_PCI_CAPS_MALFORMED;
        occupied |= mask;
        caps->entries[caps->count++] = (struct os_pci_cap_v1){id, pos};
        pos = (uint8_t)(h >> 8);
    } while (pos);

    if ((caps->msi_control & 1) && (caps->msix_control & 0x8000))
        return OS_PCI_CAPS_MALFORMED; // Mutually exclusive enable bits.
    if (caps->msix_offset && !msix_locations(f, type ? 2 : 6, caps))
        return OS_PCI_CAPS_MALFORMED;
    return OS_PCI_CAPS_OK;
}

enum os_pci_caps_status_v1 os_pci_capabilities_v1(const struct os_pci_function *f,
                                                   struct os_pci_caps_v1 *out) {
    if (!out || (uintptr_t)out % _Alignof(struct os_pci_caps_v1)) return OS_PCI_CAPS_INVALID;
    *out = (struct os_pci_caps_v1){0};
    if (!f || (uintptr_t)f % _Alignof(struct os_pci_function) ||
        f->device >= 32 || f->function >= 8 || f->vendor_id == UINT16_MAX)
        return OS_PCI_CAPS_INVALID;
    if (!same_function(f)) return OS_PCI_CAPS_UNAVAILABLE;
    struct os_pci_caps_v1 caps = {0};
    enum os_pci_caps_status_v1 status = read_list(f, &caps);
    if (!same_function(f)) return OS_PCI_CAPS_UNAVAILABLE;
    if (status == OS_PCI_CAPS_OK) *out = caps;
    return status;
}
