#include <os/memory.h>
#include <os/pci.h>
#include <os/scheduler.h>
#include "vtd_plan.h"
#include "vtd_draft.h"

/* Offline only. The single Q35 DRHD also covers the boot controller.
 * Observing its master bit cannot prove quiescence. There is deliberately
 * no register write, device claim, root pointer export or DMA admission. */
enum {
    VIRTIO = 2 << 3, EDU = 5 << 3, ICH9 = 31 << 3, DID = 1,
    READ_IOVA = 0x0fe01000, WRITE_IOVA = 0x0fe03000,
    FIRST = 1 << 20, LIMIT = 128 << 20,
    WORDS = OS_PAGE_SIZE / sizeof(uint64_t)
};
_Static_assert(OS_PAGE_SIZE == 4096 && READ_IOVA >= LIMIT &&
               (READ_IOVA & 0x1fffff) == OS_PAGE_SIZE &&
               WRITE_IOVA == READ_IOVA + 2 * OS_PAGE_SIZE &&
               WRITE_IOVA + OS_PAGE_SIZE <= (1 << 28) &&
               (READ_IOVA >> 21) == (WRITE_IOVA >> 21), "distinct EDU pages and shared path");

/* One flat root, one standard VGA device, ICH9 and optionally the
 * transitional block fixture. No bridges, hotplug, aliases or other
 * functions sharing EDU's slot. All except EDU have no context. */
static const struct {
    uint8_t rid;
    uint32_t id, class;
} peers[] = {
    {0,      0x29c08086, 0x060000},
    {8,      0x11111234, 0x030000},
    {VIRTIO, 0x10011af4, 0x010000},
    {EDU,    0x11e81234, 0x00ff00},
    {ICH9,   0x29188086, 0x060100},
    {0xfa,   0x29228086, 0x010601},
    {0xfb,   0x29308086, 0x0c0500}
};
#define PEERS (sizeof peers / sizeof peers[0])
_Static_assert(PEERS == sizeof(((struct os_iommu_plan_v1 *)0)->requester) /
                       sizeof(((struct os_iommu_plan_v1 *)0)->requester[0]), "route capacity");

struct routes {
    struct os_iommu_plan_v1 *plan;
    uint32_t ids[PEERS], commands[PEERS];
    uint8_t next;
    bool bad;
};

static void check_peer(const struct os_pci_function *f, void *ctx) {
    struct routes *r = ctx;
    struct os_iommu_plan_v1 *p = r->plan;
    if (r->bad) return;
    r->bad = true;
    if (f->bus || f->device >= 32 || f->function >= 8 ||
        os_pci_parent_v1(f).kind != OS_PCI_ROOT_V1) return;
    const unsigned rid = f->device * 8 + f->function;
    if (r->next < PEERS && peers[r->next].rid == VIRTIO && rid == EDU) ++r->next;
    const unsigned i = r->next;
    if (i >= PEERS || peers[i].rid != rid || os_pci_read32(f, 0) != peers[i].id ||
        peers[i].id != ((uint32_t)f->device_id << 16 | f->vendor_id) ||
        peers[i].class != ((uint32_t)f->class_code << 16 |
                           (uint32_t)f->subclass << 8 | f->prog_if)) return;
    const uint32_t command = os_pci_read32(f, 4);
    const uint32_t rev = os_pci_read32(f, 8);
    const uint8_t header = os_pci_read32(f, 12) >> 16;
    if ((uint16_t)command == UINT16_MAX || rev >> 8 != peers[i].class ||
        header != (rid >= ICH9 ? 0x80 : 0)) return;
    if (rid == EDU && (rev != 0x00ff0010 ||
        (command != 0x00100103 && command != 0x00100007) ||
        os_pci_read32(f, 0x2c) != 0x11001af4 || os_pci_read32(f, 0x34) != 0x40 ||
        os_pci_read32(f, 0x40) != 0x00800005)) return;
    r->ids[p->count] = peers[i].id;
    r->commands[p->count] = command;
    p->requester[p->count].rid = rid;
    p->requester[p->count].master = (command & 4) != 0;
    ++p->count;
    ++r->next;
    r->bad = false;
}

static bool root_routes(struct os_iommu_plan_v1 *p) {
    const struct os_pci_inventory_v1 *inventory = os_pci_inventory_init_v1();
    if (!inventory->cached || inventory->count < PEERS - 1 || inventory->count > PEERS)
        return false;
    struct routes r = {.plan = p};
    if (os_pci_walk(check_peer, &r) != inventory->count || r.bad ||
        p->count != inventory->count || r.next != PEERS) return false;
    // Recheck even the holes skipped by a conventional function-zero scan.
    unsigned next = 0;
    for (unsigned rid = 0; rid < 256; ++rid) {
        const struct os_pci_function f = {.device = rid / 8, .function = rid % 8};
        const uint32_t id = os_pci_read32(&f, 0);
        if (next >= p->count || p->requester[next].rid != rid) {
            if (id != UINT32_MAX) return false;
            continue;
        }
        if (id != r.ids[next] || os_pci_read32(&f, 4) != r.commands[next]) return false;
        ++next;
    }
    return next == p->count;
}

