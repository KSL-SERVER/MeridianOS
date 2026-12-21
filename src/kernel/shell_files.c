#include <os/shell_files.h>
#include <os/shell_modules.h>
#if OS_SHELL_RAMFS
#include <os/ramfs.h>
#endif
#if OS_SHELL_FAT32 && !defined(OS_SHELL_HOST_TEST)
#include <os/data_io.h>
#include <os/fat32.h>
static bool persistent;
#endif

bool os_shell_files_init_v1(void) {
#if OS_SHELL_FAT32 && !defined(OS_SHELL_HOST_TEST)
    persistent = os_fat32_mount_v1(os_data_interface_v1());
    return persistent;
#else
    return false;
#endif
}

bool os_shell_files_persistent_v1(void) {
#if OS_SHELL_FAT32 && !defined(OS_SHELL_HOST_TEST)
    return persistent;
#else
    return false;
#endif
}

bool os_shell_files_ready_v1(void) {
    return OS_SHELL_RAMFS || os_shell_files_persistent_v1();
}

void os_shell_files_open_v1(unsigned tty) {
#if OS_SHELL_FAT32 && !defined(OS_SHELL_HOST_TEST)
    if (persistent) { os_fat32_open_v1(tty); return; }
#endif
#if OS_SHELL_RAMFS
    os_ramfs_open_v1(tty);
#else
    (void)tty;
#endif
}

bool os_shell_files_editing_v1(unsigned tty) {
#if OS_SHELL_FAT32 && !defined(OS_SHELL_HOST_TEST)
    if (persistent) return os_fat32_editing_v1(tty);
#endif
#if OS_SHELL_RAMFS
    return os_ramfs_editing_v1(tty);
#else
    (void)tty;
    return false;
#endif
}

void os_shell_files_cancel_v1(unsigned tty) {
#if OS_SHELL_FAT32 && !defined(OS_SHELL_HOST_TEST)
    if (persistent) { os_fat32_cancel_v1(tty); return; }
#endif
#if OS_SHELL_RAMFS
    os_ramfs_cancel_v1(tty);
#else
    (void)tty;
#endif
}

bool os_shell_files_command_v1(unsigned tty, const char *line, size_t len, unsigned lang,
                              void (*emit)(void *, const char *, size_t), void *context) {
#if OS_SHELL_FAT32 && !defined(OS_SHELL_HOST_TEST)
    if (persistent) return os_fat32_command_v1(tty, line, len, lang, emit, context);
#endif
#if OS_SHELL_RAMFS
    return os_ramfs_command_v1(tty, line, len, lang, emit, context);
#else
    (void)tty; (void)line; (void)len; (void)lang; (void)emit; (void)context;
    return false;
#endif
}
