#ifndef MERIDIAN_SDK_SCOPE_H
#define MERIDIAN_SDK_SCOPE_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Standalone SDK preview, not a process entry or a system ABI. */
#define MERIDIAN_SCOPE_ABI_V1 1u
#define MERIDIAN_SCOPE_NO_STEP_V1 UINT32_MAX
enum { MERIDIAN_SCOPE_CAPACITY_V1 = 8 };
enum {
    MERIDIAN_SCOPE_OK_V1 = 0,
    MERIDIAN_SCOPE_INVALID_V1,
    MERIDIAN_SCOPE_LIMIT_V1,
    MERIDIAN_SCOPE_INIT_FAILED_V1,
    MERIDIAN_SCOPE_WORK_FAILED_V1,
    MERIDIAN_SCOPE_CLEANUP_FAILED_V1,
};

typedef int32_t (*meridian_scope_action_v1)(void *context);

struct meridian_scope_step_v1 {
    meridian_scope_action_v1 init;
    meridian_scope_action_v1 cleanup;
    void *context;
};

struct meridian_scope_result_v1 {
    uint32_t status;
    uint32_t initialized;      /* Successful init calls, not live resources. */
    uint32_t init_step;        /* Failed init index, or NO_STEP. */
    uint32_t cleanup_step;     /* First failing cleanup index, or NO_STEP. */
    int32_t action_code;       /* Failed init/work return value, or zero. */
    int32_t cleanup_code;      /* First cleanup error in rollback order. */
};

/* Synchronous: copy and validate all steps before invoking any callback.
 * The caller provides readable steps (NULL allowed at count zero) and
 * context valid for each callback. Work and each init/cleanup are required.
 * Callbacks must return normally: 0 means success. A failed init remains
 * responsible for its own partial work and is never cleaned by this helper.
 *
 * Initialize in listed order. Run work only if all init calls succeeded.
 * Clean every successfully initialized step exactly once in reverse order,
 * even if init/work failed or a cleanup fails. Preserve the primary
 * init/work error while reporting the first cleanup failure separately.
 * Invalid plans or unsupported counts invoke nothing. No allocation,
 * retained state, automatic constructor registration, or I/O. */
struct meridian_scope_result_v1 meridian_scope_run_v1(
    const struct meridian_scope_step_v1 *steps, size_t count,
    meridian_scope_action_v1 work, void *work_context);

#ifdef __cplusplus
}
#endif
#endif
