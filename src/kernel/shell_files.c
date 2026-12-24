#include <os/shell_files.h>
#if OS_RAMFS_WATCH_SHELL && !defined(OS_SHELL_HOST_TEST)
#include <os/shell.h>
#endif
#include <os/shell_modules.h>

#include <os/console.h>
#include <os/vfs_read.h>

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
    os_write_cwd_v1 *write_cwd;
    unsigned (*remove_path)(unsigned, const char *, size_t, bool, bool, bool, unsigned,
                            void (*)(void *, const char *, size_t), void *);
} host_files = {false, os_ramfs_open_v1, os_ramfs_editing_v1,
                os_ramfs_cancel_v1, os_ramfs_command_v1, os_ramfs_read_dir_v1,
                os_ramfs_write_cwd_v1, os_ramfs_remove_path_v1};
#define files (&host_files)
#else
#include <os/module_services.h>
#include <os/disk_manager.h>
static struct os_module_ref_v1 ram_ref, fat_ref;
static const struct os_files_module_v1 *provider(uint32_t id, struct os_module_ref_v1 *ref) {
    if (!ref->token && os_module_acquire_v1(id, OS_MODULE_ABI_V1,
            offsetof(struct os_files_module_v1, write_cwd), ref) != OS_MODULE_OK) return NULL;
    return (const struct os_files_module_v1 *)ref->iface;
}
static const struct os_files_module_v1 *files;
#endif

