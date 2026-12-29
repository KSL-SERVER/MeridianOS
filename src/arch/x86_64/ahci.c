#include <os/ahci.h>
#include <os/arch.h>
#include <os/dma.h>
#include <os/iommu.h>
#include <os/install.h>
#include <os/interrupts.h>
#include <os/log.h>
#include <os/memory.h>
#include <os/pci_io.h>

/* AHCI 1.3.1 §§3, 4, 10: direct SATA devices only, polling, non-NCQ
 * slot zero. The BSP owns the port after firmware handoff. No interrupts,
 * hotplug, port multiplier, RAID, ATAPI or host-side filesystem access. */
enum {
    PCI_MEMORY = 2, PCI_MASTER = 4, PCI_INTX_OFF = 1 << 10,
    CAP = 0, GHC = 1, PI = 3, VS = 4, CAP2 = 9, BOHC = 10,
    AE = 1u << 31, HBA_RESET = 1, HBA_INT = 2, DMA64 = 1u << 31,
    BIOS_OWNED = 1, OS_OWNED = 2, BIOS_BUSY = 16,
    CLB = 0, CLBU = 1, FB = 2, FBU = 3, IS = 4, IE = 5, CMD = 6,
    TFD = 8, SIG = 9, SSTS = 10, SCTL = 11, SERR = 12, SACT = 13, CI = 14,
    FBS = 16, FBS_EN = 1, PMA = 1 << 17, CLO = 1 << 3,
    ALPE = 1 << 26, ASP = 1 << 27, ICC = 0xfu << 28, ACTIVE = 1 << 28,
    NO_PARTIAL_SLUMBER = 3 << 8, VMWARE_VENDOR = 0x15ad, VMWARE_AHCI = 0x07e0,
    ST = 1, FRE = 16, FR = 1 << 14, CR = 1 << 15,
    ENGINES = ST | FRE | CR | FR,
    ATA_SIG = 0x101, BUSY = 0x80, DRQ = 8, DEVICE_FAULT = 0x20, ERR = 1,
    /* Task file, host bus, interface, overflow, multiplier, PHY or
     * presence change, unknown FIS. Never clear a link change and retry. */
    PORT_ERRORS = 0x7dc00050,
    IDENTIFY = 0xec, READ_EXT = 0x25, WRITE_EXT = 0x35,
    READ_DMA = 0xc8, WRITE_DMA = 0xca, FLUSH = 0xe7, FLUSH_EXT = 0xea,
    SECTOR = 512, SCAN_BLOCKS = 1024, VMWARE_SCAN_BLOCKS = 128,
};

struct command_header {
    uint32_t flags;
    volatile uint32_t transferred;
    uint64_t table;
    uint32_t reserved[4];
};
struct command_table {
    uint8_t fis[64], atapi[16], reserved[48];
    uint64_t address;
    uint32_t zero, byte_count;
};
_Static_assert(sizeof(struct command_header) == 32, "AHCI slot");
_Static_assert(offsetof(struct command_table, address) == 128 &&
               sizeof(struct command_table) == 144, "AHCI one-entry PRDT");

/* A controller, not a SATA port, is the PCI requester. Only the hardware
 * structures are in the persistent bidirectional control mapping. The
 * caller's data and the driver's software state never appear in a PRDT. */
struct control {
    struct command_header slots[32];
    uint8_t received[256];
    struct command_table table;
};
_Static_assert(offsetof(struct control, received) == 1024 &&
               offsetof(struct control, table) == 1280, "AHCI DMA offsets");

struct hba {
    struct os_pci_io_lease_v1 window;
    struct os_pci_function pci;
    struct os_dma_device_v1 dma;
    volatile uint32_t *regs;
    uint32_t abar, cap, mask, version;
    bool handoff, quarantined, surveyed;
};
struct port {
    struct hba *hba;
    struct os_dma_buffer_v1 control, payload;
    struct os_dma_mapping_v1 shared, transfer;
    volatile uint32_t *regs;
    struct os_ahci_disk_v1 disk;
    uint16_t boot_word106;
    uint8_t serial[20], flush;
    bool online, ext, dma48, single;
};
static struct hba controllers[OS_INSTALL_DISK_LIMIT];
static struct port ports[OS_INSTALL_DISK_LIMIT];
static unsigned found;

static bool wait_clear(volatile uint32_t *reg, uint32_t mask, unsigned ticks) {
    const uint64_t start = os_ticks();
    while (*reg & mask) {
        if (os_ticks() - start >= ticks) return false;
        __asm__ volatile("pause");
    }
    return true;
}

static bool start_engine(volatile uint32_t *p, uint32_t enable, uint32_t active) {
    p[CMD] |= enable;
    const uint64_t start = os_ticks();
    while ((p[CMD] & (enable | active)) != (enable | active)) {
        if (os_ticks() - start >= OS_TICKS_PER_SECOND / 2) return false;
        __asm__ volatile("pause");
    }
    return true;
}

static bool stopped(volatile uint32_t *p) {
    return !p[IE] && !(p[CMD] & (ENGINES | CLO)) && !p[CI] && !p[SACT];
}

