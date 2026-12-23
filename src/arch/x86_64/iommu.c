#include <os/boot.h>
#include <os/iommu.h>
#include <os/log.h>
#include <os/memory.h>
#include <os/pci.h>
#include "acpi_tables.h"
#include "apic.h"
#include "iommu_registers.h"
#include "mmio.h"
#include "pci_config.h"
#include "tcg.h"
#if OS_EDU_VTD_PLAN
#include "vtd_plan.h"
static enum vtd_profile profile;
static struct os_iommu_plan_v1 plan = {.status = "unavailable"};
const struct os_iommu_plan_v1 *os_iommu_plan_query_v1(void) { return &plan; }
#endif

/* Read-only snapshot. Never accept a firmware-supplied MMIO address,
 * infer isolation from a table, or inherit an active remapping domain. */
enum declaration { UNKNOWN, ABSENT, CONFLICT, IVRS, VIOT, DMAR };
struct dmar {
    uint8_t endpoint[32], bridge[32]; // one bit per bus-zero function
    uint16_t scopes;
    uint8_t host_bits;
    bool all;
};
_Static_assert(OS_PAGE_SIZE == 4096 && Q35_VTD_PAGE >= PC_IOAPIC_BASE + OS_PAGE_SIZE &&
               Q35_VTD_PAGE + OS_PAGE_SIZE <= PC_LAPIC_BASE, "fixed Q35 controller aperture");
static struct dmar unit;
static enum declaration firmware;
static bool captured, range_ok, initialized;
static struct os_iommu_info_v1 info = {.status = "ACPI=unverified translation=unverified"};

/* Intel VT-d rev. 4.0 §§8.1-8.3.1. Narrow Q35 profile: exactly one
 * segment-zero DRHD. Reject additional structures, malformed lengths,
 * multi-hop paths and non-root ports rather than guessing coverage. */
static bool decode_dmar(const uint8_t *p, size_t n, struct dmar *out) {
    if (n < 72 || n > 64 + 8 * 257 || p[8] != 1 ||
        (p[36] != 38 && p[36] != 47) || p[37] > 1 || le(p + 38, 8) || le(p + 46, 2) ||
        le(p + 48, 2) || le(p + 50, 2) != n - 48 || p[52] > 1 ||
        le(p + 53, 3) || le(p + 56, 8) != Q35_VTD_PAGE) return false;
    struct dmar d = {.host_bits = p[36] + 1, .all = p[52] != 0};
    bool ioapic = false;
    for (size_t pos = 64; pos < n; pos += 8) {
        const uint8_t *s = p + pos;
        if (n - pos < 8 || s[1] != 8 || le(s + 2, 3) || s[6] >= 32 || s[7] >= 8)
            return false;
        if (s[0] == 3) { // Q35's pseudo-BDF for I/O APIC 0
            if (ioapic || s[5] != 255 || s[6] || s[7]) return false;
            ioapic = true;
        } else {
            if (d.all || (s[0] != 1 && s[0] != 2) || s[5]) return false;
            unsigned dev = s[6], bit = 1u << s[7];
            if ((d.endpoint[dev] | d.bridge[dev]) & bit) return false;
            (s[0] == 1 ? d.endpoint : d.bridge)[dev] |= bit;
        }
        ++d.scopes;
    }
    if (!ioapic || (!d.all && d.scopes == 1)) return false;
    *out = d;
    return true;
}

/* Use the same selected root as MADT/MCFG. Recheck every referenced SDT
 * before treating missing signatures as negative evidence. Even unrelated
 * tables share a 2 MiB budget. No firmware view survives this call. */
void os_x86_capture_iommu_v1(os_acpi_view_v1 view, const void *map, uint64_t rsdp,
                             os_x86_mmio_range_v1 allowed) {
    if (captured || initialized) return;
    captured = true;
    struct acpi_root root;
    if (!acpi_root_read(&root, view, map, rsdp) || root.entries[8] != 1) return;
    struct dmar candidate = {0};
    enum declaration found = ABSENT;
    size_t budget = 2 * TABLE_LIMIT;
    bool fadt = false;
    for (size_t pos = HEADER; pos < root.length; pos += root.stride) {
        size_t n;
        const uint8_t *p = table(view, map, le(root.entries + pos, root.stride), NULL,
                                 budget < TABLE_LIMIT ? budget : TABLE_LIMIT, &n);
        if (!p) return;
        budget -= n;
        if (signature(p, "FACP")) {
            if (fadt || n < 116) return;
            fadt = true;
        }
        enum declaration kind = signature(p, "DMAR") ? DMAR : signature(p, "IVRS") ? IVRS :
                                signature(p, "VIOT") ? VIOT : ABSENT;
        if (kind == ABSENT) continue;
        if (found != ABSENT) { firmware = CONFLICT; return; }
        found = kind;
        if (kind == DMAR) (void)decode_dmar(p, n, &candidate);
    }
    if (!fadt) return;
    firmware = found;
    if (found == DMAR && candidate.host_bits) {
        unit = candidate;
        range_ok = allowed && allowed(map, Q35_VTD_PAGE, Q35_VTD_PAGE + OS_PAGE_SIZE);
    }
}

