#include "service.h"
#include <meridian/bytes.h>
#include <meridian/start_data.h>

typedef struct meridian_native_entry_v1 Entry;
typedef struct meridian_native_handles_v1 Handles;
typedef struct meridian_native_call_v1 Call;
typedef struct meridian_native_reply_v1 Reply;
typedef struct mrd_storage_binding_v1 Binding;
typedef struct mrd_storage_observation_v1 Sample;

_Static_assert(sizeof(Entry) == 64 && offsetof(Entry, bytes) == 8 &&
               sizeof(Call) == 40 && offsetof(Call, a) == 8 && offsetof(Call, b) == 16 &&
               offsetof(Call, c) == 24 && offsetof(Call, d) == 32 &&
               sizeof(Reply) == 16 && offsetof(Reply, value) == 8, "entry adapter");
_Static_assert(MRD_STORAGE_ENTRY == 1 &&
               (MERIDIAN_NATIVE_TAG_V1 | MERIDIAN_NATIVE_EXIT_V1) == UINT64_C(0x4d52000100000003),
               "exit adapter");
_Static_assert(offsetof(Sample, body) == 48 && sizeof(Sample) <= MERIDIAN_NATIVE_IO_BYTES_V1,
               "bounded query");
_Static_assert(sizeof(Binding) == 160 && offsetof(Binding, view) == 32 &&
               offsetof(Binding, role) == 56 && offsetof(Binding, expected) == 64 &&
               sizeof(struct mrd_storage_disk_v1) == 24 &&
               sizeof(Binding) <= MERIDIAN_NATIVE_IO_BYTES_V1, "binding wire layout");

/* Local lookup key in the installed storage role only. The kernel must
 * authorize the current main task and projection before exposing a byte.
 * Neither the key nor the returned record is a transferable capability. */
enum { QUERY_READER = 1 };

static Reply call(uint32_t op, uint64_t a, uint64_t b, uint64_t c, uint64_t d)
{
    const Call request = meridian_native_request_v1(op, a, b, c, d);
    return mrd_storage_call_v1(&request);
}

static const char *problem(uint32_t code)
{
    switch (code) {
    case MRD_STORAGE_ABI:       return ": required native operations unavailable\n";
    case MRD_STORAGE_CHANNELS:  return ": missing or invalid service channels\n";
    case MRD_STORAGE_PROVIDER:  return ": verified read-only query binding unavailable\n";
    case MRD_STORAGE_CLOCK:     return ": clock invalid or read deadline expired\n";
    case MRD_STORAGE_IO:        return ": observation read failed\n";
    case MRD_STORAGE_CHANGED:   return ": installed view not confirmed\n";
    case MRD_STORAGE_CONTROL:   return ": supervisor channel failure\n";
    case MRD_STORAGE_CANCELLED: return ": cancelled\n";
    case MRD_STORAGE_SEND:      return ": readiness not delivered\n";
    default:                    return ": unexpected failure\n";
    }
}

/* Best-effort stderr only. No identifiers, sample content or caller input. */
static void report(uint64_t error, const char *s)
{
    size_t n = meridian_strnlen_v1(s, MERIDIAN_NATIVE_IO_BYTES_V1);
    while (n) {
        Reply r = call(MERIDIAN_NATIVE_WRITE_V1, error, (uintptr_t)s, n, 0);
        if (r.status || !r.value || r.value > n) return;
        n -= r.value;
        s += r.value;
    }
}

static bool channels(const Handles *h)
{
    return !h->input && !h->output && h->error && h->send && h->recv &&
           h->error != h->send && h->error != h->recv && h->send != h->recv;
}

static uint32_t check_binding(const Handles *h, const Binding *b)
{
    if (!channels(h)) return MRD_STORAGE_CHANNELS;
    if (!b || !b->reader || b->reader == h->error || b->reader == h->send ||
        b->reader == h->recv || !b->view || !b->inventory || !b->disk ||
        b->role != mrd_storage_role_v1 ||
        (b->layout != MRD_STORAGE_IN_ROOT && b->layout != MRD_STORAGE_SEPARATE) ||
        !mrd_storage_expected_v1(b)) return MRD_STORAGE_PROVIDER;
    if (b->error != h->error || b->ready_send != h->send || b->stop_recv != h->recv)
        return MRD_STORAGE_CHANNELS;
    return 0;
}

static bool clock_now(uint64_t *floor)
{
    Reply r = call(MERIDIAN_NATIVE_TICKS_V1, 0, 0, 0, 0);
    if (r.status || r.value < *floor) return false;
    *floor = r.value;
    return true;
}

