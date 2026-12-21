#include <os/ahci.h>
#include <os/arch.h>
#include <os/install.h>
#include <os/interrupts.h>
#include <os/log.h>
#include <os/memory.h>

/* AHCI 1.3.1 §§3, 4, 10: direct SATA devices only, polling, non-NCQ
 * slot zero. The BSP owns the port after firmware handoff. No interrupts,
 * hotplug, port multiplier, RAID, ATAPI or host-side filesystem access. */
enum {
    PCI_MEMORY = 2, PCI_MASTER = 4, PCI_INTX_OFF = 1 << 10,
    CAP = 0, GHC = 1, PI = 3, VS = 4, CAP2 = 9, BOHC = 10,
    AE = 1u << 31, HBA_RESET = 1, HBA_INT = 2, DMA64 = 1u << 31,
    BIOS_OWNED = 1, OS_OWNED = 2, BIOS_BUSY = 16,
    CLB = 0, CLBU = 1, FB = 2, FBU = 3, IS = 4, IE = 5, CMD = 6,
    TFD = 8, SIG = 9, SSTS = 10, SERR = 12, SACT = 13, CI = 14,
    ST = 1, FRE = 16, FR = 1 << 14, CR = 1 << 15,
    ATA_SIG = 0x101, BUSY = 0x80, DRQ = 8, DEVICE_FAULT = 0x20, ERR = 1,
    /* Task file, host bus, interface, overflow, multiplier, PHY or
     * presence change, unknown FIS. Never clear a link change and retry. */
    PORT_ERRORS = 0x7dc00050,
    IDENTIFY = 0xec, READ_EXT = 0x25, WRITE_EXT = 0x35,
    READ_DMA = 0xc8, WRITE_DMA = 0xca, FLUSH = 0xe7, FLUSH_EXT = 0xea,
    SECTOR = 512, SCAN_BLOCKS = 1024,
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

/* Both boot paths pin the image and identity-map it. A separate DMA area
 * per port survives a timeout: do not free or lend it to another disk.
 * Only the driver's bounce buffer can appear in a PRDT, never caller RAM. */
struct port {
    _Alignas(1024) struct command_header slots[32];
    _Alignas(256) uint8_t received[256];
    _Alignas(128) struct command_table table;
    _Alignas(4096) uint64_t data[SCAN_BLOCKS * SECTOR / 8];
    volatile uint32_t *regs;
    uint32_t abar;
    struct os_ahci_disk_v1 disk;
    uint8_t serial[20], flush;
    bool online, ext;
};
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

static bool stop(volatile uint32_t *p) {
    p[IE] = 0;
    p[CMD] &= ~ST;
    if (!wait_clear(p + CMD, CR, OS_TICKS_PER_SECOND / 2)) return false;
    p[CMD] &= ~FRE;
    return wait_clear(p + CMD, FR, OS_TICKS_PER_SECOND / 2);
}

static bool same_controller(const struct port *d) {
    const struct os_pci_function *f = &d->disk.pci;
    const uint32_t id = f->vendor_id | (uint32_t)f->device_id << 16;
    return os_pci_read32(f, 0) == id && os_pci_read32(f, 0x24) == d->abar &&
           (os_pci_read32(f, 4) & (PCI_MEMORY | PCI_MASTER)) == (PCI_MEMORY | PCI_MASTER);
}

static bool fail(struct port *d, const char *reason) {
    if (d->online) {
        d->online = false;
        if (same_controller(d)) (void)stop(d->regs);
        os_log("AHCI: port "); os_log_uint(d->disk.port); os_log(" offline: ");
        os_log(reason); os_log("\n");
    }
    return false;
}

static bool linked(volatile uint32_t *p) {
    return (p[SSTS] & 0xf0f) == 0x103 && p[SIG] == ATA_SIG;
}

/* Some firmware only starts the boot port. Until a first D2H FIS
 * arrives PxSIG can still hold its reset value, even with an active
 * link. Arm receive only on such a port. No task file or command list
 * is submitted to an unclassified device (including the boot CD). */
static bool discover_ata(volatile uint32_t *p, bool dma64) {
    _Alignas(256) static uint8_t first_fis[256];
    static bool unavailable;
    if ((p[SSTS] & 0xf0f) != 0x103) return false;
    if (p[SIG] != UINT32_MAX && p[SIG] != 0) return linked(p);
    if (unavailable || (!dma64 && (uintptr_t)first_fis > UINT32_MAX)) return false;
    p[FB] = (uintptr_t)first_fis;
    if (dma64) p[FBU] = (uintptr_t)first_fis >> 32;
    p[CMD] |= FRE;
    const uint64_t start = os_ticks();
    while ((p[SIG] == UINT32_MAX || p[SIG] == 0) &&
           os_ticks() - start < OS_TICKS_PER_SECOND / 2)
        __asm__ volatile("pause");
    /* Never reuse this buffer after a stop timeout. */
    unavailable = !stop(p);
    return !unavailable && linked(p);
}

/* One command, one contiguous PRD (none for FLUSH). Poll PxCI and
 * PxIS together: an errored non-NCQ command can leave its CI bit set. */
static bool issue(struct port *d, uint8_t op, uint64_t lba, unsigned count) {
    volatile uint32_t *p = d->regs;
    const unsigned bytes = count * SECTOR;
    if (!d->online || count > SCAN_BLOCKS) return false;
    if (!same_controller(d) || !linked(p) || (p[CMD] & (ST | FRE)) != (ST | FRE) ||
        p[CLB] != (uint32_t)(uintptr_t)d->slots || p[CLBU] != (uintptr_t)d->slots >> 32 ||
        p[FB] != (uint32_t)(uintptr_t)d->received || p[FBU] != (uintptr_t)d->received >> 32 ||
        p[SACT] || p[CI] || (p[IS] & PORT_ERRORS) ||
        !wait_clear(p + TFD, BUSY | DRQ, OS_TICKS_PER_SECOND))
        return fail(d, "port unavailable or changed");

    struct command_header *slot = &d->slots[0];
    struct command_table *table = &d->table;
    slot->flags = 5u | ((op == WRITE_EXT || op == WRITE_DMA) ? 64u : 0u) |
                  (bytes ? 1u << 16 : 0);
    slot->transferred = 0;
    slot->table = (uintptr_t)table;
    table->address = (uintptr_t)d->data;
    table->byte_count = bytes ? bytes - 1 : 0;
    uint8_t *fis = table->fis;
    fis[0] = 0x27; fis[1] = 0x80; fis[2] = op;
    fis[4] = lba; fis[5] = lba >> 8; fis[6] = lba >> 16;
    fis[7] = op == IDENTIFY ? 0 : (0x40 | (d->ext ? 0 : (lba >> 24) & 15));
    fis[8] = d->ext ? lba >> 24 : 0;
    fis[9] = d->ext ? lba >> 32 : 0;
    fis[10] = d->ext ? lba >> 40 : 0;
    fis[12] = op == IDENTIFY ? 0 : count;
    fis[13] = d->ext ? count >> 8 : 0;

    /* x86 coherent DMA, UC register aperture. Acknowledge only normal
     * completions, not a PHY change racing this request. */
    p[IS] = p[IS] & ~PORT_ERRORS;
    __atomic_thread_fence(__ATOMIC_RELEASE);
    p[CI] = 1;
    const uint64_t start = os_ticks();
    while (p[CI] & 1) {
        if (p[IS] & PORT_ERRORS) return fail(d, "command error");
        if (os_ticks() - start >= 5 * OS_TICKS_PER_SECOND)
            return fail(d, "command timeout");
        __asm__ volatile("pause");
    }
    __atomic_thread_fence(__ATOMIC_ACQUIRE);
    if ((p[IS] & PORT_ERRORS) || (p[TFD] & (BUSY | DRQ | DEVICE_FAULT | ERR)) ||
        slot->transferred != bytes || !linked(p))
        return fail(d, "invalid completion");
    return true;
}

static uint16_t word(const uint8_t *id, unsigned i) {
    return id[2*i] | ((uint16_t)id[2*i + 1] << 8);
}

static bool identify(struct port *d, bool *changed) {
    if (!issue(d, IDENTIFY, 0, 1)) return false;
    const uint8_t *id = (const uint8_t *)d->data;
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
    if (changed) {
        *changed = true;
        if (d->disk.sectors != sectors || d->ext != ext || d->flush != flush)
            return fail(d, "disk parameters changed");
        for (unsigned i = 0; i < sizeof model; ++i)
            if (model[i] != d->disk.model[i]) return fail(d, "model changed");
        for (unsigned i = 0; i < sizeof d->serial; ++i)
            if (d->serial[i] != id[20 + i]) return fail(d, "serial changed");
        *changed = false;
    } else {
        d->disk.sectors = sectors;
        d->disk.supports_flush = flush != 0;
        d->ext = ext;
        d->flush = flush;
        for (unsigned i = 0; i < sizeof model; ++i) d->disk.model[i] = model[i];
        for (unsigned i = 0; i < sizeof d->serial; ++i) d->serial[i] = id[20 + i];
    }
    return true;
}

static void probe_port(const struct os_pci_function *f, uint32_t abar,
                       unsigned number, volatile uint32_t *p, bool dma64) {
    if (found >= OS_INSTALL_DISK_LIMIT) { ++found; return; }
    struct port *d = &ports[found++];
    d->disk.pci = *f;
    d->disk.port = number;
    d->regs = p;
    d->abar = abar;
    if (!dma64 && (uintptr_t)d + sizeof *d - 1 > UINT32_MAX) return;
    p[CLB] = (uintptr_t)d->slots;
    p[FB] = (uintptr_t)d->received;
    if (dma64) {
        p[CLBU] = (uintptr_t)d->slots >> 32;
        p[FBU] = (uintptr_t)d->received >> 32;
    }
    p[SERR] = UINT32_MAX;
    p[IS] = UINT32_MAX;
    p[CMD] |= FRE;
    d->online = true;
    if (!wait_clear(p + TFD, BUSY | DRQ, OS_TICKS_PER_SECOND)) {
        (void)fail(d, "ATA device not ready");
        return;
    }
    p[CMD] |= ST;
    if (!identify(d, NULL)) return;
    os_log("AHCI: SATA port="); os_log_uint(number); os_log(" model=");
    os_log(d->disk.model); os_log(" sectors="); os_log_uint(d->disk.sectors);
    os_log(d->disk.supports_flush ? " flush\n" : " no flush\n");
}

static void controller(const struct os_pci_function *f, void *unused) {
    (void)unused;
    if (f->class_code != 1 || f->subclass != 6 || f->prog_if != 1 ||
        (os_pci_read32(f, 0x0c) & 0x007f0000u)) return;
    const uint32_t abar = os_pci_read32(f, 0x24);
    /* AHCI BAR5: 32-bit, non-prefetchable, >=1 KiB aligned. Firmware
     * assigns the aperture; never relocate or probe by writing the BAR. */
    const uint32_t page = abar & ~(OS_PAGE_SIZE - 1u);
    if ((abar & 0x3ff) || !os_x86_map_mmio_page_v1(page)) return;
    const uint16_t command = os_pci_read32(f, 4);
    if (!(command & PCI_MEMORY))
        os_pci_set_command(f, (command & ~PCI_MASTER) | PCI_MEMORY);
    volatile uint32_t *h = (volatile uint32_t *)(uintptr_t)abar;
    const uint32_t mask = h[PI];
    if ((h[VS] >> 16) != 1 || (h[GHC] & HBA_RESET) || !mask) return;
    const unsigned last = 31u - __builtin_clz(mask);
    const uint64_t end = (uint64_t)abar + 0x100 + 0x80 * (last + 1);
    if (end > (UINT64_C(1) << 32) ||
        (end - page > OS_PAGE_SIZE && !os_x86_map_mmio_page_v1(page + OS_PAGE_SIZE))) return;
    if (h[VS] >= 0x10200 && (h[CAP2] & 1)) {
        h[BOHC] = OS_OWNED;
        if (!wait_clear(h + BOHC, BIOS_OWNED | BIOS_BUSY, 3 * OS_TICKS_PER_SECOND) ||
            !(h[BOHC] & OS_OWNED)) return;
    }
    h[GHC] = (h[GHC] | AE) & ~HBA_INT;
    if (!(h[GHC] & AE)) return;
    /* Quiesce all inherited command/FIS buffers, even for an optical drive
     * used to boot the Live image, before enabling our own DMA. */
    for (unsigned i = 0; i <= last; ++i) {
        if (!(mask & (1u << i))) continue;
        volatile uint32_t *p = h + 64 + i * 32;
        if (p[SACT] || p[CI] || !stop(p)) return;
    }
    os_pci_set_command(f, command | PCI_MEMORY | PCI_MASTER | PCI_INTX_OFF);
    const bool dma64 = (h[CAP] & DMA64) != 0;
    for (unsigned i = 0; i <= last; ++i) {
        if (!(mask & (1u << i))) continue;
        volatile uint32_t *p = h + 64 + i * 32;
        if (discover_ata(p, dma64)) probe_port(f, abar, i, p, dma64);
    }
}

unsigned os_ahci_probe_v1(struct os_ahci_disk_v1 *out, unsigned limit) {
    static bool probed;
    if (!probed) {
        probed = true;
        os_pci_walk(controller, NULL);
    }
    if (out)
        for (unsigned i = 0; i < found && i < OS_INSTALL_DISK_LIMIT && i < limit; ++i)
            out[i] = ports[i].disk;
    return found;
}

static struct port *get(unsigned index) {
    return index < found && index < OS_INSTALL_DISK_LIMIT && ports[index].online ?
           &ports[index] : NULL;
}

void os_ahci_quarantine_v1(unsigned index) {
    struct port *d = get(index);
    if (d) (void)fail(d, "disabled by block layer");
}

bool os_ahci_recheck_v1(unsigned index, bool *changed) {
    struct port *d = get(index);
    if (!changed) return false;
    *changed = d && !same_controller(d);
    return d && !*changed && identify(d, changed);
}

bool os_ahci_same_v1(unsigned index) {
    bool changed;
    return os_ahci_recheck_v1(index, &changed);
}

static bool read_blocks(struct port *d, uint64_t lba, unsigned count) {
    if (!count || lba >= d->disk.sectors || count > d->disk.sectors - lba ||
        count > (d->ext ? SCAN_BLOCKS : 256)) return false;
    return issue(d, d->ext ? READ_EXT : READ_DMA, lba, count);
}

bool os_ahci_read_v1(unsigned index, uint64_t lba, unsigned blocks, void *data) {
    struct port *d = get(index);
    if (!d || !data || blocks > 64 || !read_blocks(d, lba, blocks)) return false;
    const uint8_t *src = (const uint8_t *)d->data;
    for (unsigned i = 0; i < blocks * SECTOR; ++i) ((uint8_t *)data)[i] = src[i];
    return true;
}

bool os_ahci_write_v1(unsigned index, uint64_t lba, const void *data) {
    struct port *d = get(index);
    if (!d || !d->flush || !data || lba >= d->disk.sectors) return false;
    for (unsigned i = 0; i < SECTOR; ++i) ((uint8_t *)d->data)[i] = ((const uint8_t *)data)[i];
    return issue(d, d->ext ? WRITE_EXT : WRITE_DMA, lba, 1);
}

bool os_ahci_flush_v1(unsigned index) {
    struct port *d = get(index);
    return d && d->flush && issue(d, d->flush, 0, 0);
}

bool os_ahci_blank_v1(unsigned index) {
    struct port *d = get(index);
    if (!d || !d->flush || !os_ahci_same_v1(index)) return false;
    const unsigned batch = d->ext ? SCAN_BLOCKS : 256;
    for (uint64_t at = 0; at < d->disk.sectors; ) {
        const uint64_t left = d->disk.sectors - at;
        const unsigned count = left < batch ? (unsigned)left : batch;
        if (!read_blocks(d, at, count)) return false;
        uint64_t bits = 0;
        for (unsigned i = 0; i < count * (SECTOR / 8); ++i) bits |= d->data[i];
        if (bits) return false;
        at += count;
    }
    return os_ahci_same_v1(index);
}
