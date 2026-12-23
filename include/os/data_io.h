#ifndef OS_DATA_IO_H
#define OS_DATA_IO_H

#include <stdbool.h>
#include <stdint.h>

enum {
    OS_DATA_IO_ABI = 1,
    OS_DATA_SECTOR_BYTES = 512,
    OS_DATA_PARTITION_START = 133120,
    OS_DATA_PARTITION_SECTORS = 126976,
    OS_DATA_RESERVED_SECTORS = 32,
};

/* Bounded capability for the separate, marked FAT32 DATA partition. Sector
 * indices are relative to the partition; writes to its reserved prefix (BPB,
 * FSInfo and backups) are never exposed. Calls must be serialized. */
struct os_data_io_v1 {
    uint32_t version, size;
    bool (*device)(uint64_t *sectors);
    bool (*read)(uint32_t sector, void *block);
    bool (*write)(uint32_t sector, const void *block);
    bool (*flush)(void);
};

/* Borrowed provider for the pinned DATA volume. Retire the filesystem
 * before releasing the pin. NULL for all unsupported devices. */
const struct os_data_io_v1 *os_data_interface_v1(void);

/* Serialized BSP predicate for a mounted, already-validated, automatic
 * local installed DATA volume; does not select a drive or issue I/O. The
 * caller must also pin and use the active filesystem for the actual read. */
#if OS_CONFIG_DATA_IMPORT
bool os_data_auto_installed_v1(void);
#endif

#endif
