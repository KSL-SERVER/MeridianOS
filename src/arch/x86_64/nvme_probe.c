#include <os/memory.h>
#include <os/mmio.h>
#include <os/nvme_probe.h>
#include <os/scheduler.h>
#include "apic.h"
#include "nvme_probe.h"
#include "pci_config.h"

/* Trusted static QEMU Q35 NVMe profile, not a generic BAR decoder.
 * NVMe PCIe 1.1 §3.8.1.10/11 requires bits 13:04 of MLBAR fixed at 0:
 * 16 KiB is the standardized minimum decoding interval, not a measured
 * full BAR size. Firmware already assigned it; the mapper verifies the
 * first 4 KiB is not RAM, a guard, or another mapping. Only three
 * mandatory properties in that page are read (NVMe Base 1.4c §3.1).
 */
enum { NVME_CLASS = 0x010802, QEMU_NVME = 0x00101b36, Q35 = 0x29c08086,
       BAR_MIN = 16384, MEMORY_ENABLE = 2, CAP_LOW = 0, CAP_HIGH = 4, VS = 8, CSTS = 0x1c };
static const struct os_pci_function host = {.vendor_id=0x8086, .device_id=0x29c0};
static struct {
    struct os_pci_io_lease_v1 claim;
    uint32_t page;
    bool admitting, retained;
} lease;
_Static_assert(OS_PAGE_SIZE == 4096 && sizeof(struct os_nvme_probe_result_v1) == 56, "NVMe probe ABI");

static bool candidate(const struct os_pci_function *f) {
    return f->class_code == 1 && f->subclass == 8 && f->prog_if == 2;
}

struct os_pci_window_v1 os_x86_nvme_window_v1(const struct os_pci_function *f, uint32_t raw) {
    const uint32_t page = raw & ~15u;
    if (!candidate(f) || f->bus != 0 || f->device == 0 || f->device >= 32 || f->function != 0 ||
        f->vendor_id != 0x1b36 || f->device_id != 0x0010 ||
        os_pci_read32(&host, 0) != Q35 || os_pci_read32(&host, 8) >> 8 != 0x060000u ||
        os_pci_read32(f, 0) != QEMU_NVME || os_pci_read32(f, 8) >> 8 != NVME_CLASS ||
        (os_pci_read32(f, 0x0c) & 0x007f0000u) || os_pci_read32(f, 0x10) != raw ||
        (raw & (BAR_MIN - 1)) != 4 || os_pci_read32(f, 0x14) != 0 ||
        !(os_pci_read32(f, 4) & MEMORY_ENABLE) ||
        page < 0x80000000u || page > PC_IOAPIC_BASE - BAR_MIN ||
        !os_x86_pci_bar_allowed_v1(page, page + BAR_MIN))
        return (struct os_pci_window_v1){0};
    return (struct os_pci_window_v1){page, page + OS_PAGE_SIZE, OS_PCI_MMIO_RO_V1, 0};
}

bool os_x86_nvme_mmio_admit_v1(const void *owner, uint64_t physical) {
    return lease.admitting && owner == &lease && physical == lease.page &&
           os_pci_io_pending_ro_v1(lease.claim, lease.page, lease.page + OS_PAGE_SIZE);
}

static uint32_t reg32(uintptr_t page, unsigned offset) {
    return *(const volatile uint32_t *)(page + offset);
}

static uint64_t capability(uintptr_t page) {
    const uint32_t low = reg32(page, CAP_LOW);
    return (uint64_t)reg32(page, CAP_HIGH) << 32 | low;
}

static bool sample(uintptr_t page, size_t bytes, void *opaque) {
    if (!page || bytes != OS_PAGE_SIZE) return false;
    const uint64_t cap = capability(page);
    const uint32_t vs = reg32(page, VS), csts = reg32(page, CSTS);
    const uint32_t lo = (cap >> 48) & 15u, hi = (cap >> 52) & 15u;
    if (vs >> 16 != 1 || csts == UINT32_MAX || lo > hi || !(cap & 0xffffu) ||
        capability(page) != cap || reg32(page, VS) != vs || reg32(page, CSTS) != csts)
        return false;
    struct os_nvme_probe_result_v1 *out = opaque;
    out->cap = cap;
    out->version = vs;
    out->csts = csts;
    out->max_io_queue_entries = (cap & 0xffffu) + 1u;
    out->doorbell_stride_bytes = 4u << ((cap >> 32) & 15u);
    out->min_host_page_bytes = 4096u << lo;
    out->max_host_page_bytes = 4096u << hi;
    return true;
}

