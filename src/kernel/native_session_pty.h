#ifndef MERIDIAN_KERNEL_NATIVE_SESSION_PTY_H
#define MERIDIAN_KERNEL_NATIVE_SESSION_PTY_H

#include "native_sessions.h"
#include <meridian/native.h>
#include <os/pty.h>

/* NATIVE_STREAMS=1. Private, trusted BSP API, no automatic login or ELF
 * execution. Same image, start, permanent kernel callback and OS_PROCESS_*
 * results as native_sessions.h. Open requires both registered authorities,
 * a new approved session, and a nonempty subset of these directions. It
 * creates a fresh private PTY, never a master from an existing console.
 * Input mode: OS_PTY_RAW if no stdin, otherwise a supported OS_PTY_* mode. */
enum { OS_SESSION_STDIN_V1 = 1, OS_SESSION_STDOUT_V1 = 2, OS_SESSION_STDERR_V1 = 4 };
struct os_process_start_v1 os_process_session_pty_open_v1(
    const uint8_t *image, size_t bytes, const uint8_t *start, uint32_t start_bytes,
    os_process_entry_v1 continuation, uint64_t session, uint32_t directions, uint32_t mode);
/* Approved leader only. Local numbers must match the same columns of its
 * live streams; no IPC inheritance. At most one child receives stdin at a
 * time; the leader cannot read until that child closes stdin or detaches.
 * No implicit transfer, including through the old session child API. */
struct os_process_start_v1 os_process_session_pty_child_v1(
    const uint8_t *image, size_t bytes, const uint8_t *start, uint32_t start_bytes,
    os_process_entry_v1 continuation, uint32_t extra_mask, struct meridian_native_handles_v1 inherit);
struct meridian_native_handles_v1 os_process_session_pty_handles_v1(void);

/* Supervisor only, by value. Master operations are nonblocking and return
 * OS_PTY_* results. Feed input, collect committed output, or close master
 * (remaining submitted input then EOF). Drain output before ending a
 * session: revocation or leader departure discards both queues. Cancel
 * affects only a present stream wait for the named process, never WAIT.
 * The supervisor's process poll also retires invalid session providers. */
uint32_t os_process_session_pty_input_v1(uint64_t session, uint32_t bytes, struct os_pty_data_v1);
struct os_pty_read_v1 os_process_session_pty_output_v1(uint64_t session, uint32_t limit);
uint32_t os_process_session_pty_hangup_v1(uint64_t session);
bool os_process_session_pty_cancel_v1(uint64_t pid);

#endif
