#include <os/install.h>
#include <os/install_io.h>
#include <os/locale.h>
#include <os/shell_files.h>
#include <os/shell.h>
#include <os/shell_tools.h>

static bool equal(const char *a, const char *b) {
    while (*a && *a == *b) { ++a; ++b; }
    return *a == *b;
}

/* TTY writes synchronously consume the whole span. These helpers have no
 * global destination; even callbacks write only to the requesting session. */
static void put(struct os_shell *s, const char *text) {
    size_t n = 0;
    while (text[n]) ++n;
    (void)os_chardev_write(&s->device, text, n);
}

static void msg(struct os_shell *s, const char *key) { put(s, os_tr_v1(key)); }

#if OS_SHELL_RAMFS || OS_SHELL_FAT32
static void write_span(void *context, const char *bytes, size_t len) {
    struct os_shell *s = context;
    (void)os_chardev_write(&s->device, bytes, len);
}

#endif

static void number(struct os_shell *s, uint64_t value, unsigned base, unsigned width) {
    char digits[20]; // enough for uint64_t in decimal or hexadecimal
    unsigned n = 0;
    do {
        digits[sizeof digits - ++n] = "0123456789abcdef"[value % base];
        value /= base;
    } while (value || n < width);
    (void)os_chardev_write(&s->device, digits + sizeof digits - n, n);
}

static void decimal(struct os_shell *s, uint64_t value) {
    number(s, value, 10, 1);
}

static void tty_name(struct os_shell *s) {
    put(s, "TTY"); decimal(s, s->index + 1);
}

static void prompt(struct os_shell *s) {
#if OS_SHELL_RAMFS || OS_SHELL_FAT32
    if (os_shell_files_editing_v1(s->index)) { put(s, "edit> "); return; }
#endif
    tty_name(s); put(s, " OS> ");
}

#if OS_SHELL_LOCALE || OS_SHELL_INSTALLER
static const char *argument(const char *line, const char *key) {
    while (*key && *line == *key) { ++key; ++line; }
    if (*key || (*line && *line != ' ')) return 0;
    while (*line == ' ') ++line;
    return line;
}

#endif

#if OS_SHELL_INSTALLER
#ifndef OS_SHELL_HOST_TEST
static void install_progress(void *context, unsigned percent) {
    struct os_shell *s = context;
    msg(s, "Install progress: "); decimal(s, percent); put(s, "%\n");
}
#endif

static bool install_command(struct os_shell *s, const char *line) {
    if (s->install_mode) {
        const bool uefi = s->install_mode == 1;
        s->install_mode = 0;
        if (!equal(line, "ERASE vd0")) { msg(s, "Installation cancelled.\n"); return true; }
#ifndef OS_SHELL_HOST_TEST
        if (os_install_run_v1(uefi, install_progress, s)) {
            msg(s, "Installation complete. Remove the ISO before booting the target.\n");
            return true;
        }
#else
        (void)uefi;
#endif
        msg(s, "Installation failed. Do not boot the target.\n");
        return true;
    }
    const char *arg = argument(line, "install");
    if (!arg) return false;
    if (!*arg) {
#ifndef OS_SHELL_HOST_TEST
        if (os_install_available_v1())
            msg(s, "Available target: vd0 (marked 64/128 MiB disposable virtio disk)\n");
        else
#endif
            msg(s, "No eligible install target. Boot the live ISO and attach a marked disposable disk.\n");
        msg(s, "Usage: install vd0 uefi|legacy\n");
        return true;
    }
    const bool uefi = equal(arg, "vd0 uefi");
    if (!uefi && !equal(arg, "vd0 legacy")) {
        msg(s, "Usage: install vd0 uefi|legacy\n");
        return true;
    }
#ifndef OS_SHELL_HOST_TEST
    if (os_install_available_v1()) {
        s->install_mode = uefi ? 1 : 2;
        msg(s, "All data on vd0 will be erased. Type ERASE vd0 to continue or Ctrl+C to cancel.\n");
        return true;
    }
#endif
    msg(s, "No eligible install target. Boot the live ISO and attach a marked disposable disk.\n");
    return true;
}

#endif

