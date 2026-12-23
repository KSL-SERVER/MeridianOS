#ifndef OS_MODULE_SERVICES_H
#define OS_MODULE_SERVICES_H

#include <os/dirent.h>
#include <os/install.h>
#include <os/module.h>
#include <os/boot.h>
#include <os/tty.h>
#include <os/vfs_read.h>

struct os_shell;
struct os_data_io_v1;
struct os_install_io_v1;

enum os_builtin_module_v1 {
    OS_MOD_TTY = 1, OS_MOD_STORAGE, OS_MOD_TOOLS, OS_MOD_LOCALE,
    OS_MOD_RAMFS, OS_MOD_FAT32, OS_MOD_INSTALLER, OS_MOD_EDU_MSI, OS_MOD_RP_MSIX,
    OS_MOD_RANDOM, OS_MOD_EXT4_PROBE, OS_MOD_VFS, OS_MOD_CONFIG, OS_MOD_PTY, OS_MOD_ACCOUNTS, OS_MOD_NVME_PROBE
};

struct os_terminal_module_v1 {
    struct os_module_iface_v1 abi;
    struct os_tty *(*tty)(unsigned index);
    unsigned (*active)(void);
    bool (*poll)(void);
};

struct os_tools_module_v1 {
    struct os_module_iface_v1 abi;
    void (*record)(struct os_shell *, const char *);
    bool (*command)(struct os_shell *, const char *);
    /* Optional v1 tail: text output only; never dispatch the expanded result. */
    void (*echo_expand)(struct os_shell *, const char *);
};

struct os_locale_module_v1 {
    struct os_module_iface_v1 abi;
    unsigned (*id)(void);
    const char *(*translate)(const char *);
    const char *(*command)(const char *);
    const char *(*translate_for)(unsigned language, const char *);
};

struct os_files_module_v1 {
    struct os_module_iface_v1 abi;
    bool persistent;
    void (*open)(unsigned);
    bool (*editing)(unsigned);
    void (*cancel)(unsigned);
    bool (*command)(unsigned, const char *, size_t, unsigned,
                    void (*)(void *, const char *, size_t), void *);
    os_read_dir_v1 *read_dir;
    os_write_cwd_v1 *write_cwd;
    /* Optional trailing ABI v1 extension; inspect abi.size before calling. */
    unsigned (*remove_path)(unsigned, const char *, size_t, bool, bool, bool, unsigned,
                            void (*)(void *, const char *, size_t), void *);
};

struct os_installer_module_v1 {
    struct os_module_iface_v1 abi;
    bool (*available)(void);
    bool (*run)(bool uefi, void (*)(void *, unsigned), void *);
    uint32_t (*list)(struct os_install_disk_v1 *, uint32_t);
    bool (*run_selected)(const struct os_install_disk_v1 *, bool, void (*)(void *, unsigned), void *);
    bool (*run_localized)(const struct os_install_disk_v1 *, bool, unsigned,
                          void (*)(void *, unsigned), void *);
    enum os_install_result_v1 (*run_confirmed)(const struct os_install_disk_v1 *, bool,
                                               unsigned, void (*)(void *, unsigned), void *);
    /* Optional v1 extension; the prefix still serves older install clients. */
    enum os_install_result_v1 (*upgrade_probe)(const struct os_install_disk_v1 *,
                                               struct os_upgrade_plan_v1 *);
    enum os_install_result_v1 (*upgrade_run)(const struct os_upgrade_plan_v1 *,
                                             void (*)(void *, unsigned), void *);
};

int os_builtin_modules_boot_v1(const struct os_framebuffer *fb, bool storage_ready);

#endif