static bool stop(volatile uint32_t *p) {
    if (p[CMD] & CLO) return false;
    p[IE] = 0;
    p[CMD] &= ~ST;
    if (!wait_clear(p + CMD, ST | CR, OS_TICKS_PER_SECOND / 2)) return false;
    p[CMD] &= ~FRE;
    return wait_clear(p + CMD, FRE | FR, OS_TICKS_PER_SECOND / 2) && stopped(p);
}

static bool same_pci(const struct hba *c) {
    const struct os_pci_function *f = &c->pci;
    const uint32_t id = f->vendor_id | (uint32_t)f->device_id << 16;
    return c->window.token && c->window.owner == c &&
           os_pci_read32(f, 0) == id && os_pci_read32(f, 8) >> 8 == 0x010601 &&
           !(os_pci_read32(f, 0x0c) & 0x007f0000u) &&
           (os_pci_read32(f, 0x20) & 7) != 4 && os_pci_read32(f, 0x24) == c->abar;
}

static bool same_controller(const struct hba *c, bool master) {
    volatile uint32_t *h = c->regs;
    const unsigned required = PCI_MEMORY | PCI_INTX_OFF | (master ? PCI_MASTER : 0);
    return !c->quarantined && same_pci(c) &&
           (os_pci_read32(&c->pci, 4) & (PCI_MEMORY | PCI_INTX_OFF | PCI_MASTER)) == required &&
           h[VS] == c->version && h[PI] == c->mask && h[CAP] == c->cap &&
           (h[GHC] & (AE | HBA_RESET | HBA_INT)) == (uint32_t)AE &&
           (!c->handoff || (h[BOHC] & (BIOS_OWNED | BIOS_BUSY | OS_OWNED)) == OS_OWNED);
}

static bool all_stopped(const struct hba *c) {
    for (unsigned i = 0; i < 32; ++i)
        if ((c->mask & (1u << i)) && !stopped(c->regs + 64 + i * 32)) return false;
    return true;
}

static bool master(struct hba *c, bool on) {
    if (!same_pci(c)) return false;
    const uint16_t command = os_pci_read32(&c->pci, 4);
    if (!(command & PCI_MEMORY) || (on && (!same_controller(c, false) || !all_stopped(c))))
        return false;
    os_pci_set_command(&c->pci, (command & ~PCI_MASTER) | PCI_INTX_OFF | (on ? PCI_MASTER : 0));
    return same_controller(c, on) && all_stopped(c);
}

/* When ownership or any engine's stop is uncertain, never issue another
 * command on this BDF or unmap/free any published buffer this boot. Only
 * attempt to disable bus mastering if the PCI function still matches. */
static bool quarantine(struct hba *c, const char *reason) {
    if (!c->quarantined) {
        c->quarantined = true;
        for (unsigned i = 0; i < OS_INSTALL_DISK_LIMIT; ++i)
            if (ports[i].hba == c) ports[i].online = false;
        bool off = false;
        if (same_pci(c)) {
            os_pci_set_command(&c->pci, os_pci_read32(&c->pci, 4) & ~PCI_MASTER);
            off = same_pci(c) && !(os_pci_read32(&c->pci, 4) & PCI_MASTER);
        }
        os_log("AHCI: controller quarantined PCI "); os_log_uint(c->pci.bus);
        os_log(":"); os_log_uint(c->pci.device); os_log("."); os_log_uint(c->pci.function);
        os_log(": "); os_log(reason);
        os_log(off ? "; bus master off\n" : "; bus master unconfirmed\n");
    }
    return false;
}

static bool address_matches(const struct hba *c, volatile uint32_t *reg, uint64_t bus) {
    return reg[0] == (uint32_t)bus &&
           ((c->cap & DMA64) ? reg[1] == bus >> 32 : bus <= UINT32_MAX);
}

static void write_address(const struct hba *c, volatile uint32_t *reg, uint64_t bus) {
    reg[0] = (uint32_t)bus;
    if (c->cap & DMA64) reg[1] = bus >> 32;
}

/* AHCI 1.3.1 §9.3.3 requires a 4 KiB receive area for FIS switching,
 * not the direct-attach 256-byte area supported by this transport. */
static bool direct_port(volatile uint32_t *p) {
    return !(p[CMD] & (PMA | CLO)) && !(p[FBS] & FBS_EN);
}

static bool same_buffers(const struct port *d) {
    return direct_port(d->regs) && address_matches(d->hba, d->regs + CLB, d->shared.bus) &&
           address_matches(d->hba, d->regs + FB, d->shared.bus + offsetof(struct control, received));
}

/* The polling transport is serialized: no second port can have an
 * outstanding command. Engines left running must belong to another
 * identified port on this controller, never to firmware or a failed disk. */
static bool siblings_idle(const struct port *d) {
    const struct hba *c = d->hba;
    for (unsigned i = 0; i < 32; ++i) {
        if (i == d->disk.port || !(c->mask & (1u << i))) continue;
        volatile uint32_t *p = c->regs + 64 + i * 32;
        if (p[IE] || p[CI] || p[SACT] || (p[CMD] & CLO)) return false;
        if (!(p[CMD] & ENGINES)) continue;
        if ((p[CMD] & ENGINES) != ENGINES) return false;
        bool owned = false;
        for (unsigned j = 0; j < OS_INSTALL_DISK_LIMIT; ++j)
            if (ports[j].online && ports[j].hba == c && ports[j].regs == p &&
                !ports[j].transfer.token && same_buffers(&ports[j])) owned = true;
        if (!owned) return false;
    }
    return true;
}

