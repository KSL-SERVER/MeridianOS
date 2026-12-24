#ifndef OS_TIMER_H
#define OS_TIMER_H

#include <os/clock.h>

/* Kernel scheduler infrastructure, trusted built-ins on the BSP only.
 * Thread context with IRQs enabled. Deadlines are absolute monotonic ns,
 * never wall time or relative delays. UINT64_MAX is invalid, not forever. */
enum { OS_TIMER_PENDING_V1 = 32, OS_TIMER_HIGH_RES_V1 = 1u };
struct os_timer_info_v1 {
    uint64_t resolution_ns;   /* source period rounded up, not dispatch latency */
    uint32_t flags;           /* HIGH_RES clear on the PIT */
    uint32_t capacity;        /* pending slots; one additional running callback */
    uint32_t pending, running;
};
bool os_timer_query_v1(struct os_timer_info_v1 *out); /* aligned, written on success */

/* Sleep on the scheduler, not on the callback pump. No outer guard.
 * False in a timer callback or other invalid context, with no clock,
 * or on an unrepresentable deadline.
 * Use os_clock_deadline_tick_v1 + park/sync for cancellable waits. */
bool os_timer_sleep_until_ns_v1(uint64_t deadline_ns);

typedef uint64_t os_timer_token_v1;
typedef void (*os_timer_work_v1)(void *owner, os_timer_token_v1 token);

/* Initialize owner before arming: the service thread may run even before
 * a preemptible caller receives its token. A due timer is queued, never
 * called inline. Zero means failure, including queue or token exhaustion.
 * Keep owner and code alive through successful cancellation or callback
 * return. Owners may have several timers, each with a distinct token. */
os_timer_token_v1 os_timer_arm_v1(void *owner, uint64_t deadline_ns, os_timer_work_v1 work);

enum os_timer_cancel_result_v1 {
    OS_TIMER_INVALID, OS_TIMER_CANCELLED, OS_TIMER_RUNNING, OS_TIMER_NOT_FOUND
};
/* CANCELLED alone guarantees withdrawal. Even an overdue timer can be
 * withdrawn until dispatch wins. RUNNING pins the owner; NOT_FOUND also
 * covers wrong owner and stale tokens, and is not permission to free. */
enum os_timer_cancel_result_v1 os_timer_cancel_v1(void *owner, os_timer_token_v1 token);

enum os_timer_reschedule_result_v1 {
    OS_TIMER_RESCHEDULE_INVALID, OS_TIMER_RESCHEDULED,
    OS_TIMER_RESCHEDULE_RUNNING, OS_TIMER_RESCHEDULE_NOT_FOUND
};
/* Change only a pending deadline, even if overdue or the queue is full.
 * Check owner/token and dispatch state before validating the new time.
 * Same clamp as arm. No new token, slot, callback or lifetime: this is
 * NOT cancellation, and failures leave the original work untouched.
 * RUNNING means dispatch won; NOT_FOUND includes stale and wrong owner.
 * INVALID includes a bad context, null owner, zero token or bad deadline. */
enum os_timer_reschedule_result_v1 os_timer_reschedule_v1(
    void *owner, os_timer_token_v1 token, uint64_t deadline_ns);

/* Cooperative service loop only. At most one due callback per turn, in
 * deadline order (past deadlines clamp to now), FIFO by original arm
 * order on ties, including after rescheduling. Work runs
 * interruptible without a queue borrow, may arm/cancel, must be bounded,
 * must not block or yield, and must return with balanced guards. */
bool os_timer_poll_v1(void);

#endif
