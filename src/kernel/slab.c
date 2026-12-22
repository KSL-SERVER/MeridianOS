#include <os/log.h>
#include <os/scheduler.h>
#include "slab.h"

/* The two unversioned heap calls remain source compatible. Boot has one
 * caller with IRQs disabled. Close that path before enabling the first IRQ;
 * afterwards only interruptible threads can acquire a guard. The outermost
 * release can dispatch, so no allocator borrow survives it. */
static bool guarded;
void os_slab_end_boot_v1(void) { guarded = true; }

static void leave(void) {
    if (guarded && !os_preempt_enable_v1()) os_panic("unbalanced slab guard");
}

void *os_alloc(size_t size) {
    if (guarded && !os_preempt_disable_v1()) return NULL;
    void *ptr = os_slab_alloc_locked_v1(size);
    leave();
    return ptr;
}

bool os_free(void *ptr) {
    if (guarded && !os_preempt_disable_v1()) return false;
    bool released = os_slab_free_locked_v1(ptr);
    leave();
    return released;
}

struct os_slab_info_v1 os_slab_query_v1(size_t size) {
    if (guarded && !os_preempt_disable_v1()) return (struct os_slab_info_v1){0};
    struct os_slab_info_v1 info = os_slab_query_locked_v1(size);
    leave();
    return info;
}

bool os_memory_test(void) {
    if (!os_frame_test_v1()) return false;
    uint64_t before = os_pages_free();
    void *p = os_alloc(1), *q = os_alloc(16), *r = os_alloc(32);
    if (!p || !q || !r || p == q || ((uintptr_t)p & 15) || os_alloc(OS_ALLOC_MAX + 1) ||
        !os_free(q) || os_free(q))
        return false;
    void *reused = os_alloc(12);
    return reused == q && os_free(reused) && os_free(p) && os_free(r) &&
           os_pages_free() == before;
}
