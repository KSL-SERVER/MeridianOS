#ifndef OS_PTY_H
#define OS_PTY_H
#include <os/module.h>

enum { OS_PTY_PAIRS_V1=4, OS_PTY_RING_V1=128, OS_PTY_TRANSFER_V1=64 };
enum { OS_PTY_MASTER=1, OS_PTY_SLAVE=2 };
enum { OS_PTY_RAW=0, OS_PTY_LINE=1, OS_PTY_LINE_ECHO=2, OS_PTY_LINE_MAX=127 };
/* Optional mode, available only in a PTY_LINE_CLEAR=1 provider. */
enum { OS_PTY_LINE_CLEAR=3 };
enum {
    OS_PTY_OK, OS_PTY_UNAVAILABLE, OS_PTY_INVALID, OS_PTY_STALE, OS_PTY_OWNER,
    OS_PTY_LIMIT, OS_PTY_EMPTY, OS_PTY_FULL, OS_PTY_EOF, OS_PTY_CLOSED, OS_PTY_BUSY
};

struct os_pty_handle_v1 { uint64_t generation; uint32_t side, reserved; };
struct os_pty_pair_v1 {
    uint32_t status, reserved;
    struct os_pty_handle_v1 master, slave;
};
struct os_pty_data_v1 { uint8_t data[OS_PTY_TRANSFER_V1]; };
struct os_pty_read_v1 { uint32_t status, bytes; struct os_pty_data_v1 payload; };
struct os_pty_watch_v1 { uint64_t source; uint32_t status, reserved; };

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
    /* Optional tail: require abi.size through this entire member. Raw is
     * default. Only the live slave owner can select mode. A different mode
     * discards any pending (uncommitted) line but changes no queued byte;
     * selecting the same mode preserves pending input. Close discards
     * pending input; it never implicitly turns it into readable data.
     *
     * Line input accepts ASCII 0x20–0x7e, BS/DEL (erase last byte), and
     * LF/CR (each commits one LF-terminated line, including empty lines).
     * Other bytes are INVALID; no escape, signal, CRLF coalescing, or
     * Unicode policy. Echo is optional: visible byte, BS space BS on
     * successful erase, LF on submit. A master write atomically commits
     * pending edits, all completed lines and echo, or returns an error
     * without changing any of them. FULL can also mean the pending line
     * is full. Slave writes and both reads are unchanged byte streams.
     * Optional OS_PTY_LINE_CLEAR is LINE without echo, additionally consuming
     * Ctrl+U (0x15) to erase the whole uncommitted line (empty line is a
     * no-op). It never emits bytes, signals, EOF or readiness on its own;
     * a later submit applies the normal rules. A failure later in the same
     * write rolls back the erase too. Without PTY_LINE_CLEAR=1 selecting
     * this mode is INVALID. Old modes, including raw 0x15, are unchanged. */
    uint32_t (*set_input)(const void *owner, struct os_pty_handle_v1 slave, uint32_t mode);
    /* Optional tail, present only with PTY_PAIRS=EVENT_SETS=1. The caller
     * must own this live side AND the event set opened with its own kernel
     * identity cast to (uint64_t)(uintptr_t)owner. No pointer is dereferenced
     * or returned in an event. One live watch per side; repeated bind gets
     * BUSY. Drop the watch with os_event_remove_v1 or close the entire set.
     * Hold the module reference only across this call, never for the watch
     * or an event wait. Poll/wait (event_set.h) returns READABLE for buffered
     * input, READABLE|EOF after peer close and drain, and SOURCE_CLOSED for
     * local close/provider stop. A final terminal level belongs to the old
     * source; the event owner must remove it when done. This read source
     * never reports writable readiness.
     * The existing read operation remains authoritative and unchanged. */
    struct os_pty_watch_v1 (*watch_readable)(const void *owner, struct os_pty_handle_v1,
                                            uint64_t set);
    /* Optional independent tail (PTY_WRITABLE=1). Slave only, with the
     * same dual owner and generation checks as watch_readable. One source
     * per slave independent of its read watch. min_bytes (1..64) is the
     * room required for the next whole slave write, including in line/echo
     * mode: slave writes always feed the master's ordinary byte ring.
     *
     * WRITABLE is the current level, including on bind; a full or
     * insufficient ring clears it. It neither reserves bytes nor replaces
     * the write result. Either endpoint closing (or provider stop) retires
     * the write source as SOURCE_CLOSED, never EOF; no new bind to a closed
     * peer. A master handle cannot bind (INVALID). Remove the old source
     * or close the set; no registry reference is retained across waits. */
    struct os_pty_watch_v1 (*watch_writable)(const void *owner, struct os_pty_handle_v1 slave,
                                            uint64_t set, uint32_t min_bytes);
};