static enum os_nvme_probe_status_v1 observe(const struct os_pci_function *f,
                                             struct os_nvme_probe_result_v1 *out) {
    if (lease.retained) return OS_NVME_PROBE_RETAINED;
    const struct os_pci_match_v1 match = {
        OS_PCI_MATCH_BDF | OS_PCI_MATCH_VENDOR | OS_PCI_MATCH_DEVICE | OS_PCI_MATCH_CLASS |
        OS_PCI_MATCH_SUBCLASS | OS_PCI_MATCH_PROG_IF, *f
    };
    if (!os_pci_inventory_init_v1()->cached ||
        os_pci_probe_v1(&match, 0, 0) != 1) return OS_NVME_PROBE_NOT_FOUND;
    if (os_pci_parent_v1(f).kind != OS_PCI_ROOT_V1) return OS_NVME_PROBE_UNSUPPORTED;
    const uint32_t raw = os_pci_read32(f, 0x10);
    const uint16_t command = os_pci_read32(f, 4);
    const struct os_pci_window_v1 w = os_x86_nvme_window_v1(f, raw);
    if (w.space != OS_PCI_MMIO_RO_V1) return OS_NVME_PROBE_UNSUPPORTED;
    lease.claim = os_pci_io_reserve_v1(f, &lease, 0, raw);
    if (!lease.claim.token) return OS_NVME_PROBE_CONFLICT;
    lease.page = w.first;
    lease.admitting = true;
    const struct os_mmio_lease_v1 map = os_mmio_map_ro_v1(&lease, w.first, OS_PAGE_SIZE);
    lease.admitting = false;
    enum os_nvme_probe_status_v1 status = OS_NVME_PROBE_UNAVAILABLE;
    struct os_nvme_probe_result_v1 seen = {0};
    if (map.token) {
        const struct os_mmio_info_v1 p = os_mmio_query_v1(map);
        const uint32_t flags = OS_MMIO_RO_V1 | OS_MMIO_UC_V1 | OS_MMIO_NX_V1;
        if (p.flags == flags && p.physical == w.first && p.bytes == OS_PAGE_SIZE) {
            status = OS_NVME_PROBE_BAD_SAMPLE;
            if (os_mmio_observe_v1(map, sample, &seen) &&
                os_pci_io_pending_ro_v1(lease.claim, w.first, w.limit) &&
                (uint16_t)os_pci_read32(f, 4) == command)
                status = OS_NVME_PROBE_OK;
        }
        if (!os_mmio_unmap_v1(map)) {
            lease.retained = true; // still owns the address, never reuse an uncertain view
            return OS_NVME_PROBE_RETAINED;
        }
    }
    if (!os_pci_io_release_v1(lease.claim)) {
        lease.retained = true;
        return OS_NVME_PROBE_RETAINED;
    }
    lease.claim = (struct os_pci_io_lease_v1){0};
    lease.page = 0;
    if (status == OS_NVME_PROBE_OK) {
        seen.bar0_physical = w.first;
        seen.mapped_bytes = OS_PAGE_SIZE;
        seen.bar_min_bytes = BAR_MIN;
        seen.pci_command = command;
        *out = seen;
    }
    return status;
}

enum os_nvme_probe_status_v1 os_nvme_observe_v1(const struct os_pci_function *f,
                                                struct os_nvme_probe_result_v1 *out) {
    if (!out || (uintptr_t)out % _Alignof(struct os_nvme_probe_result_v1)) return OS_NVME_PROBE_INVALID;
    *out = (struct os_nvme_probe_result_v1){0};
    if (!f || (uintptr_t)f % _Alignof(struct os_pci_function) ||
        f->device >= 32 || f->function >= 8 || !candidate(f)) return OS_NVME_PROBE_INVALID;
    if (!os_scheduler_service_context_v1() || !os_preempt_disable_v1()) return OS_NVME_PROBE_UNAVAILABLE;
    const enum os_nvme_probe_status_v1 rc = observe(f, out);
    (void)os_preempt_enable_v1();
    return rc;
}
