#ifndef X86_MBR_CHAIN_H
#define X86_MBR_CHAIN_H

#include <os/mbr_diag.h>

/* The callback lends one complete 512-byte sector until the next read. */
typedef const uint8_t *(*os_mbr_read_v1)(void *context, uint32_t lba);
enum os_mbr_status_v1 os_mbr_scan_v1(uint32_t sectors, os_mbr_read_v1 read, void *context,
                                     struct os_mbr_report_v1 *out);

#endif
