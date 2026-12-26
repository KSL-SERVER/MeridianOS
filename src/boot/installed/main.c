#include <os/boot.h>
#include <os/installed_root.h>
#include <os/interrupts.h>
#include <os/log.h>
#include <os/memory.h>
#include <os_build_version.h>

_Noreturn void os_arch_halt(void);

// Linked instead of the maintenance entry. Neither firmware nor the
// presence of a plausible record can select the other boot path.
_Noreturn void os_kernel_main(const struct os_boot_info *info) {
    const char *error = os_boot_validate_v1(info);
    if (error) os_panic(error);
    os_serial_init(&info->serial);
    os_interrupts_prepare();
    os_log_screen_init(&info->framebuffer);
    os_log("Meridian OS | x86-64 | " OS_BUILD_VERSION " | installed\n");
    os_log(info->firmware == OS_FIRMWARE_BIOS ? "BIOS: long mode handoff complete\n" :
                                               "UEFI: ExitBootServices complete\n");
    if (!os_memory_init(info)) os_panic("physical allocator initialization failed");
    if (!os_paging_init(info)) os_panic("page table initialization failed");
    if (!os_memory_test()) os_panic("memory self-test failed");

    struct os_installed_expect_v1 expected;
    error = os_boot_get_installed_v1(info, &expected);
    if (error) {
        os_log("INSTALLED: rejected ");
        os_log(error);
        os_log("; stopped\n");
    } else {
        os_log(expected.layout == 1 ? "INSTALLED: record read; HOME A\n" :
                                      "INSTALLED: record read; HOME B\n");
        // No root or service is active yet. Never fall through to the
        // maintenance shell, even when the record matches.
        os_log("INSTALLED: root not bound; stopped\n");
    }
    os_arch_halt();
}
