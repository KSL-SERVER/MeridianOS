#ifndef OS_PTY_H
#define OS_PTY_H
#include <os/module.h>

enum { OS_PTY_PAIRS_V1=4, OS_PTY_RING_V1=128, OS_PTY_TRANSFER_V1=64 };
enum { OS_PTY_MASTER=1, OS_PTY_SLAVE=2 };
enum {
    OS_PTY_OK, OS_PTY_UNAVAILABLE, OS_PTY_INVALID, OS_PTY_STALE, OS_PTY_OWNER,
    OS_PTY_LIMIT, OS_PTY_EMPTY, OS_PTY_FULL, OS_PTY_EOF, OS_PTY_CLOSED
};

struct os_pty_handle_v1 { uint64_t generation; uint32_t side, reserved; };
struct os_pty_pair_v1 {
    uint32_t status, reserved;
    struct os_pty_handle_v1 master, slave;
};
struct os_pty_data_v1 { uint8_t data[OS_PTY_TRANSFER_V1]; };
struct os_pty_read_v1 { uint32_t status, bytes; struct os_pty_data_v1 payload; };

/* Acquire a live module reference before using the table, on a single-BSP
 * scheduler thread, not in IRQ/NMI. Owners are non-NULL, distinct kernel
 * object identities, never dereferenced. Keep each owner valid while its
 * side is open and close before retiring it. Handles check identity and
 * lifetime, not user credentials. No waits, pointers to data, or I/O.
 *
 * Both transfer lengths must be 1..64. Writes commit every byte or none:
 * FULL means insufficient room; CLOSED means the peer cannot receive.
 * Reads return up to the requested length, zero any unused tail, EMPTY
 * while the peer lives, and EOF only when all committed bytes are drained
 * after peer close. Errors return no bytes or data. Close drops queued
 * bytes destined for that side, leaves its already committed output for
 * the peer, and makes further calls on that handle CLOSED while the peer
 * remains. Both closed makes old handles STALE. Provider stop drops both
 * directions; old handles are STALE after restart, and tags are not reused.
 */
struct os_pty_module_v1 {
    struct os_module_iface_v1 abi;
    struct os_pty_pair_v1 (*open)(const void *master, const void *slave);
    uint32_t (*write)(const void *owner, struct os_pty_handle_v1, uint32_t bytes,
                      struct os_pty_data_v1 payload);
    struct os_pty_read_v1 (*read)(const void *owner, struct os_pty_handle_v1, uint32_t limit);
    uint32_t (*close)(const void *owner, struct os_pty_handle_v1);
};

#endif
