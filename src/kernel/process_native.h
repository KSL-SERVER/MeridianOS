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
 * gate. On successful EXIT the task never returns; its parent observes the
 * private reason below via os_process_wait_v1. A continuation returning
 * normally still gives OS_PROCESS_RETURNED, not a native exit. */
enum { OS_PROCESS_NATIVE_EXITED = 0x101 }; /* NOT a wire WAIT reason */
struct meridian_native_reply_v1 os_process_native_dispatch_v1(struct meridian_native_call_v1 call);

#endif
