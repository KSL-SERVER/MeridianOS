#ifndef OS_PROCESS_INIT_H
#define OS_PROCESS_INIT_H
#include "installed_storage.h"

/* Private D-029 deployment build only. Not a syscall, a boot-record
 * extension or a way for a caller to provide the image to be executed. */
enum {
    OS_INIT_INPUT = 1, OS_INIT_OUTPUT, OS_INIT_ERROR, OS_INIT_READY, OS_INIT_STOP,
    OS_INIT_PROGRAM, OS_INIT_PASS_READY, OS_INIT_CHILD_READY, OS_INIT_CHILD_STOP,
    OS_INIT_PASS_STOP, OS_INIT_SLOTS = 20
};
struct os_init_owner_v1 { uint64_t pid, task, space, principal; };
struct os_init_identity_v1 {
    struct os_storage_epoch_v1 epoch;
    struct os_storage_actor_v1 actor;
    uint64_t generation;
};
struct os_init_slot_v1 {
    struct os_init_owner_v1 owner;
    struct os_storage_epoch_v1 epoch;
    uint64_t generation, local, object;
    uint32_t role, kind;
    uint8_t digest[32];
};
struct os_init_request_v1 {
    struct os_init_identity_v1 identity;
    uint64_t subject, deadline;
    uint32_t op, slot, bytes, reserved;
    uint8_t data[256];
};
struct os_init_answer_v1 { uint64_t status, value; uint8_t data[64]; };

/* Permanent, trusted, synchronous service authorities only. Register
 * once, from the console before root publication. One guard, no IRQ,
 * no scheduling, file I/O, ledger reentry or borrowed addresses retained.
 *
 * reserve: the scheduler has privately reserved the REAL task and stack.
 * Obtain every resource before returning true, including the service-only
 * terminal, supervisor, service image bindings, login/storage providers
 * and dedicated channel reservations. No ordinary login is implied.
 * release: infallibly drop everything for this owner on failure (including
 * a partial reserve) or off-stack departure. Never reuse a generation.
 *
 * current/slot: fresh read-only lookups in the issuer's live protected
 * tables. Return zero on missing, revoked or unavailable dependencies.
 * Slots 0..4: init (role 4) in enum order through STOP. Slots 5..19:
 * mountd (6), deviced (3), logind (5), each PROGRAM..PASS_STOP.
 * Each slot binds the role's immutable build digest. Object numbers
 * identify distinct permanent reservations, NOT transport tokens. The
 * two ends of each child channel share one object. A one-use delegation
 * remains a reservation, not a second usable end after transfer.
 *
 * perform: one bounded, independently authorized step, no user pointer;
 * receive consumes only after the complete destination has been reserved.
 * Write/send carry exactly bytes of copied data. SPAWN, WAIT and child
 * channel requests are never forwarded to this callback.
 * Return only a committed outcome (AGAIN for an unfinished poll); the
 * provider may never synthesize a PID, exit or readiness notification.
 * No data except the reported prefix on successful receive.
 * poll: non-consuming level check by the console for a parked IO
 * operation. Return 0 while pending, 1 when retryable (including close),
 * 2 to cancel this wait. A stale binding must also fail current/slot.
 * This service runtime is not installed in the current boot catalog. */
struct os_init_source_v1 {
    uint32_t version, size;
    bool (*reserve)(struct os_init_owner_v1, struct os_storage_epoch_v1);
    struct os_init_identity_v1 (*current)(void);
    struct os_init_slot_v1 (*slot)(uint32_t index);
    void (*release)(struct os_init_owner_v1);
    struct os_init_answer_v1 (*perform)(const struct os_init_request_v1 *);
    uint32_t (*poll)(struct os_init_identity_v1, uint64_t subject, uint32_t op);
};
bool os_process_init_source_v1(struct os_init_source_v1);
struct os_process_start_v1 os_process_installed_init_v1(void);
void os_process_init_poll_v1(void);
bool os_process_installed_drained_v1(void);

#endif
