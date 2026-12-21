#ifndef OS_SHELL_DISK_H
#define OS_SHELL_DISK_H
#include <os/disk_manager.h>

/* Part of the optional Shell tools, never an owner of the storage backend.
 * Each VT retains the exact inventory and partition snapshot it displayed. */
struct os_shell;
struct os_shell_disk_v1 {
    struct os_install_disk_v1 disks[OS_INSTALL_DISK_LIMIT];
    struct os_disk_view_v1 view;
    unsigned count, index, part, cursor, step, operation;
};
void os_shell_disk_open_v1(struct os_shell *s, uint32_t count);
void os_shell_disk_event_v1(struct os_shell *s, int event);
#endif
