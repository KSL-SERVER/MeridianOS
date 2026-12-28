#include <os_build_version.h>
#include <stdbool.h>
#include <os/boot.h>
#include <os/console.h>
#include <os/early.h>
#include <os/early_proc.h>
#include <os/log.h>
#include <os/module_services.h>
#include <os/memory.h>
#include <os/interrupts.h>
#include <os/irq.h>
#include <os/iommu.h>
#include <os/pci.h>
#include <os/scheduler.h>
#include <os/shell.h>
#include <os/timer.h>
#include <os/user_space.h>
#include <os/virtio_blk.h>
#include "slab.h"
#if OS_PROCESS_TASKS
#include "process.h"
#endif
#if OS_NATIVE_CLOCK_DIAG || OS_NATIVE_WAIT_DIAG
#include "process_native.h"
#endif
#if OS_SCHED_TTY_BUDGET
#include "sched_policy.h"
#endif

#if OS_EARLY_ELF
_Static_assert(sizeof(struct os_early_load_v1) == 24 &&
               offsetof(struct os_early_load_v1, flags) == 20 &&
               offsetof(struct os_early_plan_v1, loads) == 16 &&
               sizeof(struct os_early_plan_v1) == 208, "early ELF v1 ABI");

_Static_assert(sizeof(struct os_user_space_v1) == 16 &&
               sizeof(struct os_user_space_result_v1) == 24 &&
               offsetof(struct os_user_space_info_v1, image_pages) == 24 &&
               sizeof(struct os_user_space_info_v1) == 40, "user space v1 ABI");

#if !OS_EARLY_RUN
static void stage_early_image(const struct os_boot_info *info) {
    static const uint8_t early_owner;
    struct os_early_image_v1 image;
    const char *error = os_boot_get_early_v1(info, &image);
    if (error) {
        os_log("EARLY: rejected "); os_log(error); os_log("\n");
        return;
    }
    struct os_user_space_result_v1 result =
        os_user_space_create_v1(&early_owner, image.data, image.bytes);
    if (result.status != OS_USER_SPACE_OK) {
        switch (result.status) {
        case OS_USER_SPACE_BAD_IMAGE: os_log("EARLY: rejected ELF profile\n"); break;
        case OS_USER_SPACE_LIMIT: os_log("EARLY: address space limit\n"); break;
        case OS_USER_SPACE_UNAVAILABLE: os_log("EARLY: protected paging unavailable\n"); break;
        case OS_USER_SPACE_CONFLICT: os_log("EARLY: address space conflict\n"); break;
        case OS_USER_SPACE_NO_MEMORY: os_log("EARLY: insufficient memory\n"); break;
        default: os_log("EARLY: address space unavailable\n"); break;
        }
        return;
    }
    // No process owns this staging space yet. Retire it before disk setup,
    // rather than pinning a second copy of the image for the entire boot.
    struct os_user_space_info_v1 layout = os_user_space_query_v1(result.space);
    if (!layout.root || !os_user_space_destroy_v1(result.space))
        os_panic("early address space ownership lost");
    os_log("EARLY: ELF mapped and released; not run\n");
    os_log("EARLY: loads="); os_log_uint(layout.loads);
    os_log(" image="); os_log_uint(layout.image_pages);
    os_log(" stack="); os_log_uint(layout.stack_pages);
    os_log(" tables="); os_log_uint(layout.table_pages);
    os_log(" entry="); os_log_hex(layout.entry); os_log("\n");
}
#endif
#endif

static void print_memory(void) {
    os_log("MEM total_pages="); os_log_uint(os_pages_total());
    os_log(" free_pages="); os_log_uint(os_pages_free());
    os_log(" cr3="); os_log_hex(os_page_root()); os_log("\n");
}

#if OS_NATIVE_CLOCK_DIAG
/* Explicit boot diagnostic only. Never log an address, register image
 * or IPC identity. An endpoint failure is local to that clock. */
static uint64_t clock_jobs[2];
static bool clock_late;

static void clock_results(void) {
    for (unsigned i = 0; i < 2; ++i) {
        const uint64_t pid = clock_jobs[i];
        if (!pid) continue;
        const struct os_process_clock_usage_v1 u = os_process_native_clock_usage_v1(pid);
#if OS_NATIVE_CLOCK_FX
        const struct os_process_clock_fx_v1 fx = os_process_native_clock_fx_v1(pid);
#endif
        const struct os_process_wait_v1 r = os_process_wait_v1(pid, 0);
        if (r.status == OS_PROCESS_PENDING || r.status == OS_PROCESS_RETRY) continue;
        clock_jobs[i] = 0;
        os_log(clock_late ? "NATIVE: clock late pid=" : "NATIVE: clock pid=");
        os_log_uint(pid);
        if (r.status) {
            os_log(" wait="); os_log_uint(r.status);
        } else {
            os_log(" timer="); os_log_uint(u.timer);
            os_log(" resumed="); os_log_uint(u.resumed);
            os_log(" preempted="); os_log_uint(u.preempted);
            os_log(" calls="); os_log_uint(u.calls);
            os_log(" reason="); os_log_uint(r.reason);
#if OS_NATIVE_CLOCK_FX
            os_log(" elapsed="); os_log_uint(r.value >= 8 ? r.value : 0);
            os_log(" fx=");
            os_log(r.reason != OS_PROCESS_NATIVE_EXITED ? "stopped" :
                   r.value == 1 ? "entry" : r.value == 2 ? "setup" :
                   r.value == 3 ? "resume" : r.value >= 8 ? "checked" : "unavailable");
            os_log(" fx-switches="); os_log_uint(fx.switches);
            os_log(" fx-peer="); os_log_uint(fx.peer);
#else
            os_log(" elapsed="); os_log_uint(r.value);
#endif
        }
        os_log("\n");
    }
}

