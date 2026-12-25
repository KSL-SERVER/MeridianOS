#ifndef OS_EVENT_SET_H
#define OS_EVENT_SET_H

#include <stdint.h>

/* Private kernel v1, linked with EVENT_SETS=1. Trusted BSP scheduler threads
 * with IRQs enabled only, never IRQ/NMI. IDs are nonzero kernel-assigned
 * object identities, not credentials. The caller provides its own assigned
 * identity; never accept one from users. No allocation; only the explicit
 * wait can block. Mutations serialize with a short preemption guard. No
 * source, service loop or scheduler callback is implicitly installed. */
enum {
    OS_EVENT_SETS_V1 = 4, OS_EVENT_SOURCES_V1 = 8, OS_EVENT_COMPLETIONS_V1 = 8
};
enum {
    OS_EVENT_READABLE_V1 = 1, OS_EVENT_WRITABLE_V1 = 2,
    /* Provider-only terminal levels. PTY/pipe combine EOF with READABLE after
     * drain. SOURCE_CLOSED means the watched object retired, a watched
     * writer lost its peer, a PTY input preview expired (see pty.h),
     * or the provider stopped. */
    OS_EVENT_EOF_V1 = 4, OS_EVENT_SOURCE_CLOSED_V1 = 8
};
enum {
    OS_EVENT_OK, OS_EVENT_CONTEXT, OS_EVENT_INVALID, OS_EVENT_STALE,
    OS_EVENT_DENIED, OS_EVENT_LIMIT, OS_EVENT_FULL, OS_EVENT_EMPTY, OS_EVENT_TIMEOUT,
    OS_EVENT_BUSY, OS_EVENT_CANCELLED, OS_EVENT_CLOSED
};
#define OS_EVENT_NO_DEADLINE_V1 UINT64_MAX

struct os_event_token_v1 { uint64_t token; uint32_t status, reserved; };
struct os_event_ready_v1 { uint64_t source; uint32_t flags, reserved; };
struct os_event_completion_v1 { uint64_t source, request; uint32_t code, reserved; };
struct os_event_poll_v1 {
    uint32_t status, ready;
    struct os_event_completion_v1 completion;
    struct os_event_ready_v1 sources[OS_EVENT_SOURCES_V1];
};

/* Set owner alone registers/removes sources, closes, polls or waits on its set.
 * A producer may only update its registered source. Source and set tokens
 * are separately issued, never reused, and checked together. Remove a
 * source before retiring its producer ID. Closing a set or removing a
 * source permanently invalidates its respective tokens and discards its
 * pending events; late publication then returns STALE without side effects.
 * Set close also wakes its current waiter, if still parked. If a nested
 * timer guard cannot be acquired, remove/close return CONTEXT with the
 * binding and pending work intact; drop outer guards before retrying. */
struct os_event_token_v1 os_event_open_v1(uint64_t owner);
uint32_t os_event_close_v1(uint64_t owner, uint64_t set);
struct os_event_token_v1 os_event_add_v1(uint64_t owner, uint64_t set, uint64_t producer);
uint32_t os_event_remove_v1(uint64_t owner, uint64_t set, uint64_t source);

/* Replace the current readiness level (zero clears it). Poll does not
 * clear it or reserve an I/O operation; recheck the authoritative
 * producer before acting. Intermediate levels may coalesce. */
uint32_t os_event_ready_v1(uint64_t producer, uint64_t set, uint64_t source, uint32_t flags);
/* Publish a completion for a specific nonzero, producer-owned request ID.
 * Code is opaque to this service. The producer is responsible for posting
 * once and for retaining/retrying on FULL; no unread entry is overwritten.
 * Removal/close intentionally discard entries, never report request success. */
uint32_t os_event_complete_v1(uint64_t producer, uint64_t set, uint64_t source,
                              uint64_t request, uint32_t code);

/* Snapshot all current ready sources and dequeue at most one FIFO completion.
 * Zero completion.source means no completion; unused output is always zero.
 * With no events, TIMEOUT if the absolute os_ticks() deadline has arrived,
 * otherwise EMPTY (including NO_DEADLINE). Pending events win over expiry.
 * This is a nonblocking poll, not a sleep, wait registration or wakeup API. */
struct os_event_poll_v1 os_event_poll_v1(uint64_t owner, uint64_t set, uint64_t deadline);

/* Same result as poll, but if initially empty, park one owner thread per
 * set until there is a result. A concurrent second wait gets BUSY; poll
 * stays available. No outer preemption guard or resources needed by the
 * producers; do not call in the console service loop or its callbacks.
 *
 * Already-pending events win over expiry at entry. Once parked, a publisher
 * must wake before the scheduler's deadline; TIMEOUT leaves late events
 * pending. A timely wake rechecks readiness (another owner thread may have
 * drained it); if empty, it can repark with the original deadline. Close
 * observed before we resume takes precedence over wake, cancel or expiry
 * and returns CLOSED with no data from either the old or a reused set.
 * CANCELLED consumes no events. Zeroed output on every non-OK result. */
