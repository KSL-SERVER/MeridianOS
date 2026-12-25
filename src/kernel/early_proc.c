#include <os/early_proc.h>
#include <os/early.h>
#include <os/log.h>
#if OS_IPC_ENDPOINTS
#include <os/ipc.h>
#endif
#include <os/memory.h>

_Static_assert(sizeof(struct os_early_prepared_v1) == 16 &&
               sizeof(struct os_early_result_v1) == 16 &&
               sizeof(struct os_early_wait_v1) == 24 &&
               offsetof(struct os_early_wait_v1, result) == 8 &&
               sizeof(struct os_early_proc_view_v1) == 40 &&
               offsetof(struct os_early_proc_view_v1, result) == 24, "early process ABI");

static bool same_result(struct os_early_result_v1 a, struct os_early_result_v1 b) {
    return a.reason == b.reason && a.value == b.value && a.cpl == b.cpl && a.ticks == b.ticks;
}

#if OS_IPC_ENDPOINTS
/* A single trusted kernel observer; nothing in this record is mapped into
 * user space. Pending exit summaries are not the authoritative ledger. */
static struct {
    uint64_t owner, endpoint, receive, peer[2];
    unsigned sent;
} channel;

struct notice { uint64_t id; struct os_early_result_v1 result; };
_Static_assert(sizeof(struct notice) == 24 && sizeof(struct notice) <= OS_IPC_BYTES_V1,
               "internal exit notice");

static void retire(uint64_t principal) {
    if (principal && os_ipc_retire_v1(principal) != OS_IPC_OK)
        os_panic("early IPC identity could not retire");
}

static void watch_end(void) {
    retire(channel.peer[0]);
    retire(channel.peer[1]);
    retire(channel.owner); /* close the endpoint, clear any remaining messages */
    channel.peer[0] = channel.peer[1] = 0;
    channel.owner = channel.endpoint = channel.receive = 0;
    channel.sent = 0;
}

static void watch_begin(void) {
    if (channel.owner || channel.peer[0] || channel.peer[1])
        os_panic("early IPC watcher already active");
    channel.owner = os_ipc_register_v1().token;
    if (channel.owner) {
        channel.endpoint = os_ipc_open_v1(channel.owner).token;
        if (channel.endpoint) {
            channel.receive = os_ipc_grant_v1(channel.owner, channel.endpoint, channel.owner,
                                             OS_IPC_RECV_V1).token;
            if (channel.receive) return;
        }
    }
    watch_end();
    os_log("EARLY-IPC: observer unavailable; ledger only\n");
}

/* Private hooks, called by the Rust lifecycle ledger on the BSP console,
 * once per admitted ID and once after its hardware exit or launch refusal. */
void os_early_proc_ipc_admit_v1(uint64_t id) {
    if (id == 0 || id > 2 || channel.peer[id - 1])
        os_panic("early IPC invalid admission");
    if (!channel.receive) return;
    channel.peer[id - 1] = os_ipc_register_v1().token;
    if (!channel.peer[id - 1]) os_log("EARLY-IPC: identity unavailable; ledger only for this sample\n");
}

/* IDs are boot-wide, not positions in this particular launch. A partial
 * first admission can leave just ID 2 for the next observer. */
static unsigned notice_bit(uint64_t id) {
    if (id == 0 || id > 2) os_panic("early IPC invalid exit");
    return 1u << (id - 1);
}

void os_early_proc_ipc_exit_v1(uint64_t id, struct os_early_result_v1 result) {
    const unsigned bit = notice_bit(id);
    const uint64_t peer = channel.peer[id - 1];
    if (!peer) return;
    const uint64_t grant = os_ipc_grant_v1(channel.owner, channel.endpoint, peer,
                                         OS_IPC_SEND_V1).token;
    uint32_t status = OS_IPC_STALE;
    if (grant) {
        const struct notice note = {id, result};
        const uint8_t *src = (const uint8_t *)&note;
        struct os_ipc_message_v1 msg = {.bytes = sizeof note};
        for (size_t i = 0; i < sizeof note; ++i) msg.data[i] = src[i];
        status = os_ipc_send_v1(peer, channel.endpoint, grant, msg);
    }
    /* Sender retirement must leave earlier committed data intact and free
     * the single SEND slot even if grant or send never succeeded. */
    retire(peer);
    channel.peer[id - 1] = 0;
    if (status == OS_IPC_OK) channel.sent |= bit;
    else os_log("EARLY-IPC: notification unavailable; ledger only for this sample\n");
}