static bool fail(struct port *d, const char *reason) {
    if (d->online) {
        d->online = false;
        if (!same_controller(d->hba, true) || !same_buffers(d) || !stop(d->regs) ||
            !same_controller(d->hba, true) || !same_buffers(d) || !siblings_idle(d))
            quarantine(d->hba, "port ownership or stop unconfirmed");
        os_log("AHCI: port "); os_log_uint(d->disk.port); os_log(" offline: ");
        os_log(reason); os_log("\n");
    }
    return false;
}

/* Snapshot before stopping the engine changes its registers. Distinguish
 * command failures from rejected metadata. Never log sector contents. */
static bool command_error(struct port *d, uint8_t op, uint64_t lba, unsigned count,
                          const char *reason) {
    if (!same_controller(d->hba, true)) return quarantine(d->hba, "controller changed");
    volatile uint32_t *p = d->regs;
    const uint32_t ci = p[CI], tfd = p[TFD], is = p[IS], serr = p[SERR],
                   ssts = p[SSTS], cmd = p[CMD], sig = p[SIG],
                   transferred = ((struct control *)d->control.cpu)->slots[0].transferred;
    const struct os_pci_function *f = &d->disk.pci;
    (void)fail(d, reason);
    os_log("AHCI: PCI "); os_log_uint(f->bus); os_log(":"); os_log_uint(f->device);
    os_log("."); os_log_uint(f->function); os_log(" port="); os_log_uint(d->disk.port);
    os_log(" op="); os_log_hex(op); os_log(" lba="); os_log_uint(lba);
    os_log(" count="); os_log_uint(count);
    os_log(" PRDBC="); os_log_uint(transferred); os_log("/"); os_log_uint(count * SECTOR);
    os_log("\nAHCI: CI="); os_log_hex(ci); os_log(" TFD="); os_log_hex(tfd);
    os_log(" IS="); os_log_hex(is); os_log(" SERR="); os_log_hex(serr);
    os_log(" SSTS="); os_log_hex(ssts); os_log(" CMD="); os_log_hex(cmd);
    os_log(" SIG="); os_log_hex(sig); os_log("\n");
    return false;
}

static bool linked(volatile uint32_t *p) {
    return (p[SSTS] & 0xf0f) == 0x103 && p[SIG] == ATA_SIG;
}

/* We poll with no hotplug or power-management worker. Do not inherit
 * firmware-initiated Partial/Slumber on a quiesced ATA port. Never reset
 * a link or clear a PHY change to recover an in-flight command. */
static bool keep_active(volatile uint32_t *p) {
    if ((p[SSTS] & 15) != 3 || p[SIG] != ATA_SIG || (p[SCTL] & 15) ||
        (p[CMD] & (ST | FRE | CR | FR)) || p[CI] || p[SACT] ||
        !wait_clear(p + CMD, ICC, OS_TICKS_PER_SECOND / 2)) return false;
    p[CMD] &= ~(ALPE | ASP);
    p[SCTL] |= NO_PARTIAL_SLUMBER;
    const unsigned state = (p[SSTS] >> 8) & 15;
    if (state == 2 || state == 6) {
        p[CMD] = (p[CMD] & ~ICC) | ACTIVE;
        const uint64_t start = os_ticks();
        while ((p[CMD] & ICC) || !linked(p)) {
            if (os_ticks() - start >= OS_TICKS_PER_SECOND / 2) return false;
            __asm__ volatile("pause");
        }
    }
    return linked(p);
}

/* Firmware may only start the boot port. If PxSIG is unset, receive a
 * first D2H FIS with no command engine running. No unidentified device
 * gets a task file. A temporary page is reusable only after a verified
 * stop, master-off readback and removal of the receive address. */
