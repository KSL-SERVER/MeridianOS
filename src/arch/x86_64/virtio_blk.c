#include <os/arch.h>
#include <os/data_io.h>
#include <os/interrupts.h>
#include <os/install_io.h>
#include <os/shell_modules.h>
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

/* Both boot paths pin and identity-map the whole kernel image. Even on
 * timeout, never free a buffer that might still be accessible to the device. */
static _Alignas(ALIGN) uint8_t queue[8 * ALIGN];
static struct available_ring *avail;
static struct used_ring *completed;
static uint16_t count;
static struct request_header header;
static uint8_t sector[BYTES * SCAN_SECTORS];
static enum { UNRECOGNIZED, DEMO, TARGET, INSTALLED } kind;
#if OS_SHELL_INSTALLER
static bool installing;
#else
#define installing false
#endif
static uint32_t capacity;
#if OS_SHELL_FAT32
static bool data_ready;
#endif
static bool supports_flush;
static uint8_t status;
static struct os_pci_function pci;
static uint16_t io, previous_command;
static const char *failure;

#if OS_SHELL_FAT32
static bool data_writable_lba(uint32_t lba) {
    return data_ready && kind == INSTALLED && capacity == OS_INSTALL_DATA_SECTORS &&
           lba >= OS_DATA_PARTITION_START + OS_DATA_RESERVED_SECTORS &&
           lba < OS_DATA_PARTITION_START + OS_DATA_PARTITION_SECTORS;
}
#else
#define data_writable_lba(lba) false
#endif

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
static bool request(uint32_t lba, uint32_t op, unsigned blocks) {
    const bool write = op == BLK_OUT, flush = op == BLK_FLUSH;
    if (!io || os_in8(io + STATUS) != READY || blocks > SCAN_SECTORS ||
        (!flush && (!blocks || lba >= capacity || blocks > capacity - lba)) ||
        (flush && (!supports_flush || lba || blocks)) ||
        (write && (blocks != 1 ||
            !((kind == DEMO && (lba == TEST_LBA || lba == DEMO_LANGUAGE)) ||
              ((kind == TARGET || kind == INSTALLED) && lba == TARGET_LANGUAGE) ||
              (kind == TARGET && installing && lba != TARGET_MARKER) || data_writable_lba(lba)))))
        return fail("invalid request or device not ready");

    struct descriptor *desc = (void *)queue;
    header = (struct request_header){op, 0, lba};
    status = 0xff;
    desc[0] = (struct descriptor){(uintptr_t)&header, sizeof header, DESC_NEXT, flush ? 2 : 1};
    desc[1] = (struct descriptor){(uintptr_t)sector, blocks * BYTES,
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
        completed->ring[slot].length != ((write || flush) ? 1 : blocks * BYTES + 1) || status != BLK_OK)
        return fail("invalid completion or I/O error");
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

static bool marked_target(void) {
    static const uint8_t basic[BYTES] = "MERIDIAN_INSTALL_TARGET_V1";
    static const uint8_t data[BYTES] = "MERIDIAN_INSTALL_DATA_TARGET_V1";
    return io && (capacity == OS_INSTALL_SECTORS || capacity == OS_INSTALL_DATA_SECTORS) &&
           os_in32(io + CAPACITY) == capacity && !os_in32(io + CAPACITY + 4) &&
           transfer(TARGET_MARKER, false) &&
           match(sector, capacity == OS_INSTALL_DATA_SECTORS ? data : basic, BYTES);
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
    const uint32_t features = os_in32(io + HOST_FEATURES);
    if (features & BLK_F_RO)
        return fail("read-only disk");
    supports_flush = (features & BLK_F_FLUSH) != 0;
    os_out32(io + GUEST_FEATURES, features & BLK_F_FLUSH); // No FEATURES_OK step in legacy operation.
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
    capacity = os_in32(io + CAPACITY);
    if (capacity == OS_INSTALL_SECTORS || capacity == OS_INSTALL_DATA_SECTORS) {
        if (!supports_flush || !marked_target() || !transfer(0, false))
            return fail("missing target marker or cache flush");
        static const uint8_t empty[BYTES];
        if (match(sector, empty, BYTES))
            kind = TARGET;
        else if (sector[510] == 0x55 && sector[511] == 0xaa &&
                 match(sector + 440, (const uint8_t *)"MRDN", 4))
            kind = INSTALLED;
        else return fail("foreign target boot record");
        os_log(kind == TARGET ? "VIRTIO-BLK: vd0 marked target " : "VIRTIO-BLK: vd0 installed ");
        os_log(capacity == OS_INSTALL_DATA_SECTORS ? "128 MiB\n" : "64 MiB\n");
        return true;
    }
    if (!check_fixture()) return false;
    kind = DEMO;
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
    if (kind != DEMO) {
        if (error) *error = NULL; // No accepted diagnostic disk: not an I/O failure.
        return false;
    }
    const bool ok = io && test_disk();
    if (error) *error = ok ? NULL : (failure ? failure : "device not ready");
    return ok;
}

static bool write_verified(uint32_t lba, const uint8_t *data) {
    for (unsigned i = 0; i < BYTES; ++i) sector[i] = data[i];
    if (!transfer(lba, true)) return false;
    for (unsigned i = 0; i < BYTES; ++i) sector[i] ^= 0xff;
    return transfer(lba, false) && (match(sector, data, BYTES) || fail("write verification failed"));
}

static unsigned language_record(const uint8_t *block) {
    static const uint8_t prefix[16] = "MERIDIAN_LANG_1";
    if (!match(block, prefix, sizeof prefix) || !block[16] || block[16] > 3 ||
        block[17] != (uint8_t)~block[16]) return 0;
    for (unsigned i = 18; i < BYTES; ++i)
        if (block[i]) return 0;
    return block[16];
}

static bool os_target_available(void);

static bool blank_target(void) {
    if (!os_target_available()) return false;
    // Fail closed on ANY data beyond the explicit opt-in marker and setting.
    // Never offer a force/overwrite path, even for a partially installed disk.
    static const uint8_t empty[BYTES];
    _Static_assert(OS_INSTALL_SECTORS % SCAN_SECTORS == 0 &&
                   OS_INSTALL_DATA_SECTORS % SCAN_SECTORS == 0, "whole target scan");
    for (unsigned lba = 0; lba < capacity; lba += SCAN_SECTORS) {
        if (!request(lba, BLK_IN, SCAN_SECTORS)) return false;
        for (unsigned i = 0; i < SCAN_SECTORS; ++i) {
            const uint8_t *p = sector + i * BYTES;
            if (lba + i == TARGET_MARKER) continue;
            if (lba + i == TARGET_LANGUAGE && language_record(p)) continue;
            if (!match(p, empty, BYTES)) return fail("non-empty install target");
        }
    }
    return true;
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
    const bool data = capacity == OS_INSTALL_DATA_SECTORS;
    if (!transfer(0, false) || !match(sector + 440, (const uint8_t *)"MRDN", 4) ||
        sector[510] != 0x55 || sector[511] != 0xaa)
        return false;
    if (match(sector + 446, legacy, 16)) {
        return !data ? match(sector + 462, empty, 48) :
               match(sector + 462, legacy_data, 8) &&
               disk_u32(sector + 470) == OS_DATA_PARTITION_START &&
               disk_u32(sector + 474) == OS_DATA_PARTITION_SECTORS &&
               match(sector + 478, empty, 32);
    }
    const uint32_t last = capacity - 1;
    if (!match(sector + 446, protective, 8) || disk_u32(sector + 454) != 1 ||
        disk_u32(sector + 458) != last || !match(sector + 462, empty, 48))
        return false;
    uint32_t table_crc = 0;
    uint8_t disk_guid[16];
    for (unsigned backup = 0; backup < 2; ++backup) {
        const uint32_t header = backup ? last : 1, table = backup ? last - 32 : 2;
        if (!transfer(header, false) || !match(sector, (const uint8_t *)"EFI PART", 8) ||
            disk_u32(sector + 8) != 0x10000 || disk_u32(sector + 12) != 92 ||
            disk_u32(sector + 20) || disk_u64(sector + 24) != header ||
            disk_u64(sector + 32) != (backup ? 1 : last) ||
            disk_u64(sector + 40) != 2048 || disk_u64(sector + 48) != last - 33 ||
            disk_u64(sector + 72) != table || disk_u32(sector + 80) != 128 ||
            disk_u32(sector + 84) != 128)
            return false;
        const uint32_t crc = disk_u32(sector + 16);
        for (unsigned i = 16; i < 20; ++i) sector[i] = 0;
        if (gpt_crc(sector, 92) != crc) return false;
        const uint32_t expected = disk_u32(sector + 88);
        if (!backup) {
            table_crc = expected;
            for (unsigned i = 0; i < sizeof disk_guid; ++i) disk_guid[i] = sector[56 + i];
        } else if (table_crc != expected || !match(disk_guid, sector + 56, sizeof disk_guid))
            return false;
        const unsigned used_entries = (data ? 2 : 1) * 128;
        if (!request(table, BLK_IN, 32) || gpt_crc(sector, sizeof empty) != expected ||
            !match(sector, esp_type, sizeof esp_type) ||
            disk_u64(sector + 32) != 2048 || disk_u64(sector + 40) != 129023 ||
            !match(sector + used_entries, empty, sizeof empty - used_entries))
            return false;
        if (data && (!match(sector + 128, data_type, sizeof data_type) ||
            disk_u64(sector + 160) != OS_DATA_PARTITION_START ||
            disk_u64(sector + 168) != OS_DATA_PARTITION_START + OS_DATA_PARTITION_SECTORS - 1))
            return false;
    }
    return true;
}

#if OS_SHELL_FAT32
static bool data_bpb(uint32_t lba) {
    return transfer(lba, false) && sector[11] == 0 && sector[12] == 2 && sector[13] == 1 &&
           sector[14] == OS_DATA_RESERVED_SECTORS && sector[15] == 0 && sector[16] == 2 &&
           disk_u32(sector + 17) == 0 && sector[21] == 0xf8 && !sector[22] && !sector[23] &&
           disk_u32(sector + 28) == OS_DATA_PARTITION_START &&
           disk_u32(sector + 32) == OS_DATA_PARTITION_SECTORS && disk_u32(sector + 36) == 1024 &&
           disk_u32(sector + 40) == 0 && disk_u32(sector + 44) == 2 &&
           disk_u32(sector + 48) == 0x00060001 && !sector[64 + 1] && sector[66] == 0x29 &&
           match(sector + 67, (const uint8_t *)"MRDD", 4) && sector[510] == 0x55 && sector[511] == 0xaa;
}

static bool data_device(uint64_t *volume_sectors) {
    if (!io || installing || !supports_flush || !volume_sectors || kind != INSTALLED ||
        capacity != OS_INSTALL_DATA_SECTORS)
        return false;
    if (!data_ready) {
        data_ready = marked_target() && installed_layout() &&
                     data_bpb(OS_DATA_PARTITION_START) && data_bpb(OS_DATA_PARTITION_START + 6);
        if (!data_ready) return false;
    }
    *volume_sectors = OS_DATA_PARTITION_SECTORS;
    return true;
}

static bool data_read(uint32_t relative_sector, void *block) {
    if (!io || !data_ready || installing || !block || relative_sector >= OS_DATA_PARTITION_SECTORS ||
        !transfer(OS_DATA_PARTITION_START + relative_sector, false))
        return false;
    uint8_t *out = block;
    for (unsigned i = 0; i < BYTES; ++i) out[i] = sector[i];
    return true;
}

static bool data_write(uint32_t relative_sector, const void *block) {
    if (!io || !data_ready || installing || !block || relative_sector < OS_DATA_RESERVED_SECTORS ||
        relative_sector >= OS_DATA_PARTITION_SECTORS)
        return false;
    return write_verified(OS_DATA_PARTITION_START + relative_sector, block);
}

static bool data_flush(void) {
    return io && data_ready && !installing && request(0, BLK_FLUSH, 0);
}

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
    if (!io || installing || !supports_flush) return false;
    static const uint8_t empty[BYTES];
    if (kind == DEMO)
        return check_fixture() && transfer(0, false) && match(sector, empty, BYTES) &&
               transfer(DEMO_LANGUAGE, false);
    if (!marked_target()) return false;
    if (kind == TARGET && (!writing || blank_target())) return transfer(TARGET_LANGUAGE, false);
    return kind == INSTALLED && installed_layout() && transfer(TARGET_LANGUAGE, false);
}

