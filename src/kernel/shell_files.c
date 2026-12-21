#include <os/shell_files.h>
#include <os/shell_modules.h>

#ifdef OS_SHELL_HOST_TEST
#include <os/ramfs.h>
static const struct {
    bool persistent;
    void (*open)(unsigned);
    bool (*editing)(unsigned);
    void (*cancel)(unsigned);
    bool (*command)(unsigned, const char *, size_t, unsigned,
                    void (*)(void *, const char *, size_t), void *);
    os_read_dir_v1 *read_dir;
} host_files = {false, os_ramfs_open_v1, os_ramfs_editing_v1,
                os_ramfs_cancel_v1, os_ramfs_command_v1, os_ramfs_read_dir_v1};
#define files (&host_files)
#else
#include <os/module_services.h>
static struct os_module_ref_v1 file_ref;
static const struct os_files_module_v1 *files;
#endif

bool os_shell_files_init_v1(void) {
#ifndef OS_SHELL_HOST_TEST
    /* One backend per boot. Hold its lease while either TTY or an edit draft
     * may use it. Runtime I/O errors stay on the selected backend. */
    if (!files) {
        const uint32_t providers[] = {OS_MOD_FAT32, OS_MOD_RAMFS};
        for (unsigned i = 0; i < sizeof providers / sizeof providers[0]; ++i) {
            if (os_module_acquire_v1(providers[i], OS_MODULE_ABI_V1,
                                     sizeof *files, &file_ref) == OS_MODULE_OK) {
                files = (const struct os_files_module_v1 *)file_ref.iface;
                break;
            }
        }
    }
    return files != 0;
#else
    return true;
#endif
}

bool os_shell_files_persistent_v1(void) {
#ifdef OS_SHELL_HOST_TEST
    return false;
#else
    return files && files->persistent;
#endif
}

bool os_shell_files_ready_v1(void) {
#ifdef OS_SHELL_HOST_TEST
    return true;
#else
    return files != 0;
#endif
}

void os_shell_files_open_v1(unsigned tty) {
    if (os_shell_files_ready_v1()) files->open(tty);
}

bool os_shell_files_editing_v1(unsigned tty) {
    return os_shell_files_ready_v1() && files->editing(tty);
}

void os_shell_files_cancel_v1(unsigned tty) {
    if (os_shell_files_ready_v1()) files->cancel(tty);
}

bool os_shell_files_command_v1(unsigned tty, const char *line, size_t len, unsigned lang,
                              void (*emit)(void *, const char *, size_t), void *context) {
    return os_shell_files_ready_v1() && files->command(tty, line, len, lang, emit, context);
}

bool os_shell_files_read_dir_v1(unsigned tty, const char *path, size_t len,
                                os_dir_entry_v1 emit, void *ctx) {
    return os_shell_files_ready_v1() && files->read_dir &&
           files->read_dir(tty, path, len, emit, ctx);
}
