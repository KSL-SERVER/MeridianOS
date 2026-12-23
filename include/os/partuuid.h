#ifndef OS_PARTUUID_H
#define OS_PARTUUID_H

#include <os/install.h>

/* Diagnostic snapshot, not a mount, authorization, or reusable I/O handle.
 * GUIDs use canonical (text) byte order, not the mixed-endian GPT encoding.
 * One synchronous BSP caller. Non-overlapping valid kernel objects only.
 * NULL,0 lists the first 16 rows; a 36-byte key searches ALL GPT entries.
 * A non-OK status clears the entire report. No output from a partial scan. */
enum os_partuuid_status_v1 {
    OS_PARTUUID_OK, OS_PARTUUID_INVALID, OS_PARTUUID_NOT_FOUND,
    OS_PARTUUID_CONFLICT, OS_PARTUUID_BAD_TABLE, OS_PARTUUID_INCOMPLETE
};
enum { OS_PARTUUID_ROWS = 16 };
struct os_partuuid_row_v1 {
    uint64_t first, sectors;
    uint32_t ordinal, number; /* one-based disk and partition numbers */
    uint8_t id[16], type[16];
};
struct os_partuuid_report_v1 {
    uint32_t total, shown, count;
    uint8_t transport[OS_INSTALL_DISK_LIMIT]; /* set by the disk provider */
    uint8_t disk_ids[OS_INSTALL_DISK_LIMIT][16]; /* all zero for non-GPT */
    struct os_partuuid_row_v1 rows[OS_PARTUUID_ROWS];
};
enum os_partuuid_status_v1 os_storage_partuuid_v1(const char *key, uint32_t length,
                                                   struct os_partuuid_report_v1 *out);
enum os_partuuid_status_v1 os_disk_partuuid_v1(const char *key, uint32_t length,
                                                struct os_partuuid_report_v1 *out);

/* Private parser boundary. The callback lends count*512 bytes until its
 * next call, or NULL on error. Only fixed metadata locations are requested.
 * Disk indices in the callback are zero-based; capacities count sectors. */
typedef const uint8_t *(*os_partuuid_read_v1)(unsigned disk, uint32_t lba, unsigned count);
enum os_partuuid_status_v1 os_partuuid_scan_v1(const uint32_t *capacities, uint32_t count,
                                                os_partuuid_read_v1 read, const char *key,
                                                uint32_t length, struct os_partuuid_report_v1 *out);
#endif
