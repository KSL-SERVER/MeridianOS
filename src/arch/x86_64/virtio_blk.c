#include <os/arch.h>
#include <os/disk_layout.h>
#include <os/dma.h>
#include <os/iommu.h>
#include <os/interrupts.h>
#include <os/install_io.h>
#include <os/locale.h>
#include <os/shell_modules.h>
#include <os/log.h>
#include <os/pci_io.h>
#include <os/partuuid.h>
#if OS_INSTALLED_PAIR_ADMISSION && OS_INSTALLED_PAIR_REVIEW != 1
#error "queue admission requires the isolated dual-source review"
#endif
#if OS_INSTALLED_PAIR_REVIEW
#include "../../boot/installed/pair.h"
#include <os/scheduler.h>
#endif
#if OS_INSTALLED_PAIR_SYSTEM && (OS_INSTALLED_PAIR_SYSTEM != 1 || OS_INSTALLED_PAIR_ENTRY != 1)
#error "paired system inspection requires the isolated pair entry"
#endif
#if OS_INSTALLED_PAIR_ENTRY && (OS_INSTALLED_PAIR_ENTRY != 1 || OS_INSTALLED_PAIR_WATCH != 1 || \
    OS_INSTALLED_SELECTION != 1 || OS_EXT4_PROBE != 1 || OS_INSTALLED_FIRST || OS_INSTALLED_OUTPUT || \
    OS_INSTALLED_AUTHORITY || OS_INSTALLED_COMMAND || OS_INSTALLED_LOGIN_FILES)
#error "pair preflight requires the isolated read-only observation driver"
#endif
#if OS_INSTALLED_PAIR_WATCH && (OS_INSTALLED_PAIR_WATCH != 1 || !OS_INSTALLED_SELECTION || \
                                  defined(OS_LIVE_MEDIA) || OS_INSTALLED_FIRST)
#error "pair observation requires the read-only installed driver"
#endif
#if OS_INSTALLED_SELECTION
#include <os/installed_selection.h>
#endif
#include <os/fat32_diag.h>
#include <os/ext4_dir_diag.h>
#include <os/virtio_blk.h>
#if OS_AHCI
#include <os/ahci.h>
#endif

#include "block_geometry.h"
#if OS_MBR_CHAIN_DIAG || OS_GPT_COPY_DIAG || OS_INSTALLED_MOUNT_TRACE
#include <os/scheduler.h>
#endif
#if OS_MBR_CHAIN_DIAG
#include "mbr_chain.h"
#endif
#if OS_GPT_COPY_DIAG
#include "gpt_copy_diag.h"
#endif

_Static_assert(sizeof(struct os_install_disk_v1) == 32, "inventory v1 stride");

/* QEMU virtio-blk-pci, legacy I/O BAR, MSI-X disabled, queue zero only.
 * Virtio 1.2 §§2.7, 4.1, 5.2 (legacy interface). Bounded device inventory,
 * individual pinned queues, one synchronous caller on the BSP. No hotplug,
 * interrupt completion, indirect descriptors, or offloads. */
enum {
    PCI_IO = 1, PCI_MASTER = 4, PCI_DISABLE_INTX = 1 << 10,
    HOST_FEATURES = 0, GUEST_FEATURES = 4, QUEUE_PFN = 8, QUEUE_SIZE = 12,
    QUEUE_SELECT = 14, QUEUE_NOTIFY = 16, STATUS = 18, CAPACITY = 20,
    ACK = 1, DRIVER = 2, DRIVER_OK = 4, READY = ACK | DRIVER | DRIVER_OK,
    BLK_F_RO = 1 << 5, BLK_F_FLUSH = 1 << 9, BLK_IN = 0, BLK_OUT = 1, BLK_FLUSH = 4, BLK_OK = 0,
    DESC_NEXT = 1, DESC_WRITE = 2, NO_INTERRUPT = 1,
    MAX_COUNT = 1024, ALIGN = 4096, SECTORS = 4096, BYTES = 512, MARKER_LBA = 1, TEST_LBA = 2,
    DEMO_LANGUAGE = 3, TARGET_MARKER = 34, TARGET_LANGUAGE = 35, SCAN_SECTORS = 64
};

/* These three views overlay one byte buffer at device-selected offsets.
 * The descriptor table and used ring are each page-aligned; the available
 * ring begins immediately after the 16-byte descriptors. */
struct __attribute__((may_alias)) descriptor {
    uint64_t address;
    uint32_t length;
    uint16_t flags, next;
};

struct __attribute__((may_alias)) available_ring {
    uint16_t flags, index, ring[];
};

struct __attribute__((may_alias)) used_ring {
    uint16_t flags, index;
    struct { uint32_t id, length; } ring[];
};

struct request_header {
    uint32_t type, reserved;
    uint64_t sector;
};

_Static_assert(sizeof(struct request_header) == 16, "virtio-blk request ABI");
_Static_assert(sizeof(struct descriptor) == 16, "descriptor ABI");
_Static_assert(offsetof(struct available_ring, ring) == 4, "available ring ABI");
_Static_assert(offsetof(struct used_ring, ring) == 4, "used ring ABI");

/* Control is shared for the queue lifetime. Keep the driver's state,
 * software staging data and handles outside the DMA area. */
struct virtio_control {
    uint8_t queue[8 * ALIGN];
    struct request_header header;
    uint8_t status;
};
_Static_assert(offsetof(struct virtio_control, queue) == 0, "queue PFN must be first");
_Static_assert(sizeof(struct os_dma_device_v1) == 16 &&
               sizeof(struct os_dma_buffer_v1) == 24 &&
               sizeof(struct os_dma_mapping_v1) == 32, "DMA v1 ABI");

enum disk_kind { UNRECOGNIZED, DEMO, TARGET, INSTALLED, BLANK, PROTECTED };
struct drive {
    struct os_pci_io_lease_v1 ports;
    struct os_dma_device_v1 dma;
    struct os_dma_buffer_v1 control, payload;
    struct os_dma_mapping_v1 ring;
    struct virtio_control *shared;
    struct available_ring *avail;
    struct used_ring *completed;
    uint8_t sector[BYTES * SCAN_SECTORS];
    struct os_pci_function pci;
    const char *failure;
    enum disk_kind kind;
    uint32_t capacity, features, bar, subsystem, revision, epoch;
    uint64_t reported_sectors, identity;
    uint16_t count, io, previous_command;
    uint8_t type, state, port, sata_index;
    bool installing, data_ready, supports_flush, replacing;
    bool boot_config, boot_ready; /* Only the original config/negotiation sample. */
#if OS_SHELL_INSTALLER
    bool snapshot_valid;
    uint32_t snapshot[4];
#endif
};
#if OS_INSTALLED_PAIR_WATCH
/* Only pin successful queue lifetimes; never export the actual tokens.
 * A new activation always gets a fresh stamp, even at the same BDF. */
struct pair_pin { uint64_t ports, device, mapping, generation; };
static struct pair_pin pair_pins[OS_INSTALL_DISK_LIMIT];
static uint64_t pair_serial = UINT64_C(0x100000000);
static void pin_pair_queue(unsigned i, const struct drive *d) {
    if (i >= OS_INSTALL_DISK_LIMIT) return;
    pair_pins[i] = (struct pair_pin){0};
    if (pair_serial == UINT64_MAX || !d->ports.token || !d->dma.token || !d->ring.token ||
        d->ports.owner != d || d->dma.owner != d || !d->boot_ready) return;
    pair_pins[i] = (struct pair_pin){
        d->ports.token, d->dma.token, d->ring.token, ++pair_serial
    };
}
#endif
static struct drive drives[OS_INSTALL_DISK_LIMIT];
static struct drive *unit, *fixture, *local_disk;
static struct drive *mounted;
static unsigned found;
#if OS_INSTALLED_MOUNT_TRACE
/* Exclusive VFS loan on a single-drive console. 0 = indeterminate,
 * 1 = no NOTIFY, 2 = observed. Never credit a worker, IRQ or other disk. */
enum { OBS_IDLE, OBS_ARMED, OBS_SENT, OBS_UNKNOWN };
static uint8_t observation;
static bool trace_context(void) {
    return found == 1 && os_scheduler_service_context_v1();
}
uint8_t os_installed_mount_window_v1(bool enter) {
    const uint8_t before = __atomic_load_n(&observation, __ATOMIC_RELAXED);
    const bool eligible = trace_context();
    const uint8_t next = !enter ? OBS_IDLE : eligible ? OBS_ARMED : OBS_UNKNOWN;
    __atomic_store_n(&observation, next, __ATOMIC_RELAXED);
    return !enter && eligible && (before == OBS_ARMED || before == OBS_SENT) ? before : 0;
}
#endif

#if OS_INSTALLED_PAIR_ADMISSION
/* Only the controller owner can guarantee actual media exclusion.
 * This bracket pins the activated queues, NOT the physical disks. */
_Static_assert(sizeof(struct os_pair_routes_v1) == 32 &&
               sizeof(struct os_pair_stamps_v1) == 32, "pair admission ABI");
enum admission_phase { UNUSED, STARTING, ENROLLING, CLAIMING, CONFIRMING, ADMITTED, RETIRED };
static struct {
    enum admission_phase phase;
    struct os_pair_routes_v1 routes;
    struct os_pair_stamps_v1 stamps;
    const void *enrollment, *custody;
} admission;

bool os_disk_pair_retire_v1(void) {
    const bool complete = admission.phase == ADMITTED;
    // Never reuse a published queue or unmap potentially active DMA.
    // Only withdraw the admission and its borrowed source identities.
    admission.phase = RETIRED;
    admission.routes = (struct os_pair_routes_v1){0};
    admission.stamps = (struct os_pair_stamps_v1){0};
    admission.enrollment = admission.custody = NULL;
    return complete;
}

static bool refuse_admission(void) {
    os_disk_pair_retire_v1();
    return false;
}

static uint64_t pair_route(const struct drive *d) {
    const struct os_pci_function *f = &d->pci;
    return 0x10000u | (uint32_t)f->bus << 8 | (uint32_t)f->device << 3 | f->function;
}

static bool expected_routes(void) {
    const uint64_t a = pair_route(&drives[0]), b = pair_route(&drives[1]);
    const uint64_t s = admission.routes.system.route, h = admission.routes.home.route;
    return a != b && ((a == s && b == h) || (a == h && b == s));
}

static bool capture_queue(unsigned i, bool ro) {
    const struct os_pair_route_v1 *r = ro ? &admission.routes.system : &admission.routes.home;
    struct os_pair_stamp_v1 *s = ro ? &admission.stamps.system : &admission.stamps.home;
    if (admission.phase != STARTING || s->identity || r->route != pair_route(unit) ||
        r->sectors != unit->capacity || r->epoch != unit->epoch ||
        !unit->identity || !pair_pins[i].generation) return false;
    // Issued by probe_drive itself, never filled from an inventory,
    // observer result or caller-supplied generation.
    *s = (struct os_pair_stamp_v1){unit->identity, pair_pins[i].generation};
    return true;
}

static bool admitted(void);
#endif
#if OS_VIRTIO_STATE_DIAG
static bool probed;
#endif
#if OS_AHCI
static struct os_ahci_disk_v1 sata[OS_INSTALL_DISK_LIMIT];
#endif

bool os_disk_live_v1(void) {
#ifdef OS_LIVE_MEDIA
    return true;
#else
    return false;
#endif
}

/* The original feature offer is immutable for this binding. Installer
 * state and caller-provided menu snapshots cannot grant write access. */
static bool media_read_only(const struct drive *d) {
    return d->type == OS_INSTALL_DISK_VIRTIO && (d->features & BLK_F_RO);
}

static bool operational(void) {
    return !unit->failure && (unit->io || unit->type == OS_INSTALL_DISK_AHCI);
}

#if OS_SHELL_INSTALLER
static struct drive *transaction;
static bool upgrading, upgrade_uefi;
static uint32_t upgrade_slot;

static bool upgrade_writable_lba(uint32_t lba) {
    if (unit != transaction || !upgrading || !upgrade_slot || !unit->installing ||
        unit->kind != INSTALLED || unit == mounted || unit->data_ready) return false;
    const uint32_t stage = upgrade_slot == OS_UP_CLUSTER_B ? OS_UP_STAGE_B : OS_UP_STAGE_C;
    const uint32_t fat = OS_UP_BOOT + OS_DATA_RESERVED_SECTORS + upgrade_slot / 128;
    const uint32_t file = OS_UP_ROOT + upgrade_slot - 2;
    // Absolute LBAs in the boot volume only. No GPT, DATA, marker,
    // language, original stage/PE, active slot or arbitrary gap writes.
    return (!upgrade_uefi && (!lba || (lba >= stage && lba < stage + 32))) ||
           lba == OS_UP_BOOT + 1 || lba == OS_UP_BOOT + 7 ||
           lba == OS_UP_ROOT + (upgrade_uefi ? 2 : 0) ||
           lba - fat < OS_UP_SLOT_BLOCKS / 128 ||
           lba - (fat + OS_DATA_FAT_SECTORS) < OS_UP_SLOT_BLOCKS / 128 ||
           lba - file < OS_UP_SLOT_BLOCKS;
}
#else
#define upgrade_writable_lba(lba) false
#endif

/* Serialized BSP-only requests. No user-supplied LBA reaches a write.
 * The selected FAT32 service sees only partition-relative data sectors.
 * A management transaction has a separate, short-lived metadata window. */
static uint32_t mount_start;
static bool auto_released;
#if OS_CONFIG_DATA_IMPORT && !defined(OS_LIVE_MEDIA)
static bool auto_installed_data;
#endif
static struct drive *editing;
static uint32_t edit_start;

static bool manager_writable_lba(uint32_t lba) {
    if (unit != editing || unit == mounted || unit->installing ||
        (unit->kind != PROTECTED && unit->kind != BLANK)) return false;
    if (!edit_start) return lba == 0;
    return lba >= edit_start && lba - edit_start <= OS_DATA_ROOT;
}

#if OS_SHELL_FAT32
static struct drive *data_provider(void) {
    /* Only an explicit disk menu mount can publish a volume on Live. */
    if (mounted) return mounted;
    return os_disk_live_v1() || auto_released ? NULL : local_disk;
}
static uint32_t data_start(void) {
    return mounted ? mount_start : OS_DATA_PARTITION_START;
}
static bool data_writable_lba(uint32_t lba) {
    const uint32_t start = data_start();
    return unit == data_provider() && unit->data_ready &&
           (unit->kind == INSTALLED || (unit == mounted && unit->kind == PROTECTED)) &&
           lba >= start + OS_DATA_RESERVED_SECTORS && lba < start + OS_DATA_PARTITION_SECTORS;
}
#else
#define data_writable_lba(lba) false
#endif

/* A failed queue keeps its I/O reservation. Never reset or notify a
 * replacement function through the old port number. */
static bool same_transport(void) {
    const struct os_pci_function *f = &unit->pci;
    return unit->ports.token && unit->ports.owner == unit &&
           (!unit->io || unit->io == (unit->bar & ~31u)) &&
           os_pci_read32(f, 0) == ((uint32_t)f->device_id << 16 | f->vendor_id) &&
           !(os_pci_read32(f, 0x0c) & 0x007f0000u) &&
           os_pci_read32(f, 0x10) == unit->bar && os_pci_read32(f, 0x2c) == unit->subsystem &&
           os_pci_read32(f, 8) == unit->revision;
}

static bool queue_ports(void) {
    return unit->io && same_transport() &&
           (os_pci_read32(&unit->pci, 4) & (PCI_IO | PCI_MASTER)) == (PCI_IO | PCI_MASTER);
}

