#include <os_build_version.h>
#include <stdbool.h>
#include <os/boot.h>
#include <os/console.h>
#include <os/early.h>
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

#if OS_EARLY_ELF
_Static_assert(sizeof(struct os_early_load_v1) == 24 &&
               offsetof(struct os_early_load_v1, flags) == 20 &&
               offsetof(struct os_early_plan_v1, loads) == 16 &&
               sizeof(struct os_early_plan_v1) == 208, "early ELF v1 ABI");

_Static_assert(sizeof(struct os_user_space_v1) == 16 &&
               sizeof(struct os_user_space_result_v1) == 24 &&
               offsetof(struct os_user_space_info_v1, image_pages) == 24 &&
               sizeof(struct os_user_space_info_v1) == 40, "user space v1 ABI");

static void stage_early_image(const struct os_boot_info *info) {
    static const uint8_t early_owner;
    struct os_early_image_v1 image;
    const char *error = os_boot_get_early_v1(info, &image);
    if (error) {
        os_log("EARLY: rejected "); os_log(error); os_log("\n");
        return;
    }
#if OS_EARLY_RUN
    const uint64_t before = os_pages_free();
#endif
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
#if OS_EARLY_RUN
    const struct os_early_result_v1 run = os_early_run_v1(result.space);
#endif
    if (!layout.root || !os_user_space_destroy_v1(result.space))
        os_panic("early address space ownership lost");
#if OS_EARLY_RUN
    if (os_pages_free() != before) os_panic("early frame accounting");
    if (run.reason != OS_EARLY_SKIPPED) {
        os_log("EARLY: CPL="); os_log_uint(run.cpl);
        switch (run.reason) {
        case OS_EARLY_EXIT: os_log(" exit="); os_log_uint(run.value); break;
        case OS_EARLY_UNKNOWN: os_log(" rejected call"); break;
        case OS_EARLY_BAD_STATUS: os_log(" rejected status"); break;
        case OS_EARLY_FAULT: os_log(" fault="); os_log_uint(run.value); break;
        case OS_EARLY_TIMEOUT: os_log(" timeout"); break;
        case OS_EARLY_BAD_FRAME: os_log(" invalid return frame"); break;
        default: os_panic("early exit reason");
        }
        os_log(" ticks="); os_log_uint(run.ticks);
        os_log("; kernel restored, frames released\n");
    } else os_log("EARLY: execution unavailable; released, not run\n");
#else
    os_log("EARLY: ELF mapped and released; not run\n");
#endif
    os_log("EARLY: loads="); os_log_uint(layout.loads);
    os_log(" image="); os_log_uint(layout.image_pages);
    os_log(" stack="); os_log_uint(layout.stack_pages);
    os_log(" tables="); os_log_uint(layout.table_pages);
    os_log(" entry="); os_log_hex(layout.entry); os_log("\n");
}
#endif

static void print_memory(void) {
    os_log("MEM total_pages="); os_log_uint(os_pages_total());
    os_log(" free_pages="); os_log_uint(os_pages_free());
    os_log(" cr3="); os_log_hex(os_page_root()); os_log("\n");
}

static struct os_shell shells[OS_CONSOLE_COUNT];

_Noreturn static void run_terminals(const struct os_terminal_module_v1 *terminal) {
    // Create the inactive sessions first; the hardware stays on the first VT.
    for (unsigned i = OS_CONSOLE_COUNT; i != 0; --i)
        if (!os_shell_init(&shells[i - 1], terminal->tty(i - 1), i - 1))
            os_panic("cannot open TTY for shell");

    for (;;) {
        bool worked = os_irq_poll_v1();
        if (os_timer_poll_v1()) worked = true;
        if (terminal->poll()) worked = true;
        const unsigned active = terminal->active();
        for (unsigned i = 0; i < OS_CONSOLE_COUNT; ++i) {
            if (os_shell_poll(&shells[(active + i) % OS_CONSOLE_COUNT]))
                worked = true;
        }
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
#if OS_EARLY_ELF
    stage_early_image(info);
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
