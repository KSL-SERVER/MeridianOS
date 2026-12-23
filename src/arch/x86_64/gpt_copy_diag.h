#ifndef X86_GPT_COPY_DIAG_H
#define X86_GPT_COPY_DIAG_H
#include <os/gpt_copy_diag.h>

/* The provider lends one initialized 512-byte sector until the next call. */
typedef const uint8_t *(*os_gpt_copy_read_v1)(void *context, uint32_t lba);
enum os_gpt_copy_status_v1 os_gpt_copy_scan_v1(uint32_t sectors, os_gpt_copy_read_v1 read,
                                               void *context, struct os_gpt_copy_report_v1 *out);
#endif