static bool fail(const char *why) {
    unit->failure = why;
    unit->state = OS_INSTALL_DISK_ERROR;
#if OS_AHCI
    if (unit->type == OS_INSTALL_DISK_AHCI) {
        os_ahci_quarantine_v1(unit->sata_index);
        os_log("AHCI: FAIL "); os_log(why); os_log("\n");
        return false;
    }
#endif
    if (unit->io) {
        // After queue publication, even a reset may be unconfirmed. Never
        // unmap or recycle any of this failed device's buffers this boot.
        if (same_transport()) {
            if (os_pci_read32(&unit->pci, 4) & PCI_IO) os_out8(unit->io + STATUS, 0);
            os_pci_set_command(&unit->pci, unit->previous_command & ~PCI_MASTER);
        }
        unit->io = 0;
    }
    os_log("VIRTIO-BLK: FAIL "); os_log(why); os_log("\n");
    return false;
}

static void identify(const struct os_pci_function *f, void *unused) {
    (void)unused;
    if (f->device_id != 0x1001 && f->device_id != 0x1042) return;
    if (found < OS_INSTALL_DISK_LIMIT) {
        drives[found].pci = *f;
        drives[found].type = f->device_id == 0x1001 ?
            OS_INSTALL_DISK_VIRTIO : OS_INSTALL_DISK_VIRTIO_MODERN;
        drives[found].state = OS_INSTALL_DISK_UNSUPPORTED;
    }
    ++found;
}

#if OS_INSTALLED_SELECTION && OS_INSTALLED_FIRST
/* The private staging and DMA buffers are disjoint. Copy only whole
 * sectors, before mapping or after successful unmap. Fixed-width copies
 * need neither aligned byte arrays nor a wider pointer alias. */
static void copy_payload(void *restrict dst, const void *restrict src, unsigned blocks) {
    _Static_assert(BYTES % sizeof(uint64_t) == 0, "whole sector words");
    uint8_t *to = dst;
    const uint8_t *from = src;
    for (unsigned i = 0; i < blocks * BYTES; i += sizeof(uint64_t)) {
        uint64_t word;
        __builtin_memcpy(&word, from + i, sizeof word);
        __builtin_memcpy(to + i, &word, sizeof word);
    }
}
#endif

/* Both transports use the same bounds, write capabilities, readback and
 * flush policy. Only the platform owns raw device handles. */
#if OS_INSTALLED_PAIR_REVIEW
// No ordinary or discovery client can submit even a read. Only the
// guarded read_sectors call below can enter the transport.
static bool request(uint32_t lba, uint32_t op, unsigned blocks) {
    (void)lba; (void)op; (void)blocks;
    return false;
}

