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
    OS_EXT4_NOT_FOUND, OS_EXT4_NOT_PUBLIC, OS_EXT4_IDENTITY, OS_EXT4_TOO_SMALL,
    OS_EXT4_NOT_DIR, OS_EXT4_DIR_FULL,
#if OS_EXT4_RSC_CHECK
    OS_EXT4_RSC_MISMATCH, OS_EXT4_RSC_UNAVAILABLE
#endif
};
enum { OS_EXT4_PATH_MAX = 256, OS_EXT4_FILE_MAX = 1024, OS_EXT4_PATH_COMPONENTS = 5,
       OS_EXT4_BULK_MAX = 8192 };
struct os_ext4_file_v1 {
    uint8_t uuid[16];
    uint32_t inode, uid, gid, mode, size;
    uint8_t bytes[OS_EXT4_FILE_MAX]; /* binary, not NUL terminated; tail zero */
};
struct os_ext4_path_v1 {
    const uint8_t *path;
    uint32_t length, reserved;
};
struct os_ext4_file_info_v1 {
    uint8_t uuid[16];
    uint32_t inode, uid, gid, mode, size;
};
struct os_dir_capture_v1;
struct os_ext4_dir_self_v1;
#if OS_EXT4_JOURNAL_CHECK
struct os_ext4_journal_report_v1 {
    struct os_ext4_report_v1 root;
    uint32_t journal_blocks, sequence;
};
#endif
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
    /* Optional whole-file read; inspect the table size before acquiring.
     * Requires the exact expected FS UUID in canonical byte order, plus the
     * PARTUUID key. Uses a single direct initialized extent (1 or 2 blocks).
     * The caller lends a valid, disjoint, exclusive kernel byte buffer of
     * 1..OS_EXT4_BULK_MAX bytes until the synchronous BSP call returns. Do
     * not observe it or publish it during the call. No caller-stack storage
     * is required; a private static allocation or pages are suitable.
     * Both statuses must be OK to use info and bytes. On failure a valid
     * info and a valid in-range buffer are zeroed; unused success tail is
     * zeroed. Invalid buffer bounds are never written. Not an atomic disk
     * snapshot, VFS permission decision, content authentication or loader. */
    enum os_partuuid_status_v1 (*read_public_bulk)(const char *key, uint32_t length,
        const struct os_ext4_path_v1 *path, const uint8_t expected_uuid[16],
        enum os_ext4_status_v1 *status, struct os_ext4_file_info_v1 *info,
        uint8_t *bytes, uint32_t capacity);
    /* Optional synchronous directory provider. Same PARTUUID and required
     * expected FS UUID as bulk, but permits "/". Ancestors require other+x,
     * the target other+r+x. Only checked direct regular-file/directory
     * types are reported, no dot entries or links. No partial result. */
    enum os_partuuid_status_v1 (*list_public_dir)(const char *key, uint32_t length,
        const struct os_ext4_path_v1 *path, const uint8_t expected_uuid[16],
        enum os_ext4_status_v1 *status, struct os_dir_capture_v1 *out);
    /* Optional ordinary-data read. Same trusted buffer and volume contract
     * as bulk, but admits two initialized extents in the inode leaf for a
     * two-block file. VFS_EXT4_DATA=1 also re-reads the checked leaf inode
     * after the data; different bytes return IDENTITY. This does not pin
     * the pathname or provide a stable view of the file contents.
     * Only the explicit VFS data snapshot consumes this tail; the prior
     * bulk, root, VFS and ELF paths do not. */
    enum os_partuuid_status_v1 (*read_public_extent_data)(const char *key, uint32_t length,
        const struct os_ext4_path_v1 *path, const uint8_t expected_uuid[16],
        enum os_ext4_status_v1 *status, struct os_ext4_file_info_v1 *info,
        uint8_t *bytes, uint32_t capacity);
#if OS_EXT4_RSC_CHECK || OS_EXT4_DIR_DIAG || OS_EXT4_JOURNAL_CHECK
    /* Optional Live slot; NULL when the resource check is disabled.
     * Check the pointer while holding a full-size module reference.
     * One serialized trusted BSP caller, disjoint kernel spans. Check only
     * /usr/share/meridian/MERIDIAN.RSC against this Live boot's verified
     * copy. Only two OK statuses indicate equality of the observed bytes.
     * No bytes, snapshot, authorization, activation or handle are returned. */
    enum os_partuuid_status_v1 (*check_live_rsc)(const char *key, uint32_t length,
        const uint8_t expected_uuid[16], enum os_ext4_status_v1 *status);
