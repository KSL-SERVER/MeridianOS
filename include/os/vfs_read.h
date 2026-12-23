#ifndef OS_VFS_READ_H
#define OS_VFS_READ_H

#include <os/module.h>

enum {
    OS_VFS_RAMFS_V1 = 1, OS_VFS_DATA_V1 = 2,
    OS_VFS_OPEN_READ_V1 = 1, OS_VFS_OPEN_WRITE_V1 = 2,
    OS_VFS_PATH_MAX_V1 = 127, OS_VFS_BYTES_MAX_V1 = 1024, OS_VFS_HANDLES_MAX_V1 = 8,
};

enum os_vfs_status_v1 {
    OS_VFS_OK = 0, OS_VFS_INVALID = -1, OS_VFS_READ_ONLY = -2,
    OS_VFS_UNAVAILABLE = -3, OS_VFS_NOT_FOUND = -4, OS_VFS_IS_DIR = -5,
    OS_VFS_NOT_DIR = -6, OS_VFS_IO = -7, OS_VFS_RANGE = -8,
    OS_VFS_FULL = -9, OS_VFS_STALE = -10, OS_VFS_OWNER = -11, OS_VFS_BUSY = -12,
};

struct os_vfs_opened_v1 { uint64_t token; uint32_t size, reserved; };

/* Acquire OS_MOD_VFS before using this table, and release the table reference
 * after the calls. A snapshot token is NOT a module reference. Successful
 * stop invalidates all tokens; restart never reuses them within this boot.
 *
 * Only trusted kernel callers in the serialized boot/TTY pump, not IRQs or
 * preemptible worker threads. The owner is a nonzero identity allocated by
 * the caller; do not reuse it with outstanding handles. It is a client-mixup
 * guard, not a security principal. Clients are responsible for closing all
 * their tokens. No synchronous backend callback may reenter this module.
 *
 * Select RAMFS or DATA explicitly; no fallbacks. Path: 1..127 printable
 * non-space ASCII bytes beginning with '/', not NUL-terminated. Each
 * provider resolves components and supplies the bytes of a regular file.
 * Only READ is supported; WRITE or READ|WRITE returns READ_ONLY.
 *
 * Open captures an immutable snapshot. Later write/unlink, backend stop or
 * backend I/O failure does not affect the snapshot. Read is positional,
 * clips to EOF, and accepts len <= 1024; only offset > file size is RANGE.
 * NULL dst is allowed for len=0. Outputs change only on success. Pointers
 * must address valid nonoverlapping spans and any typed output be aligned.
 */
struct os_vfs_module_v1 {
    struct os_module_iface_v1 abi;
    int32_t (*open)(uint64_t owner, uint32_t backend, uint32_t flags,
                    const char *path, uint32_t len, struct os_vfs_opened_v1 *out);
    int32_t (*read)(uint64_t owner, uint64_t token, uint64_t offset,
                    void *dst, uint32_t len, uint32_t *read);
    int32_t (*close)(uint64_t owner, uint64_t token);
};

/* Private v1 provider hook. A successful callback returns len <= 1024.
 * The destination is temporary kernel storage and discarded on failure. */
struct os_file_snapshot_v1 { uint32_t len; uint8_t bytes[OS_VFS_BYTES_MAX_V1]; };
typedef int32_t os_file_snapshot_read_v1(const uint8_t *, uint32_t, struct os_file_snapshot_v1 *);

#endif
