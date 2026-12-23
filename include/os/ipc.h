#ifndef OS_IPC_H
#define OS_IPC_H
#include <stdint.h>

/* Internal v1 only, linked with IPC_ENDPOINTS=1. BSP scheduler thread
 * context, not IRQ/NMI. Callers are trusted and supply their own assigned
 * principal, not one chosen by a user. Scalar tokens are lifetime checks,
 * not credentials, and must never be exposed as such or passed from users.
 * Each principal must be explicitly retired by its kernel lifecycle owner.
 * No calls block, allocate, or borrow caller memory beyond the call. */
enum { OS_IPC_PRINCIPALS_V1 = 16, OS_IPC_ENDPOINTS_V1 = 8, OS_IPC_DEPTH_V1 = 8,
       OS_IPC_BYTES_V1 = 64 };
enum { OS_IPC_SEND_V1 = 1, OS_IPC_RECV_V1 = 2 };
enum {
    OS_IPC_OK = 0, OS_IPC_CONTEXT = 1, OS_IPC_INVALID = 2, OS_IPC_STALE = 3,
    OS_IPC_DENIED = 4, OS_IPC_LIMIT = 5, OS_IPC_BUSY = 6, OS_IPC_FULL = 7, OS_IPC_EMPTY = 8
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

#endif
