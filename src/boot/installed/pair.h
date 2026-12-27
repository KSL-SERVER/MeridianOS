#ifndef OS_BOOT_INSTALLED_PAIR_H
#define OS_BOOT_INSTALLED_PAIR_H

#include <stdbool.h>
#include <os/boot.h>
#include <os/shell_modules.h>

#if OS_INSTALLED_PAIR_REVIEW != 1 || OS_INSTALLED_PAIR_SYSTEM != 1 || OS_INSTALLED_PAIR_ENTRY != 1 || \
    OS_INSTALLED_PAIR_WATCH != 1 || OS_EXT4_PROBE != 1 || OS_INSTALLED_SELECTION != 1 || \
    OS_SHELL_TOOLS != 1 || OS_SHELL_INSTALLER || OS_AHCI || defined(OS_LIVE_MEDIA) || \
    OS_INSTALLED_FIRST || OS_INSTALLED_COMMAND || OS_INSTALLED_OUTPUT || OS_INSTALLED_AUTHORITY || \
    OS_INSTALLED_LOGIN_FILES || OS_INSTALLED_PS2 || OS_PROTECTED_CONSOLE || OS_NATIVE_GATE || \
    OS_SERVICE_TASKS || OS_EARLY_RUN || OS_EARLY_ELF != 1 || OS_GPT_COPY_DIAG || OS_CONFIG_DATA_IMPORT || \
    OS_INSTALLED_COMMAND_IPC || OS_INSTALLED_BROKER || OS_EXT4_RUN_SAMPLE || OS_MBR_CHAIN_DIAG || \
    OS_VFS_EXT4_DATA || OS_UEFI_ROOT_OBSERVE || OS_EXT4_DIR_DIAG || OS_EXT4_JOURNAL_CHECK || OS_EXT4_RSC_CHECK
#error "pair review requires its own read-only installed entry and legacy Virtio driver"
#endif

/* Private synchronous BSP ABI. No lock, pointer or capability survives
 * review. Prepare negotiates only: the driver submits no sector requests
 * outside an independently authorized window. */
bool os_disk_pair_prepare_v1(void);
const char *os_boot_pair_review_v1(const struct os_boot_info *info);

#endif
