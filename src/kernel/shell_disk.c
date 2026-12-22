#include <os/shell.h>

#if OS_SHELL_TOOLS && !defined(OS_SHELL_HOST_TEST)
#include <os/module_services.h>
#include <os/shell_files.h>
#include "shell_output.h"

#define msg os_shell_message_v1

enum screen { CLOSED, DISKS, PARTITIONS, ACTIONS, REVIEW, CONFIRM };
enum action { CREATE, FORMAT, DELETE, MOUNT, UNMOUNT };

static const char *const names[] = {
    [CREATE] = "Create partition (62 MiB)", [FORMAT] = "Format as FAT32",
    [DELETE] = "Delete partition", [MOUNT] = "Mount", [UNMOUNT] = "Unmount"
};
static const char *const results[] = {
    [CREATE] = "Partition created.\n", [FORMAT] = "Partition formatted.\n",
    [DELETE] = "Partition deleted.\n", [MOUNT] = "Partition mounted at /.\n",
    [UNMOUNT] = "Partition unmounted.\n"
};

static bool in_use(const struct os_disk_view_v1 *v) {
    for (unsigned i = 0; i < v->count; ++i)
        if (v->parts[i].mounted) return true;
    return false;
}

static bool writable(const struct os_disk_view_v1 *v) {
    return !v->truncated && !in_use(v) &&
           (v->disk.state == OS_INSTALL_DISK_CANDIDATE || v->disk.state == OS_INSTALL_DISK_PROTECTED);
}

static bool can_create(const struct os_disk_view_v1 *v) {
    return v->can_create && v->count < OS_DISK_PART_LIMIT && writable(v);
}

/* Build the action rows exclusively from the snapshot, never from a new
 * disk lookup on Enter. Revalidation belongs to the storage provider. */
struct choices { unsigned n; enum action items[3]; };
static struct choices actions(const struct os_shell_disk_v1 *m) {
    struct choices a = {0};
    const struct os_disk_view_v1 *v = &m->view;
    if (m->part >= v->count || v->truncated) return a;
    const struct os_disk_partition_v1 *p = &v->parts[m->part];
#if OS_SHELL_FAT32
    if (p->mounted) a.items[a.n++] = UNMOUNT;
    else if (p->mountable && !in_use(v)) a.items[a.n++] = MOUNT;
#endif
    if (p->managed && writable(v)) {
        a.items[a.n++] = FORMAT;
        a.items[a.n++] = DELETE;
    }
    return a;
}

static void marker(struct os_shell *s, unsigned i) {
    put(s, s->disk.cursor == i ? "> " : "  ");
}

static void partition(struct os_shell *s, const struct os_disk_partition_v1 *p) {
    char id[4];
    os_shell_disk_name_v1(&s->disk.view.disk, id);
    put(s, id); put(s, "p"); decimal(s, p->number);
    put(s, " - ");
    if (p->sectors % 2048 == 0) {
        decimal(s, p->sectors / 2048); put(s, " MiB");
    } else {
        decimal(s, p->sectors); msg(s, " sectors");
    }
    put(s, " - ");
    if (p->type == 0xef) put(s, "ESP");
    else if (s->disk.view.table == OS_DISK_TABLE_GPT)
        msg(s, p->type == 0x07 ? "Basic data" : "Other");
    else { put(s, "0x"); number(s, p->type, 16, 2); }
    put(s, " - ");
    switch (p->fs) {
    case OS_DISK_FS_FAT32: put(s, "FAT32"); break;
    case OS_DISK_FS_EXFAT: put(s, "exFAT"); break;
    case OS_DISK_FS_NTFS: put(s, "NTFS"); break;
    case OS_DISK_FS_NONE: msg(s, "Unformatted"); break;
    default: msg(s, "Unknown"); break;
    }
    if (p->mounted) msg(s, " [mounted /]");
    if (!p->managed) msg(s, " [protected]");
    put(s, "\n");
}

static unsigned last_row(const struct os_shell_disk_v1 *m) {
    switch (m->step) {
    case DISKS: return m->count;
    case PARTITIONS: return m->view.count + can_create(&m->view);
    case ACTIONS: return actions(m).n;
    default: return 1;
    }
}