static bool discover_ata(struct hba *c, volatile uint32_t *p) {
    if (!same_controller(c, false) || !stopped(p)) return quarantine(c, "discovery port active");
    if (!direct_port(p)) return false;
    if (p[SIG] == ATA_SIG) return keep_active(p);
    if ((p[SSTS] & 0xf0f) != 0x103 || (p[SIG] != UINT32_MAX && p[SIG] != 0)) return false;
    struct os_dma_buffer_v1 fis = os_dma_alloc_v1(c->dma, 256, 256, OS_DMA_FROM_DEVICE_V1);
    if (!fis.token) {
        os_log("AHCI: DMA discovery allocation rejected\n");
        return false;
    }
    const struct os_dma_mapping_v1 map =
        os_dma_map_v1(c->dma, fis, 0, fis.bytes, OS_DMA_FROM_DEVICE_V1);
    if (!map.token) {
        if (!os_dma_free_v1(c->dma, fis)) return quarantine(c, "discovery rollback rejected");
        os_log("AHCI: DMA discovery mapping rejected\n");
        return false;
    }
    if (!same_controller(c, false) || !stopped(p) || !direct_port(p))
        return quarantine(c, "discovery port changed");
    write_address(c, p + FB, map.bus);
    if (!address_matches(c, p + FB, map.bus) || !master(c, true) || !direct_port(p))
        return quarantine(c, "discovery activation rejected");
    if (!start_engine(p, FRE, FR)) return quarantine(c, "discovery engine start unconfirmed");
    const uint64_t start = os_ticks();
    while ((p[SIG] == UINT32_MAX || p[SIG] == 0) &&
           os_ticks() - start < OS_TICKS_PER_SECOND / 2)
        __asm__ volatile("pause");
    if (!same_controller(c, true) || !direct_port(p) || (p[CMD] & ENGINES) != (FRE | FR) ||
        !address_matches(c, p + FB, map.bus) || !stop(p) || !master(c, false))
        return quarantine(c, "discovery stop unconfirmed");
    write_address(c, p + FB, 0);
    if (!address_matches(c, p + FB, 0) || !same_controller(c, false) || !stopped(p) ||
        !os_dma_unmap_v1(c->dma, fis, map) || !os_dma_free_v1(c->dma, fis))
        return quarantine(c, "discovery detach rejected");
    return keep_active(p);
}

static bool running(const struct port *d) {
    volatile uint32_t *p = d->regs;
    if (!same_controller(d->hba, true) || !same_buffers(d))
        return quarantine(d->hba, "controller or DMA addresses changed");
    if (p[SACT] || p[CI] || !siblings_idle(d))
        return quarantine(d->hba, "unexpected command or sibling activity");
    return linked(p) && !p[IE] && (p[CMD] & ENGINES) == ENGINES && !(p[IS] & PORT_ERRORS);
}

/* One command, one contiguous PRD (none for FLUSH). Poll PxCI and
 * PxIS together: an errored non-NCQ command can leave its CI bit set. */
static bool issue(struct port *d, uint8_t op, uint64_t lba, unsigned count, const void *src) {
    volatile uint32_t *p = d->regs;
    const bool write = op == WRITE_EXT || op == WRITE_DMA;
    const bool flush = op == FLUSH || op == FLUSH_EXT;
    if (!d->online || d->transfer.token || count > SCAN_BLOCKS || (write && (!src || count != 1)) ||
        flush != (count == 0) || (op == IDENTIFY && count != 1) ||
        (!write && !flush && op != READ_EXT && op != READ_DMA && op != IDENTIFY)) return false;
    const unsigned bytes = count * SECTOR;
    if (!running(d) || !wait_clear(p + TFD, BUSY | DRQ, OS_TICKS_PER_SECOND))
        return command_error(d, op, lba, count, "port unavailable or changed");

    if (bytes) {
        if (write)
            for (unsigned i = 0; i < bytes; ++i)
                ((uint8_t *)d->payload.cpu)[i] = ((const uint8_t *)src)[i];
        d->transfer = os_dma_map_v1(d->hba->dma, d->payload, 0, bytes,
                                    write ? OS_DMA_TO_DEVICE_V1 : OS_DMA_FROM_DEVICE_V1);
        if (!d->transfer.token) return fail(d, "DMA payload mapping rejected");
    }
    struct control *control = d->control.cpu;
    struct command_header *slot = &control->slots[0];
    struct command_table *table = &control->table;
    slot->flags = 5u | (write ? 64u : 0u) | (bytes ? 1u << 16 : 0);
    slot->transferred = 0;
    slot->table = d->shared.bus + offsetof(struct control, table);
    table->address = bytes ? d->transfer.bus : 0;
    table->byte_count = bytes ? bytes - 1 : 0;
    uint8_t *fis = table->fis;
    fis[0] = 0x27; fis[1] = 0x80; fis[2] = op;
    fis[4] = lba; fis[5] = lba >> 8; fis[6] = lba >> 16;
    /* Include the traditional device-0/obsolete bits for emulated ATA
     * task files. Select address fields by opcode, not drive capability. */
    const bool ext = op == READ_EXT || op == WRITE_EXT;
    fis[7] = 0xe0 | (ext ? 0 : (lba >> 24) & 15);
    fis[8] = ext ? lba >> 24 : 0;
    fis[9] = ext ? lba >> 32 : 0;
    fis[10] = ext ? lba >> 40 : 0;
    fis[12] = op == IDENTIFY ? 0 : count;
    fis[13] = ext ? count >> 8 : 0;

    /* x86 coherent DMA, UC register aperture. Acknowledge only normal
     * completions, not a PHY change racing this request. */
    if (!running(d)) return command_error(d, op, lba, count, "port changed before submission");
    p[IS] = p[IS] & ~PORT_ERRORS;
    __atomic_thread_fence(__ATOMIC_RELEASE);
    p[CI] = 1;
    const uint64_t start = os_ticks();
    while (p[CI] & 1) {
        if (p[IS] & PORT_ERRORS) return command_error(d, op, lba, count, "command error");
        if (os_ticks() - start >= 5 * OS_TICKS_PER_SECOND)
            return command_error(d, op, lba, count, "command timeout");
        __asm__ volatile("pause");
    }
    /* Allow a transient busy task file to settle after CI clears. An
     * error, short DMA or lost link is never treated as success or retried. */
    if ((p[IS] & PORT_ERRORS) || !wait_clear(p + TFD, BUSY | DRQ, OS_TICKS_PER_SECOND) ||
        !running(d) || (p[TFD] & (BUSY | DRQ | DEVICE_FAULT | ERR)))
        return command_error(d, op, lba, count, "invalid completion");
    __atomic_thread_fence(__ATOMIC_ACQUIRE);
    if (slot->transferred != bytes)
        return command_error(d, op, lba, count, "invalid byte count");
    /* No live slot should describe a completed transfer after unmap. */
    slot->flags = 0;
    table->address = 0;
    table->byte_count = 0;
    if (bytes) {
        if (!os_dma_unmap_v1(d->hba->dma, d->payload, d->transfer))
            return fail(d, "DMA completion rejected");
        d->transfer = (struct os_dma_mapping_v1){0};
    }
    return true;
}

