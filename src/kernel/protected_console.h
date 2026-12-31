#ifndef OS_PROTECTED_CONSOLE_H
#define OS_PROTECTED_CONSOLE_H
#include "process_init.h"

/* Installed deployment only, single BSP. Private kernel callbacks, not
 * a syscall or transferable authority. Register once on the permanent
 * console, before publication. All callbacks run under a single guard:
 * nonblocking resident state, no I/O waits, reentry or retained pointers.
 *
 * A dedicated, explicitly authorized device, never a maintenance VT,
 * keyboard queue, serial transcript, log or process stream. hold takes
 * exclusive custody (or fails without an acquisition); current checks
 * that exact nonreusable lease. mode discards all input, decoder state
 * and displayed/session history at each boundary, then presents only
 * the appropriate fixed prompt. No local echo, replay or typeahead.
 * next delivers ONE fresh unsigned ASCII key, EMPTY, or anything else
 * on loss/overrun. The device must remove and scrub consumed data.
 * output accepts all bytes or fails; only ordinary PTY output reaches
 * it. release is infallible: erase, detach and never reroute old input. */
enum { OS_CONSOLE_ISOLATE, OS_CONSOLE_NAME, OS_CONSOLE_SECRET, OS_CONSOLE_SESSION,
       OS_CONSOLE_EMPTY = 0x10000 };
struct os_console_device_v1 {
    uint32_t version, size;
    bool (*hold)(uint64_t terminal);
    bool (*current)(uint64_t terminal);
    bool (*mode)(uint64_t terminal, uint32_t phase);
    uint32_t (*next)(uint64_t terminal);
    bool (*output)(uint64_t terminal, const uint8_t *data, uint32_t bytes);
    void (*release)(uint64_t terminal);
};

struct os_console_lease_v1 {
    struct os_init_identity_v1 init, logind;
    uint64_t input, output, error, root, home, terminal;
};
struct os_console_binding_v1 {
    struct os_console_lease_v1 lease;
    uint64_t request, deadline, session;
    struct os_init_owner_v1 leader;
    uint64_t pty;
};

/* Independent trusted login owner. current checks the actual service,
 * mounted views, credentials, policy and delegated objects. Zero request
 * means approved to collect, nonzero request binds that exact attempt;
 * nonzero session requires independent successful redemption, not a
 * receipt. With a leader also verify the exact reserved PTY and leader.
 * No recursion into the console, process ledger or boot issuer.
 * deposit accepts the exact pending challenge into protected, revocable
 * custody ONCE, never exposing bytes to logind or ordinary callers. No
 * derivation under this guard. discard immediately revokes and scrubs
 * even a partial deposit or session. Do not retry a failed deposit. */
struct os_console_vault_v1 {
    uint32_t version, size;
    bool (*current)(const struct os_console_binding_v1 *);
    bool (*deposit)(const struct os_console_binding_v1 *, const uint8_t name[24],
                    const uint8_t *secret, uint32_t bytes);
    void (*discard)(const struct os_console_binding_v1 *);
};
bool os_console_source_v1(struct os_console_device_v1);
bool os_console_vault_v1(struct os_console_vault_v1);
/* INSTALLED_LOGIN_FILES only. Before root publication: registered
 * device and vault, not an active lease or permission to take input. */
bool os_console_vault_registered_v1(void);
bool os_console_poll_protected_v1(void); /* unguarded permanent console only */

/* Below: one existing BSP guard, never IRQ. Boot issuer checks the
 * actual private scheduler reservations and sealed deployment bindings.
 * hold requires both registered providers, not just a device. Only
 * current may run off the permanent console. detach is final for logind
 * but retains isolation for the remainder of ordered shutdown. Nothing
 * in this group starts input or authenticates a service by itself. */
uint64_t os_console_hold_v1(const struct os_init_identity_v1 *init, uint64_t root,
                            uint64_t home, uint64_t input, uint64_t output, uint64_t error);
bool os_console_bind_v1(const struct os_init_identity_v1 *, uint64_t,
                        const struct os_init_identity_v1 *logind);
bool os_console_current_v1(const struct os_init_identity_v1 *, uint64_t,
                           const struct os_init_identity_v1 *logind);
void os_console_detach_v1(const struct os_init_identity_v1 *, uint64_t,
                          const struct os_init_identity_v1 *logind);
void os_console_release_v1(const struct os_init_identity_v1 *, uint64_t);

/* Explicit verifier only. Under the original guard: actual worker
 * samples 0 invalid, 1 idle, 2 waiting, 3 complete; only the permanent
 * console can isolate an unclaimed prompt and confirm it was cleared. */
uint32_t os_console_input_state_v1(const struct os_console_lease_v1 *);
bool os_console_quiesce_v1(const struct os_console_lease_v1 *);

/* Trusted broker for the actual logind task, not user pointers. begin
 * explicitly arms a fresh finite attempt. capture: 0 waiting, 1..23 name
 * length, UINT32_MAX error. Name tail always zero. No secret read API. */
bool os_console_begin_v1(const struct os_console_lease_v1 *);
uint32_t os_console_capture_v1(const struct os_console_lease_v1 *, uint64_t request,
                              uint64_t deadline, uint8_t name[24]);
bool os_console_submit_v1(const struct os_console_lease_v1 *, uint64_t request);

/* INSTALLED_TRUST_RDSEED only. The trusted credential owner supplies a
 * stable private copy of the exact submitted binding (no session yet)
 * and a disjoint, resident, exclusive 16-byte kernel slot. Permanent
 * console only, no guard. Never a user pointer, callback, worker or log.
 * At most one draw for this request. Failure clears the slot and forbids
 * use. Revalidate before consumption; cancel on any failure and wipe on
 * every exit. Neither a successful draw nor a claim authenticates. */
bool os_console_login_random_v1(const struct os_console_binding_v1 *, uint8_t out[16]);

/* Login owner only. claim: post-redemption, leader and pty still zero.
 * commit: same reservation, now with actual leader and new LINE_ECHO
 * pair. Both are console-only. bound validates the exact current phase;
 * cancel is idempotent, by original request, including a lost reply.
 * bound/cancel serve the trusted ledger even from worker guards. */
bool os_console_claim_v1(const struct os_console_binding_v1 *);
bool os_console_commit_v1(const struct os_console_binding_v1 *);
bool os_console_bound_v1(const struct os_console_binding_v1 *);
void os_console_cancel_v1(const struct os_console_lease_v1 *, uint64_t request);
#endif
