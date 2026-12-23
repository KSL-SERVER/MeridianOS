#ifndef OS_USER_SPACE_H
#define OS_USER_SPACE_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

/* Internal BSP staging API, after scheduler startup. No IRQ callers. An
 * owner is a stable, non-NULL kernel object retained through destroy.
 * Handles check lifetime; they are not user credentials or capabilities. */
struct os_user_space_v1 { const void *owner; uint64_t token; };
enum {
    OS_USER_SPACE_OK = 0, OS_USER_SPACE_CONTEXT = 1, OS_USER_SPACE_BAD_IMAGE = 2,
    OS_USER_SPACE_LIMIT = 3, OS_USER_SPACE_UNAVAILABLE = 4, OS_USER_SPACE_CONFLICT = 5,
    OS_USER_SPACE_NO_MEMORY = 6
};
struct os_user_space_result_v1 {
    struct os_user_space_v1 space;
    uint32_t status, reserved;
};
struct os_user_space_info_v1 {
    uint64_t root, entry, stack_top;
    uint32_t image_pages, stack_pages, table_pages, loads;
};

/* Pass only immutable, kernel-readable bytes for the duration of this call.
 * Parses the static ELF itself; never accepts a caller-supplied plan. On
 * failure no handle is issued, and provisional frames are returned. */
struct os_user_space_result_v1 os_user_space_create_v1(const void *owner,
                                                       const uint8_t *data, size_t bytes);
/* Diagnostic snapshot, not a borrow or permission to activate the root.
 * Invalid handles or damaged mappings give an all-zero snapshot.
 * Destroy retains all frames on failed preflight. */
struct os_user_space_info_v1 os_user_space_query_v1(struct os_user_space_v1 space);
bool os_user_space_destroy_v1(struct os_user_space_v1 space);

#if OS_EARLY_RUN
/* Private boot diagnostic. Only the BSP console may lend its validated
 * built-in sample, once before device startup. No user pointers or PID. */
enum {
    OS_EARLY_SKIPPED, OS_EARLY_EXIT, OS_EARLY_UNKNOWN, OS_EARLY_BAD_STATUS,
    OS_EARLY_FAULT, OS_EARLY_TIMEOUT, OS_EARLY_BAD_FRAME
};
struct os_early_result_v1 {
    uint32_t reason, value; /* exit status or exception vector, otherwise zero */
    uint32_t cpl, ticks;
};
struct os_early_result_v1 os_early_run_v1(struct os_user_space_v1 space);
#endif

#endif
