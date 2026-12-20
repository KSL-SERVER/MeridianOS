#include <os/arch.h>
#include <os/interrupts.h>
#include <os/log.h>
#include <os/pci.h>
#include <os/virtio_blk.h>

/* QEMU virtio-blk-pci, legacy I/O BAR, MSI-X disabled, queue zero only.
 * Virtio 1.2 §§2.7, 4.1, 5.2 (legacy interface). No general disk probing,
 * interrupt completion, indirect descriptors, offloads or concurrent callers. */
enum {
    PCI_IO = 1, PCI_MASTER = 4, PCI_DISABLE_INTX = 1 << 10,
    HOST_FEATURES = 0, GUEST_FEATURES = 4, QUEUE_PFN = 8, QUEUE_SIZE = 12,
    QUEUE_SELECT = 14, QUEUE_NOTIFY = 16, STATUS = 18, CAPACITY = 20,
    ACK = 1, DRIVER = 2, DRIVER_OK = 4, READY = ACK | DRIVER | DRIVER_OK,
    BLK_F_RO = 1 << 5, BLK_IN = 0, BLK_OUT = 1, BLK_OK = 0,
    DESC_NEXT = 1, DESC_WRITE = 2, NO_INTERRUPT = 1,
    MAX_COUNT = 1024, ALIGN = 4096, SECTORS = 4096, BYTES = 512, MARKER_LBA = 1, TEST_LBA = 2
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

/* Both boot paths pin and identity-map the whole kernel image. Even on
 * timeout, never free a buffer that might still be accessible to the device. */
static _Alignas(ALIGN) uint8_t queue[8 * ALIGN];
static struct available_ring *avail;
static struct used_ring *completed;
static uint16_t count;
static struct request_header header;
static uint8_t sector[BYTES];
static uint8_t status;
static struct os_pci_function pci;
static uint16_t io, previous_command;
static const char *failure;

static bool fail(const char *why) {
    failure = why;
    if (io) {
        os_out8(io + STATUS, 0);
        os_pci_set_command(&pci, previous_command & ~PCI_MASTER);
        io = 0;
    }
    os_log("VIRTIO-BLK: FAIL "); os_log(why); os_log("\n");
    return false;
}

static void identify(const struct os_pci_function *f, void *context) {
    if (f->vendor_id == 0x1af4 && f->device_id == 0x1001 && f->class_code == 1) {
        pci = *f;
        ++*(size_t *)context;
    }
}

/* One request in flight. A release publishes the entire chain before the
 * index, and acquire pairs completion with the device's writes to memory.
 * The two 16-bit indices intentionally wrap, independently of ring slots. */
static bool transfer(uint64_t lba, bool write) {
    if (!io || (lba != TEST_LBA && (write || lba != MARKER_LBA)) ||
        os_in8(io + STATUS) != READY)
        return fail("invalid request or device not ready");

    struct descriptor *desc = (void *)queue;
    header = (struct request_header){write ? BLK_OUT : BLK_IN, 0, lba};
    status = 0xff;
    desc[0] = (struct descriptor){(uintptr_t)&header, sizeof header, DESC_NEXT, 1};
    desc[1] = (struct descriptor){(uintptr_t)sector, BYTES,
                                      DESC_NEXT | (write ? 0 : DESC_WRITE), 2};
    desc[2] = (struct descriptor){(uintptr_t)&status, 1, DESC_WRITE, 0};
    const uint16_t old = avail->index, next = (uint16_t)(old + 1);
    const unsigned slot = old % count;
    avail->ring[slot] = 0;
    __atomic_store_n(&avail->index, next, __ATOMIC_RELEASE);
    os_out16(io + QUEUE_NOTIFY, 0);

    const uint64_t start = os_ticks();
    uint16_t used;
    while ((used = __atomic_load_n(&completed->index, __ATOMIC_ACQUIRE)) == old) {
        if (os_ticks() - start >= 2 * OS_TICKS_PER_SECOND)
            return fail("request timed out");
        __asm__ volatile("pause");
    }
    if (used != next || completed->ring[slot].id != 0 ||
        completed->ring[slot].length != (write ? 1 : BYTES + 1) || status != BLK_OK)
        return fail("invalid completion or I/O error");
    return true;
}

static bool check_fixture(void) {
    static const uint8_t marker[BYTES] = "MERIDIAN_VIRTIO_BLK_TEST_V1";
    if (os_in32(io + CAPACITY) != SECTORS || os_in32(io + CAPACITY + 4) != 0)
        return fail("expected a 2 MiB test disk");
    if (!transfer(MARKER_LBA, false))
        return false;
    for (size_t i = 0; i < BYTES; ++i)
        if (sector[i] != marker[i])
            return fail("test disk marker mismatch");
    return true;
}

bool os_virtio_blk_init(void) {
    static bool probed;
    if (probed)
        return io != 0; // A failed queue remains quarantined until reboot.
    probed = true;
    size_t matches = 0;
    os_pci_walk(identify, &matches);
    if (matches != 1)
        return fail("expected one legacy virtio-blk device");
    const uint32_t bar = os_pci_read32(&pci, 0x10);
    if ((bar & 3) != 1 || bar < 0x1000 || bar > 0xffe1 ||
        (os_pci_read32(&pci, 8) & 0xff) != 0 || (os_pci_read32(&pci, 0x2c) >> 16) != 2)
        return fail("unsupported PCI function or I/O BAR");
    const uintptr_t base = (uintptr_t)&queue;
    if ((base & 4095) || (base >> 12) > UINT32_MAX)
        return fail("queue outside legacy DMA range");

    previous_command = (uint16_t)os_pci_read32(&pci, 4);
    const uint16_t command = previous_command | PCI_IO | PCI_DISABLE_INTX;
    os_pci_set_command(&pci, command & ~PCI_MASTER);
    io = (uint16_t)(bar & ~3u);
    os_out8(io + STATUS, 0); // Drop any firmware queue before enabling DMA.
    const uint64_t start = os_ticks();
    while (os_in8(io + STATUS) != 0)
        if (os_ticks() - start >= OS_TICKS_PER_SECOND)
            return fail("reset timed out");

    os_out8(io + STATUS, ACK);
    os_out8(io + STATUS, ACK | DRIVER);
    if (os_in32(io + HOST_FEATURES) & BLK_F_RO)
        return fail("read-only disk");
    os_out32(io + GUEST_FEATURES, 0); // No FEATURES_OK step in legacy operation.
    os_out16(io + QUEUE_SELECT, 0);
    // Legacy queue size is read-only. Some QEMU releases expose a larger
    // ring than the requested backend queue-size; always use the guest value.
    count = os_in16(io + QUEUE_SIZE);
    if (count < 3 || count > MAX_COUNT || (count & (count - 1)) ||
        os_in32(io + QUEUE_PFN) != 0)
        return fail("unsupported or busy queue");
    const size_t available_at = sizeof(struct descriptor) * count;
    // Both rings have two 16-bit control words and a trailing event field.
    const size_t avail_end = available_at + 6 + 2 * count;
    const size_t used_at = (avail_end + ALIGN - 1) & ~(size_t)(ALIGN - 1);
    if (used_at + 6 + 8 * count > sizeof queue)
        return fail("queue layout exceeds DMA buffer");
    avail = (void *)(queue + available_at);
    completed = (void *)(queue + used_at);
    avail->flags = NO_INTERRUPT;
    os_out32(io + QUEUE_PFN, (uint32_t)(base >> 12));
    if (os_in32(io + QUEUE_PFN) != (base >> 12))
        return fail("queue address rejected");
    os_pci_set_command(&pci, command | PCI_MASTER);
    os_out8(io + STATUS, READY);
    if (!check_fixture())
        return false;
    os_log("VIRTIO-BLK: ready sectors=4096 queue="); os_log_uint(count); os_log("\n");
    return true;
}

static bool test_disk(void) {
    if (!check_fixture() || !transfer(TEST_LBA, false))
        return false;

    uint8_t original[BYTES];
    for (size_t i = 0; i < BYTES; ++i) {
        original[i] = sector[i];
        sector[i] ^= 0xff;
    }
    if (!transfer(TEST_LBA, true))
        return false;
    /* Clear the DMA buffer to the opposite pattern before each readback.
     * A stale write buffer must never be mistaken for data from the disk. */
    for (size_t i = 0; i < BYTES; ++i)
        sector[i] = original[i];
    if (!transfer(TEST_LBA, false))
        return false;
    bool matched = true;
    for (size_t i = 0; i < BYTES; ++i) {
        if (sector[i] != (uint8_t)~original[i])
            matched = false;
        sector[i] = original[i];
    }
    // Restore even after a comparison mismatch, but never reuse a faulty queue.
    if (!transfer(TEST_LBA, true))
        return false;
    for (size_t i = 0; i < BYTES; ++i)
        sector[i] = (uint8_t)~original[i];
    if (!transfer(TEST_LBA, false))
        return false;
    for (size_t i = 0; i < BYTES; ++i)
        if (sector[i] != original[i])
            return fail("restore mismatch");
    if (!matched)
        return fail("readback mismatch; original restored");
    return true;
}

bool os_virtio_blk_test(const char **error) {
    // Any failure quarantines the device until reboot. Keep the original
    // diagnosis available to a later caller without reissuing I/O.
    const bool ok = io && test_disk();
    if (error) *error = ok ? NULL : (failure ? failure : "test disk unavailable");
    return ok;
}
