#ifndef OS_MBR_DIAG_H
#define OS_MBR_DIAG_H

#include <os/install.h>

enum { OS_MBR_EBR_LIMIT_V1 = 16, OS_MBR_ROWS_V1 = 4 + OS_MBR_EBR_LIMIT_V1 };
enum os_mbr_status_v1 {
    OS_MBR_OK_V1, OS_MBR_INVALID_V1, OS_MBR_UNAVAILABLE_V1,
    OS_MBR_IDENTITY_V1, OS_MBR_IO_V1, OS_MBR_NO_TABLE_V1,
    OS_MBR_UNSUPPORTED_V1, OS_MBR_BAD_TABLE_V1, OS_MBR_LIMIT_V1,
};
enum { OS_MBR_PRIMARY_V1 = 1, OS_MBR_CONTAINER_V1, OS_MBR_LOGICAL_V1 };
struct os_mbr_row_v1 {
    uint32_t first, sectors, table_lba;
    uint8_t number, type, active, kind;
};
struct os_mbr_report_v1 {
    uint32_t ordinal, transport, sectors, count;
    struct os_mbr_row_v1 rows[OS_MBR_ROWS_V1];
};

/* MBR_CHAIN_DIAG=1, Live only. One explicit current os_disk_list_v1
 * descriptor, trusted BSP console service context; no scan/fallback.
 * Successful output is table metadata, not a volume handle or authority.
 * The selected device must stay offline to all other writers; this is
 * not atomic against external media changes. Non-OK clears valid output. */
enum os_mbr_status_v1 os_disk_mbr_inspect_v1(const struct os_install_disk_v1 *selected,
                                             struct os_mbr_report_v1 *out);

/* Optional storage-module client. Resolve a single current inventory
 * ordinal while holding the provider; never enter the legacy disk menu. */
enum os_mbr_status_v1 os_storage_mbr_v1(uint32_t ordinal, struct os_mbr_report_v1 *out);

#endif
