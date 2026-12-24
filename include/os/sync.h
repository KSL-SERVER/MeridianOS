#ifndef OS_SYNC_H
#define OS_SYNC_H

#include <os/scheduler.h>

enum { OS_SYNC_WAITERS_V1 = 8, OS_MUTEX_HELD_V1 = 8 };
#define OS_SYNC_WAIT_FOREVER_V1 UINT64_MAX

enum os_sync_result_v1 {
    OS_SYNC_OK, OS_SYNC_TIMEOUT, OS_SYNC_CANCELLED, OS_SYNC_FULL, OS_SYNC_INVALID
};

/* BSP thread context only. Initialize with exclusive access, and keep each
 * initialized object at one address until its users (including waiters) have
 * returned. A deadline is an absolute PIT tick; UINT64_MAX waits forever.
 * Do not start blocking operations inside a caller-owned preemption guard.
 * Never edit the fields or use a queue as a raw park/wake key. Ordinary mutexes
 * are nonrecursive. Both explicit exit and return with a mutex held are
 * fatal; no automatic unlock. Acquire multiple locks in a
 * fixed order, unlock in reverse and hold only the associated mutex when
 * waiting on a condition. FIFO handoff; no general lock ordering checks
 * or recovery of abandoned ordinary locks.
 *
 * A CPU owner can extend its current turn up to the largest base weight
 * among CPU workers parked directly on any of its ordinary locks. Tick
 * expiry and outermost guard release recheck live waits; elapsed ticks
 * count across unlocks. Never stack weights, lend transitively, reorder
 * waiters, preempt cooperative owners or promise a latency bound. A
 * condition waiter lends only during a blocked mandatory relock. */
struct os_sync_queue_v1 {
    os_thread_id ids[OS_SYNC_WAITERS_V1];
    uint32_t count;
    /* Mutex only: places promised to sleepers and a bit per non-cancellable
     * relock already in ids[]. Uses former v1 tail padding on x86-64. */
    uint8_t reserved, relocks;
};
struct os_semaphore_v1 {
    struct os_sync_queue_v1 queue;
    uint32_t value, limit;
};
struct os_mutex_v1 {
    struct os_sync_queue_v1 queue;
    os_thread_id owner;
    bool initialized;
};

struct os_condition_v1 {
    struct os_sync_queue_v1 queue;
    struct os_mutex_v1 *mutex;
};

bool os_semaphore_init_v1(struct os_semaphore_v1 *s, uint32_t limit, uint32_t initial);
enum os_sync_result_v1 os_semaphore_take_v1(struct os_semaphore_v1 *s, uint64_t deadline);
bool os_semaphore_give_v1(struct os_semaphore_v1 *s);
bool os_semaphore_cancel_v1(struct os_semaphore_v1 *s, os_thread_id waiter);

bool os_mutex_init_v1(struct os_mutex_v1 *m);
/* At most OS_MUTEX_HELD_V1 locks per thread. A further distinct lock
 * returns FULL before taking ownership or queuing, even if uncontended.
 * As well as recursion or invalid use, INVALID rejects a blocking request
 * that would close a verified chain of live ordinary mutex waits back to
 * this caller. The refused request neither queues nor changes ownership.
 * This does not detect cycles through other wait types or predict future
 * lock ordering. A full queue or elapsed deadline still takes precedence
 * over this chain check. */
enum os_sync_result_v1 os_mutex_lock_v1(struct os_mutex_v1 *m, uint64_t deadline);
bool os_mutex_unlock_v1(struct os_mutex_v1 *m);
bool os_mutex_cancel_v1(struct os_mutex_v1 *m, os_thread_id waiter);

/* Independent, opt-in trusted cooperative BSP repair lock (not CPU
 * preemptible workers). A nonzero selector addresses
 * a kernel-owned object, not caller storage or a user permission. Capture
 * and keep the protected data alive independently until all users are gone.
 * No condition binding; at most one repair lock owned per thread. Ordinary
 * lock ownership still makes exiting fatal, including mixed ownership. */
enum { OS_REPAIR_MUTEX_LIMIT_V1 = 8 };
typedef uint64_t os_repair_mutex_v1;
enum os_repair_result_v1 {
    OS_REPAIR_OK, OS_REPAIR_TIMEOUT, OS_REPAIR_CANCELLED, OS_REPAIR_FULL,
    OS_REPAIR_INVALID, OS_REPAIR_OWNER_DEAD, OS_REPAIR_NOT_RECOVERABLE
};
os_repair_mutex_v1 os_repair_mutex_create_v1(void);
/* Destroy only with no owner and all outstanding wait calls returned; never
 * reuse a selector. Callers serialize object lifetime and must reinitialize
 * protected data before associating it with another object. */
bool os_repair_mutex_destroy_v1(os_repair_mutex_v1 lock);
/* Only OK and OWNER_DEAD grant ownership. OWNER_DEAD permits repair only;
 * do not use the protected data normally before marking it consistent.
 * A deadline bounds waiting, not immediate acquisition. A returning/exiting
 * worker may abandon this lock; panic/CPU/stack faults are not recovered. */
enum os_repair_result_v1 os_repair_mutex_lock_v1(os_repair_mutex_v1 lock, uint64_t deadline);
bool os_repair_mutex_mark_consistent_v1(os_repair_mutex_v1 lock);
/* Unlock before marking consistent poisons the object and grants no ownership
 * to any waiter. Only the current owner may mark consistent or unlock. */
bool os_repair_mutex_unlock_v1(os_repair_mutex_v1 lock);
bool os_repair_mutex_cancel_v1(os_repair_mutex_v1 lock, os_thread_id waiter);

/* Bind to one initialized mutex for the entire condition lifetime. Use
 * separate storage; keep both objects alive through every return, not just
 * until notification. Check the predicate in a loop under the mutex and
 * handle non-OK results explicitly. Change the predicate and signal or
 * broadcast under the same mutex. No credit is saved if nobody is waiting;
 * a wake does not guarantee the predicate.
 *
 * Wait publishes and releases atomically with respect to notification. OK,
 * TIMEOUT and CANCELLED all return with the mutex reacquired. The absolute
 * deadline and cancellation apply only to the condition wait, not the FIFO
 * relock, which may block indefinitely. Each sleeper reserves one of the
 * mutex's eight waiting places, shared across its conditions. FULL refuses
 * admission without releasing the mutex. Invalid context, missing
 * ownership or holding any other mutex returns INVALID before unlock
 * or queue admission.
 *
 * Signal selects the first live waiter; broadcast returns the number woken.
 * No wake (including non-owner calls) returns false/zero. Any thread may
 * cancel a still-parked condition waiter by ID. This targets its current
 * wait, not a particular past attempt. Neither cancel API can interrupt
 * a mandatory relock. */
bool os_condition_init_v1(struct os_condition_v1 *c, struct os_mutex_v1 *mutex);
enum os_sync_result_v1 os_condition_wait_v1(struct os_condition_v1 *c, uint64_t deadline);
bool os_condition_signal_v1(struct os_condition_v1 *c);
uint32_t os_condition_broadcast_v1(struct os_condition_v1 *c);
bool os_condition_cancel_v1(struct os_condition_v1 *c, os_thread_id waiter);

#endif
