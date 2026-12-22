#ifndef OS_SYNC_H
#define OS_SYNC_H

#include <os/scheduler.h>

enum { OS_SYNC_WAITERS_V1 = 8 };
#define OS_SYNC_WAIT_FOREVER_V1 UINT64_MAX

enum os_sync_result_v1 {
    OS_SYNC_OK, OS_SYNC_TIMEOUT, OS_SYNC_CANCELLED, OS_SYNC_FULL, OS_SYNC_INVALID
};

/* BSP thread context only. Initialize with exclusive access, and keep each
 * initialized object at one address until its users (including waiters) have
 * returned. A deadline is an absolute PIT tick; UINT64_MAX waits forever.
 * Do not start blocking operations inside a caller-owned preemption guard.
 * Waiters are served FIFO. This baseline does not implement priority
 * inheritance or recover a mutex abandoned by a dead owner. */
struct os_sync_queue_v1 {
    os_thread_id ids[OS_SYNC_WAITERS_V1];
    uint32_t count;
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

bool os_semaphore_init_v1(struct os_semaphore_v1 *s, uint32_t limit, uint32_t initial);
enum os_sync_result_v1 os_semaphore_take_v1(struct os_semaphore_v1 *s, uint64_t deadline);
bool os_semaphore_give_v1(struct os_semaphore_v1 *s);
bool os_semaphore_cancel_v1(struct os_semaphore_v1 *s, os_thread_id waiter);

bool os_mutex_init_v1(struct os_mutex_v1 *m);
enum os_sync_result_v1 os_mutex_lock_v1(struct os_mutex_v1 *m, uint64_t deadline);
bool os_mutex_unlock_v1(struct os_mutex_v1 *m);
bool os_mutex_cancel_v1(struct os_mutex_v1 *m, os_thread_id waiter);

#endif
