#include "acpi_tables.h"
#include "apic.h"
#include "vmware.h"

/* ACPI 6.5 §5.2.12. This is an admission check for a small PC profile,
 * not an inventory of other interrupt models. Reject unrepresentable or
 * ambiguous routing rather than guessing a destination for an IRQ. */
static struct os_pc_madt_v1 boot_madt;
static bool have_madt, no_pic;

static bool flags_ok(unsigned f) {
    return f < 16 && (f & 3) != 2 && (f >> 2) != 2;
}

static bool decode_madt(const uint8_t *p, size_t size, bool vmware, struct os_pc_madt_v1 *out) {
    if (size < 44 || le(p + 40, 4) != 1) return false;
    uint64_t local = le(p + 36, 4);
    struct os_pc_madt_v1 topo = {0};
    topo.vmware_efi = vmware && signature(p + 10, "VMWAREEFIAPIC ");
    const bool guest = topo.vmware_efi || (vmware && signature(p + 10, "PTLTD \t APIC  "));
    // Workstation describes one LINT1 per enabled UID, interleaved on EFI.
    // Only admit its contiguous xAPIC IDs and leave all APs parked. The
    // BSP bit, CPUID and local ID must independently confirm CPU zero.
    unsigned cpus = 0, nmis = 0;
    for (unsigned i = 0; i < ISA_LINES; ++i) topo.pin[i] = (uint8_t)i;
    bool cpu = false, io = false, address_override = false, nmi = false;
    unsigned overrides = 0;
    for (size_t pos = 44; pos < size;) {
        const uint8_t *r = p + pos;
        if (size - pos < 2 || r[1] < 2 || r[1] > size - pos) return false;
        switch (r[0]) {
        case 0: { // Processor local APIC
            if (r[1] != 8) return false;
            uint32_t flags = (uint32_t)le(r + 4, 4);
            if (flags > 2) return false;
            if (guest) {
                if (flags != 1 || r[2] != r[3] || r[3] >= 15 || (cpus & (1u << r[3])))
                    return false;
                cpus |= 1u << r[3];
                cpu = true;
            } else if (flags & 1) {
                if (cpu || r[3] == 255) return false;
                topo.cpu = r[3];
                cpu = true;
            }
            break;
        }
        case 1: // I/O APIC at the conventional PC address; GSI base 0.
            if (r[1] != 12 || io || r[2] > 15 || r[3] || le(r + 4, 4) != PC_IOAPIC_BASE ||
                le(r + 8, 4)) return false;
            topo.io_id = r[2];
            io = true;
            break;
        case 2: { // ISA source override. Do not conflate IRQ numbers with GSIs.
            if (r[1] != 10 || r[2] || r[3] >= ISA_LINES || r[3] == ISA_CASCADE)
                return false;
            unsigned source = r[3], bit = 1u << source;
            uint32_t gsi = (uint32_t)le(r + 4, 4);
            unsigned flags = (unsigned)le(r + 8, 2);
            if (guest && (source || gsi != 2 || flags != 5)) return false;
            if (overrides & bit || !flags_ok(flags) ||
                (gsi != source && !(source == 0 && gsi == 2))) return false;
            overrides |= bit;
            topo.pin[source] = (uint8_t)gsi;
            if ((flags & 3) == 3) topo.active_low |= bit;
            if ((flags >> 2) == 3) topo.level |= bit;
            break;
        }
        case 4: // Leave firmware's LINT1 NMI alone; never repurpose it.
            if (r[1] != 6 || nmi || !flags_ok((unsigned)le(r + 3, 2)) || r[5] != 1)
                return false;
            if (guest) {
                if (r[2] >= 15 || le(r + 3, 2) != 5 || (nmis & (1u << r[2]))) return false;
                nmis |= 1u << r[2];
            } else nmi = true;
            break;
        case 5: // 64-bit APIC address overrides the header.
            if (guest || r[1] != 12 || address_override || r[2] || r[3]) return false;
            local = le(r + 4, 8);
            address_override = true;
            break;
        default:
            // No external NMI source, SAPIC, x2APIC or alternate controller.
            // Skip reserved/OEM records only after checking their length.
            if (guest || r[0] < 0x18) return false;
        }
        pos += r[1];
    }
    // Our PIT and keyboard top halves expect active-high edge-triggered ISA.
    if (!cpu || !io || local != PC_LAPIC_BASE || ((topo.active_low | topo.level) & 3))
        return false;
    // The I/O APIC follows the processor IDs in this firmware profile.
    if (guest && (cpus != (1u << topo.io_id) - 1 || nmis != cpus || overrides != 1))
        return false;
    *out = topo;
    return true;
}

bool os_x86_capture_madt_v1(os_acpi_view_v1 view, const void *map, uint64_t rsdp) {
    struct acpi_root root;
    have_madt = no_pic = false;
    if (!acpi_root_read(&root, view, map, rsdp)) return false;
    uint64_t address = 0;
    for (size_t i = HEADER; i < root.length; i += root.stride) {
        uint64_t entry = le(root.entries + i, root.stride);
        if (!entry || entry > UINT64_MAX - HEADER) return true;
        const uint8_t *head = view(map, entry, HEADER);
        if (!head) return true;
        if (!signature(head, "APIC")) continue;
        if (address) return true; // more than one MADT
        address = entry;
    }
    size_t length;
    const uint8_t *p = table(view, map, address, "APIC", 65536, &length);
    if (p && length >= 44) {
        no_pic = le(p + 40, 4) == 0;
        have_madt = decode_madt(p, length, vmware_guest(), &boot_madt);
    }
    return true;
}

const struct os_pc_madt_v1 *os_x86_pc_madt_v1(void) {
    return have_madt ? &boot_madt : NULL;
}

bool os_x86_legacy_pic_v1(void) { return !no_pic; }
