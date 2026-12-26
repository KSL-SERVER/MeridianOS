#ifndef OS_IPC_H
#define OS_IPC_H
#include <stdint.h>

/* Internal v1 only, linked with IPC_ENDPOINTS=1. BSP scheduler thread
 * context, not IRQ/NMI. Callers are trusted and supply their own assigned
 * principal, not one chosen by a user. Scalar tokens are lifetime checks,
 * not credentials, and must never be exposed as such or passed from users.
 * Each principal must be explicitly retired by its kernel lifecycle owner.
 * No calls block, allocate, or borrow caller memory beyond the call. */
enum {
    OS_IPC_PRINCIPALS_V1 = 16,
#if OS_INSTALLED_FIRST
    OS_IPC_ENDPOINTS_V1 = 16, /* private installed-kernel object only */
#else
    OS_IPC_ENDPOINTS_V1 = 8,
#endif
    OS_IPC_DEPTH_V1 = 8, OS_IPC_BYTES_V1 = 64
};
enum { OS_IPC_SEND_V1 = 1, OS_IPC_RECV_V1 = 2 };
enum {
    OS_IPC_OK = 0, OS_IPC_CONTEXT = 1, OS_IPC_INVALID = 2, OS_IPC_STALE = 3,
    OS_IPC_DENIED = 4, OS_IPC_LIMIT = 5, OS_IPC_BUSY = 6, OS_IPC_FULL = 7, OS_IPC_EMPTY = 8,
    OS_IPC_NOT_FOUND = 9, OS_IPC_NAME_EXISTS = 10
};
struct os_ipc_token_v1 { uint64_t token; uint32_t status, reserved; };
struct os_ipc_message_v1 { uint32_t bytes, reserved; uint8_t data[OS_IPC_BYTES_V1]; };
struct os_ipc_read_v1 { uint32_t status, reserved; struct os_ipc_message_v1 message; };
struct os_ipc_info_v1 { uint32_t status, pending, capacity, granted; };

/* Principal, endpoint and grant tokens are nonzero and never reused. */
struct os_ipc_token_v1 os_ipc_register_v1(void);
uint32_t os_ipc_retire_v1(uint64_t principal);
struct os_ipc_token_v1 os_ipc_open_v1(uint64_t owner);
uint32_t os_ipc_close_v1(uint64_t owner, uint64_t endpoint);
/* One grant per direction; replacing a live grant requires revoke first.
 * The endpoint owner has no implicit send/receive permission. */
struct os_ipc_token_v1 os_ipc_grant_v1(uint64_t owner, uint64_t endpoint,
                                       uint64_t peer, uint32_t direction);
/* IPC_RECV_WORKER=1 (off by default): only the endpoint owner can
 * create a RECV grant tied to one exact live cooperative worker ID.
 * An existing RECV grant returns BUSY; zero worker returns INVALID;
 * a system, CPU-only, exited or unknown ID returns STALE. Normal
 * receive and readable-watch registration also check the actual caller
 * for this grant (DENIED for another worker; STALE after target exit).
 * Identity checks never consume data or change readiness on failure.
 * Worker exit does not run IPC cleanup or change send semantics: the
 * owner explicitly revokes RECV (clears pending FIFO/terminates the
 * read source) or closes the endpoint. A grant is never rebound; its
 * replacement must be created explicitly. Unbound grants are unchanged. */
struct os_ipc_token_v1 os_ipc_grant_worker_recv_v1(uint64_t owner, uint64_t endpoint,
                                                  uint64_t peer, uint64_t worker);
/* Same opt-in and worker admission rules, for SEND only. Send and
 * writable-watch registration check the bound worker. Its exit makes
 * them STALE, but does not withdraw committed messages, close watches
 * or free the grant. The owner still explicitly revokes or closes;
 * revoking SEND closes its write source and preserves queued data. */
struct os_ipc_token_v1 os_ipc_grant_worker_send_v1(uint64_t owner, uint64_t endpoint,
                                                  uint64_t peer, uint64_t worker);
uint32_t os_ipc_revoke_v1(uint64_t owner, uint64_t endpoint, uint32_t direction);
/* Both grants must be live to send. Revoke/retire of the receiver clears
 * pending data; revoke/retire of the sender preserves committed messages.
 * Receive without a sender still drains the FIFO. Close/owner retirement
 * revokes both grants and clears all pending data. */