struct os_event_poll_v1 os_event_wait_v1(uint64_t owner, uint64_t set, uint64_t deadline);

/* Another trusted thread acting for this owner may cancel the current park.
 * OK means scheduler cancellation won. EMPTY means no still-parked waiter
 * or that notification/expiry already won. No credit is left for a future
 * wait and no source/completion is withdrawn. A closed token returns STALE. */
uint32_t os_event_cancel_wait_v1(uint64_t owner, uint64_t set);

/* Bind one source slot to a one-shot absolute monotonic ns deadline
 * (os_clock_monotonic_ns_v1, not a wait's absolute PIT tick). The existing
 * service pump delivers it non-inline as a READABLE level for this source,
 * never as OS_EVENT_TIMEOUT or a completion FIFO entry. INVALID signals an
 * invalid/unrepresentable deadline or unavailable clock; LIMIT means no
 * source/timer capacity or binding/token space. A past deadline remains
 * asynchronous. No generic producer has authority to change a timer source.
 *
 * Remove this source or close the set to cancel and discard any unread
 * expiry. A callback already dispatched stays pinned to permanent adapter
 * storage and cannot publish into a removed or reused source/set. Removing
 * a source does not cancel a worker's event wait; close/cancel_wait for that.
 * The owner alone may take a timer: EMPTY while still pending; OK consumes
 * its READABLE level and retires the source; INVALID for a generic source;
 * STALE for a retired token. Poll/wait observations do not consume the level. */
struct os_event_token_v1 os_event_timer_arm_v1(uint64_t owner, uint64_t set, uint64_t deadline_ns);
uint32_t os_event_timer_take_v1(uint64_t owner, uint64_t set, uint64_t source);

/* Owner only. Move the still-pending one-shot in place, without allocating
 * a slot or changing its source, the wait's PIT deadline, or the FIFO.
 * Past deadlines clamp to now; ties retain original arm order. BUSY if
 * already dispatched or readable, STALE for a retired token, INVALID for
 * a non-timer or an invalid deadline on a pending timer. Never publishes,
 * consumes or cancels an event, even when moving an overdue deadline. */
uint32_t os_event_timer_reschedule_v1(uint64_t owner, uint64_t set, uint64_t source,
                                     uint64_t deadline_ns);

/* Optional WORKER_EVENTS=1: observe one existing cooperative kernel worker
 * across all sets. Bind requires the trusted console service and real set
 * owner. The scheduler ID is exact, never reused, and must still exist at
 * bind (EXITED awaiting join is accepted; absent is STALE). System and
 * CPU/preemptive tasks are ineligible. BUSY means a watch already exists;
 * LIMIT means no event slots. This grants no right to start or join.
 *
 * A normal departure is latched by the scheduler and delivered by the
 * existing IRQ-enabled service pump. READABLE is persistent completion,
 * independent of timers and the FIFO. query returns the bound thread ID
 * and whether completion has been published; completed never resets for
 * that source, including after somebody joins the worker. A worker exits
 * without a result code; this API neither holds nor frees its stack.
 * Wait timeout follows ordinary event publication, not raw exit timing.
 * Remove or close to drop query state/detach; the normal exclusive join
 * alone reclaims the worker. No default registration or user ABI. */
struct os_event_worker_status_v1 { uint64_t thread; uint32_t status, completed; };
struct os_event_token_v1 os_event_worker_watch_v1(uint64_t owner, uint64_t set, uint64_t thread);
struct os_event_worker_status_v1 os_event_worker_query_v1(uint64_t owner, uint64_t set, uint64_t source);

/* MEM_PRESSURE_EVENTS=1: one explicit trusted BSP watch across all sets.
 * Count actual free managed physical pages, not a quota or a promise of
 * contiguous/low RAM. Require 0 <= low < high <= total. Start normal;
 * sample from the existing timer service no sooner than every 100 ms.
 * Enter at free <= low, leave at free >= high. No extra IRQ/allocator work.
 *
 * Each observed transition advances generation (starting at 1) and leaves
 * READABLE until take. Multiple unread transitions coalesce to the latest
 * sample; a generation gap reports this and short unsampled excursions can
 * disappear. No automatic reclamation, writeback or OOM policy. The owner
 * alone takes the level; poll does not consume it. On timer/epoch exhaustion,
 * SOURCE_CLOSED is reported until take (which returns CLOSED and retires the
 * source) or explicit remove/close. Removing
 * or closing cancels the timer and discards samples; no stale callback can
 * publish into a replacement set or subscription. A failed watch leaves no
 * timer/source slot. Other take errors zero all fields except status. */
struct os_event_memory_sample_v1 {
    uint64_t generation, free_pages;
    uint32_t status, pressure; /* pressure: 0=normal, 1=pressure latched */
};
struct os_event_token_v1 os_event_memory_watch_v1(uint64_t owner, uint64_t set,
                                                   uint64_t low, uint64_t high);
struct os_event_memory_sample_v1 os_event_memory_take_v1(uint64_t owner, uint64_t set,
                                                          uint64_t source);

#endif
