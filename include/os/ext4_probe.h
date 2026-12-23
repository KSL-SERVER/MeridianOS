#ifndef OS_EXT4_PROBE_H
#define OS_EXT4_PROBE_H

#include <os/module.h>
#include <os/partuuid.h>

/* A diagnostic only: no mount, access decision, or reusable I/O authority.
 * The report is zero on error. mode contains the four octal permission
 * digits, not the inode type. The FS UUID uses canonical byte order. */
struct os_ext4_report_v1 {
    uint8_t uuid[16];
    uint32_t blocks, uid, gid, mode;
};
enum os_ext4_status_v1 {
    OS_EXT4_OK = 0, OS_EXT4_INVALID, OS_EXT4_UNSUPPORTED, OS_EXT4_DIRTY,
    OS_EXT4_CORRUPT, OS_EXT4_DUPLICATE, OS_EXT4_IO,
    OS_EXT4_NOT_FOUND, OS_EXT4_NOT_PUBLIC
};
enum { OS_EXT4_PATH_MAX = 256, OS_EXT4_FILE_MAX = 1024, OS_EXT4_PATH_COMPONENTS = 5 };
struct os_ext4_file_v1 {
    uint8_t uuid[16];
    uint32_t inode, uid, gid, mode, size;
    uint8_t bytes[OS_EXT4_FILE_MAX]; /* binary, not NUL terminated; tail zero */
};
struct os_ext4_path_v1 {
    const uint8_t *path;
    uint32_t length, reserved;
};
struct os_ext4_module_v1 {
    struct os_module_iface_v1 abi;
    enum os_partuuid_status_v1 (*inspect)(const char *key, uint32_t length,
                                         enum os_ext4_status_v1 *status,
                                         struct os_ext4_report_v1 *out);
    /* Optional v1 tail. Synchronous BSP only, while holding a module
     * reference. All spans are valid, aligned and disjoint kernel objects.
     * Accepts one absolute ASCII component with no NUL or dot traversal.
     * Only a public (root other+x, file other+r) single-block regular file
     * in the inspected profile; these checks do not grant VFS access.
     * Only success of BOTH statuses publishes a result. No reusable handle. */
    enum os_partuuid_status_v1 (*read_public_file)(const char *key, uint32_t length,
                                                   const uint8_t *path, uint32_t path_length,
                                                   enum os_ext4_status_v1 *status,
                                                   struct os_ext4_file_v1 *out);
    /* Further optional v1 tail, independently size-checked. The same
     * contracts apply, with at most OS_EXT4_PATH_COMPONENTS nonempty ASCII
     * components within OS_EXT4_PATH_MAX total bytes. Every traversed
     * directory must have other+x. No normalization or symlink following. */
    enum os_partuuid_status_v1 (*read_public_path)(const char *key, uint32_t length,
                                                   const uint8_t *path, uint32_t path_length,
                                                   enum os_ext4_status_v1 *status,
                                                   struct os_ext4_file_v1 *out);
    /* Both paths use the same partition view and post-visit identity
     * check; not a filesystem point-in-time snapshot. Outputs are
     * published together or cleared. Filesystem UUIDs must match. */
    enum os_partuuid_status_v1 (*read_public_pair)(const char *, uint32_t,
                                                    const struct os_ext4_path_v1 paths[2],
                                                    enum os_ext4_status_v1 *,
                                                    struct os_ext4_file_v1 files[2]);
};

/* Private ABI. Valid, aligned, disjoint kernel buffers only. */
enum os_ext4_status_v1 os_ext4_probe_v1(const struct os_partition_view_v1 *view,
                                        struct os_ext4_report_v1 *out);
bool os_ext4_public_path_v1(const uint8_t *path, uint32_t length);
bool os_ext4_nested_path_v1(const uint8_t *path, uint32_t length);
enum os_ext4_status_v1 os_ext4_read_public_file_v1(const struct os_partition_view_v1 *view,
                                                  const uint8_t *path, uint32_t path_length,
                                                  struct os_ext4_file_v1 *out);
enum os_ext4_status_v1 os_ext4_read_public_path_v1(const struct os_partition_view_v1 *view,
                                                  const uint8_t *path, uint32_t path_length,
                                                  struct os_ext4_file_v1 *out);
#endif
