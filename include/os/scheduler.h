#ifndef OS_SCHEDULER_H
#define OS_SCHEDULER_H

#include <stdbool.h>
#include <stdint.h>

/* BSP only, after os_interrupts_init(). Call from ordinary kernel code with
 * interrupts enabled, never from an IRQ handler or inside a critical section. */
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
bool os_scheduler_demo(struct os_sched_result *result);

typedef void (*os_thread_entry)(void *argument);

/* Zero means creation failed. The name is copied; the argument must outlive
 * the entry function. Returning from entry is equivalent to os_thread_exit().
 * Each successful creation requires a single join to reclaim the stack. */
os_thread_id os_thread_create(const char *name, os_thread_entry entry, void *argument);
bool os_thread_join(os_thread_id id);
void os_thread_yield(void);
void os_thread_sleep(uint32_t ticks);
_Noreturn void os_thread_exit(void);

#endif