static void command(struct os_shell *s, const char *line, size_t len, struct os_termios attrs) {
#if OS_SHELL_RAMFS || OS_SHELL_FAT32
    if (os_shell_files_editing_v1(s->index)) {
        (void)os_shell_files_command_v1(s->index, line, len, os_locale_id_v1(), write_span, s);
        return;
    }
#else
    (void)len;
#endif
#if OS_SHELL_INSTALLER
    if (s->install_mode) { (void)install_command(s, line); return; }
#endif
    while (*line == ' ') { ++line; --len; }
    if (!*line) return;
#if OS_SHELL_TOOLS
    if (!equal(line, "history")) os_shell_tools_record_v1(s, line);
#endif
#if OS_SHELL_INSTALLER
    if (install_command(s, line)) return;
#endif
#if OS_SHELL_RAMFS || OS_SHELL_FAT32
    if (os_shell_files_command_v1(s->index, line, len, os_locale_id_v1(), write_span, s)) return;
#endif
#if OS_SHELL_LOCALE
    const char *lang_arg = argument(line, "lang");
    if (lang_arg) { put(s, os_locale_command_v1(lang_arg)); return; }
#endif
#if OS_SHELL_TOOLS
    if (os_shell_tools_command_v1(s, line)) return;
#endif
    if (equal(line, "help")) {
        msg(s, "help - commands\n");
#if OS_SHELL_TOOLS
        msg(s, "System: version clear uptime date uname whoami hostname env history\n");
        msg(s, "Resources: ps free mem pci ticks threads sched disk\n");
        msg(s, "Power: reboot shutdown fault\n");
#endif
#if OS_SHELL_RAMFS || OS_SHELL_FAT32
        if (os_shell_files_ready_v1())
            msg(s, "Files: ls cd pwd cat write mkdir rm cp mv touch edit df\n");
#endif
#if OS_SHELL_LOCALE
        msg(s, "Language: lang [en|zh-CN|zh-TW]\n");
#endif
#if OS_SHELL_INSTALLER
        msg(s, "Install: install [vd0 uefi|legacy] (Live ISO)\n");
#endif
        msg(s, "Terminal: tty echo raw\n");
        msg(s, "Ctrl+C - cancel input    Ctrl+U - erase line\n");
    } else if (equal(line, "tty")) {
        tty_name(s);
        put(s, attrs.flags & OS_TTY_ICANON ? " canonical" : " raw");
        put(s, attrs.flags & OS_TTY_ECHO ? " echo=on" : " echo=off");
        put(s, attrs.flags & OS_TTY_ISIG ? " intr=on\n" : " intr=off\n");
    } else if (equal(line, "echo on") || equal(line, "echo off")) {
        const bool on = equal(line, "echo on");
        if (on) attrs.flags |= OS_TTY_ECHO;
        else attrs.flags &= ~OS_TTY_ECHO;
        if (os_tty_setattr(&s->device, &attrs))
            msg(s, on ? "ECHO on\n" : "ECHO off\nType echo on to restore input echo.\n");
        else
            msg(s, "TTY busy: settings unchanged.\n");
    } else if (equal(line, "raw")) {
        s->saved = attrs;
        attrs.flags = 0;
        s->raw = os_tty_setattr(&s->device, &attrs);
        msg(s, s->raw ? "RAW ready: type one byte\n" : "TTY busy: settings unchanged.\n");
    } else {
        msg(s, "Unknown command. Type help.\n");
    }
}

void os_shell_modules_init_v1(void) {
    os_locale_init_v1();
#if OS_SHELL_RAMFS || OS_SHELL_FAT32
    (void)os_shell_files_init_v1();
#endif
#if OS_SHELL_INSTALLER && !defined(OS_SHELL_HOST_TEST)
    (void)os_install_bind_v1(os_target_interface_v1());
#endif
}

bool os_shell_init(struct os_shell *s, struct os_tty *tty, unsigned index) {
    if (!s || !os_tty_open(tty, &s->device)) return false;
    s->index = index;
    s->raw = false;
#if OS_SHELL_TOOLS
    s->history_head = s->history_count = 0;
#endif
    s->install_mode = 0;
#if OS_SHELL_RAMFS || OS_SHELL_FAT32
    os_shell_files_open_v1(index);
#endif
    put(s, "Meridian OS | "); tty_name(s);
    msg(s, "\nSwitch: Alt+F1/F2 or serial Ctrl+] then 1/2.\nType help for commands.\n");
#if OS_SHELL_RAMFS || OS_SHELL_FAT32
    if (os_shell_files_ready_v1())
        msg(s, os_shell_files_persistent_v1() ? "Files: FAT32 DATA (persistent).\n" :
                                              "Files: RAMFS (lost on reboot).\n");
#endif
    prompt(s);
    return true;
}

bool os_shell_poll(struct os_shell *s) {
    struct os_termios attrs;
    if (!s || !os_tty_getattr(&s->device, &attrs)) return false;
    char input[OS_TTY_LINE_MAX];
    const int n = os_chardev_read(&s->device, input, s->raw ? 1 : sizeof input);
    if (!n || n == OS_CHARDEV_INVALID) return false;
    if (s->raw) {
        // Never interpret buffered raw bytes as commands. If a producer
        // batched input, stay in byte mode until the queue drains.
        if (n == 1) {
            put(s, "RAW byte=0x"); number(s, (uint8_t)input[0], 16, 2); put(s, "\n");
        }
        if (!os_tty_setattr(&s->device, &s->saved)) return true;
        s->raw = false;
    } else {
        if (!(attrs.flags & OS_TTY_ECHO)) put(s, "\n");
        if (n == OS_TTY_INTR) {
            if (s->install_mode) {
                s->install_mode = 0;
                msg(s, "Installation cancelled.\n");
            } else {
#if OS_SHELL_RAMFS || OS_SHELL_FAT32
                os_shell_files_cancel_v1(s->index);
#endif
                msg(s, "Interrupted\n");
            }
        } else if (n == OS_TTY_OVERFLOW) {
            s->install_mode = 0;
            msg(s, "Input too long. Line discarded.\n");
        } else {
            // A NUL or other control byte must not shorten the command,
            // especially for destructive diagnostics like fault or disk.
            bool valid = n > 0 && input[n - 1] == '\n';
            for (int i = 0; i < n - 1; ++i)
                if (input[i] < ' ' || input[i] > '~') valid = false;
            if (valid) {
                input[n - 1] = 0;
                command(s, input, (size_t)n - 1, attrs);
            } else {
                s->install_mode = 0;
                msg(s, "Invalid command input.\n");
            }
        }
    }
    if (!s->raw) prompt(s);
    return true;
}
