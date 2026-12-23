#include <meridian/scope.h>

static_assert(sizeof(meridian_scope_step_v1) == 24);
static_assert(sizeof(meridian_scope_result_v1) == 24);
static_assert(offsetof(meridian_scope_result_v1, action_code) == 16);

extern "C" meridian_scope_result_v1 meridian_scope_run_v1(
    const meridian_scope_step_v1 *steps, size_t count,
    meridian_scope_action_v1 work, void *work_context)
{
    meridian_scope_result_v1 result {
        MERIDIAN_SCOPE_OK_V1, 0, MERIDIAN_SCOPE_NO_STEP_V1, MERIDIAN_SCOPE_NO_STEP_V1, 0, 0
    };

    if (count > MERIDIAN_SCOPE_CAPACITY_V1) {
        result.status = MERIDIAN_SCOPE_LIMIT_V1;
        return result;
    }
    if (!work || (count && !steps)) {
        result.status = MERIDIAN_SCOPE_INVALID_V1;
        return result;
    }

    meridian_scope_step_v1 plan[MERIDIAN_SCOPE_CAPACITY_V1];
    for (size_t i = 0; i < count; ++i) {
        plan[i] = steps[i];
        if (!plan[i].init || !plan[i].cleanup) {
            result.status = MERIDIAN_SCOPE_INVALID_V1;
            return result;
        }
    }

    for (size_t i = 0; i < count; ++i) {
        const int32_t code = plan[i].init(plan[i].context);
        if (code != 0) {
            result.status = MERIDIAN_SCOPE_INIT_FAILED_V1;
            result.init_step = static_cast<uint32_t>(i);
            result.action_code = code;
            break;
        }
        ++result.initialized;
    }
    if (result.status == MERIDIAN_SCOPE_OK_V1) {
        result.action_code = work(work_context);
        if (result.action_code != 0) result.status = MERIDIAN_SCOPE_WORK_FAILED_V1;
    }

    for (size_t i = result.initialized; i != 0; --i) {
        const int32_t code = plan[i - 1].cleanup(plan[i - 1].context);
        if (code != 0 && result.cleanup_code == 0) {
            result.cleanup_step = static_cast<uint32_t>(i - 1);
            result.cleanup_code = code;
        }
    }
    if (result.status == MERIDIAN_SCOPE_OK_V1 && result.cleanup_code != 0)
        result.status = MERIDIAN_SCOPE_CLEANUP_FAILED_V1;
    return result;
}
