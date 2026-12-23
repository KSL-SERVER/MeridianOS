#ifndef OS_PIPE_H
#define OS_PIPE_H

#include <stdint.h>

enum { OS_PIPE_PAIRS_V1 = 8, OS_PIPE_BYTES_V1 = 128, OS_PIPE_TRANSFER_V1 = 64 };
enum { OS_PIPE_READER_V1 = 1, OS_PIPE_WRITER_V1 = 2 };
enum {
    OS_PIPE_OK, OS_PIPE_CONTEXT, OS_PIPE_INVALID, OS_PIPE_STALE, OS_PIPE_DENIED,
    OS_PIPE_LIMIT, OS_PIPE_EMPTY, OS_PIPE_FULL, OS_PIPE_EOF, OS_PIPE_CLOSED,
    OS_PIPE_BROKEN, OS_PIPE_DIRECTION
};

struct os_pipe_end_v1 { uint64_t generation; uint32_t side, reserved; };
struct os_pipe_pair_v1 {
    uint32_t status, reserved;
    struct os_pipe_end_v1 reader, writer;
};
struct os_pipe_data_v1 { uint8_t data[OS_PIPE_TRANSFER_V1]; };
struct os_pipe_read_v1 { uint32_t status, bytes; struct os_pipe_data_v1 payload; };

/* Kernel-private v1 with PIPE_PAIRS=1. Trusted BSP scheduler threads,
 * interrupts enabled; no IRQ/NMI or userspace. Supply the caller's own
 * nonzero kernel-assigned identity (not a credential). Reader and writer
 * must be distinct owners. Each end has a separately issued, never reused
 * generation and tagged direction. There is no implicit ownership or
 * transfer. Raw operations neither publish events nor dispatch, allocate,
 * call I/O callbacks or block.
 *
 * Write 1..64 bytes all-or-nothing: FULL preserves old data, BROKEN means
 * the reader has closed. Read up to 1..64 requested bytes, returning EMPTY
 * when the writer is live and no data, EOF only after writer close and
 * drain. Unused read bytes and all error payloads are zero. Reader close
 * discards queued bytes; writer close leaves them for the reader. Use
 * close before retiring either owner. Closed handles return CLOSED while
 * the other end lives, and STALE after releasing both. No FD or POSIX ABI. */
struct os_pipe_pair_v1 os_pipe_open_v1(uint64_t reader_owner, uint64_t writer_owner);
uint32_t os_pipe_write_v1(uint64_t owner, struct os_pipe_end_v1 end,
                           uint32_t bytes, struct os_pipe_data_v1 data);
struct os_pipe_read_v1 os_pipe_read_v1(uint64_t owner, struct os_pipe_end_v1 end, uint32_t limit);
uint32_t os_pipe_close_v1(uint64_t owner, struct os_pipe_end_v1 end);

#endif