static void draw(struct os_shell *s, const char *notice) {
    struct os_shell_disk_v1 *m = &s->disk;
    const struct os_disk_view_v1 *v = &m->view;
    (void)os_tty_clear(&s->device);
    put(s, "Meridian OS | disk\n\n");
    if (notice) { msg(s, notice); put(s, "\n"); }
    if (m->step != DISKS) {
        os_shell_disk_row_v1(s, &m->disks[m->index], false);
        put(s, "\n");
    }
    switch (m->step) {
    case DISKS:
        msg(s, "Select a disk\n\n");
        for (unsigned i = 0; i < m->count; ++i) {
            marker(s, i);
            os_shell_disk_row_v1(s, &m->disks[i], false);
        }
        break;
    case PARTITIONS:
        msg(s, "Partitions: ");
        switch (v->table) {
        case OS_DISK_TABLE_MBR: put(s, "MBR"); break;
        case OS_DISK_TABLE_GPT: put(s, "GPT"); break;
        case OS_DISK_TABLE_EMPTY: msg(s, "None"); break;
        default: msg(s, "Unknown"); break;
        }
        put(s, "\n\n");
        if (v->truncated) msg(s, "Partial list. Changes disabled.\n");
        for (unsigned i = 0; i < v->count; ++i) {
            marker(s, i); partition(s, &v->parts[i]);
        }
        if (can_create(v)) {
            marker(s, v->count); msg(s, names[CREATE]); put(s, "\n");
        } else if (!v->count) msg(s, "No available operations.\n");
        break;
    case ACTIONS: {
        const struct choices a = actions(m);
        partition(s, &v->parts[m->part]);
        put(s, "\n");
        if (!a.n)
            msg(s, in_use(v) ? "Unmount the active partition first.\n" : "No available operations.\n");
#if OS_SHELL_FAT32
        else if (a.items[0] == MOUNT || a.items[0] == UNMOUNT) {
            msg(s, "Switches / for all terminals. RAM files are kept in memory.\n");
            if (a.items[0] == MOUNT)
                msg(s, "On a mounted volume, file changes are saved to disk.\n");
        } else if (v->parts[m->part].fs == OS_DISK_FS_FAT32 && os_shell_files_persistent_v1())
            msg(s, "To mount here, unmount the active partition first.\n");
#endif
        for (unsigned i = 0; i < a.n; ++i) {
            marker(s, i); msg(s, names[a.items[i]]); put(s, "\n");
        }
        break;
    }
    default:
        if (m->operation == CREATE) {
            msg(s, "Create a primary partition in the first free MBR slot.\n");
            if (v->table == OS_DISK_TABLE_EMPTY)
                msg(s, "This will write a new partition table.\n");
        } else {
            const struct os_disk_partition_v1 *p = &v->parts[m->part];
            partition(s, p);
            put(s, "LBA "); decimal(s, p->start); put(s, " + "); decimal(s, p->sectors);
            put(s, m->step == REVIEW ? "   [1/2]\n" : "   [2/2]\n");
            msg(s, "All data on this partition will be lost.\n");
        }
        put(s, "\n");
        marker(s, 0); msg(s, "Back\n");
        marker(s, 1);
        if (m->step == REVIEW) msg(s, "Continue: ");
        msg(s, names[m->operation]); put(s, "\n");
        break;
    }
    if (m->step < REVIEW) {
        marker(s, last_row(m));
        msg(s, m->step == DISKS ? "Exit\n" : "Back\n");
    }
    msg(s, "\nUp/Down: move   Enter: select   Esc: back   Ctrl+C: cancel\n");
}

static void page(struct os_shell *s, unsigned step, unsigned cursor, const char *notice) {
    s->disk.step = step;
    s->disk.cursor = cursor;
    draw(s, notice);
}

static void close_menu(struct os_shell *s) {
    s->disk.step = CLOSED;
    (void)os_tty_menu_v1(&s->device, false);
    (void)os_tty_clear(&s->device);
}

static void inspect(struct os_shell *s, unsigned number, const char *notice) {
    struct os_shell_disk_v1 *m = &s->disk;
    if (!os_disk_inspect_v1(&m->disks[m->index], &m->view) || m->view.count > OS_DISK_PART_LIMIT) {
        page(s, DISKS, m->index, "Cannot read this disk. Recheck the disk before continuing.\n");
        return;
    }
    unsigned cursor = 0;
    for (unsigned i = 0; i < m->view.count; ++i)
        if (m->view.parts[i].number == number) cursor = i;
    page(s, PARTITIONS, cursor, notice);
}

