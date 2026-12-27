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
#if OS_INSTALLED_PAIR_ADMISSION
#if OS_INSTALLED_PAIR_ADMISSION != 1
#error "invalid private transport admission profile"
#endif
/* Only static, opaque source identities are retained until retirement.
 * The route and stamp arrays are in role order: system RO, HOME FLUSH.
 * They never transport disk identifiers, ordinals or DMA/PIO handles. */
struct os_pair_route_v1 { uint64_t route; uint32_t sectors, epoch; };
struct os_pair_stamp_v1 { uint64_t identity, generation; };
struct os_pair_routes_v1 { struct os_pair_route_v1 system, home; };
struct os_pair_stamps_v1 { struct os_pair_stamp_v1 system, home; };
bool os_disk_pair_admit_v1(const struct os_pair_routes_v1 *routes,
                            const void *enrollment, const void *custody);
bool os_disk_pair_issue_v1(const void *source, struct os_pair_stamps_v1 *out);
bool os_disk_pair_confirm_v1(const struct os_pair_stamps_v1 *bound);
/* True only when retiring an uninterrupted, confirmed admission. */
bool os_disk_pair_retire_v1(void);
#else
bool os_disk_pair_prepare_v1(void);
#endif
const char *os_boot_pair_review_v1(const struct os_boot_info *info);

#endif
