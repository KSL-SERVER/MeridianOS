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
/* Kernel-only IDs, valid until collection; no reuse during the same boot.
 * The preparing BSP console thread alone may operate on each record. */
struct os_early_prepared_v1 os_early_proc_prepare_v1(const struct os_boot_info *boot);
bool os_early_proc_run_v1(uint64_t id);
struct os_early_proc_view_v1 os_early_proc_query_v1(uint64_t id);
/* Exact child of the kernel launcher, not a general user process API.
 * INVALID covers bad context, another caller and unknown or consumed IDs.
 * PENDING never blocks. RETRY preserves the record after a failed destroy.
 * Only OK consumes the exit and returns its result; errors zero the result.
 * Plain reap performs the same operation but discards the result. */
enum { OS_EARLY_WAIT_OK, OS_EARLY_WAIT_INVALID, OS_EARLY_WAIT_PENDING, OS_EARLY_WAIT_RETRY };
struct os_early_wait_v1 {
    uint32_t status, reserved;
    struct os_early_result_v1 result;
};
struct os_early_wait_v1 os_early_proc_try_wait_v1(uint64_t id);
bool os_early_proc_reap_v1(uint64_t id);
/* Private transition helper for the ledger only. */
struct os_early_result_v1 os_x86_early_run_space_v1(struct os_user_space_v1 space);
#endif
#endif
