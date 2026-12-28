#ifndef MERIDIAN_KERNEL_PROCESS_NATIVE_H
#define MERIDIAN_KERNEL_PROCESS_NATIVE_H

#include "process.h"
#include <meridian/native.h>

/* NATIVE_CONTEXT=1. Private kernel preparation, NOT a syscall entry.
 * Both spans are stable kernel snapshots for this call. Only the trusted
 * continuation runs (same restrictions as os_process_spawn_v1); the ELF
 * remains inactive. Its sealed mapping stays pinned across waits and
 * preemptions until detached cleanup. Failure of first-entry validation
 * skips the continuation (OS_PROCESS_NO_RETURN). No handles are inherited;
 * no automatic start. */
struct os_process_start_v1 os_process_native_prepare_v1(
    const uint8_t *image, size_t bytes, const uint8_t *start, uint32_t start_bytes,
    os_process_entry_v1 continuation);

/* Values only, from that continuation with the kernel root current and
 * no outer guard. INFO describes this private dispatcher, not an installed
 * gate. Only a trusted channel task with an assigned direction also
 * supports CLOSE/SEND/RECV. Addresses in those calls are integer VAs
 * in its own sealed mapping. Only the actual received prefix is written.
 * Separately, native_session_pty.h can assign READ/WRITE and CLOSE to
 * actual standard streams of an approved ordinary session.
 * On successful EXIT the task never returns; its parent observes the
 * private reason below via os_process_wait_v1. A continuation returning
 * normally still gives OS_PROCESS_RETURNED, not a native exit. */
enum { OS_PROCESS_NATIVE_EXITED = 0x101 }; /* NOT a wire WAIT reason */
struct meridian_native_reply_v1 os_process_native_dispatch_v1(struct meridian_native_call_v1 call);

#if OS_NATIVE_WAIT_DIAG
/* Supervisor launches a fixed parent. The parent alone issues the public
 * SPAWN and WAIT calls. This read-only trace never consumes a child. */
struct os_process_start_v1 os_process_native_wait_pair_v1(void);
struct os_process_wait_trace_v1 {
    uint64_t child, result, wakes, calls, child_calls, repeated;
};
struct os_process_wait_trace_v1 os_process_native_wait_trace_v1(uint64_t parent);
/* Supervisor only. Child turns from the fixed parent's successful WAIT,
 * after both normal exits with matching values and before parent reap.
 * No live lookup by child ID, no counters inferred from elapsed ticks. */
struct os_process_wait_turns_v1 { uint64_t timer, resumed, preempted; };
struct os_process_wait_turns_v1 os_process_native_wait_turns_v1(uint64_t parent);
#if OS_NATIVE_WAIT_IPC
/* Supervisor readout, success counts only. No message bytes or handles. */
struct os_process_wait_ipc_v1 { uint64_t sent, received, closes, wakes; };
struct os_process_wait_ipc_v1 os_process_native_wait_ipc_v1(uint64_t parent);
#endif
#endif

#if OS_NATIVE_GATE
/* Console supervisor only. Fixed, embedded native v1 clock sampler;
 * no supplied image, startup data, handles or code pointer. The private
 * EXITED value is the sampled interval in ticks (>=8; zero on a failed
 * measurement). These private reasons are not public WAIT codes. */
enum { OS_PROCESS_NATIVE_UNAVAILABLE = 0x102, OS_PROCESS_NATIVE_FAULT = 0x103 };
struct os_process_start_v1 os_process_native_clock_v1(void);
/* Console only, until successful wait; zero if absent. Confirmed user
 * timers, subsequent verified reentries, turns that switched to another
 * thread after user expiration, and hardware calls (including EXIT). */
struct os_process_clock_usage_v1 { uint64_t timer, resumed, preempted, calls; };
struct os_process_clock_usage_v1 os_process_native_clock_usage_v1(uint64_t pid);
#if OS_NATIVE_CLOCK_FX
/* Clock diagnostic only: private exit values 1, 2, 3 distinguish dirty
 * entry, marker setup and resumed state. Only a normal measured exit
 * after detach can return an observation; no register data is exposed. */
struct os_process_clock_fx_v1 { uint64_t switches, peer; };
struct os_process_clock_fx_v1 os_process_native_clock_fx_v1(uint64_t pid);
#endif
#endif

#endif
