#include "init.h"
#include <meridian/bytes.h>
#include <meridian/start_pack.h>

typedef struct meridian_native_entry_v1 Entry;
typedef struct meridian_native_call_v1 Call;
typedef struct meridian_native_reply_v1 Reply;
typedef struct meridian_native_handles_v1 Handles;
typedef struct mrd_init_binding_v1 Binding;

_Static_assert(sizeof(Entry) == 64 && offsetof(Entry, bytes) == 8, "native startup");
_Static_assert(sizeof(Call) == 40 && offsetof(Call, a) == 8 && offsetof(Call, b) == 16 &&
               offsetof(Call, c) == 24 && offsetof(Call, d) == 32, "native call");
_Static_assert(sizeof(Reply) == 16 && offsetof(Reply, value) == 8, "native reply");
_Static_assert(MRD_INIT_ENTRY == 1 &&
               (MERIDIAN_NATIVE_TAG_V1 | MERIDIAN_NATIVE_EXIT_V1) == UINT64_C(0x4d52000100000003),
               "entry adapter");

static const char programs[MRD_INIT_COUNT][16] = {
    [MRD_INIT_MOUNT] = "/sbin/mountd",
    [MRD_INIT_DEVICE] = "/sbin/deviced",
    [MRD_INIT_LOGIN] = "/sbin/logind",
};
static const char ready[] = "ready-v1", stop[] = "stop-v1";

struct run {
    const Entry *entry;
    const Binding *bindings;
    uint64_t pid[MRD_INIT_COUNT];
    uint64_t floor;
};

static Reply call(uint32_t op, uint64_t a, uint64_t b, uint64_t c, uint64_t d)
{
    const Call request = meridian_native_request_v1(op, a, b, c, d);
    return mrd_init_call_v1(&request);
}

/* Diagnostics are bounded and nonblocking. Never echo startup data, handle
 * values or message bytes, or let a broken error stream delay shutdown. */
static void report(uint64_t error, const char *s)
{
    size_t n = meridian_strnlen_v1(s, MERIDIAN_NATIVE_IO_BYTES_V1);
    while (error && n) {
        Reply r = call(MERIDIAN_NATIVE_WRITE_V1, error, (uintptr_t)s, n, 0);
        if (r.status || !r.value || r.value > n) return;
        n -= r.value;
        s += r.value;
    }
}

static const char *problem(uint32_t code)
{
    switch (code) {
    case MRD_INIT_ABI:       return "init: required native operations unavailable\n";
    case MRD_INIT_STDIO:     return "init: standard streams missing\n";
    case MRD_INIT_IMAGES:    return "init: service image bindings missing\n";
    case MRD_INIT_CHANNELS:  return "init: dedicated service channels missing or reused\n";
    case MRD_INIT_CLOCK:     return "init: no finite monotonic deadline\n";
    case MRD_INIT_SPAWN:     return "init: cannot start service\n";
    case MRD_INIT_READY:     return "init: readiness not confirmed\n";
    case MRD_INIT_CHILD:     return "init: service exit or wait failure\n";
    case MRD_INIT_CONTROL:   return "init: supervisor channel failure\n";
    case MRD_INIT_CANCELLED: return "init: startup or wait cancelled\n";
    case MRD_INIT_UNREAPED:  return "init: child unresolved; supervisor takeover required\n";
    case MRD_INIT_STOPPED:   return "init: services stopped\n";
    default:                 return "init: unexpected failure\n";
    }
}

static uint32_t check_bindings(const Handles *h, const Binding *b)
{
    if (!h->input || !h->output || !h->error || h->input == h->output || h->input == h->error)
        return MRD_INIT_STDIO;
    if (!b) return MRD_INIT_IMAGES;
    /* stdout and stderr can share a stream. No service, image or
     * management channel can alias a stream or another binding. */
    uint64_t seen[5 + 5 * MRD_INIT_COUNT] = {h->input, h->output, h->error, h->send, h->recv};
    size_t n = 5;
    for (size_t i = 0; i < MRD_INIT_COUNT; ++i) {
        if (!b[i].image) return MRD_INIT_IMAGES;
        seen[n++] = b[i].image;
        seen[n++] = b[i].ready_send;
        seen[n++] = b[i].ready_recv;
        seen[n++] = b[i].stop_send;
        seen[n++] = b[i].stop_recv;
    }
    for (size_t i = 3; i < n; ++i) {
        if (!seen[i]) return MRD_INIT_CHANNELS;
        for (size_t j = 0; j < i; ++j)
            if (seen[j] == seen[i]) return MRD_INIT_CHANNELS;
    }
    return 0;
}

/* Zero denotes failure here, never turn overflow into FOREVER. */
static uint64_t deadline(struct run *s, unsigned seconds)
{
    Reply now = call(MERIDIAN_NATIVE_TICKS_V1, 0, 0, 0, 0);
    uint64_t span = (uint64_t)s->entry->tick_hz * seconds;
    if (now.status || now.value < s->floor || now.value >= UINT64_MAX - span) return 0;
    s->floor = now.value;
    return now.value + span;
}

