#include <os/install.h>
#include <os/module_services.h>
#include <os/locale.h>
#include <os/shell_files.h>
#include <os/shell.h>
#include <os/shell_tools.h>
#include "shell_help.h"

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

void os_shell_message_v1(struct os_shell *s, const char *key) {
#if OS_SHELL_LOCALE && !defined(OS_SHELL_HOST_TEST)
    struct os_module_ref_v1 ref;
    if (os_module_acquire_v1(OS_MOD_LOCALE, OS_MODULE_ABI_V1,
                             sizeof(struct os_locale_module_v1), &ref) == OS_MODULE_OK) {
        put(s, ((const struct os_locale_module_v1 *)ref.iface)->translate(key));
        (void)os_module_release_v1(ref.token);
        return;
    }
#elif OS_SHELL_LOCALE && defined(OS_SHELL_HOST_TEST)
    key = os_tr_v1(key);
#endif
    put(s, key);
}
#define msg os_shell_message_v1

static unsigned language_id(void) {
#if OS_SHELL_LOCALE && !defined(OS_SHELL_HOST_TEST)
    struct os_module_ref_v1 ref;
    if (os_module_acquire_v1(OS_MOD_LOCALE, OS_MODULE_ABI_V1,
                             sizeof(struct os_locale_module_v1), &ref) == OS_MODULE_OK) {
        unsigned id = ((const struct os_locale_module_v1 *)ref.iface)->id();
        (void)os_module_release_v1(ref.token);
        return id;
    }
#elif defined(OS_SHELL_HOST_TEST)
    return os_locale_id_v1();
#endif
    return 1;
}

const char *os_shell_language_v1(void) {
    unsigned id = language_id();
    return id == 2 ? "zh-CN" : id == 3 ? "zh-TW" : "en";
}

#if OS_SHELL_TOOLS || OS_SHELL_LOCALE || OS_SHELL_INSTALLER
static bool module_active(uint32_t id) {
#ifdef OS_SHELL_HOST_TEST
    (void)id;
    return true;
#else
    return os_module_active_v1(id);
#endif
}
#endif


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

static const char *argument(const char *line, const char *key) {
    while (*key && *line == *key) { ++key; ++line; }
    if (*key || (*line && *line != ' ')) return 0;
    while (*line == ' ') ++line;
    return line;
}

static const char *help_text(const struct help_text *text, unsigned lang) {
#if OS_SHELL_LOCALE
    if (lang == 2) return text->cn;
    if (lang == 3) return text->tw;
#else
    (void)lang;
#endif
    return text->en;
}

static bool help_available(enum help_group group) {
    switch (group) {
#if OS_SHELL_TOOLS
    case H_SYSTEM: case H_RESOURCES: case H_POWER:
        return module_active(OS_MOD_TOOLS);
#endif
#if OS_SHELL_RAMFS || OS_SHELL_FAT32
    case H_FILES:
        return os_shell_files_ready_v1();
#endif
#if OS_SHELL_LOCALE
    case H_LANGUAGE:
        return module_active(OS_MOD_LOCALE);
#endif
#if OS_SHELL_INSTALLER
    case H_INSTALL:
        return module_active(OS_MOD_INSTALLER);
#endif
    case H_OVERVIEW: case H_TERMINAL:
        return true;
    default:
        return false;
    }
}

static bool complete(struct os_shell *s, struct os_tty_line_v1 *line) {
    (void)s; (void)line;
    return false;
}

static void help_group(struct os_shell *s, enum help_group group, const char *title) {
    if (!help_available(group)) return;
    msg(s, title);
    for (size_t i = 0; i < sizeof topics / sizeof topics[0]; ++i) {
        if (topics[i].group != group) continue;
        put(s, " "); put(s, topics[i].name);
        if (group == H_LANGUAGE || group == H_INSTALL) {
            put(s, " "); put(s, topics[i].syntax.en);
        }
    }
    put(s, group == H_INSTALL ? " (Live media)\n" : "\n");
}

