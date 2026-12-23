#ifndef OS_SERVICE_ORDER_H
#define OS_SERVICE_ORDER_H

#include <os/service_plan.h>

enum { OS_SERVICE_ORDER_SESSIONS_V1 = 4 };
enum {
    OS_ORDER_OK, OS_ORDER_CONTEXT, OS_ORDER_INVALID, OS_ORDER_STALE, OS_ORDER_DENIED,
    OS_ORDER_LIMIT, OS_ORDER_BUSY, OS_ORDER_EMPTY, OS_ORDER_BAD_PLAN, OS_ORDER_BLOCKED
};
enum {
    OS_ORDER_IDLE, OS_ORDER_STARTING, OS_ORDER_HEALTHY, OS_ORDER_DRAINING,
    OS_ORDER_DRAINED, OS_ORDER_STOP_BLOCKED,
};
enum { OS_ORDER_NO_REASON, OS_ORDER_CANCEL_REQUESTED, OS_ORDER_START_FAILED };
enum { OS_ORDER_START = 1, OS_ORDER_STOP = 2 };

struct os_service_order_token_v1 { uint64_t session; uint32_t status, reserved; };
struct os_service_order_submission_v1 {
    uint64_t run;
    uint32_t status, plan_status, service, dependency;
};
struct os_service_order_receipt_v1 { uint64_t run, ticket; uint32_t id, action; };
struct os_service_order_claim_v1 {
    uint32_t status, optional_gap;
    struct os_service_order_receipt_v1 receipt;
};
struct os_service_order_view_v1 {
    uint64_t run, last_healthy_run;
    uint32_t status, phase, reason, count, started;
    uint32_t start_failure_id, start_failure_code, stop_failure_id, stop_failure_code, reserved;
    struct os_service_order_receipt_v1 inflight;
};
struct os_service_order_history_v1 {
    uint64_t run;
    uint32_t status, reserved;
    struct os_service_plan_v1 plan;
};

/* Kernel-private v1, with SERVICE_PLAN=1. Trusted BSP scheduler threads
 * with IRQs enabled only; no IRQ/NMI/user callers. Nonzero kernel-assigned
 * owner IDs aren't credentials. No pointers to user data, callbacks,
 * process or I/O actions. The caller alone carries out and confirms steps.
 * One in-flight step per session. Session/run generations never recur;
 * tickets never recur within a run. Claim/cancel/retry require the exact
 * run generation, and delayed calls cannot affect a replacement run.
 *
 * Submit revalidates the original by-value proposal. It may replace a run
 * only when no step or acknowledged service remains and no start plan is
 * still active. Refusal preserves state. The last fully confirmed healthy
 * plan is historical; it is not a claim those services are still running.
 * Only a fully confirmed uncancelled start replaces it. */
struct os_service_order_token_v1 os_service_order_open_v1(uint64_t owner);
uint32_t os_service_order_release_v1(uint64_t owner, uint64_t session);
struct os_service_order_submission_v1 os_service_order_submit_v1(
        uint64_t owner, uint64_t session, struct os_service_proposal_v1 proposal);
struct os_service_order_claim_v1 os_service_order_claim_v1(uint64_t owner, uint64_t session, uint64_t run);

/* Accepts only the exact outstanding receipt. Zero failure_code confirms
 * success; nonzero records a failure. The start caller must finish the
 * claim even after cancellation: late success must still be stopped.
 * A failed start assumes it did not start (caller must resolve any
 * ambiguous or partial outcome before reporting). Cleanup only lists
 * confirmed starts, newest first. A failed stop retains the item and
 * blocks stopping its prerequisites. No automatic retry or recovery. */
uint32_t os_service_order_report_v1(uint64_t owner, uint64_t session,
                                   struct os_service_order_receipt_v1 receipt, uint32_t failure_code);
uint32_t os_service_order_cancel_v1(uint64_t owner, uint64_t session, uint64_t run);
uint32_t os_service_order_retry_stop_v1(uint64_t owner, uint64_t session, uint64_t run);
struct os_service_order_view_v1 os_service_order_view_v1(uint64_t owner, uint64_t session);
struct os_service_order_history_v1 os_service_order_last_healthy_v1(uint64_t owner, uint64_t session);

#endif
