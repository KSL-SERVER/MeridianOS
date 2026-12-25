#ifndef OS_IPC_CLOCK_H
#define OS_IPC_CLOCK_H
#include <stdint.h>

/* Private maintenance console, opt-in only; no handles or user pointers.
 * Each call requires the existing cooperative console service context.
 * Index is the already-selected kernel VT, never parsed from commands.
 * Poll performs no TTY output. Status takes a terminal result at most once.
 * No samples are returned by begin/cancel, and errors never carry a sample.
 * The same VT may replace its fully retired cancellation with an explicit
 * begin. Admission failure preserves it through the original expiry after
 * clean rollback. Samples, failures and timeouts cannot be replaced.
 * With SERVICE_RETRY_POLICY=1 a failed, fully retired query also gates
 * explicit retries on that VT. BUSY can mean cooldown or full restart
 * budget even when take reports IDLE. A denial schedules nothing. */
enum {
    OS_IPC_CLOCK_IDLE, OS_IPC_CLOCK_PENDING, OS_IPC_CLOCK_SAMPLE,
    OS_IPC_CLOCK_CANCELLED, OS_IPC_CLOCK_TIMEOUT, OS_IPC_CLOCK_UNAVAILABLE,
    OS_IPC_CLOCK_BUSY, OS_IPC_CLOCK_OTHER_VT, OS_IPC_CLOCK_FAILED
};
struct os_ipc_clock_result_v1 { uint64_t ns; uint32_t status, reserved; };
uint32_t os_ipc_clock_begin_v1(uint32_t vt);
void os_ipc_clock_poll_v1(uint32_t vt);
uint32_t os_ipc_clock_cancel_v1(uint32_t vt);
struct os_ipc_clock_result_v1 os_ipc_clock_take_v1(uint32_t vt);

#if OS_IPC_CLOCK_QUERY && OS_SERVICE_RETRY_POLICY
#include <os/service_retry.h>
/* Idle-only advice for the already-selected maintenance VT. Returns an
 * OS_RETRY_* decision; remaining PIT ticks are zero unless gated. Never
 * advances the ledger, consumes advice or changes the current receipt. */
uint32_t os_ipc_clock_retry_view_v1(uint32_t vt, uint64_t *remaining);
#endif

#endif