static uint16_t word(const uint8_t *id, unsigned i) {
    return id[2*i] | ((uint16_t)id[2*i + 1] << 8);
}

static bool vmware_model(const char *model) {
    static const char vmware[] = "VMware Virtual SATA Hard Drive";
    for (unsigned i = 0; i < sizeof vmware; ++i)
        if (model[i] != vmware[i]) return false;
    return true;
}

/* Layout probes on VMware need the conservative single-sector path.
 * Only a full, read-only blank check on the known controller/drive pair
 * may use larger DMA28 requests. Keep the 8-bit count nonzero there. */
static unsigned read_limit(const struct port *d, bool scan) {
    if (!d->single) return d->dma48 ? SCAN_BLOCKS : 256;
    return scan && !d->dma48 && d->disk.pci.vendor_id == VMWARE_VENDOR &&
           d->disk.pci.device_id == VMWARE_AHCI && vmware_model(d->disk.model) ?
           VMWARE_SCAN_BLOCKS : 1;
}

static bool identify(struct port *d, bool *changed) {
    if (!issue(d, IDENTIFY, 0, 1, NULL)) return false;
    const uint8_t *id = d->payload.cpu;
    const uint16_t caps = word(id, 83), logical = word(id, 106);
    if ((word(id, 0) & 0x8000) || (word(id, 49) & 0x300) != 0x300 ||
        (caps & 0xc000) != 0x4000 || (logical & 0xd000) == 0x5000)
        return fail(d, "requires ATA DMA, LBA and 512-byte logical sectors");
    const bool ext = (caps & (1 << 10)) != 0;
    const uint8_t flush = (ext && (caps & (1 << 13))) ? FLUSH_EXT :
                          (caps & (1 << 12)) ? FLUSH : 0;
    uint64_t sectors = 0;
    for (unsigned i = ext ? 4 : 2; i; --i)
        sectors = (sectors << 16) | word(id, (ext ? 100 : 60) + i - 1);
    if (!sectors || sectors > (UINT64_C(1) << (ext ? 48 : 28)))
        return fail(d, "invalid capacity");

    char model[41] = {0};
    for (unsigned i = 0; i < 40; ++i) {
        const uint8_t c = id[54 + (i ^ 1)];
        model[i] = (c >= 32 && c <= 126) ? c : ' ';
    }
    for (unsigned end = 40; end && model[end - 1] == ' '; --end) model[end - 1] = 0;
    const bool single = d->disk.pci.vendor_id == VMWARE_VENDOR || vmware_model(model);
    const uint32_t legacy = word(id, 60) | ((uint32_t)word(id, 61) << 16);
    /* Use the simpler 28-bit task file only if IDENTIFY reports exactly
     * the same complete address range. Never truncate an LBA. */
    const bool dma48 = ext && !(single && sectors < (UINT64_C(1) << 28) && sectors == legacy);
    if (changed) {
        *changed = true;
        if (d->disk.sectors != sectors || d->ext != ext || d->flush != flush ||
            d->dma48 != dma48 || d->single != single)
            return fail(d, "disk parameters changed");
        for (unsigned i = 0; i < sizeof model; ++i)
            if (model[i] != d->disk.model[i]) return fail(d, "model changed");
        for (unsigned i = 0; i < sizeof d->serial; ++i)
            if (d->serial[i] != id[20 + i]) return fail(d, "serial changed");
        *changed = false;
    } else {
        d->disk.sectors = sectors;
        d->boot_word106 = logical;
        d->disk.supports_flush = flush != 0;
        d->ext = ext;
        d->dma48 = dma48;
        d->single = single;
        d->flush = flush;
        for (unsigned i = 0; i < sizeof model; ++i) d->disk.model[i] = model[i];
        for (unsigned i = 0; i < sizeof d->serial; ++i) d->serial[i] = id[20 + i];
    }
    return true;
}

/* Prepare all ports with bus mastering still disabled. Unpublished
 * allocations can be rolled back; once CLB/FB is written retain the
 * controller binding and dedicated pages for the rest of this boot. */