/* Intel VT-d legacy root/context entries and second-stage 4 KiB
 * translation. An unpublished draft occupies a single exact kernel run:
 * root, context, 3 or 4 levels, two private blank data pages. A device
 * would have read OR write permission on separate leaves, never on a
 * table, on both directions of the same page, or on the gap between. */
static bool layout(volatile uint64_t *span, uint64_t base, unsigned levels) {
    const unsigned leaf = 1 + levels;
    const unsigned pages = levels + 4;
    const unsigned words = pages * WORDS;
    const uint64_t context = (base + OS_PAGE_SIZE) | 1;
    const uint64_t root = (base + 2 * OS_PAGE_SIZE) | 1;
    const uint64_t attributes = (DID << 8) | (levels - 2);
    const uint64_t read = (base + (leaf + 1) * OS_PAGE_SIZE) | 1;
    const uint64_t write = (base + (leaf + 2) * OS_PAGE_SIZE) | 2;
    for (unsigned i = 0; i < words; ++i) span[i] = 0;
    span[leaf * WORDS + (READ_IOVA / OS_PAGE_SIZE) % WORDS] = read;
    span[leaf * WORDS + (WRITE_IOVA / OS_PAGE_SIZE) % WORDS] = write;
    for (unsigned page = 2; page < leaf; ++page) {
        const unsigned shift = 12 + 9 * (leaf - page);
        const unsigned index = ((uint64_t)READ_IOVA >> shift) & 511;
        span[page * WORDS + index] = (base + (page + 1) * OS_PAGE_SIZE) | 3;
    }
    span[WORDS + EDU * 2 + 1] = attributes;
    span[WORDS + EDU * 2] = root;
    span[0] = context;

    // Check every non-zero word against the fixed profile without ever
    // following addresses read from RAM. This also checks the two blank pages.
    unsigned used = 0;
    for (unsigned i = 0; i < words; ++i) used += span[i] != 0;
    if (used != levels + 4 || span[0] != context ||
        span[WORDS + EDU * 2] != root || span[WORDS + EDU * 2 + 1] != attributes ||
        span[leaf * WORDS + 1] != read || span[leaf * WORDS + 3] != write) return false;
    for (unsigned page = 2; page < leaf; ++page) {
        const unsigned index = page + 1 == leaf ? READ_IOVA >> 21 : 0;
        if (span[page * WORDS + index] != ((base + (page + 1) * OS_PAGE_SIZE) | 3))
            return false;
    }
    return true;
}

struct draft_run {
    uint64_t base;
    unsigned pages;
};

static bool run_address_valid(const struct draft_run *r) {
    return r->base >= FIRST && r->base <= LIMIT - r->pages * OS_PAGE_SIZE &&
           !(r->base % OS_PAGE_SIZE);
}

static bool scrub_run(void *ctx) {
    const struct draft_run *r = ctx;
    if (!run_address_valid(r)) return false;
    volatile uint64_t *span = (volatile uint64_t *)(uintptr_t)r->base;
    const unsigned words = r->pages * WORDS;
    for (unsigned i = 0; i < words; ++i) span[i] = 0;
    for (unsigned i = 0; i < words; ++i)
        if (span[i]) return false;
    return true;
}

static bool return_run(void *ctx) {
    const struct draft_run *r = ctx;
    return os_page_run_free_v1(r->base, r->pages);
}

static struct os_iommu_plan_v1 draft(unsigned levels) {
    struct os_iommu_plan_v1 p = {.status = "offline", .target = EDU, .domain = DID,
        .read_iova = READ_IOVA, .write_iova = WRITE_IOVA, .levels = levels};
    if (!root_routes(&p)) return (struct os_iommu_plan_v1){.status = "unsupported-route"};
    struct draft_run r = {.pages = levels + 4};
    r.base = os_page_run_alloc_v1(r.pages, 1, FIRST, LIMIT);
    if (!r.base) return (struct os_iommu_plan_v1){.status = "no-memory"};
    struct vtd_draft owner = {.state = VTD_DRAFT_PRIVATE};
    const bool ok = run_address_valid(&r) &&
        layout((volatile uint64_t *)(uintptr_t)r.base, r.base, levels);
    const enum vtd_rollback_result result =
        vtd_draft_rollback(&owner, scrub_run, return_run, &r);
    if (result == VTD_ROLLBACK_UNRELEASED)
        return (struct os_iommu_plan_v1){.status = "release-failed"};
    if (result != VTD_ROLLBACK_RETURNED)
        return (struct os_iommu_plan_v1){.status = "rollback-retained"};
    return ok ? p : (struct os_iommu_plan_v1){.status = "invalid-layout"};
}

struct os_iommu_plan_v1 os_x86_vtd_plan_v1(enum vtd_profile profile, uint8_t bits) {
    if (profile == VTD_DIRTY) return (struct os_iommu_plan_v1){.status = "nonreset"};
    if (profile != VTD_Q35 || (bits != 39 && bits != 48))
        return (struct os_iommu_plan_v1){.status = "unsupported-profile"};
    if (!os_preempt_disable_v1()) return (struct os_iommu_plan_v1){.status = "unavailable"};
    struct os_iommu_plan_v1 result = draft(bits == 39 ? 3 : 4);
    os_preempt_enable_v1();
    return result;
}