/* An initial READ returns the independent deployment expectations, not
 * an observation. Never complete a partial binding with a second READ or
 * bootstrap from the first sample. The provider rechecks every operation. */
static uint32_t acquire(Binding *out, uint32_t hz, uint64_t *floor)
{
    if (!clock_now(floor) || *floor >= UINT64_MAX - hz) return MRD_STORAGE_CLOCK;
    const uint64_t end = *floor + hz;
    meridian_memset_v1(out, 0, sizeof *out);
    Reply r = call(MERIDIAN_NATIVE_READ_V1, QUERY_READER, (uintptr_t)out, sizeof *out, end);
    if (r.status == MERIDIAN_NATIVE_CANCELLED_V1 && !r.value) return MRD_STORAGE_CANCELLED;
    if (r.status == MERIDIAN_NATIVE_TIMEOUT_V1 && !r.value) return MRD_STORAGE_CLOCK;
    if (r.status || r.value != sizeof *out || out->reader != QUERY_READER)
        return MRD_STORAGE_PROVIDER;
    if (!clock_now(floor) || *floor >= end) return MRD_STORAGE_CLOCK;
    if (mrd_storage_role_v1 == MRD_STORAGE_DEVICE) {
        const uint8_t *bytes = (const uint8_t *)out;
        for (size_t i = offsetof(Binding, expected) + sizeof out->expected.device;
             i < sizeof *out; ++i)
            if (bytes[i]) return MRD_STORAGE_PROVIDER;
    }
    return 0;
}

#define CONTINUE UINT32_MAX

/* Poll before and after a bounded read. A successful stop before the only
 * readiness notification is a cancelled start, not a clean service run. */
static uint32_t control(uint64_t handle, uint64_t end, bool running)
{
    static const char stop[] = "stop-v1";
    uint8_t message[MERIDIAN_NATIVE_IPC_BYTES_V1];
    Reply r = call(MERIDIAN_NATIVE_RECV_V1, handle, (uintptr_t)message, sizeof message, end);
    if (!r.status && r.value == sizeof stop - 1 &&
        !meridian_memcmp_v1(message, stop, sizeof stop - 1))
        return running ? MRD_STORAGE_STOPPED : MRD_STORAGE_CANCELLED;
    if (r.value) return MRD_STORAGE_CONTROL;
    if (r.status == MERIDIAN_NATIVE_CANCELLED_V1) return MRD_STORAGE_CANCELLED;
    if (r.status == (end ? MERIDIAN_NATIVE_TIMEOUT_V1 : MERIDIAN_NATIVE_AGAIN_V1))
        return CONTINUE;
    return MRD_STORAGE_CONTROL;
}

static uint32_t observe(const Binding *b, uint64_t sequence, uint64_t end, uint64_t *floor,
                        bool whole)
{
    Sample s;
    meridian_memset_v1(&s, 0, sizeof s);
    uint8_t *p = (uint8_t *)&s;
    size_t left = mrd_storage_bytes_v1;
    while (left) {
        Reply r = call(MERIDIAN_NATIVE_READ_V1, b->reader, (uintptr_t)p, left, end);
        if (r.status == MERIDIAN_NATIVE_CANCELLED_V1 && !r.value) return MRD_STORAGE_CANCELLED;
        if (r.status == MERIDIAN_NATIVE_TIMEOUT_V1 && !r.value) return MRD_STORAGE_CLOCK;
        /* A queued stop can close the installed reader after the last
         * poll. Only the original, independently bound receive handle
         * delivering the complete stop makes this a normal shutdown. */
        if (whole && sequence > 1 && r.status == MERIDIAN_NATIVE_CLOSED_V1 && !r.value &&
            control(b->stop_recv, 0, true) == MRD_STORAGE_STOPPED)
            return MRD_STORAGE_STOPPED;
        if (r.status || !r.value || r.value > left || (whole && r.value != left))
            return MRD_STORAGE_IO;
        left -= r.value;
        p += r.value;
    }
    uint32_t rc = control(b->stop_recv, 0, sequence != 1);
    if (rc != CONTINUE) return rc;
    const uint64_t start = *floor;
    if (!clock_now(floor) || *floor >= end) return MRD_STORAGE_CLOCK;
    if (s.version != 1 || s.bytes != mrd_storage_bytes_v1 || s.role != b->role ||
        s.layout != b->layout || s.sequence != sequence || s.tick < start || s.tick > *floor ||
        s.view != b->view || s.inventory != b->inventory || s.disk != b->disk ||
        !mrd_storage_matches_v1(b, &s)) return MRD_STORAGE_CHANGED;
    return CONTINUE;
}

