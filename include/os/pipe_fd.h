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
 * No runtime unload, event registration or blocking. */
struct os_pipe_fd_pair_v1 os_pipe_fd_create_v1(uint64_t reader_owner, uint64_t writer_owner);
uint32_t os_pipe_fd_write_v1(uint64_t owner, struct os_pipe_fd_v1 fd,
                              uint32_t bytes, struct os_pipe_data_v1 data);
struct os_pipe_read_v1 os_pipe_fd_read_v1(uint64_t owner, struct os_pipe_fd_v1 fd, uint32_t limit);
uint32_t os_pipe_fd_close_v1(uint64_t owner, struct os_pipe_fd_v1 fd);

#endif
