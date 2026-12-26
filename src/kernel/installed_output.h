#ifndef OS_INSTALLED_OUTPUT_H
#define OS_INSTALLED_OUTPUT_H
#include "installed_session.h"

/* Kernel-private HOME output provider. Register only a permanent trusted
 * implementation before any process is issued. All pointers are borrowed
 * synchronously, never retained. The login, foreground and handles come
 * from the guarded process ledger, not from the requesting user. */
struct os_home_job_v1 {
    struct os_login_binding_v1 binding;
    uint64_t writer;                   /* leader's newly issued local slot */
    struct os_init_owner_v1 child;     /* zero until exact delegation */
    uint64_t output;                   /* independent child slot or zero */
    uint32_t mode, length;             /* 1 replace or 2 append, 1..31 */
    uint8_t name[32];                  /* copied single leaf; zero tail */
};

/* offer, advance and abort run under one process guard: no blocking,
 * ledger entry, callbacks into user space, I/O or borrowed pointer escape.
 * offer sees the reserved login before sealing. It never grants a file.
 * advance(1) binds a reserved foreground child before its publication;
 * (2) accepts exactly bytes copied from the active writer, all or none;
 * (3) observes an off-stack, released and successfully WAITed normal
 * zero-status child with no remaining writers. 1/3 use NULL,0; 2 uses
 * 1..256 bytes. On failure the stream must not be publishable.
 * abort discards an open stream (no publication) exactly once on revocation,
 * explicit abandon or error. The leader's writer identifies the stream;
 * the child fields can be populated even when delegation failed.
 *
 * stage and finish run without the guard on the actual shell's kernel task.
 * Never use a job or leaf alone as authority: independently check the
 * credential, current binding, HOME, directory, target and storage fences.
 * Recheck os_process_home_current_v1(job) on acquisition and before commit;
 * guarantee the authority remains pinned throughout publication.
 * stage(false) leaves nothing open. finish always consumes, returns true
 * ONLY for a verified commit, and quarantines uncertain writes. No unlock
 * callback can race abort: a revoked in-flight stage is discarded on return.
 * Revoke separately on lost authority; do not depend on a future syscall. */
enum { OS_HOME_DELEGATE = 1, OS_HOME_WRITE = 2, OS_HOME_COLLECTED = 3 };
struct os_home_source_v1 {
    uint32_t version, size;
    bool (*offer)(const struct os_login_claim_v1 *);
    bool (*stage)(const struct os_home_job_v1 *);
    bool (*advance)(const struct os_home_job_v1 *, uint32_t, const uint8_t *, uint32_t);
    bool (*finish)(const struct os_home_job_v1 *);
    void (*abort)(const struct os_home_job_v1 *);
};
bool os_process_home_source_v1(struct os_home_source_v1);
bool os_process_home_current_v1(const struct os_home_job_v1 *);
#endif
