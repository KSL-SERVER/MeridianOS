#include <os/boot.h>
#include <os/installed_root.h>
#include <os/interrupts.h>
#include <os/log.h>
#include <os/memory.h>
#include <os_build_version.h>
#if OS_EXT4_PROBE
#include <os/installed_selection.h>
#include <os/iommu.h>
#include <os/pci.h>
#include <os/scheduler.h>
#include <os/virtio_blk.h>
#include "../../kernel/slab.h"

/* Only after the independent deployment handoff succeeded. As in the
 * maintenance entry, PIT must run before devices, and IOMMU admission
 * precedes every DMA client. Do not boot the maintenance catalog here. */
static void locate(const struct os_boot_info *info, const struct os_installed_expect_v1 *expected) {
    os_slab_end_boot_v1();
    os_interrupts_init();
    if (!os_pci_inventory_init_v1()->cached) {
        os_log("INSTALLED: incomplete PCI inventory\n");
        return;
    }
    os_pci_init_extended_v1(info);
    os_scheduler_init();
    os_iommu_init_v1(info);
    if (!os_disk_init_v1()) {
        os_log("INSTALLED: storage unavailable\n");
        return;
    }
    struct os_installed_candidates_v1 found;
    const char *error = os_installed_discover_v1(expected, &found);
    if (error) {
        os_log("INSTALLED: "); os_log(error); os_log("\n");
        return;
    }
    os_log(found.home.disk.identity ? "INSTALLED: root and HOME IDs matched\n" :
                                     "INSTALLED: root IDs matched\n");
    error = os_boot_check_system_v1(info, &found);
    if (error) {
        os_log("INSTALLED: "); os_log(error); os_log("; system not verified\n");
        return;
    }
    os_log("INSTALLED: manifest and 8 system files matched; no execution\n");
}
#endif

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
#if OS_EXT4_PROBE
        locate(info, &expected);
#else
        os_log("INSTALLED: volume provider unavailable\n");
#endif
        // No root or service is active yet. Never fall through to the
        // maintenance shell, even when the record matches.
        os_log("INSTALLED: root not bound; stopped\n");
    }
    os_arch_halt();
}
