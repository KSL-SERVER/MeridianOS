#include <os/early_proc.h>
#include <os/early.h>
#include <os/log.h>
#include <os/memory.h>

_Static_assert(sizeof(struct os_early_prepared_v1) == 16 &&
               sizeof(struct os_early_result_v1) == 16 &&
               sizeof(struct os_early_proc_view_v1) == 40 &&
               offsetof(struct os_early_proc_view_v1, result) == 24, "early process ABI");

static void report_create_failure(uint32_t code) {
    switch (code) {
    case OS_USER_SPACE_BAD_IMAGE: os_log("EARLY: rejected ELF profile\n"); break;
    case OS_USER_SPACE_LIMIT: os_log("EARLY: address space limit\n"); break;
    case OS_USER_SPACE_UNAVAILABLE: os_log("EARLY: protected paging unavailable\n"); break;
    case OS_USER_SPACE_CONFLICT: os_log("EARLY: address space conflict\n"); break;
    case OS_USER_SPACE_NO_MEMORY: os_log("EARLY: insufficient memory\n"); break;
    default: os_log("EARLY: process preparation unavailable\n"); break;
    }
}

static void report_exit(struct os_early_proc_view_v1 view) {
    struct os_early_result_v1 r = view.result;
    os_log("EARLY-PROC: id="); os_log_uint(view.id);
    os_log(" root="); os_log_hex(view.root);
    if (!r.reason) { os_log(" execution unavailable; not run\n"); return; }
    os_log(" CPL="); os_log_uint(r.cpl);
    switch (r.reason) {
    case OS_EARLY_EXIT: os_log(" exit="); os_log_uint(r.value); break;
    case OS_EARLY_UNKNOWN: os_log(" rejected call"); break;
    case OS_EARLY_BAD_STATUS: os_log(" rejected status"); break;
    case OS_EARLY_FAULT: os_log(" fault="); os_log_uint(r.value); break;
    case OS_EARLY_TIMEOUT: os_log(" timeout"); break;
    case OS_EARLY_BAD_FRAME: os_log(" invalid return frame"); break;
    default: os_panic("early exit reason");
    }
    os_log(" ticks="); os_log_uint(r.ticks); os_log("; status retained\n");
}

void os_early_proc_boot_v1(const struct os_boot_info *boot) {
    struct os_early_image_v1 image;
    const char *error = os_boot_get_early_v1(boot, &image);
    if (error) { os_log("EARLY: rejected "); os_log(error); os_log("\n"); return; }
    const uint64_t before = os_pages_free();
    const struct os_early_prepared_v1 a = os_early_proc_prepare_v1(boot);
    if (!a.id) {
        report_create_failure(a.status);
        if (os_pages_free() != before) os_panic("early process preparation leaked");
        return;
    }
    const struct os_early_prepared_v1 b = os_early_proc_prepare_v1(boot);
    if (!b.id) report_create_failure(b.status);
    if (b.id && os_early_proc_query_v1(a.id).root == os_early_proc_query_v1(b.id).root)
        os_panic("early process roots not independent");

    const uint64_t ids[] = {a.id, b.id};
    // Both images remain owned even after the first has exited. No
    // overlap in Ring 3; each return releases only its temporary RSP0 stack.
    for (size_t i = 0; i < 2 && ids[i]; ++i)
        if (!os_early_proc_run_v1(ids[i])) os_panic("early process launch state");

    for (size_t i = 0; i < 2 && ids[i]; ++i) {
        const struct os_early_proc_view_v1 r = os_early_proc_query_v1(ids[i]);
        if (r.id != ids[i] || r.state != OS_EARLY_EXITED) os_panic("early process exit record");
        report_exit(r);
        if (!os_early_proc_reap_v1(ids[i])) os_panic("early process still owns frames");
        os_log("EARLY-PROC: id="); os_log_uint(ids[i]); os_log(" reaped; frames released\n");
    }
    if (os_pages_free() != before) os_panic("early process frame accounting");
}
