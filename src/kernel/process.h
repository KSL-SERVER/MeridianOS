#ifndef MERIDIAN_KERNEL_PROCESS_H
#define MERIDIAN_KERNEL_PROCESS_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

/* PROCESS_TASKS=1. Private BSP kernel interface, never a syscall ABI.
 * Enter from the unguarded console supervisor or the currently bound
 * main task. No IRQ or nested-guard callers. Task IDs, process IDs and
 * IPC principals are independent namespaces. Zero is never a child ID. */
enum {
    OS_PROCESS_OK, OS_PROCESS_CONTEXT, OS_PROCESS_INVALID, OS_PROCESS_LIMIT,
    OS_PROCESS_IDENTITY, OS_PROCESS_IMAGE, OS_PROCESS_THREAD, OS_PROCESS_PENDING,
    OS_PROCESS_TIMEOUT, OS_PROCESS_CANCELLED, OS_PROCESS_RETRY
};
enum { OS_PROCESS_RETURNED = 1, OS_PROCESS_NO_RETURN };
struct os_process_start_v1 { uint64_t pid; uint32_t status, reserved; };
struct os_process_wait_v1 { uint32_t status, reason, value, reserved; };
/* Immutable kernel span, with the same contract as os_user_space_create_v1.
 * The image stays inactive. Only entry, a permanent trusted kernel function
 * subject to CPU worker restrictions, runs. Its return value is recorded;
 * directly leaving via os_thread_exit records NO_RETURN instead. */
typedef uint32_t (*os_process_entry_v1)(void);
struct os_process_start_v1 os_process_spawn_v1(const uint8_t *image, size_t bytes,
                                                os_process_entry_v1 entry);
uint64_t os_process_current_v1(void); /* zero outside a bound task */
uint64_t os_process_child_after_v1(uint64_t after); /* next owned ID, zero if none */
/* Zero deadline: poll; otherwise absolute os_ticks(), UINT64_MAX forever.
 * Supervisor may only poll. Only OK consumes the result. Retry after a
 * failed inactive-space check; it never releases a second task or identity. */
struct os_process_wait_v1 os_process_wait_v1(uint64_t child, uint64_t deadline);
/* The console can cancel a currently parked parent waiting for this child.
 * Does not cancel the child or pre-arm a future cancellation. */
bool os_process_cancel_wait_v1(uint64_t child);
/* Console service loop: detach and finalize at most one departed task. */
bool os_process_poll_v1(void);

/* Scheduler/ledger glue only. Never call these from a process entry. */
uint64_t os_scheduler_process_start_v1(void);
uint64_t os_scheduler_process_collect_v1(void);
#if OS_SERVICE_TASKS || OS_NATIVE_SESSIONS
bool os_scheduler_process_live_v1(uint64_t task);
#endif
void os_process_run_v1(void);

#endif
