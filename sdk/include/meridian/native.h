#ifndef MERIDIAN_NATIVE_H
#define MERIDIAN_NATIVE_H

#include <stdint.h>

/* Meridian native process v1 wire types. These describe register values,
 * not a trap frame, hardware entry point or proof of runtime support.
 * All fields are unsigned little-endian. A handle is local to its process;
 * zero denotes an absent inherited handle, never a usable one. */
#define MERIDIAN_NATIVE_TAG_V1 UINT64_C(0x4d52000100000000)
#define MERIDIAN_NATIVE_FOREVER_V1 UINT64_MAX
#define MERIDIAN_NATIVE_IO_BYTES_V1 256u
#define MERIDIAN_NATIVE_IPC_BYTES_V1 64u
#define MERIDIAN_NATIVE_HOSTNAME_BYTES_V1 64u
#define MERIDIAN_NATIVE_START_MIN_V1 11u
#define MERIDIAN_NATIVE_START_MAX_V1 4096u

enum {
    MERIDIAN_NATIVE_INFO_V1 = 0,    /* -> supported operation bits */
    MERIDIAN_NATIVE_PID_V1 = 1,     /* -> caller PID */
    MERIDIAN_NATIVE_TICKS_V1 = 2,   /* -> monotonic ticks */
    MERIDIAN_NATIVE_EXIT_V1 = 3,    /* code; no success return */
    MERIDIAN_NATIVE_SPAWN_V1 = 4,   /* image, start VA, bytes, handles VA -> PID */
    MERIDIAN_NATIVE_WAIT_V1 = 5,    /* child PID, deadline -> reason:code */
    MERIDIAN_NATIVE_CLOSE_V1 = 6,   /* handle -> 0; only OK retires it */
    MERIDIAN_NATIVE_READ_V1 = 7,    /* handle, VA, bytes, deadline -> count */
    MERIDIAN_NATIVE_WRITE_V1 = 8,   /* same */
    MERIDIAN_NATIVE_SEND_V1 = 9,    /* same, atomic 1..64 bytes */
    MERIDIAN_NATIVE_RECV_V1 = 10,   /* same, capacity exactly 64 */
    /* Optional: index 0..7, others zero -> eight little-endian bytes of
     * the mounted root's boot label. Require INFO bit 11. Read all eight
     * words in this session or discard; not a live configuration API. */
    MERIDIAN_NATIVE_HOSTNAME_V1 = 11,
    /* Optional INFO bit 12. Selector in a, all other words zero.
     * Never use the result as a tick deadline or as wall time. */
    MERIDIAN_NATIVE_MONOTONIC_NS_V1 = 12,
    /* Optional INFO bit 13. Finite absolute TICKS deadline in a, all
     * other words zero. Waits only the calling task, no handle or target. */
    MERIDIAN_NATIVE_SLEEP_UNTIL_V1 = 13,
};

enum {
    MERIDIAN_NATIVE_MONOTONIC_NOW_V1 = 0,         /* ns since counter start */
    MERIDIAN_NATIVE_MONOTONIC_PERIOD_CEIL_V1 = 1, /* ceil(ns/tick), not accuracy */
};

enum {
    MERIDIAN_NATIVE_OK_V1 = 0,
    MERIDIAN_NATIVE_VERSION_V1 = 1,
    MERIDIAN_NATIVE_UNKNOWN_V1 = 2,
    MERIDIAN_NATIVE_INVALID_V1 = 3,
    MERIDIAN_NATIVE_RANGE_V1 = 4,
    MERIDIAN_NATIVE_HANDLE_V1 = 5,
    MERIDIAN_NATIVE_DENIED_V1 = 6,
    MERIDIAN_NATIVE_LIMIT_V1 = 7,
    MERIDIAN_NATIVE_IMAGE_V1 = 8,
    MERIDIAN_NATIVE_CHILD_V1 = 9,
    MERIDIAN_NATIVE_AGAIN_V1 = 10,
    MERIDIAN_NATIVE_TIMEOUT_V1 = 11,
    MERIDIAN_NATIVE_CANCELLED_V1 = 12,
    MERIDIAN_NATIVE_CLOSED_V1 = 13,
    MERIDIAN_NATIVE_IO_V1 = 14,
    MERIDIAN_NATIVE_UNAVAILABLE_V1 = 15,
    MERIDIAN_NATIVE_RETRY_V1 = 16,
};
enum {
    MERIDIAN_NATIVE_EXITED_V1 = 1,
    MERIDIAN_NATIVE_FAULT_V1 = 2,
    MERIDIAN_NATIVE_TERMINATED_V1 = 3,
};