static void sample_clocks(void) {
    const uint64_t start = os_ticks();
    for (unsigned i = 0; i < 2; ++i) {
        const struct os_process_start_v1 r = os_process_native_clock_v1();
        if (r.status || !r.pid) {
            os_log("NATIVE: clock slot="); os_log_uint(i);
            os_log(" create="); os_log_uint(r.status); os_log("\n");
        } else {
            clock_jobs[i] = r.pid;
        }
    }
    /* No synthetic ticks or forced worker yields. The console merely
     * offers its own turn, and polls only after the old stacks detached. */
    for (unsigned n = 0; n < 128 && (clock_jobs[0] || clock_jobs[1]) &&
            os_ticks() - start < 5 * OS_TICKS_PER_SECOND; ++n) {
        os_thread_yield();
        for (unsigned i = 0; i < 2; ++i)
            if (!os_process_poll_v1()) break;
        clock_results();
    }
    for (unsigned i = 0; i < 2; ++i) {
        if (!clock_jobs[i]) continue;
        os_log("NATIVE: clock timeout pid="); os_log_uint(clock_jobs[i]); os_log("\n");
        clock_late = true; // terminal service still collects any later exit
    }
}
#endif

#if OS_NATIVE_WAIT_DIAG
/* The supervisor only owns the parent. A detached child is normally
 * consumed by WAIT in that parent, not by this diagnostic observer. */
static uint64_t family_job;
static bool family_late, family_orphan;

static void family_result(void) {
    if (!family_job) return;
    const struct os_process_wait_trace_v1 t = os_process_native_wait_trace_v1(family_job);
    const struct os_process_wait_turns_v1 u = os_process_native_wait_turns_v1(family_job);
#if OS_NATIVE_WAIT_IPC
    const struct os_process_wait_ipc_v1 ipc = os_process_native_wait_ipc_v1(family_job);
#endif
    const struct os_process_wait_v1 r = os_process_wait_v1(family_job, 0);
    if (r.status == OS_PROCESS_PENDING || r.status == OS_PROCESS_RETRY) return;
    os_log(family_late ? "NATIVE: wait late " : "NATIVE: wait ");
    os_log(family_orphan ? "orphan=" : "parent="); os_log_uint(family_job);
    family_job = 0;
    if (r.status) {
        os_log(" error="); os_log_uint(r.status);
    } else {
        os_log(" reason="); os_log_uint(r.reason);
        os_log(" exit="); os_log_uint(r.value);
        if (!family_orphan) {
            os_log(" child="); os_log_uint(t.child);
            os_log(" calls="); os_log_uint(t.calls);
            os_log(" child-calls="); os_log_uint(t.child_calls);
            os_log(" wakes="); os_log_uint(t.wakes);
            os_log(" result="); os_log_uint(t.result >> 32);
            os_log(" code="); os_log_uint((uint32_t)t.result);
            os_log(" repeated="); os_log_uint(t.repeated);
#if OS_NATIVE_WAIT_IPC
            os_log(" sent="); os_log_uint(ipc.sent);
            os_log(" received="); os_log_uint(ipc.received);
            os_log(" closes="); os_log_uint(ipc.closes);
            os_log(" recv-wakes="); os_log_uint(ipc.wakes);
#endif
            os_log(" child-timer="); os_log_uint(u.timer);
            os_log(" child-resumed="); os_log_uint(u.resumed);
            os_log(" child-preempted="); os_log_uint(u.preempted);
            if (t.child && !t.result) {
                /* Parent exited without receiving an outcome. Only now
                 * may the console poll its separately reported orphan. */
                family_job = t.child;
                family_orphan = true;
            }
        }
    }
    os_log("\n");
}

static void sample_family(void) {
    const uint64_t start = os_ticks();
    const struct os_process_start_v1 r = os_process_native_wait_pair_v1();
    if (r.status || !r.pid) {
        os_log("NATIVE: wait create="); os_log_uint(r.status); os_log("\n");
        return;
    }
    family_job = r.pid;
    for (unsigned n = 0; n < 512 && family_job &&
            os_ticks() - start < 5 * OS_TICKS_PER_SECOND; ++n) {
        os_thread_yield();
        for (unsigned i = 0; i < 2; ++i)
            if (!os_process_poll_v1()) break;
        family_result();
    }
    if (family_job) {
        os_log("NATIVE: wait timeout pid="); os_log_uint(family_job); os_log("\n");
        family_late = true;
    }
}
#endif

