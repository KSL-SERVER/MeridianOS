#ifndef OS_SHELL_H
#define OS_SHELL_H

#include <os/tty.h>
#include <os/shell_modules.h>
#if OS_SHELL_RAMFS || OS_SHELL_FAT32
#include <os/shell_file_commands.h>
#endif
#if OS_SHELL_TOOLS && !defined(OS_SHELL_HOST_TEST)
#include <os/shell_disk.h>
#endif
#if OS_SHELL_INSTALLER || (OS_SHELL_TOOLS && !defined(OS_SHELL_HOST_TEST))
#include <os/install.h>
#endif

/* A Shell is a client of one TTY. Keep one session per terminal, including
 * while it is in the background. Neither the input source nor the display
 * needs to be known by the command loop. */
#define OS_SHELL_HISTORY 32u /* 4 KiB per statically allocated VT; no history on the stack */
#if OS_SHELL_TOOLS
#define OS_SHELL_ENV_SLOTS 8u
#define OS_SHELL_ENV_NAME 16u
#define OS_SHELL_ENV_VALUE 64u
struct os_shell_variable {
    char name[OS_SHELL_ENV_NAME + 1];
    char value[OS_SHELL_ENV_VALUE + 1];
};
#endif
struct os_shell {
    struct os_chardev device;
    unsigned index;
    bool raw;
#if OS_SHELL_FAT32
    bool fat_edit_prompt; /* Last prompt shown here, not current volume state. */
#endif
    struct os_termios saved;
#if OS_SHELL_RAMFS || OS_SHELL_FAT32
    struct os_shell_remove_v1 remove;
#endif
#if OS_SHELL_TOOLS
#ifndef OS_SHELL_HOST_TEST
    struct os_shell_disk_v1 disk;
#endif
    unsigned history_head, history_count, history_depth;
    struct os_tty_line_v1 draft;
    char history[OS_SHELL_HISTORY][OS_TTY_LINE_MAX];
    struct os_shell_variable env[OS_SHELL_ENV_SLOTS];
#endif
    unsigned install_mode; /* 0 idle; otherwise a confirmation step. */
#if OS_SHELL_INSTALLER
    /* Per-TTY inventory: never turn a displayed row into a fresh disk lookup. */
    struct os_install_disk_v1 install_disks[OS_INSTALL_DISK_LIMIT];
    unsigned install_count, install_index, install_cursor;
    unsigned install_language; /* Wizard UI: captured once on entry. */
    unsigned install_target_language; /* Saved only on the selected disk. */
    bool install_uefi, upgrading;
    /* A fresh plan and validation result for each inventory entry. */
    struct os_upgrade_plan_v1 upgrades[OS_INSTALL_DISK_LIMIT];
    enum os_install_result_v1 upgrade_status[OS_INSTALL_DISK_LIMIT];
#endif
#if OS_SHELL_RAMFS || OS_SHELL_FAT32
    /* Only the working directory actually printed, not the input line. */
    struct os_shell_cwd { size_t len; char path[OS_TTY_LINE_MAX]; } shown;
#endif
};

void os_shell_modules_init_v1(void);
#if OS_SHELL_INSTALLER || (OS_SHELL_TOOLS && !defined(OS_SHELL_HOST_TEST))
void os_shell_disk_name_v1(const struct os_install_disk_v1 *disk, char name[4]);
void os_shell_disk_row_v1(struct os_shell *s, const struct os_install_disk_v1 *disk, bool wizard);
#endif
void os_shell_message_v1(struct os_shell *, const char *);
const char *os_shell_language_v1(void);
bool os_shell_init(struct os_shell *shell, struct os_tty *tty, unsigned index);
/* Nonblocking. Pump after each input byte so attribute changes take effect
 * before subsequent bytes are edited. Returns true if input was consumed. */
bool os_shell_poll(struct os_shell *shell);

#endif
