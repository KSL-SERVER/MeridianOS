#ifndef OS_GPT_COPY_DIAG_H
#define OS_GPT_COPY_DIAG_H

#include <os/install.h>

enum os_gpt_copy_status_v1 {
    OS_GPT_COPY_OK_V1, OS_GPT_COPY_INVALID_V1, OS_GPT_COPY_UNAVAILABLE_V1,
    OS_GPT_COPY_IDENTITY_V1, OS_GPT_COPY_IO_V1,
};
enum os_gpt_pmbr_v1 {
    OS_GPT_PMBR_UNREAD_V1, OS_GPT_PMBR_PROTECTIVE_V1,
    OS_GPT_PMBR_ABSENT_V1, OS_GPT_PMBR_INVALID_V1, OS_GPT_PMBR_IO_V1,
};
enum os_gpt_side_v1 {
    OS_GPT_SIDE_UNCHECKED_V1, OS_GPT_SIDE_PASSED_V1, OS_GPT_SIDE_SIGNATURE_V1,
    OS_GPT_SIDE_UNSUPPORTED_V1, OS_GPT_SIDE_HEADER_CRC_V1, OS_GPT_SIDE_HEADER_FIELDS_V1,
    OS_GPT_SIDE_ARRAY_CRC_V1, OS_GPT_SIDE_ENTRIES_V1,
    OS_GPT_SIDE_HEADER_IO_V1, OS_GPT_SIDE_ARRAY_IO_V1,
};
enum os_gpt_consistency_v1 {
    OS_GPT_NOT_DECIDED_V1, OS_GPT_AGREE_V1, OS_GPT_PRIMARY_ONLY_V1,
    OS_GPT_BACKUP_ONLY_V1, OS_GPT_DISAGREE_V1, OS_GPT_NEITHER_PASSED_V1,
};
struct os_gpt_copy_report_v1 { uint32_t pmbr, primary, backup, consistency; };

/* Opt-in trusted BSP Live caller, exactly one current cached inventory
 * descriptor and distinct kernel output. OK means a completed observation,
 * not a valid global disk inventory or authority. IO may report the one
 * failed stage, but no other side remains certified. Other errors clear out.
 * Passes are only structural within the supported format. No identifiers,
 * partition rows, source preference, media edits or repair plan. */
enum os_gpt_copy_status_v1 os_disk_gpt_copy_check_v1(const struct os_install_disk_v1 *selected,
                                                     struct os_gpt_copy_report_v1 *out);

/* Optional storage-module client. Resolve only a current explicit ordinal
 * and hold the provider throughout the observation. Like the provider,
 * only a genuine I/O result may retain one failure phase. */
enum os_gpt_copy_status_v1 os_storage_gpt_copy_v1(uint32_t ordinal,
                                                  struct os_gpt_copy_report_v1 *out);

#endif