static uint32_t serve(const Binding *b, uint32_t hz, uint64_t floor, bool whole)
{
    static const char ready[] = "ready-v1";
    for (uint64_t sequence = 1; sequence; ++sequence) {
        uint32_t rc = control(b->stop_recv, 0, sequence != 1);
        if (rc != CONTINUE) return rc;
        if (!clock_now(&floor) || floor >= UINT64_MAX - hz) return MRD_STORAGE_CLOCK;
        rc = observe(b, sequence, floor + hz, &floor, whole);
        if (rc != CONTINUE) return rc;
        /* Do not advertise if even the first finite control wait would
         * overflow after time spent reading the observation. */
        if (floor >= UINT64_MAX - hz) return MRD_STORAGE_CLOCK;
        if (sequence == 1) {
            /* A fresh dedicated endpoint must have space. Never queue
             * readiness later on the basis of a now-stale observation. */
            Reply r = call(MERIDIAN_NATIVE_SEND_V1, b->ready_send, (uintptr_t)ready,
                           sizeof ready - 1, 0);
            if (r.status || r.value != sizeof ready - 1) return MRD_STORAGE_SEND;
        }
        floor += hz;
        rc = control(b->stop_recv, floor, true);
        if (rc != CONTINUE) return rc;
        /* RECV timed out: the next clock sample must have reached floor. */
    }
    return MRD_STORAGE_CHANGED;
}

#define BIT(op) (UINT64_C(1) << MERIDIAN_NATIVE_##op##_V1)

static uint32_t run(const Entry *entry, uint32_t bytes, const Binding *binding, bool fetch)
{
    if (!entry || ((uintptr_t)entry & 15) || bytes < sizeof *entry ||
        !meridian_native_entry_valid_v1(entry, bytes)) return MRD_STORAGE_ENTRY;
    const uint8_t *data = (const uint8_t *)entry + sizeof *entry;
    struct meridian_start_result_v1 arg = meridian_start_arg_v1(data, bytes - sizeof *entry, 0);
    if (arg.status || arg.argc != 1 || arg.envc ||
        arg.length != meridian_strnlen_v1(mrd_storage_program_v1, 32) ||
        meridian_memcmp_v1(data + arg.offset, mrd_storage_program_v1, arg.length))
        return MRD_STORAGE_ENTRY;

    const uint64_t base = BIT(INFO) | BIT(PID) | BIT(TICKS) | BIT(EXIT);
    const uint64_t needed = BIT(WRITE) | BIT(READ) | BIT(SEND) | BIT(RECV);
    Reply info = call(MERIDIAN_NATIVE_INFO_V1, 0, 0, 0, 0);
    if (info.status || (info.value & base) != base ||
        ((info.value & BIT(SPAWN)) && !(info.value & BIT(WAIT)))) return MRD_STORAGE_ABI;
    Reply pid = call(MERIDIAN_NATIVE_PID_V1, 0, 0, 0, 0);
    if (pid.status || pid.value != entry->pid) return MRD_STORAGE_IDENTITY;

    const Handles *h = &entry->handles;
    Binding issued;
    uint64_t floor = 0;
    if (fetch) {
        if (!channels(h) || h->error == QUERY_READER || h->send == QUERY_READER ||
            h->recv == QUERY_READER) return MRD_STORAGE_CHANNELS;
        if ((info.value & needed) != needed) return MRD_STORAGE_ABI;
        uint32_t result = acquire(&issued, entry->tick_hz, &floor);
        if (result) return result;
        binding = &issued;
    }
    uint32_t rc = check_binding(h, binding);
    /* Don't try even stderr until its binding was verified. */
    if (fetch && rc) return rc;
    if (!rc && (info.value & needed) != needed) rc = MRD_STORAGE_ABI;
    if (!rc) rc = serve(binding, entry->tick_hz, floor, fetch);
    if (rc && (info.value & BIT(WRITE)) && h->error && h->error != h->input &&
        h->error != h->output && h->error != h->send && h->error != h->recv &&
        (!binding || (h->error == binding->error && h->error != binding->reader &&
                      h->error != binding->ready_send && h->error != binding->stop_recv))) {
        report(h->error, mrd_storage_program_v1);
        report(h->error, problem(rc));
    }
    return rc;
}

uint32_t mrd_storage_entry_v1(const Entry *entry, uint32_t bytes)
{
    return run(entry, bytes, NULL, true);
}

#ifndef MRD_STORAGE_ELF
uint32_t mrd_storage_v1(const Entry *entry, uint32_t bytes, const Binding *binding)
{
    return run(entry, bytes, binding, false);
}
#endif