static int send(uint64_t channel, const char *msg, size_t len, uint64_t end)
{
    Reply r = call(MERIDIAN_NATIVE_SEND_V1, channel, (uintptr_t)msg, len, end);
    return !r.status && r.value == len;
}

/* Only a fresh channel dedicated to this one launch can carry readiness.
 * A message contributes no PID, image object, credential or new grant. */
static uint32_t receive(uint64_t channel, uint64_t end, const char *expected, size_t len)
{
    uint8_t data[MERIDIAN_NATIVE_IPC_BYTES_V1];
    Reply r = call(MERIDIAN_NATIVE_RECV_V1, channel, (uintptr_t)data, sizeof data, end);
    if (r.status)
        return r.value || r.status > MERIDIAN_NATIVE_RETRY_V1 ?
            MERIDIAN_NATIVE_INVALID_V1 : (uint32_t)r.status;
    return r.value == len && !meridian_memcmp_v1(data, expected, len) ?
        MERIDIAN_NATIVE_OK_V1 : MERIDIAN_NATIVE_INVALID_V1;
}

/* A successful WAIT consumes the result, even if the service returned
 * zero before we expected it. No further spawn after a failed observation. */
static uint32_t live(struct run *s, size_t count)
{
    for (size_t i = 0; i < count; ++i) {
        Reply r = call(MERIDIAN_NATIVE_WAIT_V1, s->pid[i], 0, 0, 0);
        if (r.status == MERIDIAN_NATIVE_AGAIN_V1 && !r.value) continue;
        if (!r.status) s->pid[i] = 0;
        return r.status == MERIDIAN_NATIVE_CANCELLED_V1 && !r.value ? MRD_INIT_CANCELLED : MRD_INIT_CHILD;
    }
    return 0;
}

static uint32_t launch(struct run *s, size_t i)
{
    const Binding *b = &s->bindings[i];
    const Handles *h = &s->entry->handles;
    const Handles inherit = {
        .input = i == MRD_INIT_LOGIN ? h->input : 0,
        .output = i == MRD_INIT_LOGIN ? h->output : 0,
        .error = h->error,
        .send = b->ready_send, .recv = b->stop_recv,
    };
    const struct meridian_start_field_v1 program = {
        (const uint8_t *)programs[i], meridian_strnlen_v1(programs[i], sizeof programs[i])
    };
    uint8_t block[32];
    struct meridian_start_pack_result_v1 args =
        meridian_start_pack_v1(block, sizeof block, &program, 1, NULL, 0);
    if (args.status) return MRD_INIT_SPAWN;
    uint64_t end = deadline(s, 5);
    if (!end) return MRD_INIT_CLOCK;
    Reply r = call(MERIDIAN_NATIVE_SPAWN_V1, b->image, (uintptr_t)block, args.size,
                   (uintptr_t)&inherit);
    /* Cancelling the creation wait conveys no PID to collect. */
    if (r.status == MERIDIAN_NATIVE_CANCELLED_V1 && !r.value) return MRD_INIT_CANCELLED;
    if (r.status || !r.value || r.value == s->entry->pid) return MRD_INIT_SPAWN;
    for (size_t j = 0; j < i; ++j) if (r.value == s->pid[j]) return MRD_INIT_SPAWN;
    s->pid[i] = r.value;
    uint32_t status = receive(b->ready_recv, end, ready, sizeof ready - 1);
    if (status == MERIDIAN_NATIVE_CANCELLED_V1) return MRD_INIT_CANCELLED;
    return status ? MRD_INIT_READY : live(s, i + 1);
}

static uint32_t cancelled(uint64_t recv)
{
    uint32_t status = receive(recv, 0, stop, sizeof stop - 1);
    if (!status || status == MERIDIAN_NATIVE_CANCELLED_V1) return MRD_INIT_CANCELLED;
    return status == MERIDIAN_NATIVE_AGAIN_V1 ? 0 : MRD_INIT_CONTROL;
}

static uint32_t supervise(struct run *s)
{
    const Handles *h = &s->entry->handles;
    for (size_t i = 0; i < MRD_INIT_COUNT; ++i) {
        uint32_t rc = cancelled(h->recv);
        if (rc) return rc;
        rc = live(s, i);
        if (rc) return rc;
        rc = launch(s, i);
        if (rc) {
            report(h->error, "init: startup blocked at ");
            report(h->error, programs[i]);
            report(h->error, "\n");
            return rc;
        }
    }

    uint32_t pending = cancelled(h->recv);
    if (pending) return pending;
    pending = live(s, MRD_INIT_COUNT);
    if (pending) return pending;
    uint64_t end = deadline(s, 1);
    if (!end) return MRD_INIT_CLOCK;
    if (!send(h->send, ready, sizeof ready - 1, end)) return MRD_INIT_CONTROL;
    for (;;) {
        uint32_t rc = live(s, MRD_INIT_COUNT);
        if (rc) return rc;
        end = deadline(s, 1);
        if (!end) return MRD_INIT_CLOCK;
        uint32_t status = receive(h->recv, end, stop, sizeof stop - 1);
        if (!status) return 0;
        if (status == MERIDIAN_NATIVE_CANCELLED_V1) return MRD_INIT_CANCELLED;
        if (status != MERIDIAN_NATIVE_TIMEOUT_V1) return MRD_INIT_CONTROL;
        s->floor = end;
    }
}