static bool prepare_port(struct hba *c, unsigned number) {
    if (found >= OS_INSTALL_DISK_LIMIT) { ++found; return false; }
    struct port *d = &ports[found++];
    d->hba = c;
    d->disk.pci = c->pci;
    d->disk.port = number;
    volatile uint32_t *p = d->regs = c->regs + 64 + number * 32;
    d->control = os_dma_alloc_v1(c->dma, sizeof(struct control), 1024, OS_DMA_BIDIRECTIONAL_V1);
    if (d->control.token) {
        d->payload = os_dma_alloc_v1(c->dma, SCAN_BLOCKS * SECTOR, OS_PAGE_SIZE,
                                     OS_DMA_BIDIRECTIONAL_V1);
        if (d->payload.token)
            d->shared = os_dma_map_v1(c->dma, d->control, 0, d->control.bytes,
                                       OS_DMA_BIDIRECTIONAL_V1);
    }
    if (!d->shared.token) {
        if ((d->payload.token && !os_dma_free_v1(c->dma, d->payload)) ||
            (d->control.token && !os_dma_free_v1(c->dma, d->control)))
            return quarantine(c, "port rollback rejected");
        d->hba = NULL;
        os_log("AHCI: DMA port allocation or mapping rejected\n");
        return false;
    }
    if (!same_controller(c, false) || !stopped(p) || !direct_port(p) || !linked(p))
        return quarantine(c, "port changed before activation");
    write_address(c, p + CLB, d->shared.bus);
    write_address(c, p + FB, d->shared.bus + offsetof(struct control, received));
    if (!same_buffers(d)) return quarantine(c, "DMA address readback failed");
    return true;
}

static void probe_port(struct port *d) {
    volatile uint32_t *p = d->regs;
    if (!same_controller(d->hba, true) || !same_buffers(d) || !stopped(p) || !linked(p)) {
        quarantine(d->hba, "port activation rejected");
        return;
    }
    p[SERR] = UINT32_MAX;
    p[IS] = UINT32_MAX;
    d->online = true;
    if (!start_engine(p, FRE, FR) || !wait_clear(p + TFD, BUSY | DRQ, OS_TICKS_PER_SECOND)) {
        (void)fail(d, "ATA device not ready");
        return;
    }
    if (!start_engine(p, ST, CR)) {
        (void)fail(d, "command engine not ready");
        return;
    }
    if (!identify(d, NULL)) return;
    os_log("DMA v1: AHCI port="); os_log_uint(d->disk.port);
    os_log(d->hba->cap & DMA64 ? " 64-bit" : " 32-bit");
    os_log(" coherent direct; no IOMMU isolation\n");
    os_log("AHCI: SATA port="); os_log_uint(d->disk.port); os_log(" model=");
    os_log(d->disk.model); os_log(" sectors="); os_log_uint(d->disk.sectors);
    os_log(d->dma48 ? " DMA48" : " DMA28");
    if (d->single) {
        os_log(" single-sector scan=");
        os_log_uint(read_limit(d, true));
    }
    os_log(d->disk.supports_flush ? " flush\n" : " no flush\n");
}

