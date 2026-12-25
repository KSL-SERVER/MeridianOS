#ifndef OS_SCHEDULER_H
#define OS_SCHEDULER_H

#include <stdbool.h>
#include <stdint.h>

/* BSP only, after os_interrupts_init(). Except for the HAL tick hook, call
 * from thread context with interrupts enabled. Blocking/yield/exit under
 * a preemption guard is forbidden, except for the explicit park primitive. */
void os_scheduler_init(void);
void os_scheduler_wait(void); /* Console: wait for the next timer tick. */
typedef uint64_t os_thread_id;

struct os_thread_info {
    os_thread_id id;
    const char *name, *state;
    uint64_t dispatches;
};
typedef void (*os_thread_visit)(const struct os_thread_info *info, void *context);
/* Returns the number of reclaimed threads. Views are valid only during
 * the callback, which must not yield or change the scheduler. */
uint64_t os_scheduler_walk(os_thread_visit visit, void *context);

struct os_sched_result {
    char trace[7];
    uint64_t reclaimed, idle_runs, ticks;
};
/* A guarded caller or failed pair admission returns false with zero
 * output. A partial pair never runs or contributes to the join count. */
bool os_scheduler_demo(struct os_sched_result *result);

typedef void (*os_thread_entry)(void *argument);

/* Zero means creation failed. The name is copied; the argument must outlive
 * the entry function. Returning from entry is equivalent to os_thread_exit().
 * Release all ordinary mutexes before either form of exit; violation is fatal.
 * Each successful creation requires a single join to reclaim the stack. */
os_thread_id os_thread_create(const char *name, os_thread_entry entry, void *argument);
/* A cooperative thread may request a larger stack. Counts are in pages,
 * excluding the two guard pages. Regular and CPU tasks default to 4 pages.
 * Exited, unjoined workers retain their slot and mapped stack budget. A
 * cap or allocation failure returns zero without publishing a new ID. */
enum { OS_STACK_MIN_PAGES_V1 = 4, OS_STACK_MAX_PAGES_V1 = 16,
       OS_WORKER_MAX_V1 = 126, OS_WORKER_STACK_PAGES_V1 = 512 };
os_thread_id os_thread_create_sized_v1(const char *name, os_thread_entry entry,
                                       void *argument, uint32_t stack_pages);
/* Opt in only for CPU work using thread-private data, atomics or the
 * scheduler/synchronization APIs (including timer requests, not callback
 * dispatch). Do not enter non-reentrant services
 * (allocator, devices, module registry, logs, TTY) from these threads.
 * Existing os_thread_create() tasks and the service loop stay cooperative.
 * Base weights are 1/2/3 timer ticks per turn, not strict priorities.
 * A CPU worker holding an ordinary mutex can borrow a direct waiter's
 * larger weight for the current turn (see sync.h). No change to pick order. */
enum os_priority_v1 { OS_PRIORITY_LOW = 1, OS_PRIORITY_NORMAL, OS_PRIORITY_HIGH };
os_thread_id os_thread_create_cpu_v1(const char *name, os_thread_entry entry,
                                     void *argument, uint32_t priority);
struct os_thread_runtime_v1 {
    uint64_t cpu_ticks, preemptions;
    uint32_t priority; /* base weight, zero for cooperative */
};
bool os_thread_runtime_v1(os_thread_id id, struct os_thread_runtime_v1 *out);
/* BSP-wide PIT sample totals since scheduler initialization, including
 * work by already joined threads. Idle + console + worker equals total;
 * counters stop at UINT64_MAX samples, never wrap. These count acknowledged
 * IRQ ticks, not wall-clock busy time. Worker counts describe stored
 * states, not a deadline poll. System threads are absent from counts. */
struct os_scheduler_load_v1 {
    uint64_t total_ticks, idle_ticks, console_ticks, worker_ticks;
    uint32_t ready, running, sleeping, blocked, exited, reserved; /* blocked = park or join */
};
/* Trusted thread context with IRQs enabled. No callback/dispatch. Valid
 * aligned output is cleared on failure, including pre-init/IRQ contexts. */
bool os_scheduler_load_v1(struct os_scheduler_load_v1 *out);
os_thread_id os_thread_current_v1(void); /* zero before init or in an interrupt */
/* IPC_RECV_WORKER: exact live cooperative worker, not a system thread.
 * IRQs enabled in a thread with the BSP guard held. No pin or dispatch. */
bool os_scheduler_coop_worker_live_v1(os_thread_id id);
/* Optional internal liveness query (ANON_VIEWS=1). Exact, never-reused
 * thread ID. Reject idle, CPU-only, exited or absent threads. No pin. */
bool os_thread_cooperative_live_v1(os_thread_id id);
/* Optional read-only query (ANON_VIEWS=1). True only for an issued ID
 * unable ever to resume, whether exited awaiting join or already joined.
 * Ready, waiting, sleeping and unknown IDs do not count as retired. */
bool os_thread_retired_v1(os_thread_id id);
/* Cooperative console thread only, IRQs enabled, no outstanding guard. */
bool os_scheduler_service_context_v1(void);

/* Nestable, BSP-only; IRQs remain enabled while the caller holds a guard.
 * Suppress dispatch for short, bounded sections only. Unbalanced release,
 * overflow and non-thread calls fail. Final release honors any expired turn. */
bool os_preempt_disable_v1(void);
bool os_preempt_enable_v1(void);

/* Queue identity is an opaque, non-null address that must remain valid
 * until the caller retires its wait record. Publish the record under one
 * guard, then park atomically. On every return the same guard is held.
 * Absolute os_ticks() deadlines use the saturating (non-wrapping) BSP clock;
 * UINT64_MAX means forever. A deadline equal to now is already expired.
 * Wake requires a guard, fails on a stale/mismatched/timed-out waiter and
 * never dispatches inside the caller's queue mutation. */
enum os_park_result_v1 { OS_PARK_INVALID, OS_PARK_WAKE, OS_PARK_TIMEOUT, OS_PARK_CANCEL };
/* Preflight with exactly one guard held, before releasing any resources.
 * Remains true while the same thread retains that single guard. */
bool os_thread_can_park_v1(void);
enum os_park_result_v1 os_thread_park_v1(const void *queue, uint64_t deadline);
bool os_thread_wake_v1(os_thread_id id, const void *queue, bool cancel);

/* HAL only. IRQ source has been acknowledged, local IRQs remain disabled. */
void os_scheduler_tick_v1(void);

bool os_thread_join(os_thread_id id);
/* Join one worker by absolute os_ticks() deadline (UINT64_MAX: forever).
 * A worker already exited and unclaimed at entry is reaped immediately,
 * even with a past deadline. After blocking, a tie goes to timeout.
 * Only RECLAIMED ends the caller's obligation to provide live arguments.
 * A timeout drops this wait, not the target: another thread may join it
 * even before this caller resumes. BUSY denotes a competing joiner;
 * INVALID covers bad context, stale/system IDs and join cycles. */
enum os_join_result_v1 { OS_JOIN_INVALID, OS_JOIN_RECLAIMED, OS_JOIN_TIMEOUT, OS_JOIN_BUSY };
enum os_join_result_v1 os_thread_join_until_v1(os_thread_id id, uint64_t deadline);
void os_thread_yield(void);
void os_thread_sleep(uint32_t ticks);
_Noreturn void os_thread_exit(void);

#endif
