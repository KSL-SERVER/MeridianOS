#include "pci_config.h"
#include <os/pci.h>

static uint32_t config(uint8_t bus, uint8_t dev, uint8_t fn, uint8_t reg) {
    select_register(bus, dev, fn, reg);
    return os_in32(0xcfc);
}

uint32_t os_pci_read32(const struct os_pci_function *f, uint8_t reg) {
    const uint32_t previous = os_in32(0xcf8);
    const uint32_t value = config(f->bus, f->device, f->function, reg);
    os_out32(0xcf8, previous);
    return value;
}

void os_pci_set_command(const struct os_pci_function *f, uint16_t command) {
    const uint32_t previous = os_in32(0xcf8);
    select_register(f->bus, f->device, f->function, 4);
    os_out16(0xcfc, command); // Do not write back adjacent write-one-to-clear status.
    os_out32(0xcf8, previous);
}

static size_t scan(os_pci_visit visit, void *context) {
    size_t count = 0;
    const uint32_t previous = os_in32(0xcf8);
    for (unsigned bus = 0; bus < 256; ++bus) {
        for (unsigned dev = 0; dev < 32; ++dev) {
            const uint32_t zero = config(bus, dev, 0, 0);
            if ((uint16_t)zero == UINT16_MAX) continue;
            const unsigned limit = config(bus, dev, 0, 0x0c) & 0x00800000u ? 8 : 1;
            for (unsigned fn = 0; fn < limit; ++fn) {
                const uint32_t ids = fn ? config(bus, dev, fn, 0) : zero;
                if ((uint16_t)ids == UINT16_MAX) continue;
                const uint32_t cls = config(bus, dev, fn, 8);
                const struct os_pci_function f = {
                    .bus = bus, .device = dev, .function = fn,
                    .class_code = cls >> 24, .subclass = cls >> 16, .prog_if = cls >> 8,
                    .vendor_id = ids, .device_id = ids >> 16,
                };
                ++count;
                if (visit) visit(&f, context);
            }
        }
    }
    os_out32(0xcf8, previous);
    return count;
}

static struct os_pci_function functions[OS_PCI_SNAPSHOT_LIMIT_V1];
static struct os_pci_inventory_v1 inventory;
static bool initialized;

struct upstream {
    uint16_t parent; // cached function index + 1
    uint8_t last, depth;
};
static struct upstream buses[256];
static bool topology;

/* In BDF order each parent must precede its descendants. Disjoint sibling
 * windows plus containment in the parent's interval exclude crossing and
 * ambiguous routes. Do not write bridge registers or follow pointers. */
static bool capture_topology(void) {
    for (size_t i = 0; i < inventory.count; ++i) {
        const struct os_pci_function *f = &functions[i];
        const struct upstream *up = &buses[f->bus];
        if (f->bus && !up->parent) return false;
        const uint32_t header = os_pci_read32(f, 0x0c) >> 16 & 0x7f;
        const bool bridge = f->class_code == 6 && f->subclass == 4;
        if (!header && !bridge) continue;
        if (!bridge || header != 1 ||
            os_pci_read32(f, 0) != ((uint32_t)f->device_id << 16 | f->vendor_id) ||
            os_pci_read32(f, 8) >> 8 != (0x060400u | f->prog_if)) return false;
        const uint32_t route = os_pci_read32(f, 0x18);
        const uint8_t first = route >> 8, last = route >> 16;
        if (!first && !last) continue; // unconfigured
        if ((uint8_t)route != f->bus || first <= f->bus || last < first ||
            (f->bus && last > up->last) || buses[first].parent) return false;
        for (unsigned b = 1; b <= last; ++b) {
            const struct upstream *peer = &buses[b];
            if (peer->parent && first <= peer->last &&
                functions[peer->parent - 1].bus == f->bus) return false;
        }
        buses[first] = (struct upstream){(uint16_t)(i + 1), last, (uint8_t)(up->depth + 1)};
    }
    return true;
}