static bool pair_read(uint32_t lba, unsigned blocks) {
    const uint32_t op = BLK_IN;
#else
static bool request(uint32_t lba, uint32_t op, unsigned blocks) {
#endif
#if OS_INSTALLED_SELECTION
    // This deployment stage has no writable clients. Enforce the boundary
    // before either transport can see a write or a flush request.
    if (op != BLK_IN) return false;
#endif
    const bool write = op == BLK_OUT, flush = op == BLK_FLUSH;
    // A policy refusal is not a transport failure. Do not touch ports,
    // mappings, descriptors or the queue; subsequent reads remain valid.
    if (op != BLK_IN && media_read_only(unit)) return false;
    if (!operational() || (op != BLK_IN && !write && !flush) || blocks > SCAN_SECTORS ||
        (!flush && (!blocks || lba >= unit->capacity || blocks > unit->capacity - lba)) ||
        (flush && (!unit->supports_flush || lba || blocks)) ||
        (write && (blocks != 1 ||
            !((!os_disk_live_v1() &&
               ((unit->kind == DEMO && (lba == TEST_LBA || lba == DEMO_LANGUAGE)) ||
                ((unit->kind == TARGET || unit->kind == INSTALLED) && lba == TARGET_LANGUAGE))) ||
              (unit->installing && ((unit->kind == TARGET && lba != TARGET_MARKER) ||
                                     unit->kind == BLANK || (unit->replacing && unit->kind == PROTECTED))) ||
              upgrade_writable_lba(lba) || data_writable_lba(lba) || manager_writable_lba(lba)))))
        return fail("invalid request or device not ready");

#if OS_AHCI
    if (unit->type == OS_INSTALL_DISK_AHCI) {
        const unsigned index = unit->sata_index;
        const bool ok = flush ? os_ahci_flush_v1(index) :
                        write ? os_ahci_write_v1(index, lba, unit->sector) :
                                os_ahci_read_v1(index, lba, blocks, unit->sector);
        return ok || fail("request failed");
    }
#endif
    if (!queue_ports()) return fail("PIO ownership changed");
    if (os_in8(unit->io + STATUS) != READY) return fail("Virtio device not ready");
    /* One request in flight. A release publishes the entire chain before
     * the index, acquire pairs completion with the device's writes. The
     * two 16-bit indices wrap independently of ring slots. */
    struct virtio_control *shared = unit->shared;
    struct descriptor *desc = (void *)shared->queue;
    struct os_dma_mapping_v1 data = {0};
    const unsigned bytes = blocks * BYTES;
    if (!flush) {
        // For reads, preserve the caller's anti-stale readback pattern as
        // well. No caller pointer or driver metadata enters the descriptors.
#if OS_INSTALLED_SELECTION && OS_INSTALLED_FIRST
        copy_payload(unit->payload.cpu, unit->sector, blocks);
#else
        __builtin_memcpy(unit->payload.cpu, unit->sector, bytes);
#endif
        data = os_dma_map_v1(unit->dma, unit->payload, 0, bytes,
                             write ? OS_DMA_TO_DEVICE_V1 : OS_DMA_FROM_DEVICE_V1);
        if (!data.token) return fail("cannot submit DMA payload");
    }
    shared->header = (struct request_header){op, 0, lba};
    shared->status = 0xff;
    desc[0] = (struct descriptor){unit->ring.bus + offsetof(struct virtio_control, header),
                                 sizeof shared->header, DESC_NEXT, flush ? 2 : 1};
    desc[1] = (struct descriptor){data.bus, bytes, DESC_NEXT | (write ? 0 : DESC_WRITE), 2};
    desc[2] = (struct descriptor){unit->ring.bus + offsetof(struct virtio_control, status),
                                 1, DESC_WRITE, 0};
    const uint16_t old = unit->avail->index, next = (uint16_t)(old + 1);
    const unsigned slot = old % unit->count;
    unit->avail->ring[slot] = 0;
    __atomic_store_n(&unit->avail->index, next, __ATOMIC_RELEASE);
    os_out16(unit->io + QUEUE_NOTIFY, 0);

    const uint64_t start = os_ticks();
#if OS_INSTALLED_MOUNT_TRACE
    if (__atomic_load_n(&observation, __ATOMIC_RELAXED) == OBS_ARMED) {
        const bool ours = unit == &drives[0] && trace_context();
        __atomic_store_n(&observation, ours ? OBS_SENT : OBS_UNKNOWN, __ATOMIC_RELAXED);
    }
#endif
    uint16_t used;
    while ((used = __atomic_load_n(&unit->completed->index, __ATOMIC_ACQUIRE)) == old) {
        if (os_ticks() - start >= 2 * OS_TICKS_PER_SECOND)
            return fail("request timed out");
        __asm__ volatile("pause");
    }
    if (used != next || unit->completed->ring[slot].id != 0 ||
        unit->completed->ring[slot].length != ((write || flush) ? 1 : blocks * BYTES + 1) || shared->status != BLK_OK)
        return fail("invalid completion or I/O error");
    if (!flush) {
        if (!os_dma_unmap_v1(unit->dma, unit->payload, data))
            return fail("DMA completion rejected");
#if OS_INSTALLED_SELECTION && OS_INSTALLED_FIRST
        if (!write) copy_payload(unit->sector, unit->payload.cpu, blocks);
#else
        if (!write) __builtin_memcpy(unit->sector, unit->payload.cpu, bytes);
#endif
    }
    return true;
}

static bool transfer(uint32_t lba, bool write) {
    return request(lba, write ? BLK_OUT : BLK_IN, 1);
}

static bool match(const uint8_t *a, const uint8_t *b, size_t bytes) {
    for (size_t i = 0; i < bytes; ++i)
        if (a[i] != b[i]) return false;
    return true;
}

static const uint8_t blank_sector[BYTES], mark64[BYTES] = "MERIDIAN_INSTALL_TARGET_V1",
                     mark128[BYTES] = "MERIDIAN_INSTALL_DATA_TARGET_V1";

static const uint8_t *install_marker(void) {
    return unit->capacity >= OS_INSTALL_DATA_SECTORS ? mark128 : mark64;
}

static bool capacity_ok(void) {
    return unit->reported_sectors == unit->capacity &&
           os_install_capacity_v1(unit->type, unit->reported_sectors);
}

/* Transitional Virtio data-only disks need not have the installer's
 * exact fixture sizes. Keep the existing installer gates unchanged. */
static bool data_capacity(void) {
    return capacity_ok() || (unit->type == OS_INSTALL_DISK_VIRTIO &&
        unit->capacity == unit->reported_sectors && unit->capacity >= OS_INSTALL_SECTORS &&
        unit->capacity <= OS_INSTALL_AHCI_MAX_SECTORS);
}

static bool same_device(void);

static bool marked_target(void) {
    return same_device() && transfer(TARGET_MARKER, false) &&
           match(unit->sector, install_marker(), BYTES);
}

static bool check_fixture(void) {
    static const uint8_t marker[BYTES] = "MERIDIAN_VIRTIO_BLK_TEST_V1";
    if (!queue_ports()) return fail("PIO ownership changed");
    if (os_in32(unit->io + CAPACITY) != SECTORS || os_in32(unit->io + CAPACITY + 4) != 0)
        return fail("expected a 2 MiB test disk");
    if (!transfer(MARKER_LBA, false))
        return false;
    for (size_t i = 0; i < BYTES; ++i)
        if (unit->sector[i] != marker[i])
            return fail("test disk marker mismatch");
    return true;
}

static const char *prepare_dma(void) {
    // Legacy queue PFNs have 32 bits and describe 4 KiB pages. Keep the
    // control block and payload in this same conservative 44-bit window.
    unit->dma = os_dma_open_v1(&unit->pci, unit, 44, OS_DMA_DIRECT_V1);
    if (!unit->dma.token) return "DMA binding rejected";
    unit->control = os_dma_alloc_v1(unit->dma, sizeof(struct virtio_control),
                                   ALIGN, OS_DMA_BIDIRECTIONAL_V1);
    if (unit->control.token) {
        const unsigned direction = media_read_only(unit) ?
            OS_DMA_FROM_DEVICE_V1 : OS_DMA_BIDIRECTIONAL_V1;
        unit->payload = os_dma_alloc_v1(unit->dma, sizeof unit->sector, BYTES, direction);
        if (unit->payload.token) {
            unit->ring = os_dma_map_v1(unit->dma, unit->control, 0, unit->control.bytes,
                                       OS_DMA_BIDIRECTIONAL_V1);
            if (unit->ring.token) {
                unit->shared = unit->control.cpu;
                return NULL;
            }
            (void)os_dma_free_v1(unit->dma, unit->payload);
        }
        (void)os_dma_free_v1(unit->dma, unit->control);
    }
    // Addresses have not been published to the device yet.
    (void)os_dma_close_v1(unit->dma);
    return !unit->control.token ? "DMA queue allocation rejected" :
           !unit->payload.token ? "DMA payload allocation rejected" : "DMA queue mapping rejected";
}

static bool setup_virtio(unsigned index) {
    if (unit->type != OS_INSTALL_DISK_VIRTIO) return false;
    unit->bar = os_pci_read32(&unit->pci, 0x10);
    unit->subsystem = os_pci_read32(&unit->pci, 0x2c);
    unit->revision = os_pci_read32(&unit->pci, 8);
    unit->ports = os_pci_io_acquire_v1(&unit->pci, unit, 0, unit->bar);
    if (!same_transport()) return fail("PIO window rejected");
    unit->previous_command = (uint16_t)os_pci_read32(&unit->pci, 4);
    const uint16_t command = unit->previous_command | PCI_IO | PCI_DISABLE_INTX;
    os_pci_set_command(&unit->pci, command & ~PCI_MASTER);
    if (!same_transport() || (os_pci_read32(&unit->pci, 4) & (PCI_IO | PCI_MASTER)) != PCI_IO)
        return fail("PIO activation rejected");
    unit->io = (uint16_t)(unit->bar & ~3u);
    os_out8(unit->io + STATUS, 0); // Drop any firmware queue before enabling DMA.
    const uint64_t start = os_ticks();
    while (os_in8(unit->io + STATUS) != 0)
        if (os_ticks() - start >= OS_TICKS_PER_SECOND)
            return fail("reset timed out");

    os_out8(unit->io + STATUS, ACK);
    os_out8(unit->io + STATUS, ACK | DRIVER);
    unit->features = os_in32(unit->io + HOST_FEATURES);
    unit->capacity = os_in32(unit->io + CAPACITY);
    unit->reported_sectors = unit->capacity | (uint64_t)os_in32(unit->io + CAPACITY + 4) << 32;
    unit->boot_config = true;
    const bool readonly = media_read_only(unit);
    if (unit->reported_sectors != unit->capacity || (readonly && !data_capacity())) {
        (void)fail(readonly ? "read-only disk" : "unsupported disk size");
        unit->state = readonly ? OS_INSTALL_DISK_READONLY : OS_INSTALL_DISK_UNSUPPORTED;
        return false;
    }
    // Virtio §5.2.6.1: acknowledge RO if offered. A read-only binding
    // does not negotiate FLUSH, even when offered alongside RO. The
    // legacy interface has no FEATURES_OK step.
    const uint32_t accepted = readonly ? BLK_F_RO : (unit->features & BLK_F_FLUSH);
    unit->supports_flush = accepted == BLK_F_FLUSH;
    os_out32(unit->io + GUEST_FEATURES, accepted);
    os_out16(unit->io + QUEUE_SELECT, 0);
    // Legacy queue size is read-only. Some QEMU releases expose a larger
    // ring than the requested backend queue-size; always use the guest value.
    unit->count = os_in16(unit->io + QUEUE_SIZE);
    if (unit->count < 3 || unit->count > MAX_COUNT || (unit->count & (unit->count - 1)) ||
        os_in32(unit->io + QUEUE_PFN) != 0)
        return fail("unsupported or busy queue");
    const size_t available_at = sizeof(struct descriptor) * unit->count;
    // Both rings have two 16-bit control words and a trailing event field.
    const size_t avail_end = available_at + 6 + 2 * unit->count;
    const size_t used_at = (avail_end + ALIGN - 1) & ~(size_t)(ALIGN - 1);
    if (used_at + 6 + 8 * unit->count > sizeof unit->shared->queue)
        return fail("queue layout exceeds DMA buffer");
    // Some legacy transports re-enable bus mastering during negotiation.
    // The queue is still empty. Reassert the disabled state before claiming
    // any pages; the DMA HAL verifies the live PCI command and identity.
    os_pci_set_command(&unit->pci, command & ~PCI_MASTER);
    const char *error = prepare_dma();
    if (error) return fail(error);
    const uint64_t base = unit->ring.bus;
    unit->avail = (void *)(unit->shared->queue + available_at);
    unit->completed = (void *)(unit->shared->queue + used_at);
    unit->avail->flags = NO_INTERRUPT;
    if (!same_transport() || (os_pci_read32(&unit->pci, 4) & (PCI_IO | PCI_MASTER)) != PCI_IO)
        return fail("PIO ownership changed");
    os_out32(unit->io + QUEUE_PFN, (uint32_t)(base >> 12));
    if (os_in32(unit->io + QUEUE_PFN) != (base >> 12))
        return fail("queue address rejected");
    os_pci_set_command(&unit->pci, command | PCI_MASTER);
    if (!queue_ports()) return fail("DMA activation rejected");
    os_out8(unit->io + STATUS, READY);
    if (!queue_ports() || os_in8(unit->io + STATUS) != READY)
        return fail("DMA activation rejected");
    unit->boot_ready = true;
#if OS_INSTALLED_PAIR_WATCH
    pin_pair_queue(index, unit);
#endif
    os_log("DMA v1: vd"); os_log_uint(index);
    os_log(" coherent direct queue; no IOMMU isolation\n");
    return true;
}

static bool probe_drive(unsigned index) {
    if (unit->type == OS_INSTALL_DISK_VIRTIO) {
        if (!setup_virtio(index)) return false;
    } else if (unit->type != OS_INSTALL_DISK_AHCI) return false;
    uint32_t lo, hi;
    __asm__ volatile("rdtsc" : "=a"(lo), "=d"(hi));
    unit->identity = ((uint64_t)hi << 32 | lo) ^ ((uint64_t)(index + 1) << 48);
#if OS_INSTALLED_PAIR_ADMISSION
    // Correlation within this boot only. RDTSC may repeat; no trust,
    // freshness or secrecy follows from it. Never substitute an ordinal.
    if (!capture_queue(index, media_read_only(unit))) return false;
#else
    if (!unit->identity) unit->identity = index + 1;
#endif
    if (media_read_only(unit)) {
        // Explicit reads only, never a fixture, blank target, settings
        // source or auto-mounted DATA provider. Do not probe for markers.
        unit->state = OS_INSTALL_DISK_READONLY;
        unit->kind = PROTECTED;
        return true;
    }
#if OS_INSTALLED_PAIR_REVIEW
    // Negotiate only. Quarantine every writable candidate until the
    // original two queues match the external Site under both guards.
    // Never classify an installer, fixture or blank target at startup.
    if (!data_capacity() || !unit->supports_flush) return false;
    unit->state = OS_INSTALL_DISK_PROTECTED;
    unit->kind = PROTECTED;
    return true;
#else
    if (data_capacity()) {
        if (!unit->supports_flush) return true;
        if (!transfer(TARGET_MARKER, false)) return false;
        const bool marked = match(unit->sector, install_marker(), BYTES);
        const bool no_marker = match(unit->sector, blank_sector, BYTES);
        if (!transfer(0, false)) return false;
        unit->state = OS_INSTALL_DISK_PROTECTED;
        unit->kind = PROTECTED;
        if (match(unit->sector, blank_sector, BYTES)) {
            /* A marker alone can never grant SATA write access. Only the
             * existing Virtio single-disk fixture supports automated setup. */
            if (marked && capacity_ok() && unit->type == OS_INSTALL_DISK_VIRTIO) unit->kind = TARGET;
            else if (no_marker) {
                unit->kind = BLANK;
                if (capacity_ok()) unit->state = OS_INSTALL_DISK_CANDIDATE;
            }
        } else if (marked && capacity_ok() && unit->sector[510] == 0x55 && unit->sector[511] == 0xaa &&
                   match(unit->sector + 440, (const uint8_t *)"MRDN", 4)) {
            unit->kind = INSTALLED;
        }
        os_log(unit->type == OS_INSTALL_DISK_AHCI ? "AHCI: sd" : "VIRTIO-BLK: vd"); os_log_uint(index);
        switch (unit->kind) {
        case TARGET: os_log(" marked target "); break;
        case INSTALLED: os_log(" installed "); break;
        case BLANK: os_log(" unmarked candidate "); break;
        default: os_log(" protected "); break;
        }
        os_log_uint(unit->capacity / 2048); os_log(" MiB\n");
        return true;
    }
    if (unit->type != OS_INSTALL_DISK_VIRTIO || unit->capacity != SECTORS) return true;
    if (!check_fixture()) return false;
    unit->kind = DEMO;
    unit->state = OS_INSTALL_DISK_PROTECTED;
    os_log("VIRTIO-BLK: ready sectors=4096 queue="); os_log_uint(unit->count); os_log("\n");
    return true;
#endif
}

bool os_disk_init_v1(void) {
#if OS_INSTALLED_PAIR_ADMISSION
    if (admission.phase != STARTING) return false;
#endif
    /* A failed queue remains quarantined for the rest of this boot. */
#if !OS_VIRTIO_STATE_DIAG
    static bool probed;
#endif
    if (probed) return found != 0;
    probed = true;
    if (!os_iommu_query_v1()->direct) {
        os_log("STORAGE: direct DMA blocked; skipping Virtio and SATA probes\n");
        return false;
    }
    const struct os_pci_match_v1 virtio = {
        .fields = OS_PCI_MATCH_VENDOR | OS_PCI_MATCH_CLASS,
        .value = {.vendor_id = 0x1af4, .class_code = 1}
    };
    os_pci_probe_v1(&virtio, identify, NULL);
#if OS_INSTALLED_PAIR_REVIEW
    if (found != 2 || drives[0].type != OS_INSTALL_DISK_VIRTIO ||
        drives[1].type != OS_INSTALL_DISK_VIRTIO) return false;
#if OS_INSTALLED_PAIR_ADMISSION
    // No reset or DMA on an unplanned route.
    if (!expected_routes()) return false;
#endif
#endif
#if OS_AHCI
    /* Append deterministic port order after Virtio to preserve existing vdN
     * ordinals. Disable all writes on inventory overflow, never truncate the
     * caller's view into an apparently safe single-disk setup. */
    const unsigned count = os_ahci_probe_v1(sata, OS_INSTALL_DISK_LIMIT);
    for (unsigned i = 0; i < count && found + i < OS_INSTALL_DISK_LIMIT; ++i) {
        struct drive *d = &drives[found + i];
        d->pci = sata[i].pci;
        d->type = OS_INSTALL_DISK_AHCI;
        d->port = sata[i].port;
        d->sata_index = (uint8_t)i;
        d->state = OS_INSTALL_DISK_UNSUPPORTED;
        d->reported_sectors = sata[i].sectors;
        if (os_install_capacity_v1(d->type, d->reported_sectors)) {
            d->capacity = (uint32_t)d->reported_sectors;
            d->supports_flush = sata[i].supports_flush;
        }
    }
    found += count;
#endif
    if (!found) return false;
    if (found > OS_INSTALL_DISK_LIMIT) {
        os_log("STORAGE: inventory limit; no targets enabled\n");
        return true;
    }
    unsigned demos = 0, locals = 0;
    for (unsigned i = 0; i < found; ++i) {
        unit = &drives[i];
        if (!probe_drive(i)) continue;
        if (unit->kind == DEMO) { fixture = unit; ++demos; }
        if (unit->kind == INSTALLED || unit->kind == TARGET || unit->kind == DEMO) {
            local_disk = unit;
            ++locals;
        }
    }
    // Even the reversible fixture test writes. On Live, disk opens the
    // manager instead; only explicitly requested transactions may write.
    if (os_disk_live_v1() || demos != 1) fixture = NULL;
    if (locals != 1) local_disk = NULL;
#if OS_INSTALLED_SELECTION
    // A legacy fixture, installer marker or language sector never chooses
    // the device in this build, including on an otherwise valid handoff.
    fixture = local_disk = NULL;
#endif
    unit = NULL;
    return true;
}

#if OS_VIRTIO_STATE_DIAG
enum os_virtio_blk_state_v1 os_virtio_blk_state_v1(const struct os_pci_function *f) {
    if (!f || f->class_code != 1 || f->vendor_id != 0x1af4 ||
        (f->device_id != 0x1001 && f->device_id != 0x1042)) return OS_VBLK_NOT_MATCH;
    if (!probed) return OS_VBLK_UNOBSERVED;
    if (!os_iommu_query_v1()->direct) return OS_VBLK_DMA_SKIPPED;
    if (found > OS_INSTALL_DISK_LIMIT) return OS_VBLK_LIMIT;
    for (unsigned i = 0; i < found; ++i) {
        const struct drive *d = &drives[i];
        const struct os_pci_function *p = &d->pci;
        if (f->bus != p->bus || f->device != p->device || f->function != p->function ||
            f->device_id != p->device_id || f->vendor_id != p->vendor_id ||
            f->class_code != p->class_code || f->subclass != p->subclass || f->prog_if != p->prog_if)
            continue;
        if (d->type == OS_INSTALL_DISK_VIRTIO_MODERN) return OS_VBLK_MODERN;
        if (d->type != OS_INSTALL_DISK_VIRTIO) break;
        if (d->boot_ready) return d->failure || !d->io ? OS_VBLK_STOPPED : OS_VBLK_BOUND;
        if (!d->failure) break;
        if (!d->boot_config) return OS_VBLK_REJECT_BEFORE_CONFIG;
        if (d->state == OS_INSTALL_DISK_READONLY) return OS_VBLK_READ_ONLY;
        if (d->reported_sectors != d->capacity) return OS_VBLK_CAPACITY;
        return OS_VBLK_REJECT_CONFIGURED;
    }
    return OS_VBLK_UNOBSERVED;
}
#endif

bool os_virtio_blk_init(void) {
    return os_disk_init_v1();
}

static bool test_disk(void) {
    if (!check_fixture() || !transfer(TEST_LBA, false))
        return false;

    uint8_t original[BYTES];
    for (size_t i = 0; i < BYTES; ++i) {
        original[i] = unit->sector[i];
        unit->sector[i] ^= 0xff;
    }
    if (!transfer(TEST_LBA, true))
        return false;
    /* Clear the DMA buffer to the opposite pattern before each readback.
     * A stale write buffer must never be mistaken for data from the disk. */
    for (size_t i = 0; i < BYTES; ++i)
        unit->sector[i] = original[i];
    if (!transfer(TEST_LBA, false))
        return false;
    bool matched = true;
    for (size_t i = 0; i < BYTES; ++i) {
        if (unit->sector[i] != (uint8_t)~original[i])
            matched = false;
        unit->sector[i] = original[i];
    }
    // Restore even after a comparison mismatch, but never reuse a faulty queue.
    if (!transfer(TEST_LBA, true))
        return false;
    for (size_t i = 0; i < BYTES; ++i)
        unit->sector[i] = (uint8_t)~original[i];
    if (!transfer(TEST_LBA, false))
        return false;
    for (size_t i = 0; i < BYTES; ++i)
        if (unit->sector[i] != original[i])
            return fail("restore mismatch");
    if (!matched)
        return fail("readback mismatch; original restored");
    return true;
}

bool os_virtio_blk_test(const char **error) {
    // A missing diagnostic fixture is unavailable, not an I/O failure.
    if (!fixture || fixture->installing) {
        if (error) *error = NULL;
        return false;
    }
    unit = fixture;
    const bool ok = unit->io && test_disk();
    if (error) *error = ok ? NULL : (unit->failure ? unit->failure : "device not ready");
    return ok;
}

static bool write_verified(uint32_t lba, const uint8_t *data) {
    for (unsigned i = 0; i < BYTES; ++i) unit->sector[i] = data[i];
    if (!transfer(lba, true)) return false;
    for (unsigned i = 0; i < BYTES; ++i) unit->sector[i] ^= 0xff;
    return transfer(lba, false) && (match(unit->sector, data, BYTES) || fail("write verification failed"));
}

/* Quick format: scan only the specified metadata. Keep the dirty mask
 * outside the DMA buffer because each verified write reuses that buffer. */
static bool clear_metadata(uint32_t start, uint32_t count) {
    _Static_assert(SCAN_SECTORS <= 64, "metadata bitmap");
    if (start >= unit->capacity || count > unit->capacity - start) return false;
    for (unsigned base = 0; base < count; base += SCAN_SECTORS) {
        const unsigned left = count - base;
        const unsigned n = left < SCAN_SECTORS ? left : SCAN_SECTORS;
        if (!request(start + base, BLK_IN, n)) return false;
        uint64_t dirty = 0;
        for (unsigned j = 0; j < n; ++j)
            if (!match(unit->sector + j * BYTES, blank_sector, BYTES)) dirty |= UINT64_C(1) << j;
        for (unsigned j = 0; j < n; ++j)
            if ((dirty & (UINT64_C(1) << j)) && !write_verified(start + base + j, blank_sector))
                return false;
    }
    return true;
}

static unsigned language_record(const uint8_t *block) {
    static const uint8_t prefix[16] = "MERIDIAN_LANG_1";
    if (!match(block, prefix, sizeof prefix) || !os_language_valid_v1(block[16]) ||
        block[17] != (uint8_t)~block[16]) return 0;
    for (unsigned i = 18; i < BYTES; ++i)
        if (block[i]) return 0;
    return block[16];
}

static bool recheck_device(bool *changed) {
    *changed = false;
    // Read-only media participate in the complete inventory and bounded
    // partition reads. A writable disk still needs negotiated FLUSH.
    if (!operational() || (!unit->supports_flush && !media_read_only(unit)) ||
        !data_capacity()) return false;
#if OS_AHCI
    if (unit->type == OS_INSTALL_DISK_AHCI)
        return os_ahci_recheck_v1(unit->sata_index, changed) ||
               fail(*changed ? "disk identity changed" : "disk identity read failed");
#endif
    const bool same = queue_ports() &&
           os_in8(unit->io + STATUS) == READY &&
           os_in32(unit->io + QUEUE_PFN) == (unit->ring.bus >> 12) &&
           os_in32(unit->io + HOST_FEATURES) == unit->features &&
           os_in32(unit->io + CAPACITY) == unit->capacity &&
           !os_in32(unit->io + CAPACITY + 4);
    *changed = !same;
    return same;
}

static bool same_device(void) {
    bool changed;
    return recheck_device(&changed);
}

static bool blank_target(bool marked) {
    if (!same_device() || unit->installing ||
        unit->kind != (marked ? TARGET : BLANK)) return false;
#if OS_AHCI
    if (unit->type == OS_INSTALL_DISK_AHCI) {
        /* No marker exemption here. Check every sector in DMA-sized chunks
         * and re-identify the selected port before granting write access. */
        if (marked) return false;
        if (!os_ahci_blank_v1(unit->sata_index)) {
            unit->kind = PROTECTED;
            unit->state = OS_INSTALL_DISK_PROTECTED;
            os_log("AHCI: cannot verify empty disk\n");
            return false;
        }
        return same_device();
    }
#endif
    for (unsigned lba = 0; lba < unit->capacity; lba += SCAN_SECTORS) {
        const unsigned left = unit->capacity - lba;
        const unsigned blocks = left < SCAN_SECTORS ? left : SCAN_SECTORS;
        if (!request(lba, BLK_IN, blocks)) return false;
        for (unsigned i = 0; i < blocks; ++i) {
            const uint8_t *p = unit->sector + i * BYTES;
            if (marked && lba + i == TARGET_MARKER && match(p, install_marker(), BYTES)) continue;
            if (marked && lba + i == TARGET_LANGUAGE && language_record(p)) continue;
            if (!match(p, blank_sector, BYTES) || (marked && lba + i == TARGET_MARKER)) {
                unit->kind = PROTECTED;
                unit->state = OS_INSTALL_DISK_PROTECTED;
                os_log("VIRTIO-BLK: non-empty disk\n");
                return false;
            }
        }
    }
    return same_device();
}

static uint32_t disk_u32(const uint8_t *p) {
    return (uint32_t)p[0] | (uint32_t)p[1] << 8 | (uint32_t)p[2] << 16 | (uint32_t)p[3] << 24;
}

static uint64_t disk_u64(const uint8_t *p) {
    return disk_u32(p) | (uint64_t)disk_u32(p + 4) << 32;
}

static uint32_t gpt_crc(const uint8_t *p, size_t n) {
    uint32_t c = UINT32_MAX;
    while (n--) {
        c ^= *p++;
        for (unsigned b = 0; b < 8; ++b) c = (c >> 1) ^ (c & 1 ? 0xedb88320u : 0u);
    }
    return ~c;
}

/* Recheck the exact supported MBR or both checksummed GPT tables before
 * exposing settings or DATA. A recognizable disk marker is not enough.
 * Only the explicit second FAT32 partition can become a writable volume. */
static bool installed_layout(void) {
    static const uint8_t empty[32 * BYTES];
    static const uint8_t legacy[16] = {
        0x80,32,33,0,0x0c,0xfe,0xff,0xff, 0,8,0,0, 0,0xf0,1,0
    };
    static const uint8_t legacy_data[8] = {0,0xfe,0xff,0xff,0x0c,0xfe,0xff,0xff};
    static const uint8_t protective[8] = {0,0,2,0,0xee,0xfe,0xff,0xff};
    static const uint8_t esp_type[16] = {
        0x28,0x73,0x2a,0xc1,0x1f,0xf8,0xd2,0x11,
        0xba,0x4b,0x00,0xa0,0xc9,0x3e,0xc9,0x3b
    };
    static const uint8_t data_type[16] = {
        0xa2,0xa0,0xd0,0xeb,0xe5,0xb9,0x33,0x44,
        0x87,0xc0,0x68,0xb6,0xb7,0x26,0x99,0xc7
    };
    const bool data = unit->capacity >= OS_INSTALL_DATA_SECTORS;
    if (!transfer(0, false) || !match(unit->sector + 440, (const uint8_t *)"MRDN", 4) ||
        unit->sector[510] != 0x55 || unit->sector[511] != 0xaa)
        return false;
    if (match(unit->sector + 446, legacy, 16)) {
        return !data ? match(unit->sector + 462, empty, 48) :
               match(unit->sector + 462, legacy_data, 8) &&
               disk_u32(unit->sector + 470) == OS_DATA_PARTITION_START &&
               disk_u32(unit->sector + 474) == OS_DATA_PARTITION_SECTORS &&
               match(unit->sector + 478, empty, 32);
    }
    const uint32_t last = unit->capacity - 1;
    if (!match(unit->sector + 446, protective, 8) || disk_u32(unit->sector + 454) != 1 ||
        disk_u32(unit->sector + 458) != last || !match(unit->sector + 462, empty, 48))
        return false;
    uint32_t table_crc = 0;
    uint8_t disk_guid[16];
    for (unsigned backup = 0; backup < 2; ++backup) {
        const uint32_t header_lba = backup ? last : 1, table = backup ? last - 32 : 2;
        if (!transfer(header_lba, false) || !match(unit->sector, (const uint8_t *)"EFI PART", 8) ||
            disk_u32(unit->sector + 8) != 0x10000 || disk_u32(unit->sector + 12) != 92 ||
            disk_u32(unit->sector + 20) || disk_u64(unit->sector + 24) != header_lba ||
            disk_u64(unit->sector + 32) != (backup ? 1 : last) ||
            disk_u64(unit->sector + 40) != 2048 || disk_u64(unit->sector + 48) != last - 33 ||
            disk_u64(unit->sector + 72) != table || disk_u32(unit->sector + 80) != 128 ||
            disk_u32(unit->sector + 84) != 128)
            return false;
        const uint32_t crc = disk_u32(unit->sector + 16);
        for (unsigned i = 16; i < 20; ++i) unit->sector[i] = 0;
        if (gpt_crc(unit->sector, 92) != crc) return false;
        const uint32_t expected = disk_u32(unit->sector + 88);
        if (!backup) {
            table_crc = expected;
            for (unsigned i = 0; i < sizeof disk_guid; ++i) disk_guid[i] = unit->sector[56 + i];
        } else if (table_crc != expected || !match(disk_guid, unit->sector + 56, sizeof disk_guid))
            return false;
        const unsigned used_entries = (data ? 2 : 1) * 128;
        if (!request(table, BLK_IN, 32) || gpt_crc(unit->sector, sizeof empty) != expected ||
            !match(unit->sector, esp_type, sizeof esp_type) ||
            disk_u64(unit->sector + 32) != 2048 || disk_u64(unit->sector + 40) != 129023 ||
            !match(unit->sector + used_entries, empty, sizeof empty - used_entries))
            return false;
        if (data && (!match(unit->sector + 128, data_type, sizeof data_type) ||
            disk_u64(unit->sector + 160) != OS_DATA_PARTITION_START ||
            disk_u64(unit->sector + 168) != OS_DATA_PARTITION_START + OS_DATA_PARTITION_SECTORS - 1))
            return false;
    }
    return true;
}

#if OS_SHELL_FAT32
static bool data_bpb(uint32_t lba, uint32_t start) {
    return transfer(lba, false) && unit->sector[11] == 0 && unit->sector[12] == 2 && unit->sector[13] == 1 &&
           unit->sector[14] == OS_DATA_RESERVED_SECTORS && unit->sector[15] == 0 && unit->sector[16] == 2 &&
           disk_u32(unit->sector + 17) == 0 && unit->sector[21] == 0xf8 && !unit->sector[22] && !unit->sector[23] &&
           disk_u32(unit->sector + 28) == start &&
           disk_u32(unit->sector + 32) == OS_DATA_PARTITION_SECTORS && disk_u32(unit->sector + 36) == OS_DATA_FAT_SECTORS &&
           disk_u32(unit->sector + 40) == 0 && disk_u32(unit->sector + 44) == 2 &&
           disk_u32(unit->sector + 48) == 0x00060001 && !unit->sector[64 + 1] && unit->sector[66] == 0x29 &&
           match(unit->sector + 67, (const uint8_t *)"MRDD", 4) && unit->sector[510] == 0x55 && unit->sector[511] == 0xaa;
}

static bool valid_data_headers(uint32_t start) {
    return data_bpb(start, start) && data_bpb(start + 6, start);
}

static bool data_device(uint64_t *volume_sectors) {
    unit = data_provider();
    if (!unit || !operational() || unit->installing || !unit->supports_flush || !volume_sectors)
        return false;
    if (!unit->data_ready) {
        if (mounted || unit->kind != INSTALLED || unit->capacity < OS_INSTALL_DATA_SECTORS)
            return false;
        unit->data_ready = marked_target() && installed_layout() &&
                           valid_data_headers(OS_DATA_PARTITION_START);
        if (!unit->data_ready) return false;
    }
    *volume_sectors = OS_DATA_PARTITION_SECTORS;
    return true;
}

static bool data_read(uint32_t relative_sector, void *block) {
    unit = data_provider();
    if (!unit || !operational() || !unit->data_ready || unit->installing || !block ||
        relative_sector >= OS_DATA_PARTITION_SECTORS || !transfer(data_start() + relative_sector, false))
        return false;
    uint8_t *out = block;
    for (unsigned i = 0; i < BYTES; ++i) out[i] = unit->sector[i];
    return true;
}

static bool data_write(uint32_t relative_sector, const void *block) {
    unit = data_provider();
    if (!unit || media_read_only(unit) || !operational() || !unit->data_ready ||
        unit->installing || !block || relative_sector < OS_DATA_RESERVED_SECTORS ||
        relative_sector >= OS_DATA_PARTITION_SECTORS)
        return false;
    return write_verified(data_start() + relative_sector, block);
}

static bool data_flush(void) {
    unit = data_provider();
    return unit && !media_read_only(unit) && operational() && unit->data_ready &&
           !unit->installing && request(0, BLK_FLUSH, 0);
}

#if OS_CONFIG_DATA_IMPORT
bool os_data_auto_installed_v1(void) {
#ifdef OS_LIVE_MEDIA
    return false;
#else
    return auto_installed_data && !auto_released && mounted && mounted == local_disk &&
           mount_start == OS_DATA_PARTITION_START && mounted->kind == INSTALLED &&
           mounted->data_ready && !mounted->installing && !mounted->failure;
#endif
}
#endif

const struct os_data_io_v1 *os_data_interface_v1(void) {
    static const struct os_data_io_v1 callbacks = {
        .version = OS_DATA_IO_ABI, .size = sizeof(struct os_data_io_v1),
        .device = data_device, .read = data_read, .write = data_write, .flush = data_flush
    };
    uint64_t ignored;
    return data_device(&ignored) ? &callbacks : NULL;
}
#endif

static bool language_slot(bool writing) {
    // The installer writes its selected language through commit_target()
    // only. A Live lang command cannot grant access to that same sector.
    if (os_disk_live_v1() || !local_disk) return false;
    unit = local_disk;
    if (!operational() || unit->installing || !unit->supports_flush) return false;
    static const uint8_t empty[BYTES];
    if (unit->kind == DEMO)
        return check_fixture() && transfer(0, false) && match(unit->sector, empty, BYTES) &&
               transfer(DEMO_LANGUAGE, false);
    if (!marked_target()) return false;
    if (unit->kind == TARGET && (!writing || blank_target(true))) return transfer(TARGET_LANGUAGE, false);
    return unit->kind == INSTALLED && installed_layout() && transfer(TARGET_LANGUAGE, false);
}

unsigned os_language_load_v1(void) {
    return language_slot(false) ? language_record(unit->sector) : 0;
}

static bool write_language(uint32_t lba, unsigned language) {
    uint8_t block[BYTES] = "MERIDIAN_LANG_1";
    block[16] = (uint8_t)language;
    block[17] = (uint8_t)~language;
    return write_verified(lba, block);
}

bool os_language_save_v1(unsigned language) {
    if (!os_language_valid_v1(language) || !language_slot(true) ||
        (!match(unit->sector, blank_sector, BYTES) && !language_record(unit->sector))) return false;
    return write_language(unit->kind == DEMO ? DEMO_LANGUAGE : TARGET_LANGUAGE, language) &&
           request(0, BLK_FLUSH, 0);
}

#if OS_AHCI
/* A controller may have stopped a sibling port. Never promote a row. */
static uint32_t cached_disk_state(const struct drive *d, uint32_t state) {
    if (d->type == OS_INSTALL_DISK_AHCI &&
        (state == OS_INSTALL_DISK_CANDIDATE || state == OS_INSTALL_DISK_PROTECTED ||
         state == OS_INSTALL_DISK_READONLY) && !os_ahci_cached_online_v1(d->sata_index))
        return OS_INSTALL_DISK_ERROR;
    return state;
}
#endif

/* Keep a single inventory serializer for the installer and the GPT
 * reader in each PE. The Live image also embeds the ordinary PE. */
__attribute__((noinline))
uint32_t os_disk_list_v1(struct os_install_disk_v1 *out, uint32_t limit) {
    if (!out) return 0;
#if OS_SHELL_INSTALLER
    if (transaction) return 0;
#endif
    for (uint32_t i = 0; i < found && i < limit && i < OS_INSTALL_DISK_LIMIT; ++i) {
        const struct drive *d = &drives[i];
        uint32_t state = found > OS_INSTALL_DISK_LIMIT ? OS_INSTALL_DISK_UNSUPPORTED : d->state;
#if OS_AHCI
        state = cached_disk_state(d, state);
#endif
        out[i] = (struct os_install_disk_v1){
            d->reported_sectors, d->identity, i + 1, state,
            d->pci.bus, d->pci.device, d->pci.function, d->type, d->port
        };
    }
    return found;
}

const char *os_disk_model_v1(const struct os_install_disk_v1 *disk) {
#if OS_AHCI
    if (disk && disk->ordinal && disk->ordinal <= found && disk->ordinal <= OS_INSTALL_DISK_LIMIT) {
        const struct drive *d = &drives[disk->ordinal - 1];
        if (d->type == OS_INSTALL_DISK_AHCI && disk->type == d->type &&
            disk->identity == d->identity && disk->port == d->port)
            return sata[d->sata_index].model;
    }
#else
    (void)disk;
#endif
    return NULL;
}

enum os_block_geometry_status_v1 os_disk_geometry_v1(uint32_t ordinal,
                                                     struct os_block_geometry_v1 *out) {
    if (!out || (uintptr_t)out % _Alignof(struct os_block_geometry_v1))
        return OS_BLOCK_GEOMETRY_INVALID;
    *out = (struct os_block_geometry_v1){0};
    enum os_block_geometry_status_v1 status = geometry_slot(ordinal, found);
    if (status != OS_BLOCK_GEOMETRY_OK) return status;
#if OS_SHELL_INSTALLER
    if (transaction) return OS_BLOCK_GEOMETRY_BUSY;
#endif
    if (editing) return OS_BLOCK_GEOMETRY_BUSY;
    const struct drive *d = &drives[ordinal - 1];
    struct os_block_geometry_v1 g = {
        .ordinal = ordinal, .vendor_id = d->pci.vendor_id, .device_id = d->pci.device_id,
        .bus = d->pci.bus, .device = d->pci.device, .function = d->pci.function, .port = d->port,
    };
    uint16_t ata106 = 0;
    if (d->type == OS_INSTALL_DISK_VIRTIO && d->boot_config) {
        g.source = OS_BLOCK_FROM_VIRTIO_LEGACY_V1;
        /* RO is an offer; FLUSH reports negotiated support, not the
         * raw offer. BLK_SIZE and TOPOLOGY are not negotiated. */
        g.known = OS_BLOCK_CAP_READ_ONLY_V1;
        if (media_read_only(d)) g.capabilities |= OS_BLOCK_CAP_READ_ONLY_V1;
        if (d->boot_ready) {
            g.known |= OS_BLOCK_CAP_FLUSH_V1;
            if (d->supports_flush) g.capabilities |= OS_BLOCK_CAP_FLUSH_V1;
        }
#if OS_AHCI
    } else if (d->type == OS_INSTALL_DISK_AHCI && d->reported_sectors) {
        const struct os_ahci_disk_v1 *a = &sata[d->sata_index];
        g.source = OS_BLOCK_FROM_ATA_IDENTIFY_V1;
        ata106 = os_ahci_cached_word106_v1(d->sata_index);
        g.known = OS_BLOCK_CAP_FLUSH_V1;
        if (a->supports_flush) g.capabilities |= OS_BLOCK_CAP_FLUSH_V1;
        if (a->model[0]) {
            for (unsigned i = 0; i < sizeof g.model; ++i) g.model[i] = a->model[i];
            g.known |= OS_BLOCK_KNOWN_MODEL_V1;
        }
#endif
    } else return OS_BLOCK_GEOMETRY_UNSUPPORTED;
    status = geometry_sizes(&g, d->reported_sectors, ata106);
    if (status == OS_BLOCK_GEOMETRY_OK) *out = g;
    return status;
}

#if OS_DISK_INFO
enum os_block_geometry_status_v1 os_disk_endpoint_v1(uint32_t ordinal,
                                                     struct os_block_endpoint_v1 *out) {
    if (!out || (uintptr_t)out % _Alignof(struct os_block_endpoint_v1))
        return OS_BLOCK_GEOMETRY_INVALID;
    *out = (struct os_block_endpoint_v1){0};
    enum os_block_geometry_status_v1 status = geometry_slot(ordinal, found);
    if (status == OS_BLOCK_GEOMETRY_NO_SLOT) out->count = found;
    if (status != OS_BLOCK_GEOMETRY_OK) return status;
#if OS_SHELL_INSTALLER
    if (transaction) return OS_BLOCK_GEOMETRY_BUSY;
#endif
    if (editing) return OS_BLOCK_GEOMETRY_BUSY;
    struct os_install_disk_v1 list[OS_INSTALL_DISK_LIMIT];
    uint32_t count = os_disk_list_v1(list, OS_INSTALL_DISK_LIMIT);
    if (count != found || ordinal > count || count > OS_INSTALL_DISK_LIMIT)
        return OS_BLOCK_GEOMETRY_UNAVAILABLE;
    const struct os_install_disk_v1 *row = &list[ordinal-1];
    const struct drive *d = &drives[ordinal-1];
    struct os_block_geometry_v1 g = {0};
    status = os_disk_geometry_v1(ordinal, &g);
    if (status != OS_BLOCK_GEOMETRY_OK && status != OS_BLOCK_GEOMETRY_UNSUPPORTED)
        return status;
    if (row->ordinal != ordinal || row->identity != d->identity ||
        row->sectors != d->reported_sectors || row->type != d->type ||
        row->bus != d->pci.bus || row->device != d->pci.device ||
        row->function != d->pci.function || row->port != d->port ||
        (status == OS_BLOCK_GEOMETRY_OK &&
         (g.ordinal != ordinal || g.reported_units != row->sectors ||
          g.bus != row->bus || g.device != row->device || g.function != row->function ||
          g.vendor_id != d->pci.vendor_id || g.device_id != d->pci.device_id ||
          !((row->type == OS_INSTALL_DISK_AHCI && g.source == OS_BLOCK_FROM_ATA_IDENTIFY_V1 &&
             g.port == row->port) ||
            (row->type == OS_INSTALL_DISK_VIRTIO && g.source == OS_BLOCK_FROM_VIRTIO_LEGACY_V1)))))
        return OS_BLOCK_GEOMETRY_UNAVAILABLE;
    *out = (struct os_block_endpoint_v1){.disk = *row, .geometry = g,
        .controller_path = os_pci_parent_v1(&d->pci), .count = count};
    return status;
}
#endif

#if OS_SHELL_INSTALLER
static bool os_target_available(void) {
    if (found != 1 || transaction) return false;
    unit = &drives[0];
    return unit->kind == TARGET && !unit->installing && marked_target();
}

static uint64_t os_target_stamp(void) {
    uint32_t lo, hi;
    __asm__ volatile("rdtsc" : "=a"(lo), "=d"(hi));
    return ((uint64_t)hi << 32) | lo;
}

static bool os_target_begin(void) {
    if (!os_target_available() || !blank_target(true)) return false;
    unit->installing = true;
    transaction = unit;
    return true;
}

static bool selection_matches(const struct os_install_disk_v1 *selection) {
    if (transaction || editing || !selection || !selection->ordinal || selection->ordinal > found ||
        found > OS_INSTALL_DISK_LIMIT) return false;
    unit = &drives[selection->ordinal - 1];
    return selection->identity && selection->identity == unit->identity &&
           selection->sectors == unit->reported_sectors && selection->type == unit->type &&
           selection->bus == unit->pci.bus && selection->device == unit->pci.device &&
           selection->function == unit->pci.function && selection->port == unit->port;
}

static bool os_target_begin_selected(const struct os_install_disk_v1 *selection) {
    if (!selection_matches(selection) || !capacity_ok() || unit->state != OS_INSTALL_DISK_CANDIDATE ||
        !blank_target(false)) return false;
    unit->installing = true;
    transaction = unit;
    return true;
}

/* The Live wizard may replace foreign layouts after confirmation. Never
 * infer a safe target just from an empty MBR. Protect project media even
 * if presented as a resized SATA disk, not just as USB or ATAPI. The boot
 * ABI has no arbitrary firmware-to-block-device mapping; these are the
 * formats produced by our build, not a generic hotplug/source detector. */
enum { BOOT_START = 2048, GPT_TAIL = 33 };
static bool reserved_media(const uint8_t *mbr) {
    const uint8_t *marker = mbr + TARGET_MARKER * BYTES;
    const uint8_t *payload = mbr + 33 * BYTES;
    return match(mbr + 440, (const uint8_t *)"MRDN", 4) ||
           match(mbr + 440, (const uint8_t *)"MRDU", 4) ||
           match(mbr + 384, (const uint8_t *)"MERIDIAN_DATA_MBR_V1", 20) ||
           match(marker, (const uint8_t *)"MERIDIAN_INSTALL_", 17) ||
           (mbr[446] == 0x80 && mbr[450] == 0xef &&
            disk_u32(mbr + 454) == BOOT_START && disk_u32(mbr + 458) == 129024) ||
           (mbr[0] == 0xfa && mbr[1] == 0xea && payload[0] == 'M' && payload[1] == 'Z');
}

/* A menu can remain open on another VT. Pin the first accepted layout
 * snapshot for the boot, so a second list cannot refresh an old approval.
 * CRC detects stale layout metadata, not malicious devices. Management
 * mutations also bump epoch; managed volumes are never installer targets. */
static enum os_install_result_v1 inspect_target(bool listing) {
    if (!operational()) return OS_INSTALL_IO_ERROR;
    if (unit->installing || !capacity_ok() || !unit->supports_flush || unit->epoch ||
        unit == local_disk || unit == mounted || unit->data_ready ||
        (unit->kind != PROTECTED && unit->kind != BLANK)) return OS_INSTALL_PROTECTED;
    bool changed;
    if (!recheck_device(&changed)) return changed ? OS_INSTALL_CHANGED : OS_INSTALL_IO_ERROR;
    const uint8_t *p = unit->sector;
    uint32_t sample[4];
    if (!request(0, BLK_IN, TARGET_LANGUAGE + 1)) return OS_INSTALL_IO_ERROR;
    if (reserved_media(p)) return OS_INSTALL_PROTECTED;
    sample[0] = gpt_crc(p, (TARGET_LANGUAGE + 1) * BYTES);
    if (!request(unit->capacity - GPT_TAIL, BLK_IN, GPT_TAIL)) return OS_INSTALL_IO_ERROR;
    sample[1] = gpt_crc(p, GPT_TAIL * BYTES);
    if (!transfer(BOOT_START, false)) return OS_INSTALL_IO_ERROR;
    if (match(p + 3, (const uint8_t *)"MERIDIAN", 8) &&
        match(p + 67, (const uint8_t *)"MRDN", 4)) return OS_INSTALL_PROTECTED;
    sample[2] = gpt_crc(p, BYTES);
    if (!transfer(64, false)) return OS_INSTALL_IO_ERROR; // ISO9660 primary descriptor
    if (match(p + 1, (const uint8_t *)"CD001", 5) &&
        match(p + 40, (const uint8_t *)"MERIDIANOS", 10)) return OS_INSTALL_PROTECTED;
    sample[3] = gpt_crc(p, BYTES);
    if (!unit->snapshot_valid) {
        if (!listing) return OS_INSTALL_CHANGED;
        for (unsigned i = 0; i < 4; ++i) unit->snapshot[i] = sample[i];
        unit->snapshot_valid = true;
    } else {
        for (unsigned i = 0; i < 4; ++i)
            if (sample[i] != unit->snapshot[i]) return OS_INSTALL_CHANGED;
    }
    return OS_INSTALL_OK;
}

static uint32_t os_target_list(struct os_install_disk_v1 *out, uint32_t limit) {
    const uint32_t count = os_disk_list_v1(out, limit);
    if (count > OS_INSTALL_DISK_LIMIT || editing) return count;
    for (uint32_t i = 0; i < count && i < limit; ++i) {
        unit = &drives[i];
#if OS_AHCI
        const uint32_t state = out[i].state = cached_disk_state(unit, out[i].state);
#else
        const uint32_t state = unit->state;
#endif
        if (state != OS_INSTALL_DISK_CANDIDATE && state != OS_INSTALL_DISK_PROTECTED)
            continue;
        const enum os_install_result_v1 status = inspect_target(true);
        out[i].state = status == OS_INSTALL_OK ? OS_INSTALL_DISK_CANDIDATE :
                       status == OS_INSTALL_IO_ERROR ? OS_INSTALL_DISK_ERROR : OS_INSTALL_DISK_PROTECTED;
    }
#if OS_AHCI
    /* A later qualification read can quarantine an earlier sibling. */
    for (uint32_t i = 0; i < count && i < limit; ++i)
        out[i].state = cached_disk_state(&drives[i], out[i].state);
#endif
    return count;
}

static bool readable_metadata(uint32_t start, uint32_t count) {
    while (count) {
        const unsigned n = count < SCAN_SECTORS ? count : SCAN_SECTORS;
        if (!request(start, BLK_IN, n)) return false;
        start += n;
        count -= n;
    }
    return true;
}

static enum os_install_result_v1 os_target_begin_confirmed(const struct os_install_disk_v1 *disk) {
    if (!selection_matches(disk)) return OS_INSTALL_CHANGED;
    if (disk->state != OS_INSTALL_DISK_CANDIDATE) return OS_INSTALL_PROTECTED;
    const enum os_install_result_v1 result = inspect_target(false);
    if (result != OS_INSTALL_OK) return result;
    /* Read before writing, but never require the metadata to be zero.
     * This preflight has a fixed upper bound even on a 64 GiB disk. */
    if (!readable_metadata(BOOT_START, OS_DATA_ROOT + 3) ||
        (unit->capacity >= OS_INSTALL_DATA_SECTORS &&
         !readable_metadata(OS_DATA_PARTITION_START, OS_DATA_ROOT + 1))) return OS_INSTALL_IO_ERROR;
    bool changed;
    if (!recheck_device(&changed)) return changed ? OS_INSTALL_CHANGED : OS_INSTALL_IO_ERROR;
    unit->installing = unit->replacing = true;
    transaction = unit;
    os_log("INSTALL: selected disk revalidated; replacing layout, no blank scan\n");
    return OS_INSTALL_OK;
}

static bool os_target_prepare_confirmed(void) {
    if (!transaction || !transaction->replacing || !transaction->installing) return false;
    unit = transaction;
    /* Unpublish the previous boot records first. Cover both entire GPT
     * arrays (including LBA 33), settings/marker, both FATs, roots and
     * the two EFI directory clusters. Unallocated file data is not wiped. */
    return clear_metadata(0, TARGET_LANGUAGE + 1) &&
           clear_metadata(unit->capacity - GPT_TAIL, GPT_TAIL) &&
           request(0, BLK_FLUSH, 0) &&
           clear_metadata(BOOT_START, OS_DATA_ROOT + 3) &&
           (unit->capacity < OS_INSTALL_DATA_SECTORS ||
            clear_metadata(OS_DATA_PARTITION_START, OS_DATA_ROOT + 1));
}

/* Do not turn an active install into general write access to the gap
 * between the fixed partitions and a large disk's backup GPT. Keep the
 * final boot record, marker and locale private to commit_target(). */
static bool permitted_install_lba(uint32_t lba) {
    const uint32_t last = unit->capacity - 1;
    return (lba >= 1 && lba <= 32) ||
           (lba >= 2048 && lba < OS_INSTALL_SECTORS - 2048) ||
           (unit->capacity >= OS_INSTALL_DATA_SECTORS && lba >= OS_DATA_PARTITION_START &&
            lba < OS_DATA_PARTITION_START + OS_DATA_PARTITION_SECTORS) ||
           lba == last - 32 || lba == last;
}

static bool os_target_write(uint32_t lba, const uint8_t data[BYTES]) {
    if (!transaction || upgrading) return false;
    unit = transaction;
    return unit->installing && operational() && data && permitted_install_lba(lba) &&
           write_verified(lba, data);
}

/* A timeout or failed flush quarantines this drive. Final-flush failure
 * leaves the target indeterminate, not rolled back. Never try a compensating
 * write. Flush the target-only settings and marker before the final MBR. */
static bool commit_target(const uint8_t mbr[BYTES], unsigned language) {
    if (!transaction || upgrading || !mbr) return false;
    unit = transaction;
    if (!unit->installing || !same_device()) return false;
    const bool unmarked = unit->replacing || unit->kind == BLANK;
    if (unmarked) {
        if (!transfer(TARGET_MARKER, false) || !match(unit->sector, blank_sector, BYTES)) return false;
    } else if (!marked_target()) return false;
    if (language) {
        if (!transfer(TARGET_LANGUAGE, false) ||
            (!match(unit->sector, blank_sector, BYTES) && (unmarked || !language_record(unit->sector))) ||
            !write_language(TARGET_LANGUAGE, language)) return false;
    }
    if (unmarked && !write_verified(TARGET_MARKER, install_marker())) return false;
    if (!request(0, BLK_FLUSH, 0) || !write_verified(0, mbr) ||
        !request(0, BLK_FLUSH, 0)) return false;
    unit->installing = unit->replacing = false;
    unit->kind = INSTALLED;
    unit->state = OS_INSTALL_DISK_PROTECTED;
    transaction = NULL;
    return true;
}

static bool os_target_commit(const uint8_t mbr[BYTES]) {
    return commit_target(mbr, 0);
}

static bool os_target_commit_localized(const uint8_t mbr[BYTES], unsigned language) {
    return os_language_valid_v1(language) && commit_target(mbr, language);
}

static void os_target_cancel(void) {
    if (transaction && !upgrading) {
        unit = transaction;
        transaction = NULL;
        unit->installing = unit->replacing = false;
        (void)fail("installation interrupted; check target before use");
    }
}

static uint32_t os_target_capacity(void) {
    return transaction ? transaction->capacity : (found == 1 ? drives[0].capacity : 0);
}

/* An upgrade is not an installation: it cannot prepare/clear the disk,
 * claim foreign media, or rewrite a language setting or the DATA volume. */
static enum os_install_result_v1 os_upgrade_open(const struct os_install_disk_v1 *disk) {
    if (!selection_matches(disk)) return OS_INSTALL_CHANGED;
    if (!capacity_ok() || unit->kind != INSTALLED || unit->state != OS_INSTALL_DISK_PROTECTED ||
        disk->state != unit->state || unit->installing || unit->data_ready || unit == mounted)
        return OS_INSTALL_PROTECTED;
    if (!marked_target() || !installed_layout())
        return operational() ? OS_INSTALL_PROTECTED : OS_INSTALL_IO_ERROR;
    transaction = unit;
    unit->installing = upgrading = true;
    upgrade_slot = 0;
    return OS_INSTALL_OK;
}

static bool os_upgrade_read(uint32_t lba, uint32_t count, uint8_t *data) {
    if (!transaction || !upgrading || !data || !count ||
        lba >= OS_UP_BOOT + OS_DATA_PARTITION_SECTORS ||
        count > OS_UP_BOOT + OS_DATA_PARTITION_SECTORS - lba) return false;
    unit = transaction;
    while (count) {
        const unsigned n = count < SCAN_SECTORS ? count : SCAN_SECTORS;
        if (!request(lba, BLK_IN, n)) return false;
        for (unsigned i = 0; i < n * BYTES; ++i) *data++ = unit->sector[i];
        count -= n;
        lba += n;
    }
    return true;
}

static bool os_upgrade_arm(bool uefi, uint32_t inactive) {
    if (!transaction || !upgrading || upgrade_slot ||
        (inactive != OS_UP_CLUSTER_B && inactive != OS_UP_CLUSTER_C)) return false;
    unit = transaction;
    if (!marked_target() || !installed_layout() || !transfer(0, false) ||
        (unit->sector[450] == 0xee) != uefi) return false;
    upgrade_slot = inactive;
    upgrade_uefi = uefi;
    return true;
}

static bool os_upgrade_write(uint32_t lba, const uint8_t data[BYTES]) {
    if (!transaction || !upgrading || !data) return false;
    unit = transaction;
    if (!operational() || !upgrade_writable_lba(lba)) return false;
    // Legacy commit may only change the MBR boot program.
    if (!lba && (!transfer(0, false) || !match(data + 440, unit->sector + 440, BYTES - 440)))
        return false;
    return write_verified(lba, data);
}

static bool os_upgrade_flush(void) {
    if (!transaction || !upgrading || !upgrade_slot) return false;
    unit = transaction;
    return same_device() && request(0, BLK_FLUSH, 0);
}

static void os_upgrade_close(void) {
    if (!transaction || !upgrading) return;
    if (upgrade_slot) ++transaction->epoch;
    transaction->installing = upgrading = false;
    upgrade_slot = 0;
    transaction = NULL;
}

const struct os_install_io_v1 *os_target_interface_v1(void) {
    static const struct os_install_io_v1 operations = {
        .abi = OS_INSTALL_IO_ABI, .size = sizeof(struct os_install_io_v1),
        .stamp = os_target_stamp, .available = os_target_available,
        .begin = os_target_begin, .write = os_target_write,
        .commit = os_target_commit, .cancel = os_target_cancel, .sectors = os_target_capacity,
        .list = os_target_list, .begin_selected = os_target_begin_selected,
        .commit_localized = os_target_commit_localized,
        .begin_confirmed = os_target_begin_confirmed, .prepare_confirmed = os_target_prepare_confirmed,
        .upgrade_open = os_upgrade_open, .upgrade_read = os_upgrade_read,
        .upgrade_arm = os_upgrade_arm, .upgrade_write = os_upgrade_write,
        .upgrade_flush = os_upgrade_flush, .upgrade_close = os_upgrade_close
    };
    return &operations;
}
#endif

#if OS_INSTALLED_PAIR_SYSTEM
/* This separate driver is never used by ordinary disk management.
 * Bound one complete probe or recheck, including GPT and uncached
 * page confirmation. Initial driver discovery is not a file loan. */
struct pair_window {
    os_pair_held_v1 held;
    const void *owner;
    unsigned remaining;
    bool lost;
};
static struct pair_window *active_window;

static bool still_held(void) {
    struct pair_window *w = active_window;
    if (!w || w->lost) return false;
    w->lost = true;
    if (!w->held(w->owner)) return false;
#if OS_INSTALLED_PAIR_ADMISSION
    if (!admitted()) return false;
#endif
    w->lost = false;
    return true;
}

bool os_disk_installed_pair_step_v1(os_pair_held_v1 held, const void *owner,
                                    os_pair_step_v1 step, void *context) {
    if (active_window || !held || !owner || !step || !context) return false;
    struct pair_window window = {held, owner, 512, false};
    active_window = &window;
    const bool ok = still_held() && step(context) && still_held();
    active_window = NULL;
#if OS_INSTALLED_PAIR_ADMISSION
    if (!ok) return refuse_admission();
#endif
    return ok;
}
#endif

/* Disk manager. Use exactly the installer's BSP queues, device identities,
 * scan, verification and barrier operations. Never give the Shell a handle
 * for unrestricted writes, nor accept a caller-supplied offset for edits. */
static const uint8_t *read_sectors(uint32_t lba, unsigned count) {
#if OS_INSTALLED_PAIR_SYSTEM
    if (!still_held()) return NULL;
    struct pair_window *w = active_window;
    w->lost = true;
    if (!w->remaining) return NULL;
    --w->remaining;
#if OS_INSTALLED_PAIR_REVIEW
    if (!pair_read(lba, count)) return NULL;
#else
    if (!request(lba, BLK_IN, count)) return NULL;
#endif
    w->lost = false;
    return still_held() ? unit->sector : NULL;
#else
    return request(lba, BLK_IN, count) ? unit->sector : NULL;
#endif
}

static bool disk_selected(const struct os_install_disk_v1 *selection) {
    if (editing || !selection || !selection->ordinal || selection->ordinal > found ||
        found > OS_INSTALL_DISK_LIMIT) return false;
#if OS_SHELL_INSTALLER
    if (transaction) return false;
#endif
    unit = &drives[selection->ordinal - 1];
    return !unit->installing && selection->identity && selection->identity == unit->identity &&
           selection->sectors == unit->reported_sectors && selection->type == unit->type &&
           selection->bus == unit->pci.bus && selection->device == unit->pci.device &&
           selection->function == unit->pci.function && selection->port == unit->port &&
           same_device();
}

#if OS_MBR_CHAIN_DIAG
_Static_assert(BYTES == 512 && sizeof(struct os_mbr_report_v1) == 336, "MBR report ABI");

struct mbr_target {
    struct drive *disk;
    uint32_t epoch;
    bool native_media;
};

static const uint8_t *read_mbr_table(void *context, uint32_t lba) {
    struct mbr_target *t = context;
    if (unit != t->disk || t->epoch != unit->epoch || lba >= unit->capacity)
        return NULL;
    const uint8_t *s = read_sectors(lba, 1);
    if (s && !lba &&
        (match(s + 440, (const uint8_t *)"MRDN", 4) ||
         match(s + 440, (const uint8_t *)"MRDU", 4) ||
         match(s + 384, (const uint8_t *)"MERIDIAN_DATA_MBR_V1", 20))) {
        t->native_media = true;
        return NULL;
    }
    return s;
}

enum os_mbr_status_v1 os_disk_mbr_inspect_v1(const struct os_install_disk_v1 *selected,
                                             struct os_mbr_report_v1 *out) {
    if (!out || (uintptr_t)out % _Alignof(struct os_mbr_report_v1)) return OS_MBR_INVALID_V1;
    *out = (struct os_mbr_report_v1){0};
    if (!selected || (uintptr_t)selected % _Alignof(struct os_install_disk_v1) ||
        !selected->ordinal) return OS_MBR_INVALID_V1;
    if (!os_disk_live_v1() || !os_scheduler_service_context_v1() ||
        selected->ordinal > found || found > OS_INSTALL_DISK_LIMIT)
        return OS_MBR_UNAVAILABLE_V1;

    struct drive *const previous = unit, *const dev = &drives[selected->ordinal - 1];
    // Console service is serialized; request polls without yielding, and
    // IRQs and preemptible workers do not call storage. Do not select an
    // installation/managed DATA target or reconfigure any other device.
    if (dev->kind != PROTECTED || dev == local_disk || dev == mounted ||
        dev->data_ready || (dev->type != OS_INSTALL_DISK_VIRTIO && dev->type != OS_INSTALL_DISK_AHCI))
        return OS_MBR_UNAVAILABLE_V1;

    enum os_mbr_status_v1 result = OS_MBR_IDENTITY_V1;
    if (disk_selected(selected)) {
        struct mbr_target target = {dev, dev->epoch, false};
        struct os_mbr_report_v1 report;
        result = os_mbr_scan_v1(dev->capacity, read_mbr_table, &target, &report);
        if (target.native_media) result = OS_MBR_UNSUPPORTED_V1;
        if (result == OS_MBR_OK_V1) {
            if (target.epoch != dev->epoch || !disk_selected(selected))
                result = OS_MBR_IDENTITY_V1;
            else {
                report.ordinal = selected->ordinal;
                report.transport = selected->type;
                *out = report;
            }
        }
    }
    unit = previous;
    return result;
}
#endif

#if OS_GPT_COPY_DIAG
_Static_assert(BYTES == 512 && sizeof(struct os_gpt_copy_report_v1) == 16, "GPT copy ABI");

struct gpt_copy_target {
    struct drive *disk;
    uint32_t epoch;
    bool excluded, invalidated;
};

static const uint8_t *read_gpt_copy_sector(void *context, uint32_t lba) {
    struct gpt_copy_target *t = context;
    if (unit != t->disk || unit->epoch != t->epoch || unit->capacity < 68 ||
        lba >= unit->capacity || (lba > 33 && lba < unit->capacity - 33)) {
        t->invalidated = true;
        return NULL;
    }
    const uint8_t *sector = read_sectors(lba, 1);
    if (sector && !lba &&
        (match(sector + 440, (const uint8_t *)"MRDN", 4) ||
         match(sector + 440, (const uint8_t *)"MRDU", 4) ||
         match(sector + 384, (const uint8_t *)"MERIDIAN_DATA_MBR_V1", 20))) {
        t->excluded = true;
        return NULL;
    }
    return sector;
}

enum os_gpt_copy_status_v1 os_disk_gpt_copy_check_v1(const struct os_install_disk_v1 *selected,
                                                     struct os_gpt_copy_report_v1 *out) {
    if (!out || (uintptr_t)out % _Alignof(struct os_gpt_copy_report_v1)) return OS_GPT_COPY_INVALID_V1;
    *out = (struct os_gpt_copy_report_v1){0};
    if (!selected || (uintptr_t)selected % _Alignof(struct os_install_disk_v1) ||
        !selected->ordinal) return OS_GPT_COPY_INVALID_V1;
    if (!os_disk_live_v1() || !os_scheduler_service_context_v1() ||
        selected->ordinal > found || found > OS_INSTALL_DISK_LIMIT)
        return OS_GPT_COPY_UNAVAILABLE_V1;

    struct drive *const previous = unit, *const dev = &drives[selected->ordinal - 1];
    if (dev->kind != PROTECTED || dev == local_disk || dev == mounted ||
        dev->data_ready || dev->capacity < 68 ||
        (dev->type != OS_INSTALL_DISK_VIRTIO && dev->type != OS_INSTALL_DISK_AHCI))
        return OS_GPT_COPY_UNAVAILABLE_V1;

    enum os_gpt_copy_status_v1 result = OS_GPT_COPY_IDENTITY_V1;
    if (disk_selected(selected)) {
        struct gpt_copy_target target = {.disk = dev, .epoch = dev->epoch};
        struct os_gpt_copy_report_v1 report;
        result = os_gpt_copy_scan_v1(dev->capacity, read_gpt_copy_sector, &target, &report);
        const bool endpoint = target.epoch == dev->epoch && disk_selected(selected);
        if (target.excluded) result = OS_GPT_COPY_UNAVAILABLE_V1;
        else if (target.invalidated) result = OS_GPT_COPY_IDENTITY_V1;
        else if (result == OS_GPT_COPY_IO_V1) {
            // The failed stage is an observation, not certification of any
            // endpoint, header, or peer. The parser discarded all passes.
            *out = report;
        } else if (!endpoint) result = OS_GPT_COPY_IDENTITY_V1;
        else if (result == OS_GPT_COPY_OK_V1) *out = report;
    }
    unit = previous;
    return result;
}
#endif

#if OS_SHELL_TOOLS
_Static_assert(OS_INSTALL_DISK_LIMIT == 4 && OS_PARTUUID_ROWS == 16 &&
               sizeof(struct os_partuuid_row_v1) == 56 && sizeof(struct os_partuuid_report_v1) == 976,
               "PARTUUID diagnostic ABI");

struct inventory_check {
    unsigned sata, virtio;
    bool incomplete;
};

static void check_controller(const struct os_pci_function *f, void *context) {
    if (f->class_code != 1) return;
    struct inventory_check *check = context;
    if (os_pci_parent_v1(f).kind == OS_PCI_UNKNOWN_V1 ||
        os_pci_read32(f, 0) != ((uint32_t)f->device_id << 16 | f->vendor_id) ||
        os_pci_read32(f, 8) >> 8 != (0x010000u | (unsigned)f->subclass << 8 | f->prog_if))
        check->incomplete = true;
    if (f->vendor_id == 0x1af4 && f->device_id == 0x1001) ++check->virtio;
    else if (f->subclass == 6 && f->prog_if == 1) ++check->sata;
    else check->incomplete = true;
}

static bool complete_inventory(const struct os_install_disk_v1 *list, unsigned count) {
    if (!os_iommu_query_v1()->direct || !os_pci_inventory_init_v1()->cached ||
        count != found || count > OS_INSTALL_DISK_LIMIT || editing) return false;
#if OS_SHELL_INSTALLER
    if (transaction) return false;
#endif
    struct inventory_check check = {0};
    os_pci_walk(check_controller, &check);
    if (check.incomplete) return false;
#if OS_AHCI
    if (!os_ahci_inventory_complete_v1(check.sata)) return false;
#else
    if (check.sata) return false;
#endif
    unsigned virtio = 0;
    for (unsigned i = 0; i < count; ++i) {
        if (list[i].ordinal != i + 1 || !disk_selected(&list[i])) return false;
        if (list[i].type == OS_INSTALL_DISK_VIRTIO) ++virtio;
    }
    return virtio == check.virtio;
}

static const uint8_t *read_gpt(unsigned disk, uint32_t lba, unsigned blocks) {
    if (disk >= found || disk >= OS_INSTALL_DISK_LIMIT) return NULL;
    unit = &drives[disk];
    const uint32_t n = unit->capacity;
    if (n < 68 || !((blocks == 1 && (lba <= 1 || lba == n - 1)) ||
                    (blocks == 32 && (lba == 2 || lba == n - 33)))) return NULL;
#if OS_INSTALLED_PAIR_REVIEW
    // Defer the HOME installer marker read to each authorized GPT
    // sample. Require a zero marker and a protective MBR; no fixtures.
    // The ordinary full GPT reader still checks both headers and arrays.
    if (!lba && blocks == 1 && !media_read_only(unit)) {
        const uint8_t *marker = read_sectors(TARGET_MARKER, 1);
        if (!marker || !match(marker, blank_sector, BYTES) || !same_device()) return NULL;
    }
#endif
    return read_sectors(lba, blocks);
}

enum os_partuuid_status_v1 os_disk_partuuid_v1(const char *key, uint32_t length,
                                                struct os_partuuid_report_v1 *out) {
    if (!out || (uintptr_t)out % _Alignof(struct os_partuuid_report_v1))
        return OS_PARTUUID_INVALID;
    *out = (struct os_partuuid_report_v1){0};
    struct os_install_disk_v1 list[OS_INSTALL_DISK_LIMIT] = {0};
    uint32_t capacities[OS_INSTALL_DISK_LIMIT] = {0};
    const unsigned count = os_disk_list_v1(list, OS_INSTALL_DISK_LIMIT);
    if (!complete_inventory(list, count)) return OS_PARTUUID_INCOMPLETE;
    for (unsigned i = 0; i < count; ++i) capacities[i] = drives[i].capacity;
    const enum os_partuuid_status_v1 status =
        os_partuuid_scan_v1(capacities, count, read_gpt, key, length, out);
    if (status != OS_PARTUUID_OK) return status;
    if (!complete_inventory(list, count)) {
        *out = (struct os_partuuid_report_v1){0};
        return OS_PARTUUID_INCOMPLETE;
    }
    for (unsigned i = 0; i < count; ++i) out->transport[i] = list[i].type;
    return OS_PARTUUID_OK;
}

#if OS_FAT32_DIR_DIAG
struct fat32_diag_target {
    const struct os_partuuid_row_v1 *row;
    uint64_t identity;
    uint32_t epoch;
};

static bool fat32_diag_device(const struct fat32_diag_target *t) {
    const struct os_partuuid_row_v1 *p = t->row;
    if (!os_disk_live_v1() || editing || !p->ordinal ||
        p->ordinal > found || p->ordinal > OS_INSTALL_DISK_LIMIT) return false;
#if OS_SHELL_INSTALLER
    if (transaction) return false;
#endif
    unit = &drives[p->ordinal - 1];
    return unit->kind == PROTECTED && unit != mounted && unit != local_disk &&
           !unit->installing && !unit->data_ready &&
           unit->identity == t->identity && unit->epoch == t->epoch &&
           p->first < unit->capacity && p->sectors <= unit->capacity - p->first &&
           same_device();
}

static const uint8_t *read_fat32_diag(void *context, uint32_t sector) {
    const struct fat32_diag_target *t = context;
    if (sector >= t->row->sectors || !fat32_diag_device(t)) return NULL;
    return read_sectors((uint32_t)t->row->first + sector, 1);
}

enum os_fat32_diag_status_v1 os_disk_fat32_root_diag_v1(
    const char *key, uint32_t len, uint32_t serial, struct os_fat32_diag_snapshot_v1 *out) {
    static const uint8_t basic_data[] = {
        0xeb, 0xd0, 0xa0, 0xa2, 0xb9, 0xe5, 0x44, 0x33,
        0x87, 0xc0, 0x68, 0xb6, 0xb7, 0x26, 0x99, 0xc7
    };
    if (!out || (uintptr_t)out % _Alignof(struct os_fat32_diag_snapshot_v1))
        return OS_FAT32_DIAG_INVALID;
    *out = (struct os_fat32_diag_snapshot_v1){0};
    if (!key || len != 36 || !serial) return OS_FAT32_DIAG_INVALID;
    if (!os_disk_live_v1()) return OS_FAT32_DIAG_UNAVAILABLE;
    struct drive *const previous = unit;
    struct os_partuuid_report_v1 before, after;
    const enum os_partuuid_status_v1 found_id = os_disk_partuuid_v1(key, len, &before);
    enum os_fat32_diag_status_v1 status = OS_FAT32_DIAG_IDENTITY;
    if (found_id == OS_PARTUUID_OK && before.shown == 1 &&
        before.total <= OS_PARTUUID_ROWS && before.rows[0].ordinal &&
        before.rows[0].ordinal <= found && before.rows[0].ordinal <= OS_INSTALL_DISK_LIMIT) {
        const struct os_partuuid_row_v1 *p = &before.rows[0];
        const struct drive *dev = &drives[p->ordinal - 1];
        const struct fat32_diag_target t = {p, dev->identity, dev->epoch};
        if (!match(p->type, basic_data, sizeof basic_data)) status = OS_FAT32_DIAG_UNSUPPORTED;
        else if (fat32_diag_device(&t)) {
            const struct os_fat32_diag_view_v1 view = {(void *)&t, read_fat32_diag, (uint32_t)p->sectors};
            status = os_fat32_diag_capture_v1(&view, serial, out);
            if (status == OS_FAT32_DIAG_OK &&
                (os_disk_partuuid_v1(key, len, &after) != OS_PARTUUID_OK ||
                 !match((const uint8_t *)&before, (const uint8_t *)&after, sizeof before) ||
                 !fat32_diag_device(&t))) status = OS_FAT32_DIAG_IDENTITY;
        }
    }
    if (status != OS_FAT32_DIAG_OK) *out = (struct os_fat32_diag_snapshot_v1){0};
    unit = previous;
    return status;
}
#endif

#if OS_EXT4_DIR_DIAG || OS_EXT4_RSC_CHECK || OS_EXT4_JOURNAL_CHECK
bool os_disk_ext4_dir_diag_stamp_v1(struct os_ext4_dir_diag_stamp_v1 *out) {
    if (!out) return false;
    *out = (struct os_ext4_dir_diag_stamp_v1){0};
    if (!os_disk_live_v1() || found != 1 || editing) return false;
#if OS_SHELL_INSTALLER
    if (transaction) return false;
#endif
    const struct drive *dev = &drives[0];
    if (dev->kind != PROTECTED || dev == local_disk || dev == mounted ||
        dev->data_ready || dev->installing || dev->replacing || dev->failure ||
        !dev->identity || !dev->capacity ||
        (dev->type != OS_INSTALL_DISK_VIRTIO && dev->type != OS_INSTALL_DISK_AHCI)) return false;
    *out = (struct os_ext4_dir_diag_stamp_v1){dev->identity, dev->epoch, dev->capacity};
    return true;
}
#endif

#if OS_INSTALLED_PAIR_WATCH
_Static_assert(sizeof(struct os_installed_pair_links_v1) == 80 &&
               offsetof(struct os_installed_pair_link_v1, capabilities) == 32, "pair links v1");
_Static_assert(sizeof(struct os_installed_inventory_v1) == 1072 &&
               offsetof(struct os_installed_inventory_v1, disks) == 976, "pair inventory v1");

/* Only the two existing fixed, active legacy queues. This samples no
 * sectors and cannot negotiate, flush, install or grant a disk lock. */
static bool pair_link(unsigned i, struct os_installed_pair_link_v1 *out) {
    const struct drive *d = &drives[i];
    const struct pair_pin *p = &pair_pins[i];
    const struct os_pci_function *f = &d->pci;
    if (!p->generation || d->type != OS_INSTALL_DISK_VIRTIO || d->port ||
        !d->boot_config || !d->boot_ready || d->kind != PROTECTED || d->failure ||
        d->installing || d->replacing || d->data_ready || !d->identity ||
        f->vendor_id != 0x1af4 || f->device_id != 0x1001 || f->device > 31 || f->function > 7 ||
        d->dma.owner != d || d->ports.owner != d || p->ports != d->ports.token ||
        p->device != d->dma.token || p->mapping != d->ring.token) return false;
    const bool ro = media_read_only(d);
    if (d->state != (ro ? OS_INSTALL_DISK_READONLY : OS_INSTALL_DISK_PROTECTED) ||
        d->supports_flush == ro || (!ro && !(d->features & BLK_F_FLUSH))) return false;
    unit = &drives[i];
    if (!same_device()) return false;
    *out = (struct os_installed_pair_link_v1){
        .route = 0x10000u | (uint32_t)f->bus << 8 | (uint32_t)f->device << 3 | f->function,
        .identity = d->identity, .io_generation = p->generation,
        .epoch = d->epoch, .sectors = d->capacity,
        .capabilities = ro ? OS_BLOCK_CAP_READ_ONLY_V1 : OS_BLOCK_CAP_FLUSH_V1,
    };
    return true;
}

bool os_disk_installed_pair_links_v1(struct os_installed_pair_links_v1 *out) {
    if (!out || (uintptr_t)out % _Alignof(struct os_installed_pair_links_v1)) return false;
    *out = (struct os_installed_pair_links_v1){0};
#if OS_INSTALLED_PAIR_ADMISSION
    if (admission.phase == UNUSED || admission.phase == RETIRED) return false;
#endif
    if (os_disk_live_v1() || found != 2 || fixture || local_disk || mounted || editing) return false;
#if OS_SHELL_INSTALLER
    if (transaction) return false;
#endif
    struct drive *previous = unit;
    struct os_installed_pair_links_v1 snapshot;
    struct os_installed_pair_link_v1 *a = &snapshot.links[0], *b = &snapshot.links[1];
    bool ok = pair_link(0, a) && pair_link(1, b) &&
        a->capabilities != b->capabilities && a->route != b->route &&
        a->identity != b->identity && a->io_generation != b->io_generation;
    unit = previous;
    if (ok) *out = snapshot;
    return ok;
}

#if OS_INSTALLED_PAIR_ADMISSION
static bool current_pair(void) {
    struct os_installed_pair_links_v1 now;
    if (!os_disk_installed_pair_links_v1(&now)) return false;
    for (unsigned i = 0; i < 2; ++i) {
        const struct os_installed_pair_link_v1 *l = &now.links[i];
        const bool ro = l->capabilities == OS_BLOCK_CAP_READ_ONLY_V1;
        const struct os_pair_route_v1 *r = ro ? &admission.routes.system : &admission.routes.home;
        const struct os_pair_stamp_v1 *s = ro ? &admission.stamps.system : &admission.stamps.home;
        if (r->route != l->route || r->sectors != l->sectors || r->epoch != l->epoch ||
            s->identity != l->identity || s->generation != l->io_generation) return false;
    }
    return true;
}

static bool admitted(void) {
    return admission.phase == ADMITTED && current_pair();
}

bool os_disk_pair_admit_v1(const struct os_pair_routes_v1 *routes,
                            const void *enrollment, const void *custody) {
    if (admission.phase != UNUSED || !routes ||
        (uintptr_t)routes % _Alignof(struct os_pair_routes_v1) ||
        !enrollment || !custody || enrollment == custody || !os_scheduler_service_context_v1())
        return refuse_admission();
    admission.phase = STARTING;
    admission.routes = *routes;
    admission.enrollment = enrollment;
    admission.custody = custody;
    if (!os_disk_init_v1() || !current_pair()) return refuse_admission();
    admission.phase = ENROLLING;
    return true;
}

bool os_disk_pair_issue_v1(const void *source, struct os_pair_stamps_v1 *out) {
    if (!out || (uintptr_t)out % _Alignof(struct os_pair_stamps_v1)) return refuse_admission();
    *out = (struct os_pair_stamps_v1){0};
    const bool first = admission.phase == ENROLLING;
    if ((!first && admission.phase != CLAIMING) ||
        source != (first ? admission.enrollment : admission.custody) ||
        !os_scheduler_service_context_v1() || !current_pair()) return refuse_admission();
    *out = admission.stamps;
    admission.phase = first ? CLAIMING : CONFIRMING;
    return true;
}

bool os_disk_pair_confirm_v1(const struct os_pair_stamps_v1 *bound) {
    if (admission.phase != CONFIRMING || !bound ||
        (uintptr_t)bound % _Alignof(struct os_pair_stamps_v1) ||
        bound->system.identity != admission.stamps.system.identity ||
        bound->system.generation != admission.stamps.system.generation ||
        bound->home.identity != admission.stamps.home.identity ||
        bound->home.generation != admission.stamps.home.generation ||
        !os_scheduler_service_context_v1() || !current_pair()) return refuse_admission();
    admission.phase = ADMITTED;
    return true;
}
#elif OS_INSTALLED_PAIR_REVIEW
bool os_disk_pair_prepare_v1(void) {
    struct os_installed_pair_links_v1 links;
    return os_scheduler_service_context_v1() && os_disk_init_v1() &&
           os_disk_installed_pair_links_v1(&links);
}
#endif

bool os_disk_installed_pair_inventory_v1(struct os_installed_inventory_v1 *out) {
    if (!out || (uintptr_t)out % _Alignof(struct os_installed_inventory_v1)) return false;
    *out = (struct os_installed_inventory_v1){0};
    struct os_installed_pair_links_v1 active;
    if (!os_disk_installed_pair_links_v1(&active)) return false;
    struct drive *previous = unit;
    const bool ok = os_disk_installed_inventory_v1(out);
    unit = previous;
    return ok;
}
#endif

#if OS_INSTALLED_SELECTION
bool os_disk_installed_inventory_v1(struct os_installed_inventory_v1 *out) {
    if (!out) return false;
    *out = (struct os_installed_inventory_v1){0};
    if (os_disk_live_v1() || !found || found > OS_INSTALL_DISK_LIMIT ||
        fixture || local_disk || mounted || editing) return false;
    struct os_installed_inventory_v1 sample = {0};
    // Use the same complete controller/device check and two-copy GPT
    // scanner as the partition visitor. Never select from a truncated list.
    if (os_disk_partuuid_v1(NULL, 0, &sample.gpt) != OS_PARTUUID_OK ||
        sample.gpt.count != found || sample.gpt.shown != sample.gpt.total) return false;
    for (unsigned i = 0; i < found; ++i) {
        const struct drive *d = &drives[i];
        if ((d->kind != PROTECTED && d->kind != BLANK) || d->failure ||
            d->installing || d->replacing || d->data_ready || !d->identity ||
            !d->capacity || d->reported_sectors != d->capacity ||
            (d->type != OS_INSTALL_DISK_VIRTIO && d->type != OS_INSTALL_DISK_AHCI)) return false;
        sample.disks[i] = (struct os_installed_drive_v1){
            .identity = d->identity, .epoch = d->epoch, .sectors = d->capacity,
            .bus = d->pci.bus, .device = d->pci.device, .function = d->pci.function,
            .port = d->port, .transport = d->type
        };
    }
    *out = sample;
    return true;
}
#endif

#if OS_EXT4_PROBE
struct partition_set {
    const struct os_partuuid_row_v1 *slot[OS_PARTUUID_ROWS];
    uint32_t count;
};

static const uint8_t *read_partition_block(void *context, uint32_t selector, uint32_t block) {
    const struct partition_set *set = context;
    if (selector >= set->count || (selector && block)) return NULL;
    const struct os_partuuid_row_v1 *p = set->slot[selector];
    if (!p->ordinal || p->ordinal > found || p->ordinal > OS_INSTALL_DISK_LIMIT) return NULL;
    unit = &drives[p->ordinal - 1];
    if (p->first >= unit->capacity || p->sectors > unit->capacity - p->first ||
        block >= p->sectors / 8 || !same_device()) return NULL;
    return read_sectors((uint32_t)p->first + 8 * block, 8);
}

#if OS_INSTALLED_SELECTION && OS_INSTALLED_FIRST
/* Same stack-local partition set as read_partition_block. No peer,
 * writable transport, retained capability or larger DMA buffer. */
static const uint8_t *read_partition_run(void *context, uint32_t block, uint32_t count,
                                          uint32_t *bytes) {
    const struct partition_set *set = context;
    if (!bytes) return NULL;
    *bytes = 0;
    if (!set || !set->count || set->count > OS_PARTUUID_ROWS || !count ||
        count > SCAN_SECTORS / 8 || found != 1) return NULL;
    const struct os_partuuid_row_v1 *p = set->slot[0];
    if (!p || p->ordinal != 1 || block >= p->sectors / 8 ||
        count > p->sectors / 8 - block) return NULL;
    unit = &drives[p->ordinal - 1];
    if (unit->type != OS_INSTALL_DISK_VIRTIO || !media_read_only(unit) ||
        p->first >= unit->capacity || p->sectors > unit->capacity - p->first ||
        !same_device()) return NULL;
    const uint8_t *data = read_sectors((uint32_t)p->first + 8 * block, 8 * count);
    if (!data || !same_device()) return NULL;
    *bytes = 8 * count * BYTES;
    return data;
}

struct run_visit {
    os_installed_run_visit_v1 visit;
    void *result;
};

static void lend_runs(const struct os_partition_view_v1 *view, void *context) {
    struct run_visit *call = context;
    call->visit(view, read_partition_run, call->result);
}

enum os_partuuid_status_v1 os_disk_visit_runs_v1(const char *key, uint32_t length,
                                                 os_installed_run_visit_v1 visit, void *result) {
    if (!visit || !result) return OS_PARTUUID_INVALID;
    struct run_visit call = {visit, result};
    return os_disk_visit_partition_v1(key, length, lend_runs, &call);
}
#endif

/* GPT Linux filesystem data, in the scanner's canonical GUID order. */
static const uint8_t data_type[] = {
    0x0f, 0xc6, 0x3d, 0xaf, 0x84, 0x83, 0x47, 0x72,
    0x8e, 0x79, 0x3d, 0x69, 0xd8, 0x47, 0x7d, 0xe4
};

#if OS_INSTALLED_PAIR_ENTRY
struct pair_loan {
    const struct os_installed_pair_links_v1 *links;
    struct partition_set set;
    bool lost;
};

static bool same_pair(const struct os_installed_pair_links_v1 *links) {
    struct os_installed_pair_links_v1 live;
    return os_disk_installed_pair_links_v1(&live) &&
           match((const uint8_t *)links, (const uint8_t *)&live, sizeof live);
}

/* The links sample neither borrows nor reuses the block I/O buffer. */
static const uint8_t *pair_block(void *context, uint32_t selector, uint32_t block) {
    struct pair_loan *loan = context;
    if (loan->lost) return NULL;
    loan->lost = true;
    if (!same_pair(loan->links)) return NULL;
    const uint8_t *page = read_partition_block(&loan->set, selector, block);
    if (!page || !same_pair(loan->links)) return NULL;
    loan->lost = false;
    return page;
}

static bool same_inventory(const struct os_installed_pair_links_v1 *links,
                           const struct os_installed_inventory_v1 *expected) {
    struct os_installed_inventory_v1 sample;
    return same_pair(links) && os_disk_installed_pair_inventory_v1(&sample) &&
           match((const uint8_t *)expected, (const uint8_t *)&sample, sizeof sample) &&
           same_pair(links);
}

/* Borrow only the exact pair already matched to the external Site.
 * Ordinal is the result of that match, never a boot preference. */
bool os_disk_installed_pair_visit_v1(const struct os_installed_pair_links_v1 *links,
    const struct os_installed_inventory_v1 *inventory, uint32_t ordinal,
    os_partition_visit_v1 visit, void *result) {
    if (!links || (uintptr_t)links % _Alignof(struct os_installed_pair_links_v1) ||
        !inventory || (uintptr_t)inventory % _Alignof(struct os_installed_inventory_v1) ||
        !visit || !result || ordinal < 1 || ordinal > 2 ||
        !same_inventory(links, inventory)) return false;
    const struct os_partuuid_report_v1 *g = &inventory->gpt;
    if (g->count != 2 || g->shown != g->total || g->total < 2 || g->total > 3) return false;
    struct pair_loan loan = {.links = links, .set = {.count = 2}};
    for (uint32_t i = 0; i < g->shown; ++i) {
        const struct os_partuuid_row_v1 *row = &g->rows[i];
        if (!match(row->type, data_type, sizeof data_type)) continue;
        const unsigned index = row->ordinal != ordinal;
        if (loan.set.slot[index] || row->ordinal < 1 || row->ordinal > 2 ||
            !row->sectors || row->sectors > 32768u * 8 || row->sectors % 8) return false;
        loan.set.slot[index] = row;
    }
    if (!loan.set.slot[0] || !loan.set.slot[1]) return false;
    struct drive *previous = unit;
    const struct os_partition_view_v1 view = {
        (uint32_t)loan.set.slot[0]->sectors, 1, &loan, pair_block
    };
    visit(&view, result);
    unit = previous;
    return !loan.lost && same_inventory(links, inventory);
}
#endif

enum os_partuuid_status_v1 os_disk_visit_partition_v1(const char *key, uint32_t length,
                                                      os_partition_visit_v1 visit, void *result) {
    if (!key || length != 36 || !visit || !result) return OS_PARTUUID_INVALID;
    struct os_partuuid_report_v1 check, all;
    enum os_partuuid_status_v1 rc = os_disk_partuuid_v1(key, length, &check);
    if (rc != OS_PARTUUID_OK) return rc;
    if (!match(check.rows[0].type, data_type, sizeof data_type)) return OS_PARTUUID_NOT_DATA;
    rc = os_disk_partuuid_v1(NULL, 0, &all);
    if (rc != OS_PARTUUID_OK) return rc;
    if (all.total != all.shown || all.total != check.total || all.count != check.count ||
        !match(all.transport, check.transport, sizeof all.transport) ||
        !match((const uint8_t *)all.disk_ids, (const uint8_t *)check.disk_ids, sizeof all.disk_ids))
        return OS_PARTUUID_INCOMPLETE;

    struct partition_set set = {.count = 1};
    for (uint32_t i = 0; i < all.shown; ++i) {
        const struct os_partuuid_row_v1 *p = &all.rows[i];
        if (!match(p->type, data_type, sizeof data_type)) continue;
        if (match((const uint8_t *)p, (const uint8_t *)&check.rows[0], sizeof *p)) {
            set.slot[0] = p;
        } else if (set.count < OS_PARTUUID_ROWS) {
            set.slot[set.count++] = p;
        } else return OS_PARTUUID_INCOMPLETE;
    }
    if (!set.slot[0]) return OS_PARTUUID_INCOMPLETE;
    const struct os_partition_view_v1 view = {
        (uint32_t)set.slot[0]->sectors, set.count - 1, &set, read_partition_block
    };
    visit(&view, result);
    rc = os_disk_partuuid_v1(NULL, 0, &check);
    if (rc != OS_PARTUUID_OK) return rc;
    return match((const uint8_t *)&check, (const uint8_t *)&all, sizeof all)
        ? OS_PARTUUID_OK : OS_PARTUUID_INCOMPLETE;
}
#endif
#endif

static bool empty_sector(uint32_t lba) {
    return transfer(lba, false) && match(unit->sector, blank_sector, BYTES);
}

static bool managed_layout(const uint8_t mbr[512], struct os_managed_layout_v1 *layout) {
    return unit->kind == PROTECTED && os_disk_decode_mbr_v1(mbr, unit->capacity, layout) &&
           empty_sector(TARGET_MARKER) && empty_sector(TARGET_LANGUAGE) &&
           empty_sector(1) && empty_sector(unit->capacity - 1);
}

static bool inspect(const struct os_install_disk_v1 *disk, struct os_disk_view_v1 *out,
                    struct os_managed_layout_v1 *layout) {
    if (!disk_selected(disk) || !transfer(0, false)) return false;
    uint8_t mbr[BYTES];
    for (unsigned i = 0; i < BYTES; ++i) mbr[i] = unit->sector[i];
    *out = (struct os_disk_view_v1){
        .disk = *disk, .generation = (uint64_t)unit->epoch << 32 | gpt_crc(mbr, BYTES)
    };
    if (!os_disk_read_table_v1(out, mbr, read_sectors)) return false;
    const bool blank = unit->kind == BLANK && out->table == OS_DISK_TABLE_EMPTY;
    const bool managed = out->table == OS_DISK_TABLE_MBR && managed_layout(mbr, layout);
    if (blank) *layout = (struct os_managed_layout_v1){0};
    const bool writable = OS_SHELL_FAT32 && !media_read_only(unit);
    out->can_create = writable && mounted != unit && (blank || managed) &&
                      layout->used != os_disk_slots_v1(unit->capacity);
#if OS_SHELL_FAT32
    const bool system_data = unit == local_disk && unit->kind == INSTALLED &&
        unit->capacity >= OS_INSTALL_DATA_SECTORS && marked_target() && installed_layout();
#endif
    for (uint32_t i = 0; i < out->count; ++i) {
        struct os_disk_partition_v1 *p = &out->parts[i];
        const uint32_t start = (uint32_t)p->start;
        if (!transfer(start, false)) return false;
        p->fs = os_disk_fs_signature_v1(unit->sector);
        p->mounted = mounted == unit && mount_start == start;
        p->managed = managed && writable;
        // Never expose stale FAT metadata after deleting and recreating a slot.
        if (managed && !(layout->formatted & (1u << (p->number - 1)))) p->fs = OS_DISK_FS_NONE;
#if OS_SHELL_FAT32
        if (writable && (managed || (system_data && start == OS_DATA_PARTITION_START)) &&
            p->fs == OS_DISK_FS_FAT32 && p->sectors == OS_DATA_PARTITION_SECTORS &&
            !mounted && valid_data_headers(start)) p->mountable = true;
#endif
    }
    return operational();
}

bool os_disk_inspect_v1(const struct os_install_disk_v1 *disk, struct os_disk_view_v1 *out) {
    struct os_managed_layout_v1 layout;
    struct os_disk_view_v1 snapshot;
    if (!out) return false;
    const bool ok = inspect(disk, &snapshot, &layout);
    *out = ok ? snapshot : (struct os_disk_view_v1){0};
    return ok;
}

/* Reject stale menus (including another VT creating, removing, mounting
 * or reformatting a partition between confirmation steps). Always resolve
 * LBAs from the fresh, validated view, never from the user's snapshot. */
static bool current(const struct os_disk_view_v1 *view, struct os_disk_view_v1 *fresh,
                    struct os_managed_layout_v1 *layout) {
    // All writable menu operations (including mounting DATA) come here.
    // Reject against the original binding before even a refresh read.
    if (!view || view->disk.ordinal - 1u >= OS_INSTALL_DISK_LIMIT ||
        media_read_only(&drives[view->disk.ordinal - 1u]) ||
        !inspect(&view->disk, fresh, layout) ||
        view->generation != fresh->generation || view->table != fresh->table ||
        view->count != fresh->count || view->truncated || fresh->truncated ||
        view->can_create != fresh->can_create) return false;
    for (uint32_t i = 0; i < fresh->count; ++i) {
        const struct os_disk_partition_v1 *p = &view->parts[i], *q = &fresh->parts[i];
        if (p->number != q->number || p->start != q->start || p->sectors != q->sectors ||
            p->type != q->type || p->fs != q->fs || p->managed != q->managed ||
            p->mounted != q->mounted || p->mountable != q->mountable) return false;
    }
    return true;
}

static const struct os_disk_partition_v1 *partition(const struct os_disk_view_v1 *view, uint32_t number) {
    for (uint32_t i = 0; i < view->count; ++i)
        if (view->parts[i].number == number) return &view->parts[i];
    return NULL;
}

void os_disk_auto_mounted_v1(bool active) {
    if (!os_disk_live_v1() && active && !mounted && !auto_released && local_disk && local_disk->data_ready) {
        mounted = local_disk;
        mount_start = OS_DATA_PARTITION_START;
#if OS_CONFIG_DATA_IMPORT && !defined(OS_LIVE_MEDIA)
        auto_installed_data = true;
#endif
        ++mounted->epoch;
    }
}

bool os_disk_acquire_v1(const struct os_disk_view_v1 *view, uint32_t number) {
    struct os_disk_view_v1 fresh;
    struct os_managed_layout_v1 layout;
    if (mounted || !current(view, &fresh, &layout)) return false;
    const struct os_disk_partition_v1 *p = partition(&fresh, number);
    if (!p || !p->mountable) return false;
    mounted = unit;
    mount_start = (uint32_t)p->start;
    mounted->data_ready = true;
    ++mounted->epoch;
    return true;
}

bool os_disk_matches_v1(const struct os_disk_view_v1 *view, uint32_t number) {
    struct os_disk_view_v1 fresh;
    struct os_managed_layout_v1 layout;
    if (!mounted || !current(view, &fresh, &layout)) return false;
    const struct os_disk_partition_v1 *p = partition(&fresh, number);
    return p && p->mounted;
}

bool os_disk_release_v1(void) {
    if (!mounted) return false;
    // All file mutations already flush synchronously. Never let a callback
    // from a closed volume silently fall through to the boot volume.
    mounted->data_ready = false;
    ++mounted->epoch;
    mounted = NULL;
    mount_start = 0;
    auto_released = true;
#if OS_CONFIG_DATA_IMPORT && !defined(OS_LIVE_MEDIA)
    auto_installed_data = false;
#endif
    return true;
}

/* Mutations are serialized on the BSP. Publish the complete canonical MBR
 * in one sector, verify the readback, then flush. A failed barrier leaves
 * the media indeterminate: fail() quarantines it, never retry elsewhere. */
static bool write_layout(const struct os_managed_layout_v1 *layout, uint32_t expected) {
    uint8_t mbr[BYTES];
    if (!same_device() || !transfer(0, false) || gpt_crc(unit->sector, BYTES) != expected ||
        !layout->serial || (layout->used & ~os_disk_slots_v1(unit->capacity)) ||
        (layout->formatted & ~layout->used)) return false;
    os_disk_encode_mbr_v1(layout, unit->capacity, mbr);
    editing = unit;
    edit_start = 0;
    const bool ok = write_verified(0, mbr) && request(0, BLK_FLUSH, 0);
    editing = NULL;
    if (ok) {
        ++unit->epoch;
        unit->kind = PROTECTED;
        unit->state = OS_INSTALL_DISK_PROTECTED;
    }
    return ok;
}

bool os_disk_create_v1(const struct os_disk_view_v1 *view) {
    struct os_disk_view_v1 fresh;
    struct os_managed_layout_v1 layout;
    if (!current(view, &fresh, &layout) || !fresh.can_create) return false;
    if (fresh.table == OS_DISK_TABLE_EMPTY) {
        if (!blank_target(false)) return false; // Full scan, including tail.
        layout.serial = (uint32_t)unit->identity | 1u;
    }
    const unsigned slots = os_disk_slots_v1(unit->capacity);
    for (unsigned i = 0; i < OS_DISK_PART_LIMIT; ++i) {
        const unsigned bit = 1u << i;
        if ((slots & bit) && !(layout.used & bit)) {
            layout.used |= bit;
            return write_layout(&layout, (uint32_t)fresh.generation);
        }
    }
    return false;
}

bool os_disk_delete_v1(const struct os_disk_view_v1 *view, uint32_t number) {
    struct os_disk_view_v1 fresh;
    struct os_managed_layout_v1 layout;
    if (!current(view, &fresh, &layout) || mounted == unit) return false;
    const struct os_disk_partition_v1 *p = partition(&fresh, number);
    if (!p || !p->managed) return false;
    // Delete the entry, not the underlying bytes. Re-creation always yields
    // an unformatted, inaccessible slot requiring a separate confirmation.
    const unsigned bit = 1u << (number - 1);
    layout.used &= ~bit;
    layout.formatted &= ~bit;
    return write_layout(&layout, (uint32_t)fresh.generation);
}

/* Quick format: erase reserved sectors, both FATs and the root, not file
 * data. For an already blank target avoid thousands of redundant writes. */
static bool format_metadata(uint32_t start) {
    uint8_t boot[BYTES] = {0}, info[BYTES] = {0}, fat[BYTES] = {0};
    os_data_headers_v1(boot, info, start);
    os_data_first_fat_v1(fat);
    if (!clear_metadata(start, OS_DATA_ROOT + 1)) return false;
    return write_verified(start + OS_DATA_RESERVED_SECTORS, fat) &&
           write_verified(start + OS_DATA_RESERVED_SECTORS + OS_DATA_FAT_SECTORS, fat) &&
           write_verified(start + 1, info) && write_verified(start + 7, info) &&
           write_verified(start + 6, boot) && write_verified(start, boot) &&
           request(0, BLK_FLUSH, 0);
}

bool os_disk_format_v1(const struct os_disk_view_v1 *view, uint32_t number) {
    struct os_disk_view_v1 fresh;
    struct os_managed_layout_v1 layout;
    if (!current(view, &fresh, &layout) || mounted == unit) return false;
    const struct os_disk_partition_v1 *p = partition(&fresh, number);
    if (!p || !p->managed) return false;
    const unsigned bit = 1u << (number - 1);
    uint32_t expected = (uint32_t)fresh.generation;
    if (layout.formatted & bit) {
        // Invalidate before reformatting. After a failed write or power loss
        // no incomplete filesystem should be offered as a mountable volume.
        layout.formatted &= ~bit;
        if (!write_layout(&layout, expected)) return false;
        uint8_t mbr[BYTES];
        os_disk_encode_mbr_v1(&layout, unit->capacity, mbr);
        expected = gpt_crc(mbr, BYTES);
    }
    if (!same_device() || !transfer(0, false) || gpt_crc(unit->sector, BYTES) != expected) return false;
    editing = unit;
    edit_start = (uint32_t)p->start;
    const bool ok = format_metadata(edit_start);
    edit_start = 0;
    editing = NULL;
    if (!ok) return false;
    layout.formatted |= bit;
    return write_layout(&layout, expected);
}