#endif
#if OS_EXT4_DIR_DIAG || OS_EXT4_JOURNAL_CHECK
    /* NULL without the directory option. Full-size v1 reference,
     * synchronous trusted BSP only. Like the
     * directory diagnostic, but no target data block is accessed. Only
     * two OK statuses publish a result; see ext4_dir_diag.h. */
    enum os_partuuid_status_v1 (*inspect_public_dir)(const char *key, uint32_t length,
        const struct os_ext4_path_v1 *path, const uint8_t expected_uuid[16],
        enum os_ext4_status_v1 *status, struct os_ext4_dir_self_v1 *out);
#endif
#if OS_EXT4_JOURNAL_CHECK
    /* Live only. Full-size v1 reference; the same trusted BSP contract
     * as inspect, plus the independent expected FS UUID. Both statuses
     * must be OK. No journal bytes or block addresses, no recovery,
     * handle, or write authority. Sequence may wrap and is not an ID. */
    enum os_partuuid_status_v1 (*inspect_journal)(const char *key, uint32_t length,
        const uint8_t expected_uuid[16], enum os_ext4_status_v1 *status,
        struct os_ext4_journal_report_v1 *out);
#endif
};

/* Private ABI. Valid, aligned, disjoint kernel buffers only. */
#if OS_EXT4_DIR_DIAG
enum os_ext4_status_v1 os_ext4_observe_dir_v1(const struct os_partition_view_v1 *view,
    const uint8_t *path, uint32_t length, const uint8_t expected_uuid[16],
    struct os_ext4_dir_self_v1 *out);
#endif
#if OS_EXT4_JOURNAL_CHECK
enum os_ext4_status_v1 os_ext4_observe_journal_v1(const struct os_partition_view_v1 *view,
    const uint8_t expected_uuid[16], struct os_ext4_journal_report_v1 *out);
#endif
#if OS_EXT4_RSC_CHECK
enum os_ext4_status_v1 os_ext4_check_rsc_v1(const struct os_partition_view_v1 *view,
                                            const uint8_t expected_uuid[16]);
#endif
#if OS_EXT4_PROBE && !OS_INSTALLED_SELECTION
/* Root metadata only, never an input to deployed volume selection. */
enum os_ext4_status_v1 os_ext4_maintenance_root_v1(const struct os_partition_view_v1 *view,
                                                  struct os_ext4_report_v1 *out);
#endif
enum os_ext4_status_v1 os_ext4_probe_v1(const struct os_partition_view_v1 *view,
                                        struct os_ext4_report_v1 *out);
bool os_ext4_public_path_v1(const uint8_t *path, uint32_t length);
bool os_ext4_nested_path_v1(const uint8_t *path, uint32_t length);
bool os_ext4_dir_path_v1(const uint8_t *path, uint32_t length);
enum os_ext4_status_v1 os_ext4_read_public_file_v1(const struct os_partition_view_v1 *view,
                                                  const uint8_t *path, uint32_t path_length,
                                                  struct os_ext4_file_v1 *out);
enum os_ext4_status_v1 os_ext4_read_public_path_v1(const struct os_partition_view_v1 *view,
                                                  const uint8_t *path, uint32_t path_length,
                                                  struct os_ext4_file_v1 *out);
enum os_ext4_status_v1 os_ext4_read_public_bulk_v1(const struct os_partition_view_v1 *view,
    const uint8_t *path, uint32_t length, const uint8_t expected_uuid[16],
    struct os_ext4_file_info_v1 *info, uint8_t *bytes, uint32_t capacity);
enum os_ext4_status_v1 os_ext4_list_public_dir_v1(const struct os_partition_view_v1 *view,
    const uint8_t *path, uint32_t length, const uint8_t expected_uuid[16],
    struct os_dir_capture_v1 *out);
enum os_ext4_status_v1 os_ext4_read_public_extent_data_v1(const struct os_partition_view_v1 *view,
    const uint8_t *path, uint32_t length, const uint8_t expected_uuid[16],
    struct os_ext4_file_info_v1 *info, uint8_t *bytes, uint32_t capacity);
#endif