unsigned os_language_load_v1(void) {
    return language_slot(false) ? language_record(sector) : 0;
}

bool os_language_save_v1(unsigned language) {
    static const uint8_t empty[BYTES];
    if (!language || language > 3 || !language_slot(true) ||
        (!match(sector, empty, BYTES) && !language_record(sector))) return false;
    uint8_t block[BYTES] = "MERIDIAN_LANG_1";
    block[16] = (uint8_t)language;
    block[17] = (uint8_t)~language;
    return write_verified(kind == DEMO ? DEMO_LANGUAGE : TARGET_LANGUAGE, block) &&
           request(0, BLK_FLUSH, 0);
}

static bool os_target_available(void) {
    return io && kind == TARGET && !installing && marked_target();
}

#if OS_SHELL_INSTALLER
static uint64_t os_target_stamp(void) {
    uint32_t lo, hi;
    __asm__ volatile("rdtsc" : "=a"(lo), "=d"(hi));
    return ((uint64_t)hi << 32) | lo;
}

static bool os_target_begin(void) {
    if (!blank_target()) return false;
    installing = marked_target();
    return installing;
}

static bool os_target_write(uint32_t lba, const uint8_t data[BYTES]) {
    return installing && io && data && lba && lba < capacity &&
           lba != TARGET_MARKER && lba != TARGET_LANGUAGE && write_verified(lba, data);
}

/* A timeout or failed flush quarantines DMA immediately. Never attempt a
 * compensating write on that queue: final-flush failure leaves the target
 * indeterminate, not rolled back. The caller must report and discard it. */
static bool os_target_commit(const uint8_t mbr[BYTES]) {
    if (!installing || !io || !mbr || !marked_target() ||
        !request(0, BLK_FLUSH, 0) || !write_verified(0, mbr) ||
        !request(0, BLK_FLUSH, 0)) return false;
    installing = false;
    kind = INSTALLED;
    return true;
}

static void os_target_cancel(void) {
    if (installing) {
        installing = false;
        fail("installation interrupted; discard target");
    }
}

static uint32_t os_target_capacity(void) {
    return capacity;
}

const struct os_install_io_v1 *os_target_interface_v1(void) {
    static const struct os_install_io_v1 operations = {
        .abi = OS_INSTALL_IO_ABI, .size = sizeof(struct os_install_io_v1),
        .stamp = os_target_stamp, .available = os_target_available,
        .begin = os_target_begin, .write = os_target_write,
        .commit = os_target_commit, .cancel = os_target_cancel, .sectors = os_target_capacity
    };
    return os_target_available() ? &operations : NULL;
}
#endif
