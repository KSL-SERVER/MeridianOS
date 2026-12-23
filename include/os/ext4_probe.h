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
    OS_EXT4_CORRUPT, OS_EXT4_DUPLICATE, OS_EXT4_IO
};
struct os_ext4_module_v1 {
    struct os_module_iface_v1 abi;
    enum os_partuuid_status_v1 (*inspect)(const char *key, uint32_t length,
                                         enum os_ext4_status_v1 *status,
                                         struct os_ext4_report_v1 *out);
};

/* Private ABI. Valid, aligned, disjoint kernel buffers only. */
enum os_ext4_status_v1 os_ext4_probe_v1(const struct os_partition_view_v1 *view,
                                        struct os_ext4_report_v1 *out);
#endif
