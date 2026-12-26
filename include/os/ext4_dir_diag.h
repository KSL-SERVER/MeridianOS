#ifndef OS_EXT4_DIR_DIAG_H
#define OS_EXT4_DIR_DIAG_H

#include <stdbool.h>
#include <stdint.h>

#if OS_EXT4_DIR_DIAG || OS_EXT4_RSC_CHECK || OS_EXT4_JOURNAL_CHECK

/* Trusted serial BSP, opt-in Live only. Storage stamp reflects cached
 * eligibility of the single enumerated device; obtaining it performs
 * no device operation. No persistent borrow or authority. */
struct os_ext4_dir_diag_stamp_v1 { uint64_t identity; uint32_t generation, sectors; };
bool os_disk_ext4_dir_diag_stamp_v1(struct os_ext4_dir_diag_stamp_v1 *out);
#endif

#if OS_EXT4_DIR_DIAG
struct os_dir_capture_v1;

/* Valid aligned exclusive output and disjoint readable input spans.
 * Requires explicit GPT PARTUUID (36 bytes), canonical FS UUID bytes,
 * and one non-root canonical path component (1–31 bytes after '/').
 * Reuses the existing ext4 directory provider and its read bounds.
 * Returns OS_VFS_*; clears valid output on any failure. Only names and
 * coarse types, not file content, authorization, a mount or a handle. */
int32_t os_storage_ext4_dir_diag_v1(const char *partuuid, const uint8_t fsuuid[16],
                                    const uint8_t *path, uint32_t len, struct os_dir_capture_v1 *out);

/* Same single-component Live selection and buffer rules. Reports only
 * the public directory itself. No child data, access right or durable
 * identity; generation is the observed inode field (zero is possible).
 * mode is the low nine permission bits. All fields zero on failure. */
struct os_ext4_dir_self_v1 {
    uint8_t uuid[16];
    uint32_t inode, generation, uid, gid, mode;
};
int32_t os_storage_ext4_dir_self_v1(const char *partuuid, const uint8_t fsuuid[16],
                                    const uint8_t *path, uint32_t len, struct os_ext4_dir_self_v1 *out);
#endif

#endif