/* Acquire only the required prefix, and check the optional function. */
#define OS_PTY_MODULE_READ_EVENTS_SIZE_V1 ((uint32_t)offsetof(struct os_pty_module_v1, watch_writable))

/* Optional v1 extension (PTY_INPUT_READY=1). Acquire this full size and
 * check watch_input before use. The old table/prefixes do not change.
 *
 * The live master and event set must have the same trusted owner. One
 * input watch per pair, independent of both read watches and the slave
 * write watch. Pass the intended 1..64 byte master write. Ordinary RAW
 * checks the slave ring for that many bytes. In line modes the editor previews
 * the exact batch against the current pending line, with both rings empty.
 * INVALID input, or FULL even with empty rings, installs no source. Actual
 * backpressure installs a source at level zero. WRITABLE means both the
 * submitted lines and the echo would fit now. No byte is sent, reserved
 * or retained by the watch. Retry the original write and check its result.
 *
 * Either close, provider stop or input mode change retires this source as
 * SOURCE_CLOSED. In line modes ANY successful master write also retires
 * the preview, even if it only edits a pending line. Remove that source
 * and bind again for the next batch. Failed writes, unchanged mode, and
 * reads never invalidate a preview. RAW watches survive successful writes.
 * As with watch_readable, remove or close the set to reclaim the slot. */
struct os_pty_input_module_v1 {
    struct os_pty_module_v1 base;
    struct os_pty_watch_v1 (*watch_input)(const void *owner, struct os_pty_handle_v1 master,
                                         uint64_t set, uint32_t bytes, struct os_pty_data_v1 payload);
};

/* Optional PTY_TTY_QUERY=1, trusted kernel only. Acquire the full table
 * and test both functions. Earlier optional watch slots can be NULL;
 * check their pointers as well as the prefix size.
 *
 * open_query allocates one of the four pairs, returns only the caller's
 * master and attaches a private, non-addressable TTY consumer to its
 * slave. No attachment to a pre-existing pair, VT, keyboard or serial
 * stream. Use ordinary write/read/close on this master. Its owner must
 * provide its own bytes. The entire input batch must be printable ASCII,
 * BS/DEL or CR/LF. Each terminator ends a separate record. Raw queued
 * bytes include erasures: a write not ending in CR/LF must leave one
 * slot free for a terminator (also reflected by watch_input).
 *
 * step_query runs only on request and only on this master's first complete
 * record. It edits it using a fresh canonical TTY, without echo, and
 * returns the static uname or version text, or a fixed usage hint for
 * every other line. No command dispatch, signal, credential or device I/O.
 * OK commits one entire reply to the master ring and consumes one record.
 * EMPTY means no complete record; FULL means drain replies and retry.
 * Any failure leaves the queues unchanged. Read replies as a byte stream;
 * a long version can require multiple reads. Master close discards both
 * directions and retires the pair. Normal pairs remain independent. */
struct os_pty_query_open_v1 {
    uint32_t status, reserved;
    struct os_pty_handle_v1 master;
};
struct os_pty_query_module_v1 {
    struct os_pty_input_module_v1 input;
    struct os_pty_query_open_v1 (*open_query)(const void *owner);
    uint32_t (*step_query)(const void *owner, struct os_pty_handle_v1 master);
};

#endif