static void controller(const struct os_pci_function *f, void *unused) {
    (void)unused;
    if (found > OS_INSTALL_DISK_LIMIT || !f->vendor_id || f->vendor_id == UINT16_MAX ||
        f->vendor_id == 0x1af4 || f->device_id == UINT16_MAX) return;
    unsigned index = 0;
    /* Even an empty controller retains its MMIO mapping until reboot. */
    while (index < OS_INSTALL_DISK_LIMIT && controllers[index].window.token) ++index;
    if (index == OS_INSTALL_DISK_LIMIT) {
        /* Never turn an incomplete inventory into a writable target list. */
        found = OS_INSTALL_DISK_LIMIT + 1;
        return;
    }
    struct hba *c = &controllers[index];
    *c = (struct hba){.pci = *f, .abar = os_pci_read32(f, 0x24)};
    /* AHCI BAR5: 32-bit, non-prefetchable, >=1 KiB aligned. Firmware
     * assigns the aperture; never relocate or probe by writing the BAR. */
    c->window = os_pci_io_acquire_v1(f, c, 5, c->abar);
    if (!same_pci(c)) {
        os_log("AHCI: MMIO window rejected BAR5="); os_log_hex(c->abar); os_log("\n");
        return;
    }
    const uint16_t command = os_pci_read32(f, 4);
    if (!(command & PCI_MEMORY)) {
        os_pci_set_command(f, (command & ~PCI_MASTER) | PCI_MEMORY);
        if (!same_pci(c) || (os_pci_read32(f, 4) & (PCI_MEMORY | PCI_MASTER)) != PCI_MEMORY)
            return;
    }
    volatile uint32_t *h = c->regs = (volatile uint32_t *)(uintptr_t)c->abar;
    c->mask = h[PI];
    c->version = h[VS];
    c->cap = h[CAP];
    if ((c->version >> 16) != 1 || (h[GHC] & HBA_RESET) || !c->mask ||
        c->cap == UINT32_MAX || (unsigned)__builtin_popcount(c->mask) > (c->cap & 31) + 1)
        return;
    const unsigned last = 31u - __builtin_clz(c->mask);
    if (!os_pci_io_extend_v1(c->window, 0x100 + 0x80 * (last + 1))) {
        os_log("AHCI: port window rejected\n");
        return;
    }
    c->handoff = c->version >= 0x10200 && (h[CAP2] & 1);
    if (c->handoff) {
        h[BOHC] = OS_OWNED;
        if (!wait_clear(h + BOHC, BIOS_OWNED | BIOS_BUSY, 3 * OS_TICKS_PER_SECOND) ||
            !(h[BOHC] & OS_OWNED)) return;
    }
    h[GHC] = (h[GHC] | AE) & ~HBA_INT;
    if ((h[GHC] & (AE | HBA_RESET | HBA_INT)) != (uint32_t)AE) return;
    /* No inherited CI or NCQ request may be silently aborted and no
     * inherited engine (including the boot CD) may survive the handoff. */
    for (unsigned i = 0; i <= last; ++i) {
        if (!(c->mask & (1u << i))) continue;
        volatile uint32_t *p = h + 64 + i * 32;
        if (p[SACT] || p[CI] || !stop(p)) {
            quarantine(c, "inherited activity or stop unconfirmed");
            return;
        }
    }
    if (!master(c, false)) {
        quarantine(c, "cannot quiesce controller");
        return;
    }
    c->dma = os_dma_open_v1(&c->pci, c, (c->cap & DMA64) ? 64 : 32, OS_DMA_DIRECT_V1);
    if (!c->dma.token) {
        os_log("AHCI: DMA binding rejected\n");
        return;
    }
    const unsigned first = found;
    bool prepared = false;
    for (unsigned i = 0; i <= last; ++i) {
        if (!(c->mask & (1u << i))) continue;
        if (discover_ata(c, h + 64 + i * 32) && prepare_port(c, i)) prepared = true;
        if (c->quarantined) return;
    }
    if (!prepared) {
        if (!same_controller(c, false) || !all_stopped(c) || !os_dma_close_v1(c->dma))
            quarantine(c, "empty controller detach rejected");
        else {
            c->dma = (struct os_dma_device_v1){0};
            c->surveyed = true;
        }
        return;
    }
    if (!master(c, true)) {
        quarantine(c, "cannot activate DMA");
        return;
    }
    for (unsigned i = first; i < found && i < OS_INSTALL_DISK_LIMIT && !c->quarantined; ++i)
        if (ports[i].shared.token) probe_port(&ports[i]);
    c->surveyed = !c->quarantined;
}

#if OS_SHELL_TOOLS
/* This extra check is only for stable-ID diagnostics. A failed probe must
 * not turn a disk on another controller into an apparently unique match.
 * Never touch ports on a rejected or quarantined controller. */
bool os_ahci_inventory_complete_v1(unsigned expected_controllers) {
    if (found > OS_INSTALL_DISK_LIMIT) return false;
    unsigned ready = 0, disks = 0;
    for (unsigned i = 0; i < OS_INSTALL_DISK_LIMIT; ++i) {
        const struct hba *c = &controllers[i];
        if (!c->surveyed) continue;
        if (!same_controller(c, c->dma.token != 0)) return false;
        ++ready;
        for (unsigned n = 0; n < 32; ++n) {
            if (!(c->mask & (1u << n))) continue;
            volatile uint32_t *p = c->regs + 64 + n * 32;
            const unsigned det = p[SSTS] & 15;
            if (!det) continue;
            if (det != 3 || !direct_port(p)) return false;
            if (p[SIG] == 0xeb140101) continue; /* ATAPI, outside ATA disk inventory */
            if (!linked(p)) return false;
            unsigned j = 0;
            while (j < found && (ports[j].hba != c || ports[j].disk.port != n)) ++j;
            if (j == found || !ports[j].online) return false;
            ++disks;
        }
    }
    return ready == expected_controllers && disks == found;
}
#endif

unsigned os_ahci_probe_v1(struct os_ahci_disk_v1 *out, unsigned limit) {
    if (!os_iommu_query_v1()->direct) return 0;
    static bool probed;
    if (!probed) {
        probed = true;
        const struct os_pci_match_v1 ahci = {
            .fields = OS_PCI_MATCH_CLASS | OS_PCI_MATCH_SUBCLASS | OS_PCI_MATCH_PROG_IF,
            .value = {.class_code = 1, .subclass = 6, .prog_if = 1}
        };
        os_pci_probe_v1(&ahci, controller, NULL);
    }
    if (out)
        for (unsigned i = 0; i < found && i < OS_INSTALL_DISK_LIMIT && i < limit; ++i)
            out[i] = ports[i].disk;
    return found;
}

#if OS_AHCI_STATE_DIAG
static bool cached_pci_match(const struct os_pci_function *a, const struct os_pci_function *b) {
    return a->bus == b->bus && a->device == b->device && a->function == b->function &&
           a->vendor_id == b->vendor_id && a->device_id == b->device_id &&
           a->class_code == b->class_code && a->subclass == b->subclass && a->prog_if == b->prog_if;
}

