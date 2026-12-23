#ifndef OS_PIPE_FD_H
#define OS_PIPE_FD_H

#include <os/pipe.h>

enum { OS_PIPE_FD_SLOTS_V1 = 12 };
struct os_pipe_fd_v1 { uint64_t generation; uint32_t slot, reserved; };
struct os_pipe_fd_pair_v1 {
    uint32_t status, reserved;
    struct os_pipe_fd_v1 reader, writer;
};

/* Kernel-private v1, built with PIPE_FDS=1 (requires PIPE_PAIRS=1).
 * Same trusted BSP thread and nonzero assigned-owner contract as pipe.h.
 * These opaque handles aren't process descriptors or credentials, and
 * callers cannot import, duplicate or transfer underlying ends. The raw
 * pipe API cannot address descriptor-backed ends. Owner
 * IDs must differ. The table has 12 shared slots; the lowest free slots
 * are used. Reserve both before opening the backing pipe; a failed call
 * publishes neither descriptor and returns no usable handles.
 *
 * Read/write use the same limits, atomicity, EMPTY/FULL/EOF/BROKEN and
 * zero error payloads as the raw pipe. Direction is stored in the table.
 * Close each descriptor before retiring its owner; a successful close
 * consumes the descriptor and closes its underlying end once. Later use
 * of the same descriptor is STALE even before the opposite end closes.
 * No runtime unload or blocking I/O. */
struct os_pipe_fd_pair_v1 os_pipe_fd_create_v1(uint64_t reader_owner, uint64_t writer_owner);
uint32_t os_pipe_fd_write_v1(uint64_t owner, struct os_pipe_fd_v1 fd,
                              uint32_t bytes, struct os_pipe_data_v1 data);
struct os_pipe_read_v1 os_pipe_fd_read_v1(uint64_t owner, struct os_pipe_fd_v1 fd, uint32_t limit);
uint32_t os_pipe_fd_close_v1(uint64_t owner, struct os_pipe_fd_v1 fd);

/* Optional bridge, linked only with PIPE_FD_EVENTS=1 (requires both
 * PIPE_FDS=1 and EVENT_SETS=1). The same trusted owner must own the live
 * read descriptor and event set. One live watch per reader; BUSY never
 * replaces it. Result has zero source/reserved on error; status is pipe.
 *
 * READABLE means data; consuming the last byte clears it while the writer
 * is live, or changes it to READABLE|EOF once the writer has closed. Own
 * close publishes SOURCE_CLOSED, distinct from EOF. It remains until the
 * set owner removes it; it never follows the recycled descriptor. Remove
 * via os_event_remove_v1 or close the set to detach; no provider or set
 * is pinned. Snapshots reserve no bytes. No raw-pipe watch. */
enum { OS_PIPE_FD_WATCH_BUSY = 12 };
struct os_pipe_fd_watch_v1 { uint64_t source; uint32_t status, reserved; };
struct os_pipe_fd_watch_v1 os_pipe_fd_watch_readable_v1(
    uint64_t owner, struct os_pipe_fd_v1 reader, uint64_t set);

/* Optional with PIPE_FD_WRITABLE=1 (requires PIPE_FD_EVENTS=1).
 * One independent write source per live writer; the same owner must own
 * the write descriptor AND set. min_bytes (1..64) is the free room required
 * for a whole write. WRITABLE is the current level, including at bind;
 * polling doesn't consume it or reserve bytes, and a later write can
 * still return FULL. Closing either end publishes SOURCE_CLOSED only on
 * this write source. A new bind after the reader closes returns BROKEN.
 * Remove the terminal source or close the set to recycle its event slot;
 * stale sources and descriptors do not follow a recycled backing pipe.
 * Cannot bind raw handles; the reader's READABLE/EOF contract is unchanged. */
struct os_pipe_fd_watch_v1 os_pipe_fd_watch_writable_v1(
    uint64_t owner, struct os_pipe_fd_v1 writer, uint64_t set, uint32_t min_bytes);

#endif