static void execute(struct os_shell *s) {
    struct os_shell_disk_v1 *m = &s->disk;
    const struct os_disk_view_v1 *v = &m->view;
    uint32_t part = m->operation == CREATE ? 0 : v->parts[m->part].number;
    bool ok = false;
    const char *error = "Operation failed. Check the disk and partition before retrying.\n";
    if (m->operation == CREATE && v->table == OS_DISK_TABLE_EMPTY)
        msg(s, "Checking for a blank disk. Larger disks take longer.\n");
    else msg(s, "Working...\n");
    switch (m->operation) {
    case CREATE:
        ok = can_create(v) && os_disk_create_v1(v);
        /* Select the new primary, not an unrelated existing partition. */
        part = 1;
        for (unsigned i = 0; i < v->count; ++i)
            if (v->parts[i].number == part) ++part;
        break;
    case FORMAT: ok = writable(v) && os_disk_format_v1(v, part); break;
    case DELETE: ok = writable(v) && os_disk_delete_v1(v, part); break;
#if OS_SHELL_FAT32
    case MOUNT: case UNMOUNT:
        if (!os_shell_files_can_switch_v1()) error = "Finish editing on all terminals first.\n";
        else if (m->operation == MOUNT && os_shell_files_persistent_v1())
            error = "Unmount the active partition first.\n";
        else ok = m->operation == MOUNT ? os_shell_files_mount_v1(v, part)
                                        : os_shell_files_unmount_v1(v, part);
        break;
#endif
    }
    inspect(s, part, ok ? results[m->operation] : error);
}

void os_shell_disk_open_v1(struct os_shell *s, uint32_t count) {
    if (!count) return;
    if (count > OS_INSTALL_DISK_LIMIT) {
        msg(s, "Too many disks. Disconnect extra disks and reboot.\n");
        return;
    }
    if (!os_tty_menu_v1(&s->device, true)) {
        msg(s, "TTY busy: settings unchanged.\n");
        return;
    }
    s->disk.count = count;
    page(s, DISKS, 0, 0);
}

void os_shell_disk_event_v1(struct os_shell *s, int event) {
    struct os_shell_disk_v1 *m = &s->disk;
    const unsigned i = m->cursor, last = last_row(m);
    if (event == OS_TTY_INTR || !os_module_active_v1(OS_MOD_TOOLS)) {
        close_menu(s);
    } else if (event == OS_TTY_MENU_UP || event == OS_TTY_MENU_DOWN) {
        if (event == OS_TTY_MENU_UP ? !i : i >= last) return;
        m->cursor = event == OS_TTY_MENU_UP ? i - 1 : i + 1;
        draw(s, 0);
    } else if (event == OS_TTY_MENU_BACK ||
               (event == OS_TTY_MENU_ENTER && i == (m->step >= REVIEW ? 0 : last))) {
        switch (m->step) {
        case DISKS: close_menu(s); break;
        case PARTITIONS: page(s, DISKS, m->index, 0); break;
        case ACTIONS: page(s, PARTITIONS, m->part, 0); break;
        case REVIEW: page(s, ACTIONS, 0, 0); break;
        case CONFIRM:
            if (m->operation == CREATE) page(s, PARTITIONS, m->view.count, 0);
            else page(s, REVIEW, 0, 0);
            break;
        }
    } else if (event == OS_TTY_MENU_ENTER) {
        switch (m->step) {
        case DISKS: m->index = i; inspect(s, 0, 0); break;
        case PARTITIONS:
            if (i < m->view.count) { m->part = i; page(s, ACTIONS, 0, 0); }
            else { m->operation = CREATE; page(s, CONFIRM, 0, 0); }
            break;
        case ACTIONS:
            m->operation = actions(m).items[i];
            if (m->operation == MOUNT || m->operation == UNMOUNT) execute(s);
            else page(s, REVIEW, 0, 0);
            break;
        case REVIEW: page(s, CONFIRM, 0, 0); break;
        case CONFIRM: execute(s); break;
        }
    } else if (event == OS_TTY_MENU_RESUME || (m->step >= REVIEW && i)) {
        /* A stale VT, unrecognised key or pasted text cannot keep an
         * authorization armed. Do not silently replace the target. */
        if (m->step >= REVIEW) m->cursor = 0;
        draw(s, 0);
    }
}
#endif