bool os_shell_files_init_v1(void) {
#ifndef OS_SHELL_HOST_TEST
    /* Pin the boot volume only after FAT32 validated the whole tree.
     * A rejected DATA candidate must never appear mounted. */
    if (!files) {
        files = provider(OS_MOD_FAT32, &fat_ref);
#if OS_SHELL_FAT32
        if (files) os_disk_auto_mounted_v1(true);
#endif
        if (!files) files = provider(OS_MOD_RAMFS, &ram_ref);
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

#if OS_RAMFS_WATCH_SHELL && !defined(OS_SHELL_HOST_TEST)
/* One private EventSet per subscribing terminal, never a persistent VFS
 * lease. The TTY pump serializes the callbacks and the backend selection. */
static struct file_watch {
    uint64_t set, source;
    uint32_t len;
    char path[OS_VFS_PATH_MAX_V1 + 1]; /* includes a newline for the notice */
} watches[OS_CONSOLE_COUNT];

static bool watch_drop(unsigned tty) {
    struct file_watch *w = &watches[tty];
    if (!w->set) return true;
    const uint64_t set = w->set;
    *w = (struct file_watch){0};
    const uint32_t status = os_event_close_v1((uint64_t)tty + 1, set);
    if (status == OS_EVENT_OK || status == OS_EVENT_STALE) return true;
    w->set = set; /* retry cleanup, never report or reuse a detached source */
    return false;
}

static int watch_acquire(struct os_module_ref_v1 *ref) {
    /* As with redirect, no fallback or implicit volume lookup. */
    if (!files || files->persistent || !ram_ref.token || &files->abi != ram_ref.iface)
        return OS_MODULE_NOT_ACTIVE;
    const int rc = os_module_acquire_v1(OS_MOD_VFS, OS_MODULE_ABI_V1,
                                       offsetof(struct os_vfs_module_v1, capture_ramfs_versioned), ref);
    if (rc != OS_MODULE_OK) return rc;
    const struct os_vfs_module_v1 *v = (const struct os_vfs_module_v1 *)ref->iface;
    if (v->ramfs_file_identity && v->watch_ramfs_file &&
        v->ramfs_file_revision && v->ack_ramfs_file) return OS_MODULE_OK;
    (void)os_module_release_v1(ref->token);
    return OS_MODULE_VERSION;
}

static const char *watch_bind(const struct os_vfs_module_v1 *v, unsigned tty,
                              const char *path, uint32_t len) {
    const uint64_t owner = (uint64_t)tty + 1;
    uint64_t id = 0;
    /* Match a logical path, including a future creation. Never read its
     * contents or mistake an existing directory for a regular file. */
    const int32_t rc = v->ramfs_file_identity(owner, path, len, &id);
    if (rc == OS_VFS_IS_DIR || rc == OS_VFS_NOT_DIR || rc == OS_VFS_INVALID)
        return "Usage: watchfile /file | off\n";
    if (rc != OS_VFS_NOT_FOUND && (rc != OS_VFS_OK || !id))
        return "RAMFS watch unavailable.\n";

    const struct os_event_token_v1 set = os_event_open_v1(owner);
    if (set.status == OS_EVENT_LIMIT) return "RAMFS watch busy.\n";
    if (set.status != OS_EVENT_OK || !set.token) return "RAMFS watch unavailable.\n";
    struct file_watch *w = &watches[tty];
    w->set = set.token;
    const struct os_event_token_v1 bound = v->watch_ramfs_file(owner, w->set, path, len);
    if (bound.status == OS_EVENT_BUSY || bound.status == OS_EVENT_LIMIT) return "RAMFS watch busy.\n";
    if (bound.status == OS_EVENT_INVALID) return "Usage: watchfile /file | off\n";
    if (bound.status != OS_EVENT_OK || !bound.token) return "RAMFS watch unavailable.\n";
    w->source = bound.token;
    w->len = len;
    for (uint32_t i = 0; i < len; ++i) w->path[i] = path[i];
    w->path[len] = '\n';
    return "RAMFS watch on.\n";
}

void os_shell_files_watch_v1(struct os_shell *s, const char *path, uint32_t len) {
    if (!s || s->index >= OS_CONSOLE_COUNT) return;
    const unsigned tty = s->index;
    struct file_watch *w = &watches[tty];
    const char *message = "RAMFS watch unavailable.\n";
    if (!path && !len) {
        if (watch_drop(tty)) message = "RAMFS watch off.\n";
    } else if (w->set) {
        message = "RAMFS watch busy.\n";
    } else if (path && len && len <= OS_VFS_PATH_MAX_V1) {
        struct os_module_ref_v1 ref;
        if (watch_acquire(&ref) == OS_MODULE_OK) {
            message = watch_bind((const struct os_vfs_module_v1 *)ref.iface, tty, path, len);
            if (os_module_release_v1(ref.token) != OS_MODULE_OK) {
                w->source = 0;
                message = "RAMFS watch unavailable.\n";
            }
            if (!w->source && !watch_drop(tty)) message = "RAMFS watch unavailable.\n";
        }
    }
    os_shell_message_v1(s, message);
}

static bool watch_deliver(struct os_shell *s, const struct os_vfs_module_v1 *v) {
    const struct file_watch *w = &watches[s->index];
    const uint64_t owner = (uint64_t)s->index + 1;
    /* Query also retries publication if an earlier level update failed. */
    const struct os_vfs_watch_revision_v1 seen = v->ramfs_file_revision(owner, w->set, w->source);
    if (seen.status == OS_EVENT_BUSY) return true;
    if (seen.status != OS_EVENT_OK || !seen.revision) return false;
    const struct os_event_poll_v1 p = os_event_poll_v1(owner, w->set, OS_EVENT_NO_DEADLINE_V1);
    if (p.status == OS_EVENT_EMPTY && !seen.pending) return true;
    if (p.status != OS_EVENT_OK || p.ready != 1 || p.completion.source ||
        p.sources[0].source != w->source || p.sources[0].flags != OS_EVENT_READABLE_V1 ||
        seen.pending != 1) return false;

    os_shell_message_v1(s, "RAMFS file changed: ");
    if (os_chardev_write(&s->device, w->path, w->len + 1) != (int)w->len + 1) return true;
    /* A late ack must not consume a newer publication. */
    const uint32_t ack = v->ack_ramfs_file(owner, w->set, w->source, seen.revision);
    return ack == OS_EVENT_OK || ack == OS_EVENT_BUSY || ack == OS_EVENT_STALE;
}

void os_shell_files_notice_v1(struct os_shell *s) {
    if (!s || s->index >= OS_CONSOLE_COUNT) return;
    const unsigned tty = s->index;
    const struct file_watch *w = &watches[tty];
    if (!w->set) return;
    if (!w->source) { (void)watch_drop(tty); return; }

    struct os_module_ref_v1 ref;
    const int rc = watch_acquire(&ref);
    if (rc == OS_MODULE_BUSY || rc == OS_MODULE_CAPACITY) return;
    if (rc == OS_MODULE_OK) {
        const bool keep = watch_deliver(s, (const struct os_vfs_module_v1 *)ref.iface);
        if (os_module_release_v1(ref.token) == OS_MODULE_OK && keep) return;
    }
    (void)watch_drop(tty);
    os_shell_message_v1(s, "RAMFS watch ended.\n");
}
#endif

void os_shell_files_open_v1(unsigned tty) {
#if OS_RAMFS_WATCH_SHELL && !defined(OS_SHELL_HOST_TEST)
    /* A new session or volume selection must not inherit the old feed. */
    if (tty < OS_CONSOLE_COUNT) (void)watch_drop(tty);
#endif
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

bool os_shell_files_write_cwd_v1(unsigned tty, void (*emit)(void *, const char *, size_t), void *ctx) {
    if (!os_shell_files_ready_v1()) return false;
#ifndef OS_SHELL_HOST_TEST
    /* An older v1 provider can still serve file commands without a prompt path. */
    if (files->abi.size < sizeof(struct os_files_module_v1)) return false;
#endif
    return files->write_cwd && files->write_cwd(tty, emit, ctx);
}

unsigned os_shell_files_remove_path_v1(unsigned tty, const char *path, size_t len,
                                       bool recursive, bool force, bool directory, unsigned lang,
                                       void (*emit)(void *, const char *, size_t), void *ctx) {
    if (!os_shell_files_ready_v1() || !path || !len || !emit) return 0;
#ifndef OS_SHELL_HOST_TEST
    if (files->abi.size < sizeof(struct os_files_module_v1)) return 0;
#endif
    return files->remove_path ? files->remove_path(tty, path, len, recursive, force,
                                                   directory, lang, emit, ctx) : 0;
}

int32_t os_shell_files_redirect_v1(unsigned tty, bool append, const char *path, uint32_t path_len,
                                   const uint8_t *bytes, uint32_t bytes_len) {
    if (tty >= OS_CONSOLE_COUNT) return OS_VFS_INVALID;
    const uint32_t mode = append ? OS_VFS_WRITE_APPEND_V1 : OS_VFS_WRITE_OVERWRITE_V1;
#ifdef OS_SHELL_HOST_TEST
    /* The pinned host Shell links only its RAMFS provider. Guest tests
     * exercise the actual module lease and VFS namespace below. */
    return os_ramfs_atomic_write_v1(mode, (const uint8_t *)path, path_len, bytes, bytes_len);
#else
    /* The serialized TTY pump owns both selections for the duration.
     * Do not fall back to RAMFS when the Shell selected another root. */
    if (!files || files->persistent || !ram_ref.token || &files->abi != ram_ref.iface)
        return OS_VFS_UNAVAILABLE;
    struct os_module_ref_v1 ref;
    if (os_module_acquire_v1(OS_MOD_VFS, OS_MODULE_ABI_V1,
                             offsetof(struct os_vfs_module_v1, ramfs_fd_open), &ref) != OS_MODULE_OK)
        return OS_VFS_UNAVAILABLE;
    const struct os_vfs_module_v1 *vfs = (const struct os_vfs_module_v1 *)ref.iface;
    /* Synchronous write; no owner token retained or exposed to the caller. */
    const int32_t rc = vfs->write_file_path
        ? vfs->write_file_path((uint64_t)tty + 1, mode, path, path_len, bytes, bytes_len)
        : OS_VFS_UNAVAILABLE;
    (void)os_module_release_v1(ref.token);
    return rc;
#endif
}

bool os_shell_files_read_dir_v1(unsigned tty, const char *path, size_t len,
                                os_dir_entry_v1 emit, void *ctx) {
    return os_shell_files_ready_v1() && files->read_dir &&
           files->read_dir(tty, path, len, emit, ctx);
}

#if OS_SHELL_FAT32 && !defined(OS_SHELL_HOST_TEST)
bool os_shell_files_can_switch_v1(void) {
    /* The root is shared by all terminals. A half-typed "rm" on an
     * inactive terminal is just as important as an open editor. */
    struct os_module_ref_v1 ref;
    if (os_module_acquire_v1(OS_MOD_TTY, OS_MODULE_ABI_V1,
                             sizeof(struct os_terminal_module_v1), &ref) != OS_MODULE_OK)
        return false;
    const struct os_terminal_module_v1 *term = (const struct os_terminal_module_v1 *)ref.iface;
    bool idle = true;
    for (unsigned i = 0; i < OS_CONSOLE_COUNT; ++i)
        if (os_shell_files_editing_v1(i) || os_tty_input_pending_v1(term->tty(i))) idle = false;
    (void)os_module_release_v1(ref.token);
    return idle;
}

static void switch_root(const struct os_files_module_v1 *target) {
    files = target;
    for (unsigned i = 0; i < OS_CONSOLE_COUNT; ++i) os_shell_files_open_v1(i);
}

bool os_shell_files_mount_v1(const struct os_disk_view_v1 *view, uint32_t number) {
    if (!view || os_module_active_v1(OS_MOD_FAT32) || !os_shell_files_can_switch_v1() ||
        !os_disk_acquire_v1(view, number)) return false;
    /* Start reruns the same volume validation as auto-mount. Leave RAMFS
     * and both of its working directories untouched on any failure. */
    if (os_module_start_v1(OS_MOD_FAT32) == OS_MODULE_OK) {
        const struct os_files_module_v1 *fat = provider(OS_MOD_FAT32, &fat_ref);
        if (fat) {
            switch_root(fat);
            return true;
        }
        (void)os_module_stop_v1(OS_MOD_FAT32);
    }
    (void)os_disk_release_v1();
    return false;
}

bool os_shell_files_unmount_v1(const struct os_disk_view_v1 *view, uint32_t number) {
    if (!view || !fat_ref.token || !os_shell_files_can_switch_v1() ||
        !os_disk_matches_v1(view, number)) return false;
    /* Keep RAMFS pinned across switches. All FAT writes are synchronous
     * and flushed per command. Stop invalidates caches before dropping the
     * partition capability. Another module's live lease vetoes the stop. */
    const struct os_files_module_v1 *ram = provider(OS_MOD_RAMFS, &ram_ref);
#if OS_SHELL_RAMFS
    if (!ram) return false;
#endif
    if (os_module_release_v1(fat_ref.token) != OS_MODULE_OK) return false;
    fat_ref = (struct os_module_ref_v1){0};
    if (os_module_stop_v1(OS_MOD_FAT32) != OS_MODULE_OK) {
        files = provider(OS_MOD_FAT32, &fat_ref);
        return false;
    }
    files = NULL;
    if (!os_disk_release_v1()) return false;
    switch_root(ram);
    return true;
}
#else
bool os_shell_files_can_switch_v1(void) { return false; }
bool os_shell_files_mount_v1(const struct os_disk_view_v1 *view, uint32_t number) {
    (void)view; (void)number; return false;
}
bool os_shell_files_unmount_v1(const struct os_disk_view_v1 *view, uint32_t number) {
    (void)view; (void)number; return false;
}
#endif