struct os_pci_path_v1 os_pci_parent_v1(const struct os_pci_function *f) {
    if (!topology || !f || (uintptr_t)f % _Alignof(struct os_pci_function))
        return (struct os_pci_path_v1){0};
    for (size_t i = 0; i < inventory.count; ++i) {
        const struct os_pci_function *p = &functions[i];
        if (f->bus != p->bus || f->device != p->device || f->function != p->function ||
            f->vendor_id != p->vendor_id || f->device_id != p->device_id ||
            f->class_code != p->class_code || f->subclass != p->subclass || f->prog_if != p->prog_if)
            continue;
        if (!p->bus) return (struct os_pci_path_v1){.kind = OS_PCI_ROOT_V1};
        const struct upstream *up = &buses[p->bus];
        return (struct os_pci_path_v1){functions[up->parent - 1], OS_PCI_BRIDGE_V1, up->depth};
    }
    return (struct os_pci_path_v1){0};
}

static void remember(const struct os_pci_function *f, void *context) {
    size_t *next = context;
    if (*next < OS_PCI_SNAPSHOT_LIMIT_V1)
        functions[(*next)++] = *f;
}

const struct os_pci_inventory_v1 *os_pci_inventory_init_v1(void) {
    if (!initialized) {
        size_t saved = 0;
        inventory.count = scan(remember, &saved);
        inventory.cached = saved == inventory.count;
        topology = inventory.cached && capture_topology();
        initialized = true; // A complete, empty inventory is valid too.
    }
    return &inventory;
}

size_t os_pci_walk(os_pci_visit visit, void *context) {
    if (!inventory.cached)
        return scan(visit, context);
    if (visit) {
        for (size_t i = 0; i < inventory.count; ++i)
            visit(&functions[i], context);
    }
    return inventory.count;
}

struct probe {
    const struct os_pci_match_v1 *match;
    os_pci_visit visit;
    void *context;
    size_t found;
};

static void candidate(const struct os_pci_function *f, void *context) {
    struct probe *probe = context;
    const struct os_pci_function *v = &probe->match->value;
    const uint32_t fields = probe->match->fields;
    if (((fields & OS_PCI_MATCH_BDF) &&
         (f->bus != v->bus || f->device != v->device || f->function != v->function)) ||
        ((fields & OS_PCI_MATCH_VENDOR) && f->vendor_id != v->vendor_id) ||
        ((fields & OS_PCI_MATCH_DEVICE) && f->device_id != v->device_id) ||
        ((fields & OS_PCI_MATCH_CLASS) && f->class_code != v->class_code) ||
        ((fields & OS_PCI_MATCH_SUBCLASS) && f->subclass != v->subclass) ||
        ((fields & OS_PCI_MATCH_PROG_IF) && f->prog_if != v->prog_if))
        return;

    // A BDF from the boot inventory is not authority to program a device.
    // Streaming scans have just read these registers directly.
    if (inventory.cached) {
        const uint32_t id = (uint32_t)f->device_id << 16 | f->vendor_id;
        const uint32_t cls = (uint32_t)f->class_code << 16 |
                             (uint32_t)f->subclass << 8 | f->prog_if;
        if (os_pci_read32(f, 0) != id || os_pci_read32(f, 8) >> 8 != cls)
            return;
    }
    ++probe->found;
    if (probe->visit)
        probe->visit(f, probe->context);
}

size_t os_pci_probe_v1(const struct os_pci_match_v1 *match, os_pci_visit visit, void *context) {
    const uint32_t known = OS_PCI_MATCH_BDF | OS_PCI_MATCH_VENDOR | OS_PCI_MATCH_DEVICE |
                           OS_PCI_MATCH_CLASS | OS_PCI_MATCH_SUBCLASS | OS_PCI_MATCH_PROG_IF;
    if (!match || !match->fields || (match->fields & ~known))
        return 0;
    struct probe probe = {match, visit, context, 0};
    os_pci_walk(candidate, &probe);
    return probe.found;
}