static void watch_drain(const uint64_t ids[2]) {
    if (!channel.receive) return;
    const struct os_ipc_info_v1 view = os_ipc_query_v1(channel.owner, channel.endpoint);
    const unsigned expected = (channel.sent & 1u) + ((channel.sent >> 1) & 1u);
    if (view.status != OS_IPC_OK || view.granted != OS_IPC_RECV_V1 || view.pending != expected ||
        channel.peer[0] || channel.peer[1])
        os_panic("early IPC sender retirement inconsistent");
    for (size_t i = 0; i < 2 && ids[i]; ++i) {
        if (!(channel.sent & notice_bit(ids[i]))) continue;
        const struct os_ipc_read_v1 got = os_ipc_receive_v1(channel.owner, channel.endpoint,
                                                           channel.receive);
        struct notice note;
        uint8_t *dst = (uint8_t *)&note;
        if (got.status != OS_IPC_OK || got.message.bytes != sizeof note)
            os_panic("early IPC exit summary length");
        for (size_t j = 0; j < sizeof note; ++j) dst[j] = got.message.data[j];
        const struct os_early_proc_view_v1 record = os_early_proc_query_v1(ids[i]);
        if (record.state != OS_EARLY_EXITED || note.id != ids[i] ||
            !same_result(note.result, record.result))
            os_panic("early IPC exit summary mismatch");
        os_log("EARLY-IPC: id="); os_log_uint(ids[i]);
        os_log(" exit observed after sender retirement\n");
    }
    if (os_ipc_receive_v1(channel.owner, channel.endpoint, channel.receive).status != OS_IPC_EMPTY)
        os_panic("early IPC extra exit summaries");
}
#else
static void watch_begin(void) { os_log("EARLY-IPC: not built; ledger only\n"); }
static void watch_end(void) {}
static void watch_drain(const uint64_t ids[2]) { (void)ids; }
void os_early_proc_ipc_admit_v1(uint64_t id) { (void)id; }
void os_early_proc_ipc_exit_v1(uint64_t id, struct os_early_result_v1 result) {
    (void)id; (void)result;
}
#endif

/* The sample marker contains no process address or payload bytes. */
void os_early_copy_report_v1(uint64_t id, uint32_t status) {
    os_log("EARLY-COPY: id="); os_log_uint(id);
    switch (status) {
    case 0: os_log(" two-page mailbox verified\n"); break;
    case 1: os_log(" sample did not exit normally; not verified\n"); break;
    case 2: os_log(" copy in refused; not run\n"); break;
    default: os_log(" sample reply mismatch; not verified\n"); break;
    }
}

static void report_create_failure(uint32_t code) {
    switch (code) {
    case OS_USER_SPACE_BAD_IMAGE: os_log("EARLY: rejected ELF profile\n"); break;
    case OS_USER_SPACE_LIMIT: os_log("EARLY: address space limit\n"); break;
    case OS_USER_SPACE_UNAVAILABLE: os_log("EARLY: protected paging unavailable\n"); break;
    case OS_USER_SPACE_CONFLICT: os_log("EARLY: address space conflict\n"); break;
    case OS_USER_SPACE_NO_MEMORY: os_log("EARLY: insufficient memory\n"); break;
    default: os_log("EARLY: process preparation unavailable\n"); break;
    }
}

static void report_exit(struct os_early_proc_view_v1 view) {
    struct os_early_result_v1 r = view.result;
    os_log("EARLY-PROC: id="); os_log_uint(view.id);
    os_log(" root="); os_log_hex(view.root);
    if (!r.reason) { os_log(" execution unavailable; not run\n"); return; }
    os_log(" CPL="); os_log_uint(r.cpl);
    switch (r.reason) {
    case OS_EARLY_EXIT: os_log(" exit="); os_log_uint(r.value); break;
    case OS_EARLY_UNKNOWN: os_log(" rejected call"); break;
    case OS_EARLY_BAD_STATUS: os_log(" rejected status"); break;
    case OS_EARLY_FAULT: os_log(" fault="); os_log_uint(r.value); break;
    case OS_EARLY_TIMEOUT: os_log(" timeout"); break;
    case OS_EARLY_BAD_FRAME: os_log(" invalid return frame"); break;
    default: os_panic("early exit reason");
    }
    os_log(" ticks="); os_log_uint(r.ticks); os_log("; status retained\n");
}

void os_early_proc_boot_v1(const struct os_boot_info *boot) {
    struct os_early_image_v1 image;
    const char *error = os_boot_get_early_v1(boot, &image);
    if (error) { os_log("EARLY: rejected "); os_log(error); os_log("\n"); return; }
    const uint64_t before = os_pages_free();
    watch_begin();
    const struct os_early_prepared_v1 a = os_early_proc_prepare_v1(boot);
    if (!a.id) {
        report_create_failure(a.status);
        watch_end();
        if (os_pages_free() != before) os_panic("early process preparation leaked");
        return;
    }
    const struct os_early_prepared_v1 b = os_early_proc_prepare_v1(boot);
    if (!b.id) report_create_failure(b.status);
    if (b.id && os_early_proc_query_v1(a.id).root == os_early_proc_query_v1(b.id).root)
        os_panic("early process roots not independent");

    const uint64_t ids[] = {a.id, b.id};
    // Both images remain owned even after the first has exited. No
    // overlap in Ring 3; each return releases only its temporary RSP0 stack.
    for (size_t i = 0; i < 2 && ids[i]; ++i)
        if (!os_early_proc_run_v1(ids[i])) os_panic("early process launch state");

    watch_drain(ids);
    watch_end();
    for (size_t i = 0; i < 2 && ids[i]; ++i) {
        const struct os_early_proc_view_v1 r = os_early_proc_query_v1(ids[i]);
        if (r.id != ids[i] || r.state != OS_EARLY_EXITED) os_panic("early process exit record");
        report_exit(r);
        const struct os_early_wait_v1 wait = os_early_proc_try_wait_v1(ids[i]);
        if (wait.status != OS_EARLY_WAIT_OK) os_panic("early process still owns frames");
        if (!same_result(wait.result, r.result)) os_panic("early process wait mismatch");
        os_log("EARLY-PROC: id="); os_log_uint(ids[i]); os_log(" reaped; frames released\n");
    }
    if (os_pages_free() != before) os_panic("early process frame accounting");
}
