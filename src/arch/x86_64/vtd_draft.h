#ifndef OS_X86_VTD_DRAFT_H
#define OS_X86_VTD_DRAFT_H

#include <stdbool.h>

/* Internal ownership model, not an MMIO protocol. In the planner only
 * PRIVATE is constructed. Host tests exercise hypothetical visibility;
 * no firmware or device observation is translated into a retirement proof. */
enum vtd_draft_state {
    VTD_DRAFT_PRIVATE,
    VTD_DRAFT_POSSIBLY_VISIBLE,
    VTD_DRAFT_RETIRED,
    VTD_DRAFT_RETURNED,
    VTD_DRAFT_RETAINED
};

enum vtd_retirement_proof {
    VTD_REQUESTER_DRAINED = 1,
    VTD_TRANSLATION_OFF_AND_ROOT_DETACHED = 2,
    VTD_CACHES_RETIRED = 4
};

struct vtd_draft {
    enum vtd_draft_state state;
};

static inline bool vtd_draft_mark_visible(struct vtd_draft *draft) {
    if (draft->state != VTD_DRAFT_PRIVATE) return false;
    draft->state = VTD_DRAFT_POSSIBLY_VISIBLE;
    return true;
}

static inline bool vtd_draft_retire(struct vtd_draft *draft, unsigned proof) {
    if (draft->state != VTD_DRAFT_POSSIBLY_VISIBLE) return false;
    if (proof != (VTD_REQUESTER_DRAINED | VTD_TRANSLATION_OFF_AND_ROOT_DETACHED |
                  VTD_CACHES_RETIRED)) {
        draft->state = VTD_DRAFT_RETAINED;
        return false;
    }
    draft->state = VTD_DRAFT_RETIRED;
    return true;
}

enum vtd_rollback_result {
    VTD_ROLLBACK_RETURNED,
    VTD_ROLLBACK_BLOCKED,
    VTD_ROLLBACK_UNSCRUBBED,
    VTD_ROLLBACK_UNRELEASED
};

/* Keep allocator ownership while scrubbing and verifying. A failed or
 * unverifiable rollback is terminal: never attempt a second release. */
static inline enum vtd_rollback_result vtd_draft_rollback(struct vtd_draft *draft,
        bool (*scrub)(void *), bool (*release)(void *), void *ctx) {
    if (draft->state != VTD_DRAFT_PRIVATE && draft->state != VTD_DRAFT_RETIRED)
        return VTD_ROLLBACK_BLOCKED;
    draft->state = VTD_DRAFT_RETAINED;
    if (!scrub || !scrub(ctx)) return VTD_ROLLBACK_UNSCRUBBED;
    if (!release || !release(ctx)) return VTD_ROLLBACK_UNRELEASED;
    draft->state = VTD_DRAFT_RETURNED;
    return VTD_ROLLBACK_RETURNED;
}

#endif