uint32_t os_ipc_send_v1(uint64_t principal, uint64_t endpoint, uint64_t grant,
                         struct os_ipc_message_v1 message);
struct os_ipc_read_v1 os_ipc_receive_v1(uint64_t principal, uint64_t endpoint, uint64_t grant);
/* The owner alone can query; granted is the SEND|RECV mask. */
struct os_ipc_info_v1 os_ipc_query_v1(uint64_t owner, uint64_t endpoint);

/* Optional with IPC_EVENTS=1 (requires IPC_ENDPOINTS=EVENT_SETS=1).
 * The current receive grant is required, even for the endpoint owner.
 * Supply your own kernel-assigned event_owner, which may be distinct
 * from your IPC principal; the event set must belong to that identity.
 * A grant has at most one live watch (repeat returns BUSY). No event
 * carries data, credentials, endpoint identity or a receive reservation.
 *
 * READABLE is a nonempty FIFO, immediately on bind if already nonempty.
 * Poll/wait do not consume it; receive separately, and the last message
 * withdraws the level. Sender revoke/retirement preserves queued data.
 * Receive revoke/retirement or endpoint close/owner retirement wipes
 * old data and retires the associated source as SOURCE_CLOSED, not EOF.
 * Remove it or close the set to reclaim the event slot; a replacement
 * grant cannot publish into the old source. No implicit pin or watch. */
struct os_ipc_token_v1 os_ipc_watch_readable_v1(uint64_t principal, uint64_t endpoint,
    uint64_t receive_grant, uint64_t event_owner, uint64_t set);

/* Optional with IPC_WRITABLE=1 (default off; requires IPC_EVENTS=1).
 * One watch for the current SEND grant. The sender supplies its own IPC
 * and event identities, not a receive token. Without a live receiver
 * binding returns STALE. WRITABLE means room for one message now; it
 * neither reserves space nor sends, and the next send may return FULL
 * or STALE. Wait, deadline and cancel leave committed messages alone.
 * Either grant's revocation/retirement, or endpoint/owner close, terminates
 * this source as SOURCE_CLOSED. Use a fresh watch after regranting; remove
 * the terminal source or close the set to reclaim its slot. This does not
 * extend either grant or change how the FIFO or read source is retired. */
struct os_ipc_token_v1 os_ipc_watch_writable_v1(uint64_t principal, uint64_t endpoint,
    uint64_t send_grant, uint64_t event_owner, uint64_t set);

/* Optional explicit naming, IPC_DISCOVERY=1 (requires IPC_ENDPOINTS=1).
 * Fixed data by value: 1..24 ASCII bytes, lowercase first character,
 * then lowercase letters, digits and hyphens; reserved and unused tail
 * must be zero. No paths, case folding or name-based authorization.
 *
 * Only the current owner may publish one name for a live endpoint.
 * The four-name global limit is separate from the endpoint limit.
 * BUSY means that endpoint is already named, NAME_EXISTS that another
 * endpoint owns the name. No replacement, aliases or implicit grants.
 * Success returns a nonreused registration ticket; unpublish checks that
 * ticket, the endpoint and its owner. Close/owner retirement remove the
 * registration atomically with closing; unpublish doesn't close anything.
 *
 * Any live registered trusted principal may look up a canonical name.
 * Lookup returns the current endpoint token only, or NOT_FOUND; the
 * token does not authenticate a service, reserve lifetime or authorize
 * SEND/RECV. Lookup and use are separate, and the old endpoint can be
 * stale by the time of use. No user, boot, wait or dispatch integration. */
enum { OS_IPC_SERVICE_NAMES_V1 = 4, OS_IPC_SERVICE_NAME_BYTES_V1 = 24 };
struct os_ipc_service_name_v1 {
    uint32_t bytes, reserved;
    uint8_t name[OS_IPC_SERVICE_NAME_BYTES_V1];
};
struct os_ipc_token_v1 os_ipc_service_publish_v1(uint64_t owner, uint64_t endpoint,
    struct os_ipc_service_name_v1 name);
uint32_t os_ipc_service_unpublish_v1(uint64_t owner, uint64_t endpoint, uint64_t registration);
struct os_ipc_token_v1 os_ipc_service_lookup_v1(uint64_t principal, struct os_ipc_service_name_v1 name);

#endif
