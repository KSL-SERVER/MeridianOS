#ifndef OS_SERVICE_RETRY_H
#define OS_SERVICE_RETRY_H
#include <stdint.h>

enum { OS_SERVICE_RETRY_VERSION_V1 = 1, OS_SERVICE_RETRY_SLOTS_V1 = 3, OS_RETRY_CRITICAL_V1 = 1 };
enum {
    OS_RETRY_OK_V1, OS_RETRY_INVALID_V1, OS_RETRY_STALE_V1, OS_RETRY_CLOCK_V1,
    OS_RETRY_ORDER_V1, OS_RETRY_EXHAUSTED_V1,
};
enum {
    OS_RETRY_ACTIVE_V1 = 1, OS_RETRY_WAITING_V1, OS_RETRY_PENDING_V1,
    OS_RETRY_QUIET_V1, OS_RETRY_REPORT_ONLY_V1,
};
enum {
    OS_RETRY_POLL_V1 = 1, OS_RETRY_FAILED_V1, OS_RETRY_HEALTHY_V1,
    OS_RETRY_COMPLETED_V1, OS_RETRY_CANCELLED_V1, OS_RETRY_ADVICE_FAILED_V1,
};
enum {
    OS_RETRY_NONE_V1, OS_RETRY_COOLDOWN_V1, OS_RETRY_RATE_LIMIT_V1, OS_RETRY_BOTH_V1,
    OS_RETRY_ADVISE_V1, OS_RETRY_AWAIT_RESULT_V1, OS_RETRY_CRITICAL_REPORT_V1,
    OS_RETRY_POLICY_UNAVAILABLE_V1,
};
struct os_service_retry_config_v1 {
    uint64_t cooldown, window;
    uint32_t version, size, limit, flags;
};
struct os_service_retry_state_v1 {
    struct os_service_retry_config_v1 policy;
    uint64_t tick, failed_at, generation, attempts[OS_SERVICE_RETRY_SLOTS_V1];
    uint32_t phase, count, last_failure, reserved;
};
struct os_service_retry_event_v1 {
    uint64_t tick, generation;
    uint32_t kind, failure_code;
};
struct os_service_retry_result_v1 {
    struct os_service_retry_state_v1 next;
    uint64_t remaining, advice;
    uint32_t status, decision;
};

/* Optional SERVICE_RETRY_POLICY=1. Pure values, one caller-owned state per
 * logical service binding. No clock read, allocation, authority, activation,
 * waiting or scheduling. The caller retains/copies next unchanged and adopts
 * it once before consuming advice. A new binding needs caller-established
 * distinct identity. Generations never repeat within one binding. */
struct os_service_retry_result_v1 os_service_retry_begin_v1(
        struct os_service_retry_config_v1 config, uint64_t generation, uint64_t tick);

/* Caller supplies non-wrapping monotone ticks (ties allowed) and the exact
 * current generation. FAILED applies to ACTIVE; ADVICE_FAILED and HEALTHY
 * acknowledge PENDING only, never a current ACTIVE instance. Failures
 * need nonzero failure_code. COMPLETED quiets ACTIVE; CANCELLED quiets any
 * non-quiet state. Neither spends nor refunds budget. Only POLL may issue
 * advice; each issue consumes a slot until its age reaches window. Health
 * never resets the budget. remaining is max(cooldown left, window wait) in
 * the caller's tick units, not an absolute deadline. A rejected step leaves
 * next exactly unchanged with no advice. Critical failure only reports. */
struct os_service_retry_result_v1 os_service_retry_step_v1(
        struct os_service_retry_state_v1 state, struct os_service_retry_event_v1 event);
#endif