static struct os_shell shells[OS_CONSOLE_COUNT];

_Noreturn static void run_terminals(const struct os_terminal_module_v1 *terminal) {
    // Create the inactive sessions first; the hardware stays on the first VT.
    for (unsigned i = OS_CONSOLE_COUNT; i != 0; --i)
        if (!os_shell_init(&shells[i - 1], terminal->tty(i - 1), i - 1))
            os_panic("cannot open TTY for shell");

    for (;;) {
        bool worked = os_irq_poll_v1();
        if (os_timer_poll_v1()) worked = true;
#if OS_PROCESS_TASKS
        if (os_process_poll_v1()) worked = true;
#if OS_NATIVE_WAIT_DIAG
        if (family_job) family_result();
#endif
#if OS_NATIVE_CLOCK_DIAG
        if (clock_jobs[0] || clock_jobs[1]) clock_results();
#endif
#endif
        if (terminal->poll()) worked = true;
        const unsigned active = terminal->active();
        for (unsigned i = 0; i < OS_CONSOLE_COUNT; ++i) {
            if (os_shell_poll(&shells[(active + i) % OS_CONSOLE_COUNT]))
                worked = true;
        }
#if OS_SCHED_TTY_BUDGET
        os_scheduler_note_poll_v1(worked);
#endif
        // PIT also wakes the loop for the polled serial backend.
        if (!worked) os_scheduler_wait();
        else os_thread_yield();  // A busy console must also offer time to workers.
    }
}

_Noreturn void os_kernel_main(const struct os_boot_info *info) {
    const char *error = os_boot_validate_v1(info);
    if (error) os_panic(error);
    os_serial_init(&info->serial);
    os_interrupts_prepare();
    os_log_screen_init(&info->framebuffer);
    const bool bios = info->firmware == OS_FIRMWARE_BIOS;
    os_log("Meridian OS | x86-64 | " OS_BUILD_VERSION "\n");
    os_log(bios ? "BIOS: long mode handoff complete\n" : "UEFI: ExitBootServices complete\n");
    os_log(bios ? "VBE " : "GOP "); os_log_uint(info->framebuffer.width); os_log("x");
    os_log_uint(info->framebuffer.height); os_log(" pitch=");
    os_log_uint(info->framebuffer.pitch); os_log("\n");
    os_log("Image base="); os_log_hex(info->image_base); os_log("\n");
    os_log("Boot ABI v"); os_log_uint(info->version);
    os_log(" image_bytes="); os_log_uint(info->image_size);
    os_log(" stack_bytes="); os_log_uint(info->stack_size);
    os_log(" descriptor_bytes="); os_log_uint(info->descriptor_size); os_log("\n");
    os_log(bios ? "BIOS memory map entries=" : "UEFI memory map entries=");
    os_log_uint(info->descriptor_count); os_log("\n");
    if (!os_memory_init(info)) os_panic("physical allocator initialization failed");
    if (!os_paging_init(info)) os_panic("page table initialization failed");
    if (!os_memory_test()) os_panic("memory self-test failed");
    os_log("MM: self-test passed\n");
    print_memory();
    const uint64_t high_pages = os_memory_high_pages_v1();
    if (high_pages) {
        os_log("MM: high pages self-test passed; pages=");
        os_log_uint(high_pages);
        os_log("\n");
    }
    os_slab_end_boot_v1();
    os_interrupts_init();
    const struct os_pci_inventory_v1 *pci = os_pci_inventory_init_v1();
    os_log("PCI functions="); os_log_uint(pci->count); os_log("\n");
    if (!pci->cached)
        os_log("PCI: inventory limit exceeded; using full hardware scans\n");
    os_pci_init_extended_v1(info);
    os_scheduler_init();
#if OS_EARLY_RUN
    os_early_proc_boot_v1(info);
#elif OS_EARLY_ELF
    stage_early_image(info);
#endif
#if OS_NATIVE_CLOCK_DIAG
    sample_clocks();
#endif
#if OS_NATIVE_WAIT_DIAG
    sample_family();
#endif
    // Temporary MMIO observations use the scheduler guard, before DMA clients.
    os_iommu_init_v1(info);
    // The test device is optional. Boot never writes to disk.
    const bool storage = os_disk_init_v1();
    if (os_builtin_modules_boot_v1(&info->framebuffer, storage) != OS_MODULE_OK)
        os_panic("required module initialization failed; boot stopped");
    struct os_module_ref_v1 tty = {0};
    if (os_module_acquire_v1(OS_MOD_TTY, OS_MODULE_ABI_V1,
                             sizeof(struct os_terminal_module_v1), &tty) != OS_MODULE_OK)
        os_panic("required TTY module unavailable");
    os_shell_modules_init_v1();
    os_log("TTY: virtual consoles ready count="); os_log_uint(OS_CONSOLE_COUNT); os_log("\n");
    run_terminals((const struct os_terminal_module_v1 *)tty.iface);
}