static uint32_t drain(struct run *s, uint32_t rc)
{
    for (size_t i = MRD_INIT_COUNT; i-- > 0;) {
        if (!s->pid[i]) continue;
        /* A failed clock allows one poll only. Do not stop prerequisites
         * underneath a still-unresolved process, even after a timeout. */
        uint64_t end = deadline(s, 5);
        int sent = send(s->bindings[i].stop_send, stop, sizeof stop - 1, end);
        Reply r = call(MERIDIAN_NATIVE_WAIT_V1, s->pid[i], end, 0, 0);
        /* RETRY preserves the child. One bounded cleanup retry, same
         * deadline, without repeating the stop message or the spawn. */
        if (end && r.status == MERIDIAN_NATIVE_RETRY_V1 && !r.value)
            r = call(MERIDIAN_NATIVE_WAIT_V1, s->pid[i], end, 0, 0);
        struct meridian_native_exit_v1 result;
        if (!meridian_native_unpack_wait_v1(r, &result)) return MRD_INIT_UNREAPED;
        s->pid[i] = 0;
        if (!rc && (!end || !sent || result.reason != MERIDIAN_NATIVE_EXITED_V1 || result.code))
            rc = MRD_INIT_CHILD;
    }
    return rc;
}

/* The D-028 header carries the five ordinary local indices. The fixed
 * init profile also receives three groups of five local indices as
 * argv, not identity, tokens or a pointer to kernel storage. No number
 * can authorize any operation; the kernel checks its own live table. */
static int startup_indices(const uint8_t *data, uint32_t bytes,
                           struct meridian_start_result_v1 name, Binding *out)
{
    static const char init[] = "/sbin/init";
    if (name.argc != 1 + 5 * MRD_INIT_COUNT || name.envc ||
        name.length != sizeof init - 1 || meridian_memcmp_v1(data + name.offset, init, name.length))
        return 0;
    for (size_t i = 0; i < MRD_INIT_COUNT; ++i) {
        uint64_t group[5];
        for (size_t j = 0; j < 5; ++j) {
            struct meridian_start_result_v1 a = meridian_start_arg_v1(data, bytes, 1 + 5 * i + j);
            if (a.status || a.length != 16) return 0;
            uint64_t value = 0;
            for (size_t k = 0; k < a.length; ++k) {
                unsigned c = data[a.offset + k];
                if (c >= '0' && c <= '9') c -= '0';
                else if (c >= 'a' && c <= 'f') c -= 'a' - 10;
                else return 0;
                value = (value << 4) | c;
            }
            group[j] = value;
        }
        out[i] = (Binding){group[0], group[1], group[2], group[3], group[4]};
    }
    return 1;
}

#define BIT(op) (UINT64_C(1) << MERIDIAN_NATIVE_##op##_V1)

uint32_t mrd_init_v1(const Entry *entry, uint32_t bytes, const Binding *bindings)
{
    if (!entry || ((uintptr_t)entry & 15) || bytes < sizeof *entry ||
        !meridian_native_entry_valid_v1(entry, bytes)) return MRD_INIT_ENTRY;
    struct meridian_start_result_v1 name =
        meridian_start_arg_v1((const uint8_t *)entry + sizeof *entry, bytes - sizeof *entry, 0);
    if (name.status || !name.length) return MRD_INIT_ENTRY;

    const uint64_t base = BIT(INFO) | BIT(PID) | BIT(TICKS) | BIT(EXIT);
    const uint64_t needed = BIT(SPAWN) | BIT(WAIT) | BIT(WRITE) | BIT(SEND) | BIT(RECV);
    Reply info = call(MERIDIAN_NATIVE_INFO_V1, 0, 0, 0, 0);
    if (info.status || (info.value & base) != base) return MRD_INIT_ABI;
    Reply pid = call(MERIDIAN_NATIVE_PID_V1, 0, 0, 0, 0);
    if (pid.status || pid.value != entry->pid) return MRD_INIT_IDENTITY;

    Binding local[MRD_INIT_COUNT];
    if (!bindings && startup_indices((const uint8_t *)entry + sizeof *entry,
                                    bytes - sizeof *entry, name, local)) bindings = local;
    uint32_t rc = check_bindings(&entry->handles, bindings);
    if (!rc && (info.value & needed) != needed) rc = MRD_INIT_ABI;
    if (!rc) {
        struct run s = {.entry = entry, .bindings = bindings};
        rc = supervise(&s);
        rc = drain(&s, rc);
    }
    if (info.value & BIT(WRITE)) report(entry->handles.error, problem(rc));
    return rc;
}
