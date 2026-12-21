#ifndef OS_DISK_MANAGER_H
#define OS_DISK_MANAGER_H

#include <os/install.h>

/* The v1 manager only writes bounded, independently confirmed DATA
 * partitions. Callers keep a complete snapshot from selection to commit.
 * Disk ordinals use os_disk_list_v1; partition numbers are one-based. */
enum { OS_DISK_PART_LIMIT = 4 };
enum os_disk_table_v1 {
    OS_DISK_TABLE_UNKNOWN, OS_DISK_TABLE_EMPTY, OS_DISK_TABLE_MBR, OS_DISK_TABLE_GPT
};
enum os_disk_fs_v1 {
    OS_DISK_FS_UNKNOWN, OS_DISK_FS_NONE, OS_DISK_FS_FAT32, OS_DISK_FS_NTFS, OS_DISK_FS_EXFAT
};
struct os_disk_partition_v1 {
    uint64_t start, sectors;
    uint32_t number, fs, type; /* type: MBR id, 0xef for ESP, 0x07 for GPT basic data */
    bool managed, mounted, mountable;
};
struct os_disk_view_v1 {
    struct os_install_disk_v1 disk;
    uint64_t generation;
    uint32_t table, count;
    bool can_create, truncated;
    struct os_disk_partition_v1 parts[OS_DISK_PART_LIMIT]; /* packed by ascending number */
};

bool os_disk_inspect_v1(const struct os_install_disk_v1 *disk, struct os_disk_view_v1 *out);
/* Creates a 62 MiB unformatted primary in the first free managed slot. */
bool os_disk_create_v1(const struct os_disk_view_v1 *view);
bool os_disk_delete_v1(const struct os_disk_view_v1 *view, uint32_t number);
bool os_disk_format_v1(const struct os_disk_view_v1 *view, uint32_t number);
/* Selects DATA for os_data_interface_v1 until release; excludes writes to
 * partition metadata. Mounting and stopping the filesystem is the caller's job. */
bool os_disk_acquire_v1(const struct os_disk_view_v1 *view, uint32_t number);
bool os_disk_matches_v1(const struct os_disk_view_v1 *view, uint32_t number);
bool os_disk_release_v1(void);
/* Boot handoff after the system DATA driver's first successful mount. */
void os_disk_auto_mounted_v1(bool mounted);

#endif
