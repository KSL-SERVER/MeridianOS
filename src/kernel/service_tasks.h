#ifndef MERIDIAN_KERNEL_SERVICE_TASKS_H
#define MERIDIAN_KERNEL_SERVICE_TASKS_H

#include <os/service_order.h>
#include "process.h"

/* SERVICE_TASKS=1. Private BSP bridge, not a user ABI, init entry, or
 * authority to run an image. Only the permanent unguarded console can
 * submit/launch/advance/view. One independent run, one to four services
 * sharing existing process capacity. Ordinary wait and child enumeration
 * cannot take these results. No claim or external order receipt accepted. */
enum { OS_TASKS_POLL, OS_TASKS_CANCEL, OS_TASKS_RETRY_STOP };
enum { OS_TASKS_EARLY_EXIT = 0x10000 };
struct os_service_task_event_v1 {
    uint64_t pid;
    uint32_t status, id, action, process, reason, value;
};
struct os_service_tasks_view_v1 {
    struct os_service_order_view_v1 order;
    uint64_t held; /* exact in-flight or blocked PID, otherwise zero */
    uint32_t lost, next;
};
struct os_service_order_submission_v1 os_service_tasks_submit_v1(
        struct os_service_proposal_v1 proposal);

/* Supply the exact next service ID and the same trusted arguments as
 * os_process_spawn_v1. Event.status is OS_ORDER_*, process is OS_PROCESS_*.
 * Launch success means ownership only, NEVER ready. Failure drains the
 * confirmed prefix. No more launches until the pending step settles. */
struct os_service_task_event_v1 os_service_tasks_launch_v1(
        uint64_t run, uint32_t id, const uint8_t *image, size_t bytes, os_process_entry_v1 entry);

/* Drive explicitly alongside os_process_poll_v1. At most one result per
 * call. EMPTY = no step to report; inspect view for current plan state.
 * Accepted cancellation with no owned task returns OK and a zero action.
 * PENDING includes stop requested but not exited and not yet collected.
 * OK START with reason zero confirms observed live readiness; even late
 * readiness during cancellation requires reverse cleanup, never health.
 * Nonzero reason is the once-only actual wait result (RETURNED with value
 * or NO_RETURN). On START it means EARLY_EXIT, including a zero return.
 * On STOP it confirms collection regardless of exit code. RETRY retains
 * ownership: retry POLL for a pending START, explicit RETRY_STOP after a
 * blocked STOP. Pass the blocked PID for RETRY_STOP (zero otherwise);
 * delayed retries cannot release a different instance. No forced kill,
 * automatic timeout, restart or orphan reap by this component.
 * First lost confirmed dependency triggers drain at poll or launch; view
 * is a snapshot of the last observation, not an independent liveness test. */
struct os_service_task_event_v1 os_service_tasks_advance_v1(
        uint64_t run, uint32_t command, uint64_t retry_pid);
struct os_service_tasks_view_v1 os_service_tasks_view_v1(uint64_t run);

/* Only the exact bound process worker can signal once before a stop or
 * observe its own cooperative stop request. It must return or explicitly
 * exit; a non-cooperating task holds its step and all prerequisites. */
bool os_service_task_ready_v1(void);
bool os_service_task_stopping_v1(void);

#endif