struct os_ahci_report_v1 os_ahci_report_v1(const struct os_pci_function *f) {
    if (!f || f->class_code != 1 || f->subclass != 6 || f->prog_if != 1 ||
        !f->vendor_id || f->vendor_id == UINT16_MAX || f->vendor_id == 0x1af4 ||
        f->device_id == UINT16_MAX)
        return (struct os_ahci_report_v1){.state = OS_AHCI_NOT_MATCH};
    if (!os_iommu_query_v1()->direct)
        return (struct os_ahci_report_v1){.state = OS_AHCI_DMA_SKIPPED};
    if (found > OS_INSTALL_DISK_LIMIT)
        return (struct os_ahci_report_v1){.state = OS_AHCI_LIMIT};
    const struct hba *c = NULL;
    for (unsigned i = 0; i < OS_INSTALL_DISK_LIMIT; ++i)
        if (cached_pci_match(f, &controllers[i].pci)) {
            c = &controllers[i];
            break;
        }
    if (!c) return (struct os_ahci_report_v1){.state = OS_AHCI_UNOBSERVED};
    struct os_ahci_report_v1 out = {.state = c->quarantined ? OS_AHCI_QUARANTINED :
                                            c->surveyed ? OS_AHCI_SURVEYED : OS_AHCI_NOT_SURVEYED};
    for (unsigned i = 0; i < found; ++i) {
        const struct port *d = &ports[i];
        if (d->disk.port >= 32 || !cached_pci_match(f, &d->disk.pci)) continue;
        const uint32_t bit = UINT32_C(1) << d->disk.port;
        out.recorded |= bit;
        if (d->hba != c || !d->disk.sectors) continue;
        out.identified |= bit;
        if (d->online && !c->quarantined) out.online |= bit;
        if (d->disk.supports_flush) out.flush |= bit;
    }
    return out;
}
#endif

static struct port *get(unsigned index) {
    return index < found && index < OS_INSTALL_DISK_LIMIT && ports[index].online ?
           &ports[index] : NULL;
}

bool os_ahci_cached_online_v1(unsigned index) {
    const struct port *d = get(index);
    return d && !d->hba->quarantined;
}

uint16_t os_ahci_cached_word106_v1(unsigned index) {
    return index < found && index < OS_INSTALL_DISK_LIMIT ? ports[index].boot_word106 : 0;
}

void os_ahci_quarantine_v1(unsigned index) {
    struct port *d = get(index);
    if (d) (void)fail(d, "disabled by block layer");
}

bool os_ahci_recheck_v1(unsigned index, bool *changed) {
    struct port *d = get(index);
    if (!changed) return false;
    *changed = d && !same_controller(d->hba, true);
    if (*changed) return quarantine(d->hba, "controller changed");
    return d && identify(d, changed);
}

bool os_ahci_same_v1(unsigned index) {
    bool changed;
    return os_ahci_recheck_v1(index, &changed);
}

static bool read_blocks(struct port *d, uint64_t lba, unsigned count, bool scan) {
    if (!count || lba >= d->disk.sectors || count > d->disk.sectors - lba ||
        count > read_limit(d, scan)) return false;
    return issue(d, d->dma48 ? READ_EXT : READ_DMA, lba, count, NULL);
}

bool os_ahci_read_v1(unsigned index, uint64_t lba, unsigned blocks, void *data) {
    struct port *d = get(index);
    if (!d || !data || !blocks || blocks > 64 || lba >= d->disk.sectors ||
        blocks > d->disk.sectors - lba) return false;
    const uint8_t *src = d->payload.cpu;
    const unsigned batch = d->single ? 1 : blocks;
    for (unsigned at = 0; at < blocks; at += batch) {
        if (!read_blocks(d, lba + at, batch, false)) return false;
        for (unsigned i = 0; i < batch * SECTOR; ++i)
            ((uint8_t *)data)[at * SECTOR + i] = src[i];
    }
    return true;
}

bool os_ahci_write_v1(unsigned index, uint64_t lba, const void *data) {
    struct port *d = get(index);
    if (!d || !d->flush || !data || lba >= d->disk.sectors) return false;
    return issue(d, d->dma48 ? WRITE_EXT : WRITE_DMA, lba, 1, data);
}

bool os_ahci_flush_v1(unsigned index) {
    struct port *d = get(index);
    return d && d->flush && issue(d, d->flush, 0, 0, NULL);
}

bool os_ahci_blank_v1(unsigned index) {
    struct port *d = get(index);
    if (!d || !d->flush || !os_ahci_same_v1(index)) return false;
    const unsigned batch = read_limit(d, true);
    for (uint64_t at = 0; at < d->disk.sectors; ) {
        const uint64_t left = d->disk.sectors - at;
        const unsigned count = left < batch ? (unsigned)left : batch;
        /* Stale zeros from a previous batch must never authorize a write.
         * Poison only the CPU-owned bytes, before mapping for DMA. */
        uint64_t *words = d->payload.cpu;
        const unsigned length = count * (SECTOR / sizeof *words);
        for (unsigned i = 0; i < length; ++i) words[i] = UINT64_MAX;
        if (!read_blocks(d, at, count, true)) return false;
        uint64_t bits = 0;
        for (unsigned i = 0; i < length; ++i) bits |= words[i];
        if (bits) return false;
        at += count;
    }
    return os_ahci_same_v1(index);
}
