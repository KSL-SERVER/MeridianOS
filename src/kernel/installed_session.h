#ifndef OS_INSTALLED_SESSION_H
#define OS_INSTALLED_SESSION_H
#include "native_session_pty.h"
#include "process_init.h"

/* Private BSP handoff for an installed system with NATIVE_STREAMS.
 * This is the protected login owner's *post-redemption* interface, not
 * a credential or a user ABI. No default issuer. Nothing here can be
 * submitted by the terminal, a message, a PID or a startup record. */
struct os_login_claim_v1 {
    struct os_init_identity_v1 init, logind;
    /* Protected service terminal objects, not local handles. */
    uint64_t input, output, error, root, home;
    /* HOME is zero for layout A. request belongs to logind.generation.
     * claim is the durable creation ID; account/password are revisions.
     * deadline is the original finite transfer deadline, in kernel ticks. */
    uint64_t terminal, request, claim, account, password, deadline;
    struct os_session_grant_v1 grant;
};
struct os_login_binding_v1 {
    struct os_login_claim_v1 login;
    struct os_init_owner_v1 leader;
    uint64_t pty;
};

/* Register once before publication, from the permanent console.
 * Only resident, trusted, non-reentrant kernel callbacks. One BSP guard,
 * no I/O, parking, user calls, process ledger entry or retained pointer.
 *
 * take: reserve at most one already redeemed, explicitly shell-approved
 * session of the authentic logind. The secure input owner has stopped
 * capture and relinquished all bytes. Verify caller, request, purpose,
 * entropy/credential policy, root, HOME, enabled account and terminal;
 * never convert a check result, account directory or receipt to a grant.
 * On false reserve nothing. On true fill the entire claim. No replay,
 * even on subsequent failure. Requests strictly increase per service;
 * sessions strictly increase for this boot.
 *
 * current: fresh immutable reservation with zero leader/pty, or the full
 * committed binding. Return zero immediately on suspension, lost owner,
 * account or password change, stale terminal, mount or policy failure.
 * A revoked generation must never return again.
 * commit: under the same guard, independently revalidate this exact claim
 * and deadline and exclusively bind the actual reserved leader and PTY.
 * Do not report success to clients or schedule work inside this callback.
 * release: infallibly revoke or cancel this reservation (including partial
 * commit), from any guarded task. Quarantine the terminal until cleanup
 * including any unlocked state has been confirmed. The owner must also
 * revoke independently on service loss, even if the console never polls. */
struct os_login_source_v1 {
    uint32_t version, size;
    bool (*take)(struct os_login_claim_v1 *);
    struct os_login_binding_v1 (*current)(void);
    bool (*commit)(const struct os_login_binding_v1 *);
    void (*release)(const struct os_login_claim_v1 *);
};
bool os_process_login_source_v1(struct os_login_source_v1);
/* INSTALLED_LOGIN_FILES only. Pre-publication registration check;
 * never a generic session source or authorization to launch a shell. */
bool os_process_login_source_registered_v1(void);
/* This table uses os_process_init_poll_v1 for publication and collection.
 * The explicit verifier profile may instead register its private issuer
 * for synchronous publication; poll then only collects its Shells. No public
 * launch API, path or arguments. Only the checked /bin/mrdsh, with three
 * private PTY directions, can start here. Drain as in native_session_pty.h.
 * Revocation, service loss or exit invalidates the entire session. */
#endif