static void show_help(struct os_shell *s, const char *query) {
    if (!*query) {
        msg(s, "help - commands\n");
        help_group(s, H_SYSTEM, "System:");
        help_group(s, H_RESOURCES, "Resources:");
        help_group(s, H_POWER, "Power:");
        help_group(s, H_FILES, "Files:");
        help_group(s, H_LANGUAGE, "Language:");
        help_group(s, H_INSTALL, "Install:");
        help_group(s, H_TERMINAL, "Terminal:");
        msg(s, "Ctrl+C - cancel input    Ctrl+U - erase line\n");
        return;
    }

    unsigned lang = language_id();
    const char *suggestion = 0;
    size_t matches = 0;
    for (size_t i = 0; i < sizeof topics / sizeof topics[0]; ++i) {
        const struct help_topic *t = &topics[i];
        size_t n = 0;
        while (t->name[n] && query[n] == t->name[n]) ++n;
        if (query[n] && query[n] != ' ') continue;
        if (t->name[n]) {
            /* Prefix suggestions are informational, never abbreviations. */
            if (help_available(t->group)) { ++matches; suggestion = t->name; }
            continue;
        }
        while (query[n] == ' ') ++n;
        if (query[n]) { /* Extra operands: show the help command's syntax. */
            show_help(s, "help");
            return;
        }
        put(s, help_text(&usage_label, lang)); put(s, t->name);
        const char *syntax = help_text(&t->syntax, lang);
        if (*syntax) { put(s, " "); put(s, syntax); }
        put(s, "\n"); put(s, help_text(&arguments_label, lang));
        put(s, help_text(&t->arguments, lang)); put(s, "\n");
        put(s, help_text(&description_label, lang));
        put(s, help_text(&t->description, lang)); put(s, "\n");
        if (!help_available(t->group)) {
            put(s, help_text(&unavailable, lang)); put(s, "\n");
        }
        return;
    }
    msg(s, "Unknown command. Type help.\n");
    if (matches == 1) {
        put(s, help_text(&suggestion_label, lang)); put(s, suggestion); put(s, "?\n");
    }
}

#if OS_SHELL_INSTALLER
#ifndef OS_SHELL_HOST_TEST
static void install_progress(void *context, unsigned percent) {
    struct os_shell *s = context;
    msg(s, "Install progress: "); decimal(s, percent); put(s, "%\n");
}
#endif

#ifndef OS_SHELL_HOST_TEST
static bool installer_call(struct os_shell *s, bool execute, bool uefi) {
    struct os_module_ref_v1 ref;
    if (os_module_acquire_v1(OS_MOD_INSTALLER, OS_MODULE_ABI_V1,
                             sizeof(struct os_installer_module_v1), &ref) != OS_MODULE_OK)
        return false;
    const struct os_installer_module_v1 *api = (const struct os_installer_module_v1 *)ref.iface;
    const bool result = execute ? api->run(uefi, install_progress, s) : api->available();
    (void)os_module_release_v1(ref.token);
    return result;
}
#endif