struct meridian_native_call_v1 {
    uint64_t selector, a, b, c, d; /* TAG | operation; zero unused words */
};
struct meridian_native_reply_v1 {
    uint64_t status, value; /* nonzero status implies zero value */
};
struct meridian_native_handles_v1 {
    uint64_t input, output, error, send, recv;
};
/* At entry these 64 bytes are followed immediately by a start_data block.
 * bytes includes this header but not any external stack alignment padding. */
struct meridian_native_entry_v1 {
    uint64_t tag;
    uint32_t bytes, tick_hz;
    uint64_t pid;
    struct meridian_native_handles_v1 handles;
};

/* Check a readable header and exact total byte count, not the payload.
 * Also require successful start_arg(data, bytes - 64, 0) with length > 0.
 * Absent handles are valid; applications choose which ones they need. */
static inline int meridian_native_entry_valid_v1(const struct meridian_native_entry_v1 *entry,
                                                uint32_t bytes)
{
    return entry && entry->tag == MERIDIAN_NATIVE_TAG_V1 && entry->pid && entry->tick_hz &&
           entry->bytes == bytes && bytes >= 64u + MERIDIAN_NATIVE_START_MIN_V1 &&
           bytes <= 64u + MERIDIAN_NATIVE_START_MAX_V1;
}

static inline struct meridian_native_call_v1 meridian_native_request_v1(
    uint32_t operation, uint64_t a, uint64_t b, uint64_t c, uint64_t d)
{
    const struct meridian_native_call_v1 call = { MERIDIAN_NATIVE_TAG_V1 | operation, a, b, c, d };
    return call;
}

/* Build from INFO only. No invocation, or guarantee of a clock sample.
 * Ignore unknown bits. On failure leave the destination unchanged. */
static inline int meridian_native_monotonic_ns_request_v1(struct meridian_native_reply_v1 info,
    uint64_t selector, struct meridian_native_call_v1 *out)
{
    const uint64_t required = UINT64_C(15) | (UINT64_C(1) << MERIDIAN_NATIVE_MONOTONIC_NS_V1);
    if (!out || info.status != MERIDIAN_NATIVE_OK_V1 || (info.value & required) != required ||
        ((info.value & (UINT64_C(1) << MERIDIAN_NATIVE_SPAWN_V1)) &&
         !(info.value & (UINT64_C(1) << MERIDIAN_NATIVE_WAIT_V1))) ||
        (selector != MERIDIAN_NATIVE_MONOTONIC_NOW_V1 &&
         selector != MERIDIAN_NATIVE_MONOTONIC_PERIOD_CEIL_V1)) return 0;
    *out = meridian_native_request_v1(MERIDIAN_NATIVE_MONOTONIC_NS_V1, selector, 0, 0, 0);
    return 1;
}

/* Decode a successful MONOTONIC_NS only, with its original selector.
 * A zero sample is valid. A period is positive. UINT64_MAX is reserved.
 * On failure leave the destination unchanged. */
static inline int meridian_native_unpack_monotonic_ns_v1(uint64_t selector,
    struct meridian_native_reply_v1 reply, uint64_t *out)
{
    if (!out || reply.status != MERIDIAN_NATIVE_OK_V1 || reply.value == UINT64_MAX ||
        (selector != MERIDIAN_NATIVE_MONOTONIC_NOW_V1 &&
         (selector != MERIDIAN_NATIVE_MONOTONIC_PERIOD_CEIL_V1 || !reply.value))) return 0;
    *out = reply.value;
    return 1;
}

