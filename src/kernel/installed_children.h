#ifndef OS_INSTALLED_CHILDREN_H
#define OS_INSTALLED_CHILDREN_H
#include "process_init.h"

/* Kernel-resident issuer, registered before publication. Not readable
 * from a boot volume, not a user ABI or a process creation entry point.
 * Only the permanent supervisor registers. No replacement or retries. */
struct os_child_five_v1 { uint64_t input, output, error, send, recv; };
struct os_child_grant_v1 {
    struct os_init_identity_v1 init, worker;
    struct os_child_five_v1 local, objects;
    uint64_t image, reader, query, ready_recv, stop_send;
    uint32_t role, reserved;
};

/* reserve is given the real, still-invisible scheduler and IPC owner. It
 * must obtain a fresh non-login service identity, program and exact
 * directional delegations from this init generation. No resource can be
 * inferred from a path, PID or digest. Local values are per child (the
 * reserved storage reader is 1); objects correspond to the init slots.
 * query identifies a distinct reserved, read-only observation grant.
 * logind additionally needs the actual protected terminal, credential
 * and session providers. No such issuer is installed by default.
 *
 * current returns a fresh immutable record for the requested MRDSYS
 * role (6 mountd, 3 deviced, 5 logind), zero on any lost dependency.
 * Generations increase across ALL workers; revocation is permanent.
 * commit is infallible. release rolls back even partial reserve or drops
 * the retired generation; parent loss revokes all dependencies without
 * making later release unsafe. Calls execute synchronously under one BSP
 * guard; never reenter the ledger, block, start I/O or retain pointers.
 * write can only accept a bounded copy for this exact service's stderr;
 * it must independently verify the authority. No delegation to users. */
struct os_child_authority_v1 {
    uint32_t version, size;
    bool (*reserve)(struct os_init_identity_v1 init, struct os_init_owner_v1 worker,
                    uint32_t role);
    struct os_child_grant_v1 (*current)(uint32_t role);
    void (*commit)(struct os_init_owner_v1 owner);
    void (*release)(struct os_init_owner_v1 owner);
    struct os_init_answer_v1 (*write)(const struct os_init_request_v1 *);
};
bool os_process_installed_children_v1(struct os_child_authority_v1 authority);
#endif