static bool install_command(struct os_shell *s, const char *line) {
    if (s->install_mode) {
        const bool uefi = s->install_mode == 1;
        s->install_mode = 0;
        if (!equal(line, "ERASE vd0")) { msg(s, "Installation cancelled.\n"); return true; }
#ifndef OS_SHELL_HOST_TEST
        if (installer_call(s, true, uefi)) {
            msg(s, "Installation complete. Remove the live media before booting the target.\n");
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
        if (installer_call(s, false, false))
            msg(s, "Available target: vd0 (marked 64/128 MiB disposable virtio disk)\n");
        else
#endif
            msg(s, "No eligible install target. Boot live media and attach a marked disposable disk.\n");
        msg(s, "Usage: install vd0 uefi|legacy\n");
        return true;
    }
    const bool uefi = equal(arg, "vd0 uefi");
    if (!uefi && !equal(arg, "vd0 legacy")) {
        msg(s, "Usage: install vd0 uefi|legacy\n");
        return true;
    }
#ifndef OS_SHELL_HOST_TEST
    if (installer_call(s, false, false)) {
        s->install_mode = uefi ? 1 : 2;
        msg(s, "All data on vd0 will be erased. Type ERASE vd0 to continue or Ctrl+C to cancel.\n");
        return true;
    }
#endif
    msg(s, "No eligible install target. Boot live media and attach a marked disposable disk.\n");
    return true;
}

#endif

static void command(struct os_shell *s, const char *line, size_t len, struct os_termios attrs) {
#if OS_SHELL_RAMFS || OS_SHELL_FAT32
    if (os_shell_files_editing_v1(s->index)) {
        (void)os_shell_files_command_v1(s->index, line, len, language_id(), write_span, s);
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
    if ((attrs.flags & OS_TTY_ECHO) && !equal(line, "history")) {
#ifdef OS_SHELL_HOST_TEST
        os_shell_tools_record_v1(s, line);
#else
        struct os_module_ref_v1 ref;
        if (os_module_acquire_v1(OS_MOD_TOOLS, OS_MODULE_ABI_V1,
                                 sizeof(struct os_tools_module_v1), &ref) == OS_MODULE_OK) {
            ((const struct os_tools_module_v1 *)ref.iface)->record(s, line);
            (void)os_module_release_v1(ref.token);
        }
#endif
    }
#endif
    const char *query = argument(line, "help");
    if (query) { show_help(s, query); return; }
#if OS_SHELL_INSTALLER
    if (install_command(s, line)) return;
#endif
#if OS_SHELL_RAMFS || OS_SHELL_FAT32
    if (os_shell_files_command_v1(s->index, line, len, language_id(), write_span, s)) return;
#endif
#if OS_SHELL_LOCALE
    const char *lang_arg = argument(line, "lang");
    if (lang_arg) {
#ifdef OS_SHELL_HOST_TEST
        put(s, os_locale_command_v1(lang_arg));
#else
        struct os_module_ref_v1 ref;
        if (os_module_acquire_v1(OS_MOD_LOCALE, OS_MODULE_ABI_V1,
                                 sizeof(struct os_locale_module_v1), &ref) == OS_MODULE_OK) {
            put(s, ((const struct os_locale_module_v1 *)ref.iface)->command(lang_arg));
            (void)os_module_release_v1(ref.token);
        } else {
            msg(s, "Unknown command. Type help.\n");
        }
#endif
        return;
    }
#endif
#if OS_SHELL_TOOLS
#ifdef OS_SHELL_HOST_TEST
    if (os_shell_tools_command_v1(s, line)) return;
#else
    struct os_module_ref_v1 ref;
    if (os_module_acquire_v1(OS_MOD_TOOLS, OS_MODULE_ABI_V1,
                             sizeof(struct os_tools_module_v1), &ref) == OS_MODULE_OK) {
        const bool handled = ((const struct os_tools_module_v1 *)ref.iface)->command(s, line);
        (void)os_module_release_v1(ref.token);
        if (handled) return;
    }
#endif
#endif
    if (equal(line, "tty")) {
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

/* Browse the exact ring displayed by history, never a global copy. Depth
 * zero denotes the unsubmitted draft, including its insertion point. */
static bool edit_line(void *client, enum os_tty_request_v1 request, struct os_tty_line_v1 *line) {
    struct os_shell *s = client;
    if (request == OS_TTY_RESET) {
#if OS_SHELL_TOOLS
        s->history_depth = 0;
#endif
        return false;
    }
    if (s->install_mode) return false;
#if OS_SHELL_RAMFS || OS_SHELL_FAT32
    if (os_shell_files_editing_v1(s->index)) return false;
#endif
    if (request == OS_TTY_COMPLETE) {
        if (!complete(s, line)) return false;
        prompt(s);
        return true;
    }
#if OS_SHELL_TOOLS
    if (!module_active(OS_MOD_TOOLS)) return false;
    if (request == OS_TTY_PREVIOUS) {
        if (s->history_depth == s->history_count) return false;
        if (!s->history_depth) s->draft = *line;
        ++s->history_depth;
    } else {
        if (!s->history_depth) return false;
        if (!--s->history_depth) {
            *line = s->draft;
            return false;
        }
    }
    unsigned slot = (s->history_head + OS_SHELL_HISTORY - s->history_depth) % OS_SHELL_HISTORY;
    unsigned n = 0;
    while (s->history[slot][n] && n + 1 < OS_TTY_LINE_MAX) {
        line->bytes[n] = s->history[slot][n];
        ++n;
    }
    line->bytes[n] = 0;
    line->cursor = line->length = n;
#endif
    return false;
}

void os_shell_modules_init_v1(void) {
#ifdef OS_SHELL_HOST_TEST
    os_locale_init_v1();
#endif
#if OS_SHELL_RAMFS || OS_SHELL_FAT32
    (void)os_shell_files_init_v1();
#endif
}

bool os_shell_init(struct os_shell *s, struct os_tty *tty, unsigned index) {
    if (!s || !os_tty_open(tty, &s->device)) return false;
    tty->editor = edit_line;
    tty->client = s;
    s->index = index;
    s->raw = false;
#if OS_SHELL_TOOLS
    s->history_head = s->history_count = s->history_depth = 0;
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