struct match { unsigned count; bool mismatch; };
static void check_scope(const struct os_pci_function *f, void *ctx) {
    if (f->bus) return;
    struct match *m = ctx;
    const bool bridge = f->class_code == 6 && f->subclass == 4;
    if (f->device >= 32 || f->function >= 8 ||
        !((bridge ? unit.bridge : unit.endpoint)[f->device] & (1u << f->function)))
        m->mismatch = true;
    ++m->count;
}

static bool overlaps(uint64_t start, uint64_t bytes) {
    return start < Q35_VTD_PAGE + OS_PAGE_SIZE && start + bytes > Q35_VTD_PAGE;
}

static bool probe_allowed(const struct os_boot_info *boot) {
    const struct os_pc_madt_v1 *madt = os_x86_pc_madt_v1();
    if (!range_ok || !tcg_guest() || !os_apic_active_v1() || !madt || madt->io_id ||
        !os_x86_q35_window_v1(Q35_VTD_PAGE, OS_PAGE_SIZE) ||
        !os_pci_inventory_init_v1()->cached ||
        overlaps(boot->image_base, boot->image_size) ||
        overlaps(boot->framebuffer.base, boot->framebuffer.size)) return false;
    for (size_t i = 0; i < boot->descriptor_count; ++i) {
        const struct os_memory_descriptor *d = &boot->memory_map[i];
        if (overlaps(d->physical_start, d->pages * OS_PAGE_SIZE)) return false;
    }
    if (!unit.all) {
        struct match m = {0};
        os_pci_walk(check_scope, &m);
        if (m.mismatch || m.count + 1 != unit.scopes) return false;
    }
    return true;
}

// The VT-d observation profile. Open admission only around the checked map request,
// not during register reads, after failure, or for later DMA clients.
static bool admitting;

bool os_x86_iommu_mmio_admit_v1(const void *owner, uint64_t physical) {
    return admitting && owner == &unit && physical == Q35_VTD_PAGE;
}

static bool read_status(uintptr_t base, size_t bytes, void *context) {
    if (bytes != OS_PAGE_SIZE || vtd_version(base) != 0x10) return false;
    const uint32_t status = vtd_global_status(base);
#if OS_EDU_VTD_PLAN
    // Same RO lease. Ignore the sample if the outer check or unmap fails.
    if (!status) profile = vtd_profile_read(base, unit.host_bits);
#endif
    if (vtd_global_status(base) != status || vtd_version(base) != 0x10) return false;
    *(uint32_t *)context = status;
    return true;
}

static bool probe_status(const struct os_boot_info *boot, uint32_t *status) {
    if (!probe_allowed(boot)) return false;
    admitting = true;
    struct os_mmio_lease_v1 lease = os_mmio_map_ro_v1(&unit, Q35_VTD_PAGE, OS_PAGE_SIZE);
    admitting = false;
    if (!lease.token) return false;
    const struct os_mmio_info_v1 page = os_mmio_query_v1(lease);
    const bool ok = page.physical == Q35_VTD_PAGE && page.bytes == OS_PAGE_SIZE &&
                    (page.flags & ~OS_MMIO_NX_V1) == (OS_MMIO_RO_V1 | OS_MMIO_UC_V1) &&
                    os_mmio_observe_v1(lease, read_status, status);
    // Always retire the temporary view, including an invalid register sample.
    // A failed removal retains the lease and cannot authorize direct DMA.
    if (!os_mmio_unmap_v1(lease)) {
        os_log("MM: VT-d observation retained; mapping mismatch\n");
        return false;
    }
    os_log("MM: VT-d observation released\n");
    return ok;
}

void os_iommu_init_v1(const struct os_boot_info *boot) {
    if (initialized) return;
    initialized = true;
    switch (os_boot_validate_v1(boot) ? UNKNOWN : firmware) {
    case ABSENT:
        info.status = "ACPI=none-reported translation=unverified";
        info.direct = true;
        break;
    case DMAR:
        info.status = "ACPI=DMAR translation=unverified";
        info.host_bits = unit.host_bits;
        info.scopes = unit.scopes;
        uint32_t status;
        if (!probe_status(boot, &status)) break;
        // Only QEMU's stable reset state authorizes direct addressing.
        // TES=1 says nothing about the owner or coverage of any domain.
        if (!status) {
            info.status = "ACPI=DMAR translation=disabled";
#if OS_EDU_VTD_PLAN
            plan = os_x86_vtd_plan_v1(profile, unit.host_bits);
#endif
            info.direct = true;
        } else if (!(status & 0x007fffffu) && (status & (1u << 31))) {
            info.status = "ACPI=DMAR translation=enabled";
        }
        break;
    case IVRS: info.status = "ACPI=IVRS translation=unverified"; break;
    case VIOT: info.status = "ACPI=VIOT translation=unverified"; break;
    case CONFLICT: info.status = "ACPI=conflict translation=unverified"; break;
    case UNKNOWN: break;
    }
    os_log("IOMMU: "); os_log(info.status);
    os_log(info.direct ? " direct=allowed" : " direct=blocked");
    os_log(" isolation=none\n");
#if OS_EDU_VTD_PLAN
    os_log("VT-d: EDU plan="); os_log(plan.status); os_log(" applied=no\n");
#endif
}

const struct os_iommu_info_v1 *os_iommu_query_v1(void) { return &info; }
