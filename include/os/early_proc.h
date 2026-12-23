#ifndef OS_EARLY_PROC_H
#define OS_EARLY_PROC_H
#if OS_EARLY_RUN
#include <os/user_space.h>
struct os_boot_info;
/* Private BSP boot diagnostic. Never accepts a raw image or user pointer. */
void os_early_proc_boot_v1(const struct os_boot_info *boot);
enum {
    OS_EARLY_SKIPPED, OS_EARLY_EXIT, OS_EARLY_UNKNOWN, OS_EARLY_BAD_STATUS,
    OS_EARLY_FAULT, OS_EARLY_TIMEOUT, OS_EARLY_BAD_FRAME
};
struct os_early_result_v1 { uint32_t reason, value, cpl, ticks; };
enum { OS_EARLY_PREPARED = 1, OS_EARLY_RUNNING, OS_EARLY_EXITED };
struct os_early_prepared_v1 { uint64_t id; uint32_t status, reserved; };
struct os_early_proc_view_v1 {
    uint64_t id, root; /* diagnostic root, not permission to switch */
    uint32_t state, reserved;
    struct os_early_result_v1 result;
};
/* Kernel-only IDs, valid until reap; no reuse during the same boot. */
struct os_early_prepared_v1 os_early_proc_prepare_v1(const struct os_boot_info *boot);
bool os_early_proc_run_v1(uint64_t id);
struct os_early_proc_view_v1 os_early_proc_query_v1(uint64_t id);
bool os_early_proc_reap_v1(uint64_t id);
/* Private transition helper for the ledger only. */
struct os_early_result_v1 os_x86_early_run_space_v1(struct os_user_space_v1 space);
#endif
#endif
