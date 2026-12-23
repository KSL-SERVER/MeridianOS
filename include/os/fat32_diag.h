#ifndef OS_FAT32_DIAG_H
#define OS_FAT32_DIAG_H

#include <stdint.h>

enum os_fat32_diag_status_v1 {
    OS_FAT32_DIAG_OK = 0, OS_FAT32_DIAG_INVALID = -1,
    OS_FAT32_DIAG_UNAVAILABLE = -2, OS_FAT32_DIAG_IDENTITY = -3,
    OS_FAT32_DIAG_UNSUPPORTED = -4, OS_FAT32_DIAG_CORRUPT = -5,
    OS_FAT32_DIAG_IO = -6, OS_FAT32_DIAG_RANGE = -7
};
enum {
    OS_FAT32_DIAG_ROWS_V1 = 16, OS_FAT32_DIAG_NAME_MAX_V1 = 585,
    OS_FAT32_DIAG_FILE_V1 = 1, OS_FAT32_DIAG_DIRECTORY_V1 = 2,
    OS_FAT32_DIAG_SHORT_V1 = 1, OS_FAT32_DIAG_LONG_V1 = 2,
    OS_FAT32_DIAG_UTF8_V1 = 1, OS_FAT32_DIAG_TERMINAL_V1 = 2
};
struct os_fat32_diag_entry_v1 {
    uint16_t name_len;
    uint8_t slot, kind, spelling; /* zero-based physical directory slot */
    uint8_t short_raw[11];        /* FAT directory spelling, not a path */
    uint8_t name[OS_FAT32_DIAG_NAME_MAX_V1], reserved;
};
struct os_fat32_diag_snapshot_v1 {
    uint32_t count, serial;
    struct os_fat32_diag_entry_v1 rows[OS_FAT32_DIAG_ROWS_V1];
};

/* Trusted kernel/BSP only. Live, explicit GPT Basic Data PARTUUID and expected
 * nonzero volume serial. This returns a bounded copy of that volume's single
 * root-directory sector, never the OS root or a mount/handle. No file data,
 * writes or flush are requested. The caller owns valid non-overlapping
 * buffers exclusively until return and should not put the snapshot on a
 * constrained kernel stack. Success requires complete validation and final
 * media-identity rechecks; failure clears the whole valid output. Available
 * only to Live kernel clients built with OS_FAT32_DIR_DIAG=1. */
#if OS_FAT32_DIR_DIAG
enum os_fat32_diag_status_v1 os_storage_fat32_root_diag_v1(
    const char *partuuid, uint32_t len, uint32_t serial,
    struct os_fat32_diag_snapshot_v1 *out);

/* Copies a frozen name without I/O. No terminator; len is set on success.
 * Terminal form emits ASCII only, with each non-ASCII/control byte escaped
 * as \xHH. RANGE and other errors clear valid output; no truncation.
 * cap may be zero (and dst NULL) and must be at most four times NAME_MAX. */
enum os_fat32_diag_status_v1 os_fat32_diag_name_v1(
    const struct os_fat32_diag_snapshot_v1 *snapshot, uint32_t index,
    uint32_t format, uint8_t *dst, uint32_t cap, uint32_t *len);

/* Private storage/parser boundary; borrowed bytes last until the next call. */
typedef const uint8_t *(*os_fat32_diag_read_v1)(void *, uint32_t rel_sector);
struct os_fat32_diag_view_v1 {
    void *context;
    os_fat32_diag_read_v1 read;
    uint32_t sectors;
};
enum os_fat32_diag_status_v1 os_fat32_diag_capture_v1(
    const struct os_fat32_diag_view_v1 *view, uint32_t serial,
    struct os_fat32_diag_snapshot_v1 *out);
enum os_fat32_diag_status_v1 os_disk_fat32_root_diag_v1(
    const char *partuuid, uint32_t len, uint32_t serial,
    struct os_fat32_diag_snapshot_v1 *out);

#else
/* Compile-time fallback with no reference to any disk path or provider. */
static inline enum os_fat32_diag_status_v1 os_storage_fat32_root_diag_v1(
    const char *key, uint32_t len, uint32_t serial, struct os_fat32_diag_snapshot_v1 *out) {
    (void)key; (void)len; (void)serial;
    if (!out || (uintptr_t)out % _Alignof(struct os_fat32_diag_snapshot_v1))
        return OS_FAT32_DIAG_INVALID;
    *out = (struct os_fat32_diag_snapshot_v1){0};
    return OS_FAT32_DIAG_UNAVAILABLE;
}
#endif

#endif