/* From a TICKS reply, not MONOTONIC_NS. Compute a finite deadline once
 * and reuse it on retries. Never turn overflow into polling or FOREVER. */
static inline int meridian_native_deadline_after_ticks_v1(struct meridian_native_reply_v1 ticks,
    uint64_t span, uint64_t *out)
{
    if (!out || ticks.status != MERIDIAN_NATIVE_OK_V1 || !span ||
        span >= MERIDIAN_NATIVE_FOREVER_V1 - ticks.value) return 0;
    *out = ticks.value + span;
    return 1;
}

/* Callers check INFO and supply an active local direction. This checks
 * only wire shape and address arithmetic, not access or ownership.
 * Keep the buffer live through the call. Both helpers leave out unchanged
 * on failure; neither invokes a call, retries, or changes a deadline. */
static inline int meridian_native_ipc_request_v1(uint32_t operation, uint64_t handle,
    uint64_t address, uint64_t bytes, uint64_t deadline, struct meridian_native_call_v1 *out)
{
    if (!out || !handle || !address || !bytes || bytes > MERIDIAN_NATIVE_IPC_BYTES_V1 ||
        (operation != MERIDIAN_NATIVE_SEND_V1 &&
         (operation != MERIDIAN_NATIVE_RECV_V1 || bytes != MERIDIAN_NATIVE_IPC_BYTES_V1)) ||
        address > UINT64_MAX - bytes) return 0;
    *out = meridian_native_request_v1(operation, handle, address, bytes, deadline);
    return 1;
}

/* Use the original request. SEND is atomic; RECV exposes only this
 * prefix. CLOSED is a separate status, never a zero-byte success. */
static inline int meridian_native_unpack_ipc_v1(struct meridian_native_call_v1 call,
    struct meridian_native_reply_v1 reply, uint32_t *out)
{
    const uint32_t op = (uint32_t)call.selector;
    struct meridian_native_call_v1 checked;
    if (!out || reply.status != MERIDIAN_NATIVE_OK_V1 || !reply.value || reply.value > call.c ||
        (op == MERIDIAN_NATIVE_SEND_V1 && reply.value != call.c) ||
        !meridian_native_ipc_request_v1(op, call.a, call.b, call.c, call.d, &checked) ||
        call.selector != checked.selector) return 0;
    *out = (uint32_t)reply.value;
    return 1;
}

/* INFO advertises WAIT, not ownership of a child. Preserve the absolute
 * tick, including 0 for poll and FOREVER. Neither helper invokes anything
 * or changes its destination on failure. */
static inline int meridian_native_wait_request_v1(struct meridian_native_reply_v1 info,
    uint64_t child, uint64_t deadline, struct meridian_native_call_v1 *out)
{
    const uint64_t required = UINT64_C(15) | (UINT64_C(1) << MERIDIAN_NATIVE_WAIT_V1);
    if (!out || info.status != MERIDIAN_NATIVE_OK_V1 || (info.value & required) != required ||
        !child) return 0;
    *out = meridian_native_request_v1(MERIDIAN_NATIVE_WAIT_V1, child, deadline, 0, 0);
    return 1;
}

/* Decode a successful WAIT only. The output is unchanged on any error. */
struct meridian_native_exit_v1 { uint32_t reason, code; };
static inline int meridian_native_unpack_wait_v1(struct meridian_native_reply_v1 reply,
                                                struct meridian_native_exit_v1 *out)
{
    if (!out || reply.status != MERIDIAN_NATIVE_OK_V1) return 0;
    const uint32_t reason = (uint32_t)(reply.value >> 32), code = (uint32_t)reply.value;
    if (reason != MERIDIAN_NATIVE_EXITED_V1 &&
        ((reason != MERIDIAN_NATIVE_FAULT_V1 && reason != MERIDIAN_NATIVE_TERMINATED_V1) || code))
        return 0;
    out->reason = reason;
    out->code = code;
    return 1;
}

#endif
