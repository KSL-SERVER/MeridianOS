#ifndef MERIDIAN_KERNEL_NATIVE_SESSIONS_H
#define MERIDIAN_KERNEL_NATIVE_SESSIONS_H

#include "process.h"

/* NATIVE_SESSIONS=1. Private BSP kernel interface; not a syscall ABI.
 * This is the result of an already-authorized ordinary login, NOT an
 * authentication protocol. No names, secrets, or user-provided identities.
 * Session and view are separately issued, nonzero, nonreusable generations.
 * Primary and supplementary IDs: 1000..UINT32_MAX-1 in this profile.
 * Supplementary groups are strictly increasing, exclude the primary GID,
 * and have a zero tail. No implicit groups or elevation. */
enum { OS_SESSION_CHILDREN_V1 = 1, OS_SESSION_EXTRA_V1 = 7 };
struct os_session_grant_v1 {
    uint64_t session, view;
    uint32_t uid, gid, extra[OS_SESSION_EXTRA_V1], count, umask, flags;
};
struct os_session_effective_v1 {
    uint32_t status, reserved; /* OS_PROCESS_OK or invalid identity */
    struct os_session_grant_v1 grant;
};

/* Install once from the permanent console supervisor. Both functions are
 * permanent trusted kernel code, nonblocking, non-reentrant, callable on
 * the BSP while guarded from any process or console. Their authoritative
 * state changes only outside a guarded operation; never call the process
 * ledger, park or enter the VFS here.
 *
 * ready_view: zero unless the verified installed root and required HOME
 * are ready for ordinary sessions. Replacement/loss revokes that generation.
 * approved: immutable result from the authenticated login owner for the
 * named session, or all zero. Never use a locked account, catalogue row,
 * volume snapshot or a caller-provided number as proof. A suspended or
 * revoked session cannot be restored under either the same session ID
 * or a previous root publication. No provider is installed by default. */
struct os_session_source_v1 {
    uint32_t version, size;
    uint64_t (*ready_view)(void);
    struct os_session_grant_v1 (*approved)(uint64_t session);
};
bool os_process_session_source_v1(struct os_session_source_v1 source);

/* Same immutable kernel snapshots and permanent trusted continuation as
 * os_process_native_prepare_v1; the ELF stays inactive. Open is supervisor
 * only, in increasing session order. No user pointer, mapped file, IPC
 * right or stream is transferred. The signed-in leader alone can request
 * an explicit child if permitted. The child's extra mask can only tighten
 * the parent's mask and its delegation right is always cleared. */
struct os_process_start_v1 os_process_session_open_v1(
    const uint8_t *image, size_t bytes, const uint8_t *start, uint32_t start_bytes,
    os_process_entry_v1 continuation, uint64_t session);
struct os_process_start_v1 os_process_session_child_v1(
    const uint8_t *image, size_t bytes, const uint8_t *start, uint32_t start_bytes,
    os_process_entry_v1 continuation, uint32_t extra_mask);
/* By-value diagnostic snapshot only; check status first. Never cache this
 * as authority for a future access. On error uid/gid are UINT32_MAX.
 * Supervisor revocation forgets all bindings, without killing processes. */
struct os_session_effective_v1 os_process_session_current_v1(void);
bool os_process_session_revoke_v1(uint64_t session);

#endif
