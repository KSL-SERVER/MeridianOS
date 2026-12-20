#include <stdbool.h>
#include <os/arch.h>
#include <os/boot.h>
#include <os/log.h>
#include <os/interrupts.h>
#include <os/memory.h>

_Noreturn void os_kernel_main(const struct os_boot_info *info) {
    os_serial_init();
    os_interrupts_prepare();
    os_log_screen_init(&info->framebuffer);
    os_log("SDCOM OS | x86-64\nUEFI: ExitBootServices complete\n");
    os_log("GOP "); os_log_uint(info->framebuffer.width); os_log("x");
    os_log_uint(info->framebuffer.height); os_log(" pitch=");
    os_log_uint(info->framebuffer.pitch); os_log("\n");
    os_log("Image base="); os_log_hex(info->image_base); os_log("\n");
    os_log("UEFI memory map entries="); os_log_uint(info->descriptor_count); os_log("\n");
    if (!os_memory_init(info)) os_panic("physical allocator initialization failed");
    if (!os_paging_init(info)) os_panic("page table initialization failed");
    if (!os_memory_test()) os_panic("memory self-test failed");
    os_log("MM: self-test passed\n");
    os_interrupts_init();
    os_log("Boot diagnostic ready.\n");
    for (;;) os_cpu_idle();
}
