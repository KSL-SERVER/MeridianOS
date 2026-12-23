#ifndef OS_RAMFS_FD_H
#define OS_RAMFS_FD_H

#include <stdint.h>

enum { OS_RAMFS_FD_TRANSFER_V1 = 64 };

struct os_ramfs_fd_v1 { uint64_t generation; };
struct os_ramfs_fd_opened_v1 { struct os_ramfs_fd_v1 fd; uint32_t size, reserved; };
struct os_ramfs_fd_read_v1 { int32_t status; uint32_t bytes; uint8_t data[OS_RAMFS_FD_TRANSFER_V1]; };

/* Private sequential read-only RAMFS descriptors. Use the optional v1
 * OS_MOD_VFS table tail, acquiring/releasing a VFS ref for each call or
 * serialized group. No userspace or worker calls; use the same serialized
 * kernel pump as VFS/RAMFS. ID is the caller's assigned nonzero identity,
 * not permission or an OS credential. VFS stop retires all descriptors.
 *
 * Open accepts a readable kernel span (canonical RAMFS-internal absolute
 * path, printable non-space ASCII, 1..127 bytes; /mnt and /mnt/data plus
 * descendants of /mnt/data are unavailable to this interface). It calls
 * only the explicit RAMFS provider and never follows namespace routing,
 * even if another root or DATA route is selected. Snapshot is immutable
 * across file writes or provider stop. Eight snapshot slots are shared with
 * positional clients, but handles and operations are not interchangeable.
 * Open's aligned output is disjoint from the path and zeroed on failure.
 * No snapshot token is borrowed.
 *
 * Each descriptor has its own cursor and accepts 1..64 bytes per read.
 * OK advances only by returned bytes, with any unused bytes zero.
 * END is sticky EOF (no payload), not failure or a close. All errors return
 * zero payload and do not advance. Close consumes the correct nonzero
 * owner/generation once; the same handle thereafter gets STALE. No
 * seek, write, transfer, dup, path mutation, loading, blocking or events. */

#endif
