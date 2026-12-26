#ifndef OS_INSTALLED_STORAGE_H
#define OS_INSTALLED_STORAGE_H

#include <stdbool.h>
#include <stdint.h>
#include <stddef.h>
#include "process.h"

/* Private BSP ledger adapter; not a syscall, extension of argv, transferable
 * lease or route to a disk. Available only in the installed reader built
 * with NATIVE_GATE and SERVICE_TASKS. No issuer is installed by default. */
enum {
    OS_STORAGE_MOUNT = 1, OS_STORAGE_DEVICE = 2,
    OS_STORAGE_BIND = 0, OS_STORAGE_READ = 7, OS_STORAGE_SEND = 9, OS_STORAGE_RECV = 10,
};
struct os_storage_epoch_v1 { uint64_t view, inventory; };
struct os_storage_actor_v1 {
    uint64_t pid, task, space, principal;
    uint32_t uid, gid;
    uint8_t digest[32];
};
struct os_storage_lease_v1 {
    uint64_t generation;
    struct os_storage_epoch_v1 epoch;
    struct os_storage_actor_v1 init, worker;
    uint64_t reader, error, ready_send, stop_recv, ready_recv, stop_send;
    uint32_t role, reserved;
};
struct os_storage_request_v1 {
    uint64_t serial, generation, handle, deadline;
    struct os_storage_actor_v1 current;
    uint32_t role, op, bytes, reserved;
    uint8_t data[8];
};
struct os_storage_reply_v1 {
    uint32_t status, bytes; /* D-028 status; send count has no returned data */
    uint8_t data[184];
};

/* Register once from the permanent supervisor BEFORE publication.
 * Permanent, trusted kernel functions only. These callbacks run under
 * one preemption hold, without VFS, allocation, scheduling or re-entry.
 * - live: the process ledger's nondelegable, immutable approval for this
 *   role's loaded child of init. Require the exact authorized mappings
 *   from this verified view, service credentials, open handles, proper
 *   parent relationship, reserved service UID and GID (1..999), and live tasks. Revoke on close, exit, identity
 *   or dependency change. Serials and lease generations are monotonic
 *   across both roles; zero means absent. No user-chosen identities.
 * - pending: one kernel-owned request from the authorized launch path
 *   (BIND) or captured from a verified current process with its complete
 *   destination already reserved. No user pointer. BIND, READ and RECV
 *   have zero data. READ accepts exactly one record and a finite deadline;
 *   SEND is nonblocking. Every poll has a fresh serial. The caller parks
 *   outside this service and handles AGAIN against the original deadline.
 * - finish: infallible synchronous copy to the same kernel reservation.
 *   Never retain the pointer or wake a process until outside the guard.
 *   When a request is withdrawn, no reply may be expected for that serial.
 * No caller may submit a raw lease, snapshots, PID or endpoint as input. */
struct os_storage_source_v1 {
    uint32_t version, size;
    struct os_storage_lease_v1 (*live)(uint32_t role);
    struct os_storage_request_v1 (*pending)(void);
    void (*finish)(uint64_t serial, const struct os_storage_reply_v1 *);
};

bool os_installed_storage_source_v1(struct os_storage_source_v1 source);
/* Diagnostic numbers only, both zero until the whole set passes review. */
struct os_storage_epoch_v1 os_installed_storage_epoch_v1(void);
/* Under a single process guard: same checked publication and a resident
 * ledger source. NOT authority to spawn a child or run a program. */
bool os_installed_storage_committed_v1(struct os_storage_epoch_v1 epoch);
/* Same single-guard requirement. Descriptive mount generations only;
 * zero root on failure, zero home for layout A. Not a write lease. */
struct os_storage_mounts_v1 { uint64_t root, home; };
struct os_storage_mounts_v1 os_installed_storage_mounts_v1(struct os_storage_epoch_v1 epoch);

/* One successful init loan per boot. Permanent console only, no guard.
 * The trusted launch routine may enter a process guard and observe the
 * epoch, but must neither reenter VFS nor retain the image. It must perform
 * independent approval and either publish one task or roll back entirely. */
typedef struct os_process_start_v1 (*os_installed_init_v1)(
    struct os_storage_epoch_v1, const uint8_t *, size_t);
struct os_process_start_v1 os_installed_borrow_init_v1(os_installed_init_v1 launch);

/* Private one-step handoff of an independently pinned MRDSYS service
 * (mountd, deviced or logind). An active init PID and the expected epoch
 * are additional constraints, never credentials. The resident ledger
 * callback must independently match an actual parked request. Stage an
 * inactive address space only; no publication until after VFS release. */
typedef bool (*os_installed_child_stage_v1)(struct os_storage_epoch_v1,
                                           uint32_t, const uint8_t *, size_t);
bool os_installed_borrow_child_v1(struct os_storage_epoch_v1, uint64_t init_pid,
                                  uint32_t role, os_installed_child_stage_v1);
/* Separate fixed role 1, never selected through a service ticket. The
 * registered launcher must independently approve the actual login,
 * ordinary session and pending terminal reservation before staging. */
bool os_installed_borrow_shell_v1(struct os_storage_epoch_v1, uint64_t init_pid,
                                  os_installed_child_stage_v1);

/* Permanent console, no guard. Process at most one pending request.
 * False: no dispatch; recheck the epoch before retrying. On media loss
 * fail all pending work and retire the service group, never rebind. */
bool os_boot_storage_step_v1(void);

#endif
