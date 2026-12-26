#include <os/install.h>
#include <os/virtio_blk.h>
#include <os/module_services.h>
#include <os/locale.h>
#include <os/shell_files.h>
#include <os/shell.h>
#include <os/shell_tools.h>
#if OS_IPC_CLOCK_QUERY && !defined(OS_SHELL_HOST_TEST)
#include <os/ipc_clock.h>
#endif
#include <stddef.h>
#include "shell_help.h"
#include "shell_output.h"
#include "shell_text.h"

static bool equal(const char *a, const char *b) {
    while (*a && *a == *b) { ++a; ++b; }
    return *a == *b;
}

void os_shell_message_v1(struct os_shell *s, const char *key) {
#if OS_SHELL_LOCALE && !defined(OS_SHELL_HOST_TEST)
    struct os_module_ref_v1 ref;
    if (os_module_acquire_v1(OS_MOD_LOCALE, OS_MODULE_ABI_V1,
                             offsetof(struct os_locale_module_v1, translate_for), &ref) == OS_MODULE_OK) {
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
                             offsetof(struct os_locale_module_v1, translate_for), &ref) == OS_MODULE_OK) {
        unsigned id = ((const struct os_locale_module_v1 *)ref.iface)->id();
        (void)os_module_release_v1(ref.token);
        return id;
    }
#elif defined(OS_SHELL_HOST_TEST)
    return os_locale_id_v1();
#endif
    return OS_LANG_EN;
}

const char *os_shell_language_v1(void) {
    unsigned id = language_id();
    return id == OS_LANG_ZH_CN ? "zh-CN" : id == OS_LANG_ZH_TW ? "zh-TW" : "en";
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

/* Keep streaming long paths to the console, but never save a prefix as
 * a complete path. The provider calls this under its own lock. */
static void capture_cwd(void *context, const char *bytes, size_t len) {
    struct os_shell_cwd *p = context;
    if (p->len > sizeof p->path || len > sizeof p->path - p->len) {
        p->len = sizeof p->path + 1;
        return;
    }
    for (size_t i = 0; i < len; ++i) p->path[p->len++] = bytes[i];
}

static void print_cwd(void *context, const char *bytes, size_t len) {
    struct os_shell *s = context;
    capture_cwd(&s->shown, bytes, len);
    write_span(s, bytes, len);
}

static size_t resume_prompt(void *client, char *prefix, size_t len, size_t cap) {
    struct os_shell *s = client;
    static const char head[] = "TTY1 OS:";
    const size_t start = sizeof head - 1;
    if (!s || s->index >= 9 || !s->shown.len || s->shown.len > sizeof s->shown.path ||
        len != start + s->shown.len + 2 || len > cap || s->raw || s->install_mode ||
        s->remove.phase || prefix[len - 2] != '>' || prefix[len - 1] != ' ') return 0;
    for (size_t i = 0; i < start + s->shown.len; ++i) {
        const char expected = i == 3 ? (char)('1' + s->index) :
            i < start ? head[i] : s->shown.path[i - start];
        if (prefix[i] != expected) return 0;
    }

    struct os_shell_cwd now = {0};
    if (!os_shell_files_write_cwd_v1(s->index, capture_cwd, &now) || !now.len ||
        now.len > sizeof now.path || now.len > cap - start - 2 || now.path[0] != '/') return 0;
    bool changed = now.len != s->shown.len;
    for (size_t i = 0; i < now.len; ++i) {
        if (now.path[i] < '!' || now.path[i] > '~') return 0;
        if (!changed && prefix[start + i] != now.path[i]) changed = true;
        prefix[start + i] = now.path[i];
    }
    if (!changed) return 0;
    s->shown = now;
    prefix[start + now.len] = '>';
    prefix[start + now.len + 1] = ' ';
    return start + now.len + 2;
}
#endif

static void prompt(struct os_shell *s) {
#if OS_SHELL_RAMFS || OS_SHELL_FAT32
    s->shown.len = 0;
    const bool editing = os_shell_files_editing_v1(s->index);
#if OS_SHELL_FAT32
    s->fat_edit_prompt = editing && os_shell_files_persistent_v1();
#endif
    if (editing) { put(s, "edit> "); return; }
#endif
    tty_name(s); put(s, " OS:");
#if OS_SHELL_RAMFS || OS_SHELL_FAT32
    if (!os_shell_files_write_cwd_v1(s->index, print_cwd, s)) {
        s->shown.len = 0;
        put(s, "?");
    }
#else
    put(s, "?");
#endif
    put(s, "> ");
}

static const char *argument(const char *line, const char *key) {
    while (*key && *line == *key) { ++key; ++line; }
    if (*key || (*line && *line != ' ')) return 0;
    while (*line == ' ') ++line;
    return line;
}

/* Match only the maintenance command; consume exactly one separator so
 * text after it is not tokenized or trimmed. Input is NUL-terminated. */
static const char *echo_argument(const char *line) {
    if (line[0] != 'e' || line[1] != 'c' || line[2] != 'h' || line[3] != 'o' ||
        (line[4] && line[4] != ' ')) return 0;
    return line + 4 + (line[4] == ' ');
}

#if OS_SHELL_TOOLS
/* The only other UTF-8 input path is an explicit env NAME=value tail.
 * The provider still verifies the exact assignment and its length. */
static const char *env_value_tail(const char *line) {
    const char *arg = argument(line, "env");
    if (!arg) return 0;
    while ((unsigned char)*arg >= ' ' && (unsigned char)*arg <= '~') {
        if (*arg++ == '=') return arg;
    }
    return 0;
}
#endif

#if OS_SHELL_RAMFS || OS_SHELL_FAT32
static bool redirect_target_char(char ch) {
    return (ch >= 'a' && ch <= 'z') || (ch >= 'A' && ch <= 'Z') ||
           (ch >= '0' && ch <= '9') || ch == '/' || ch == '.' || ch == '_' || ch == '-';
}

static bool redirect_protected(const char *path) {
    static const char *const protected[] = {"/mnt", "/boot", "/dev", "/proc", "/sys"};
    if (!path[1]) return true;
    for (size_t i = 0; i < sizeof protected / sizeof protected[0]; ++i) {
        const char *key = protected[i], *p = path;
        while (*key && *key == *p) { ++key; ++p; }
        if (!*key && (!*p || *p == '/')) return true;
    }
    return false;
}

#if OS_RAMFS_WATCH_SHELL && !defined(OS_SHELL_HOST_TEST)
static void watchfile(struct os_shell *s, const char *arg) {
    if (equal(arg, "off")) {
        os_shell_files_watch_v1(s, NULL, 0);
        return;
    }
    size_t n = 0;
    while (redirect_target_char(arg[n])) ++n;
    if (arg[0] != '/' || arg[n] || n > OS_VFS_PATH_MAX_V1 || redirect_protected(arg)) {
        msg(s, "Usage: watchfile /file | off\n");
        return;
    }
    os_shell_files_watch_v1(s, arg, (uint32_t)n);
}
#endif

static void echo_redirect(struct os_shell *s, const char *text, const char *separator, bool absolute_only) {
    if (!*separator || (separator != text && separator[-1] != ' ')) goto syntax;
    const bool append = separator[1] == '>';
    const char *target = separator + (append ? 2 : 1);
    if (*target != ' ') goto syntax;
    while (*target == ' ') ++target;

    /* Resolve against this VT at execution, never the last prompt. Include
     * the terminator in the bounded copy; reject overflow, not a prefix. */
    struct os_shell_cwd cwd;
    if (*target != '/') {
        cwd.len = 0;
        if (absolute_only || !*target ||
            !os_shell_files_write_cwd_v1(s->index, capture_cwd, &cwd) || !cwd.len) goto syntax;
        if (cwd.len != 1) capture_cwd(&cwd, "/", 1);
        size_t len = 0;
        while (target[len]) ++len;
        capture_cwd(&cwd, target, len + 1);
        if (cwd.len > sizeof cwd.path || cwd.path[0] != '/') goto syntax;
        target = cwd.path;
    }
    size_t target_len = 0;
    while (redirect_target_char(target[target_len])) ++target_len;
    if (target[target_len] || target_len > OS_VFS_PATH_MAX_V1) goto syntax;
    if (redirect_protected(target)) {
        msg(s, "Output target is protected.\n");
        return;
    }

    size_t n = (size_t)(separator - text);
    if (n) --n; /* consume exactly one space before the operator */
    uint8_t data[OS_TTY_LINE_MAX];
    if (n >= sizeof data) goto syntax;
    for (size_t i = 0; i < n; ++i) data[i] = (uint8_t)text[i];
    data[n++] = '\n';
    switch (os_shell_files_redirect_v1(s->index, append, target, (uint32_t)target_len, data, (uint32_t)n)) {
    case OS_VFS_OK: msg(s, "Saved to RAMFS.\n"); break;
    case OS_VFS_BUSY: msg(s, "Output target is in use.\n"); break;
    case OS_VFS_RANGE: msg(s, "Output file exceeds 1024 bytes.\n"); break;
#if OS_RAMFS_PAGES
    case OS_VFS_FULL: msg(s, "RAMFS has no free slot or page.\n"); break;
#else
    case OS_VFS_FULL: msg(s, "RAMFS has no free file slot.\n"); break;
#endif
    case OS_VFS_READ_ONLY: case OS_VFS_UNAVAILABLE: msg(s, "RAMFS output unavailable.\n"); break;
    case OS_VFS_INVALID: case OS_VFS_IS_DIR: case OS_VFS_NOT_DIR: case OS_VFS_NOT_FOUND:
        msg(s, "Invalid output target.\n"); break;
    default: msg(s, "RAMFS output failed.\n"); break;
    }
    return;
syntax:
    msg(s, "Usage: echo [text] > file or >> file\n");
}
#endif

static void echo_command(struct os_shell *s, const char *line, const char *text, struct os_termios attrs) {
    const bool on = equal(line, "echo on");
    if (on || equal(line, "echo off")) {
        if (on) attrs.flags |= OS_TTY_ECHO;
        else attrs.flags &= ~OS_TTY_ECHO;
        if (os_tty_setattr(&s->device, &attrs))
            msg(s, on ? "ECHO on\n" : "ECHO off\nType echo on to restore input echo.\n");
        else
            msg(s, "TTY busy: settings unchanged.\n");
        return;
    }
    if (text[0] == '-' && text[1] == '-' && (!text[2] || text[2] == ' ')) {
        text += 2 + (text[2] == ' ');
    } else if (text[0] == '-' && text[1] == 'v' && (!text[2] || text[2] == ' ')) {
#if OS_SHELL_TOOLS
        text += 2 + (text[2] == ' ');
#ifdef OS_SHELL_HOST_TEST
        os_shell_tools_echo_expand_v1(s, text);
        return;
#else
        struct os_module_ref_v1 ref;
        if (os_module_acquire_v1(OS_MOD_TOOLS, OS_MODULE_ABI_V1,
                                 sizeof(struct os_tools_module_v1), &ref) == OS_MODULE_OK) {
            const struct os_tools_module_v1 *tools = (const struct os_tools_module_v1 *)ref.iface;
            const bool available = tools->echo_expand != 0;
            if (available) tools->echo_expand(s, text);
            (void)os_module_release_v1(ref.token);
            if (available) return;
        }
#endif
#endif
        msg(s, "Echo expansion unavailable.\n");
        return;
    } else {
        /* Keep -o's absolute-only contract. Neither -- nor an expanded
         * value can change the output destination. */
        const bool legacy = text[0] == '-' && text[1] == 'o' && (!text[2] || text[2] == ' ');
        if (legacy) text += 2 + (text[2] == ' ');
        const char *separator = text;
        while (*separator && *separator != '>') ++separator;
        if (legacy || (*separator && (separator == text || separator[-1] == ' '))) {
#if OS_SHELL_RAMFS || OS_SHELL_FAT32
            echo_redirect(s, text, separator, legacy);
#else
            msg(s, "RAMFS output unavailable.\n");
#endif
            return;
        }
    }
    put(s, text);
    put(s, "\n");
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

/* Collect before printing. The biggest Stage 2 directory has 32 entries
 * of 31 bytes, plus a slash and two separators each. Never treat a partial
 * directory scan or a full buffer as proof of a unique match. */
struct completions {
    const struct os_tty_line_v1 *line;
    unsigned start, end, count, used, column;
    bool directories, overflow;
    char names[32 * (31 + 1 + 2) + 1];
};

static bool same_letter(char a, char b, bool fold) {
    if (fold && a >= 'a' && a <= 'z') a -= 'a' - 'A';
    if (fold && b >= 'a' && b <= 'z') b -= 'a' - 'A';
    return a == b;
}

static void candidate(void *ctx, const char *name, size_t len, bool directory, bool fold) {
    struct completions *c = ctx;
    const struct os_tty_line_v1 *line = c->line;
    if (c->directories && !directory) return;
    if (!name || !len || len >= OS_TTY_LINE_MAX) { c->overflow = true; return; }
    const unsigned left = line->cursor - c->start, right = c->end - line->cursor;
    if (len < left + right) return;
    for (size_t i = 0; i < len; ++i) {
        if (name[i] <= ' ' || name[i] > '~' || name[i] == '/') { c->overflow = true; return; }
        if (i < left && !same_letter(line->bytes[c->start + i], name[i], fold)) return;
        if (i >= len - right && !same_letter(line->bytes[c->end - (len - i)], name[i], fold)) return;
    }
    if (c->used + 2 + len + directory >= sizeof c->names) { c->overflow = true; return; }
    if (c->count++) {
        if (c->column + 2 + len + directory > 72) {
            c->names[c->used++] = '\n';
            c->column = 0;
        } else {
            c->names[c->used++] = ' ';
            c->names[c->used++] = ' ';
            c->column += 2;
        }
    }
    for (size_t i = 0; i < len; ++i) c->names[c->used++] = name[i];
    if (directory) c->names[c->used++] = '/';
    c->column += len + directory;
    c->names[c->used] = 0;
}

/* Complete just the component at the cursor. Check both halves of a split
 * word so editing "he|p" yields "help", never "helpp" or a lost suffix. */
static bool complete(struct os_shell *s, struct os_tty_line_v1 *line) {
    if (!line || line->length >= sizeof line->bytes || line->cursor > line->length ||
        line->bytes[line->length]) return false;
    char *text = line->bytes;
    for (unsigned i = 0; i < line->length; ++i)
        if (text[i] < ' ' || text[i] > '~') return false;
    unsigned token = 0, arg = 0;
    while (token < line->cursor && text[token] == ' ') ++token;
    const char *cmd = text + token;
    for (unsigned i = token; i < line->cursor; ++i) {
        if (text[i] != ' ') continue;
        while (i + 1 < line->cursor && text[i + 1] == ' ') ++i;
        token = i + 1;
        ++arg;
    }

    struct completions c = {.line = line, .start = token, .end = line->cursor};
    while (c.end < line->length && text[c.end] != ' ' && text[c.end] != '/') ++c.end;
    const bool slash = text[c.end] == '/';
    if (!arg || (arg == 1 && argument(cmd, "help"))) {
        if (slash) return false;
        for (size_t i = 0; i < sizeof topics / sizeof topics[0]; ++i) {
            const struct help_topic *t = &topics[i];
            if (!help_available(t->group)) continue;
            size_t n = 0;
            while (t->name[n]) ++n;
            candidate(&c, t->name, n, false, false);
        }
    } else {
#if OS_SHELL_RAMFS || OS_SHELL_FAT32
        /* Only file operands: never complete write's body or non-file commands. */
        const bool transfer = argument(cmd, "cp") || argument(cmd, "mv");
        if (arg > (transfer ? 2u : 1u)) return false;
        const bool folder = argument(cmd, "cd") || argument(cmd, "mkdir");
        c.directories = slash || folder;
        if (!transfer && !folder &&
            !argument(cmd, "cat") && !argument(cmd, "write") && !argument(cmd, "edit") &&
            !argument(cmd, "ls") && !argument(cmd, "touch") && !argument(cmd, "rm")) return false;
        for (unsigned i = token; i < line->cursor; ++i)
            if (text[i] == '/') c.start = i + 1;
        /* An empty component before a slash already has meaning. Inserting
         * a name there could turn an absolute path into a relative one. */
        if (slash && c.start == c.end) return false;
        unsigned parent = c.start - token;
        if (!os_shell_files_read_dir_v1(s->index, parent ? text + token : ".",
                                         parent ? parent : 1, candidate, &c)) return false;
#else
        return false;
#endif
    }
    if (!c.count || c.overflow) return false;
    if (c.count > 1) {
        put(s, "\n"); put(s, c.names); put(s, "\n");
        return true;
    }

    /* Move the remaining arguments and NUL intact; never truncate the line. */
    const unsigned after = c.end + slash;
    if (c.used < after - c.start) return false;
    const unsigned extra = c.used - (after - c.start);
    if (line->length + extra >= sizeof line->bytes) return false;
    for (unsigned i = line->length + 1; i > after; --i) text[i - 1 + extra] = text[i - 1];
    for (unsigned i = 0; i < c.used; ++i) text[c.start + i] = c.names[i];
    line->length += extra;
    line->cursor = c.start + c.used;
    return false;
}

static void help_group(struct os_shell *s, enum help_group group, const char *title) {
    if (!help_available(group)) return;
    msg(s, title);
    for (size_t i = 0; i < sizeof topics / sizeof topics[0]; ++i) {
        if (topics[i].group != group) continue;
        put(s, " "); put(s, topics[i].name);
        if ((group == H_LANGUAGE || group == H_INSTALL) && topics[i].syntax.en[0]) {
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
#if OS_MBR_CHAIN_DIAG
        if (equal(t->name, "disk") && help_available(t->group)) {
            put(s, "disk mbr <1..4>: ");
            put(s, lang == 2 ? "只读检查所选磁盘的 MBR/EBR。\n" :
                   lang == 3 ? "唯讀檢查所選磁碟的 MBR/EBR。\n" :
                               "read-only MBR/EBR on the selected disk.\n");
        }
#endif
#if OS_DISK_INFO
        if (equal(t->name, "disk") && help_available(t->group))
            put(s, "disk info <1..4>: cached disk facts only; no install or change authorization.\n");
#endif
#if OS_FAT32_DIR_DIAG
        if (equal(t->name, "disk") && help_available(t->group)) {
            put(s, "disk fat32-dir PARTUUID SERIAL8: ");
            put(s, lang == 2 ? "只读列出 FAT32 目录，序列号为 8 位十六进制。\n" :
                   lang == 3 ? "唯讀列出 FAT32 目錄，序號為 8 位十六進位。\n" :
                               "read-only FAT32 listing, 8 hex digits for the serial.\n");
        }
#endif
#if OS_EXT4_JOURNAL_CHECK
        if (equal(t->name, "disk") && help_available(t->group)) {
            put(s, "disk ext4-journal PARTUUID FSUUID: ");
            put(s, lang == 2 ? "只读检查内部日志，不回放。\n" :
                   lang == 3 ? "唯讀檢查內部日誌，不回放。\n" :
                               "inspect an internal journal; no writes or replay.\n");
        }
#endif
#if OS_EXT4_DIR_DIAG
        if (equal(t->name, "disk") && help_available(t->group)) {
            put(s, "disk ext4-dir PARTUUID FSUUID /DIR: read-only data directory.\n");
            put(s, "disk ext4-dir -d PARTUUID FSUUID /DIR: public directory metadata only.\n");
        }
#endif
#if OS_GPT_COPY_DIAG
        if (equal(t->name, "disk") && help_available(t->group)) {
            put(s, "disk gpt <1..4>: ");
            put(s, lang == 2 ? "只读核对所选磁盘的 GPT 主备。\n" :
                   lang == 3 ? "唯讀核對所選磁碟的 GPT 主備。\n" :
                               "read-only check of primary and backup GPT.\n");
        }
#endif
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
enum {
    INSTALL_AUTO_UEFI = 1, INSTALL_AUTO_BIOS, /* marked automation, not a menu */
    INSTALL_DISK, INSTALL_MODE, INSTALL_LANGUAGE, INSTALL_REVIEW, INSTALL_CONFIRM
};

/* The other VT may change the global locale between any two wizard
 * steps. Translate from this session's snapshot without changing it. */
static void install_msg(struct os_shell *s, const char *key) {
#if OS_SHELL_LOCALE && !defined(OS_SHELL_HOST_TEST)
    struct os_module_ref_v1 ref;
    if (os_module_acquire_v1(OS_MOD_LOCALE, OS_MODULE_ABI_V1,
                             sizeof(struct os_locale_module_v1), &ref) == OS_MODULE_OK) {
        const struct os_locale_module_v1 *api = (const struct os_locale_module_v1 *)ref.iface;
        put(s, api->translate_for ? api->translate_for(s->install_language, key) : key);
        (void)os_module_release_v1(ref.token);
        return;
    }
#elif OS_SHELL_LOCALE && defined(OS_SHELL_HOST_TEST)
    key = os_tr_language_v1(s->install_language, key);
#endif
    put(s, key);
}

#ifndef OS_SHELL_HOST_TEST
static void install_progress(void *context, unsigned percent) {
    struct os_shell *s = context;
    install_msg(s, s->upgrading ? "Upgrade progress: " : "Install progress: ");
    decimal(s, percent); put(s, "%\n");
}
#endif

/* These paths are deliberately separate: a typed automation command can
 * never authorize overwriting an unmarked disk, even with a stale selection. */
static bool installer_test(struct os_shell *s, bool execute, bool uefi) {
#ifndef OS_SHELL_HOST_TEST
    struct os_module_ref_v1 ref;
    if (os_module_acquire_v1(OS_MOD_INSTALLER, OS_MODULE_ABI_V1,
                             offsetof(struct os_installer_module_v1, run_confirmed), &ref) != OS_MODULE_OK)
        return false;
    const struct os_installer_module_v1 *api = (const struct os_installer_module_v1 *)ref.iface;
    const bool result = !execute ? api->available() :
        api->run_localized && api->run_localized(NULL, uefi, s->install_target_language, install_progress, s);
    (void)os_module_release_v1(ref.token);
    return result;
#else
    (void)s; (void)execute; (void)uefi;
    return false;
#endif
}

#ifndef OS_SHELL_HOST_TEST
/* Never send an unterminated or device-controlled escape string to TTY.
 * The installer validates the full numeric version and ordering. */
static bool upgrade_label(const char *label, size_t limit) {
    if (label[0] != 'v') return false;
    for (size_t i = 1; i < limit; ++i) {
        if (!label[i]) return i > 1;
        if (label[i] != '.' && (label[i] < '0' || label[i] > '9')) return false;
    }
    return false;
}

static uint32_t installer_size(const struct os_shell *s) {
    return s->upgrading ? sizeof(struct os_installer_module_v1) :
                          offsetof(struct os_installer_module_v1, upgrade_probe);
}
#endif

static enum os_install_result_v1 installer_confirmed(struct os_shell *s) {
#ifndef OS_SHELL_HOST_TEST
    struct os_module_ref_v1 ref;
    if (os_module_acquire_v1(OS_MOD_INSTALLER, OS_MODULE_ABI_V1,
                             installer_size(s), &ref) != OS_MODULE_OK)
        return OS_INSTALL_FAILED;
    const struct os_installer_module_v1 *api = (const struct os_installer_module_v1 *)ref.iface;
    enum os_install_result_v1 result = OS_INSTALL_FAILED;
    /* Never fall through to a destructive installation if the upgrade
     * implementation is missing. Run must revalidate the exact snapshot. */
    if (s->upgrading) {
        if (api->upgrade_run)
            result = api->upgrade_run(&s->upgrades[s->install_index], install_progress, s);
    } else if (api->run_confirmed)
        result = api->run_confirmed(&s->install_disks[s->install_index], s->install_uefi,
                                    s->install_target_language, install_progress, s);
    (void)os_module_release_v1(ref.token);
    return result;
#else
    (void)s;
    return OS_INSTALL_FAILED;
#endif
}

static uint32_t installer_disks(struct os_shell *s, bool *live) {
    if (live) *live = false;
#ifndef OS_SHELL_HOST_TEST
    struct os_module_ref_v1 ref;
    if (os_module_acquire_v1(OS_MOD_INSTALLER, OS_MODULE_ABI_V1,
                             installer_size(s), &ref) != OS_MODULE_OK)
        return 0;
    const struct os_installer_module_v1 *api = (const struct os_installer_module_v1 *)ref.iface;
    const bool ready = api->list && (s->upgrading ? api->upgrade_probe && api->upgrade_run :
                                     api->run_confirmed != NULL);
    if (live) *live = ready;
    const uint32_t found = ready ? api->list(s->install_disks, OS_INSTALL_DISK_LIMIT) : 0;
    if (s->upgrading && found <= OS_INSTALL_DISK_LIMIT) {
        for (unsigned i = 0; i < found; ++i) {
            const struct os_install_disk_v1 *disk = &s->install_disks[i];
            s->upgrade_status[i] = OS_INSTALL_PROTECTED;
            if (disk->state == OS_INSTALL_DISK_PROTECTED && disk->ordinal == i + 1) {
                struct os_upgrade_plan_v1 *plan = &s->upgrades[i];
                *plan = (struct os_upgrade_plan_v1){0};
                enum os_install_result_v1 status = api->upgrade_probe(disk, plan);
                if ((status == OS_INSTALL_OK || status == OS_INSTALL_NOT_NEWER) &&
                    (plan->disk.ordinal != disk->ordinal || plan->disk.identity != disk->identity ||
                     !upgrade_label(plan->current, sizeof plan->current) ||
                     !upgrade_label(plan->target, sizeof plan->target)))
                    status = OS_INSTALL_UNKNOWN_VERSION;
                s->upgrade_status[i] = status;
            }
        }
    }
    (void)os_module_release_v1(ref.token);
    return found;
#else
    (void)s;
    return 0;
#endif
}

#endif

#if OS_SHELL_INSTALLER || (OS_SHELL_TOOLS && !defined(OS_SHELL_HOST_TEST))
/* Inventory numbers span both controllers. Use the same disk name in
 * the inventory, selection and destructive confirmation. */
_Static_assert(OS_INSTALL_DISK_LIMIT <= 9, "single-digit disk selection");
void os_shell_disk_name_v1(const struct os_install_disk_v1 *disk, char name[4]) {
    name[0] = disk->type == OS_INSTALL_DISK_AHCI ? 's' : 'v';
    name[1] = 'd';
    name[2] = (char)('0' + disk->ordinal - 1);
    name[3] = '\0';
}

void os_shell_disk_row_v1(struct os_shell *s, const struct os_install_disk_v1 *disk, bool wizard) {
    void (*translate)(struct os_shell *, const char *) = msg;
#if OS_SHELL_INSTALLER
    if (wizard) translate = install_msg;
#endif
    char name[4];
    os_shell_disk_name_v1(disk, name);
    decimal(s, disk->ordinal); put(s, ") "); put(s, name);
    put(s, " - ");
    if (disk->sectors) {
        decimal(s, disk->sectors / 2048);
        put(s, " MiB");
    } else translate(s, "Unknown capacity");
    put(s, " - ");
    if (disk->type == OS_INSTALL_DISK_AHCI) {
        put(s, "SATA (AHCI) p"); decimal(s, disk->port);
#ifndef OS_SHELL_HOST_TEST
        /* ATA IDENTIFY text is device input, never a terminal escape or
         * translated key. Bound it independently of the driver's checks. */
        const char *model = os_disk_model_v1(disk);
        if (model && *model) {
            char text[41];
            unsigned n = 0;
            for (; n < sizeof(text) - 1 && model[n]; ++n)
                text[n] = model[n] >= ' ' && model[n] <= '~' ? model[n] : '?';
            text[n] = '\0';
            put(s, " "); put(s, text);
        }
#endif
    } else {
        put(s, disk->type == OS_INSTALL_DISK_VIRTIO ? "Virtio block" : "Virtio block (modern)");
    }
    put(s, wizard ? "\n     [PCI " : " [PCI "); number(s, disk->bus, 16, 2);
    put(s, ":"); number(s, disk->device, 16, 2);
    put(s, "."); number(s, disk->function, 16, 1);
    put(s, "]");
    const char *state = "Unsupported";
    switch (disk->state) {
    case OS_INSTALL_DISK_CANDIDATE: state = wizard ? "Available for installation" : 0; break;
    case OS_INSTALL_DISK_PROTECTED: state = wizard ? "Protected" : 0; break;
    case OS_INSTALL_DISK_READONLY: state = "Read-only"; break;
    case OS_INSTALL_DISK_ERROR: state = "I/O unavailable"; break;
    }
#if OS_SHELL_INSTALLER
    /* Upgrade has its own eligibility. A protected system disk may be
     * upgraded, while a blank install candidate may not. */
    if (wizard && s->upgrading &&
        (disk->state == OS_INSTALL_DISK_PROTECTED || disk->state == OS_INSTALL_DISK_CANDIDATE))
        state = 0;
#endif
    if (state) { put(s, " - "); translate(s, state); }
    put(s, "\n");
}
#endif

#if OS_SHELL_INSTALLER
static bool installer_cancel(struct os_shell *s) {
    s->install_mode = 0;
    install_msg(s, s->upgrading ? "Upgrade cancelled.\n" : "Installation cancelled.\n");
    return true;
}

static void upgrade_error(struct os_shell *s, enum os_install_result_v1 result) {
    switch (result) {
    case OS_INSTALL_CHANGED:
        install_msg(s, "Target disk changed. Select the disk again.\n");
        break;
    case OS_INSTALL_IO_ERROR:
        install_msg(s, "Disk I/O error. Check the disk and its connection.\n");
        break;
    case OS_INSTALL_NOT_NEWER:
        install_msg(s, "The live version is not newer.\n");
        break;
    case OS_INSTALL_UNKNOWN_VERSION:
        install_msg(s, "Cannot verify the installed or live version.\n");
        break;
    case OS_INSTALL_COMMIT_UNCERTAIN:
        install_msg(s, "Cannot verify the boot switch. Check the disk before retrying.\n");
        break;
    case OS_INSTALL_PROTECTED:
        install_msg(s, "No supported Meridian OS installation found.\n");
        break;
    default:
        install_msg(s, "System or media verification failed.\n");
    }
}

static bool installer_result(struct os_shell *s, enum os_install_result_v1 result) {
    if (s->upgrading) {
        if (result == OS_INSTALL_OK)
            install_msg(s, "Upgrade complete. Remove the live media before booting the target.\n");
        else {
            install_msg(s, "Upgrade stopped: ");
            upgrade_error(s, result);
        }
        return true;
    }
    switch (result) {
    case OS_INSTALL_OK:
        install_msg(s, "Installation complete. Remove the live media before booting the target.\n");
        break;
    case OS_INSTALL_CHANGED:
        install_msg(s, "Target disk changed. Select the disk again.\n");
        break;
    case OS_INSTALL_PROTECTED:
        install_msg(s, "Target disk is protected or unsupported.\n");
        break;
    case OS_INSTALL_IO_ERROR:
        install_msg(s, "Disk I/O error. Check the disk and its connection. Do not boot the target.\n");
        break;
    default:
        install_msg(s, "Installation failed. Do not boot the target.\n");
        break;
    }
    return true;
}

static const char *const install_languages[] = {
    [OS_LANG_EN] = "English (en)",
#if OS_SHELL_LOCALE
    [OS_LANG_ZH_CN] = "简体中文 (zh-CN)",
    [OS_LANG_ZH_TW] = "繁體中文 (zh-TW)",
#endif
};

static bool eligible(const struct os_shell *s, unsigned i) {
    return i < s->install_count && s->install_disks[i].ordinal == i + 1 &&
           (s->upgrading ? s->upgrade_status[i] == OS_INSTALL_OK :
                           s->install_disks[i].state == OS_INSTALL_DISK_CANDIDATE);
}

/* Both destructive choices require a fresh Down + Enter. Back comes first
 * on those two screens so repeated Enter can never authorize writes. */
static unsigned last_row(const struct os_shell *s) {
    switch (s->install_mode) {
    case INSTALL_DISK: return s->install_count;
    case INSTALL_MODE: return 2;
    case INSTALL_LANGUAGE: return sizeof install_languages / sizeof *install_languages - 1;
    default: return 1;
    }
}

static void marker(struct os_shell *s, unsigned i) {
    put(s, i == s->install_cursor ? "> " : "  ");
}

static void installer_row(struct os_shell *s, unsigned i) {
    os_shell_disk_row_v1(s, &s->install_disks[i], true);
    if (!s->upgrading) return;
    const enum os_install_result_v1 status = s->upgrade_status[i];
    const struct os_upgrade_plan_v1 *plan = &s->upgrades[i];
    if (status == OS_INSTALL_OK || status == OS_INSTALL_NOT_NEWER) {
        put(s, plan->uefi ? "     UEFI: " : "     Legacy BIOS: ");
        put(s, plan->current); put(s, " -> "); put(s, plan->target); put(s, "\n");
    }
    if (status != OS_INSTALL_OK && (s->install_disks[i].state == OS_INSTALL_DISK_PROTECTED ||
                                    s->install_disks[i].state == OS_INSTALL_DISK_CANDIDATE)) {
        put(s, "     ");
        upgrade_error(s, status);
    }
}

static void install_summary(struct os_shell *s) {
    const struct os_install_disk_v1 *disk = &s->install_disks[s->install_index];
    installer_row(s, s->install_index);
    if (s->upgrading) {
        install_msg(s, "Only system and boot files change. DATA and language settings are kept.\n\n");
        return;
    }
    if (disk->type == OS_INSTALL_DISK_AHCI)
        install_msg(s, "Boot: 62 MiB, DATA: 62 MiB. Remaining space will be unused.\n");
    char name[4];
    os_shell_disk_name_v1(disk, name);
    install_msg(s, "Warning: "); put(s, name);
    install_msg(s, " will be repartitioned. All data will be lost!\nBoot mode: ");
    put(s, s->install_uefi ? "UEFI\n" : "Legacy BIOS\n");
    install_msg(s, "Language:"); put(s, " ");
    put(s, install_languages[s->install_target_language]); put(s, "\n");
    install_msg(s, "This is not a secure erase. Some data may be recoverable.\n\n");
}

static void install_draw(struct os_shell *s) {
    (void)os_tty_clear(&s->device);
    if (s->upgrading) {
        put(s, "Meridian OS | upgrade [");
        decimal(s, s->install_mode == INSTALL_DISK ? 1 : s->install_mode - INSTALL_REVIEW + 2);
        put(s, "/3]\n\n");
    } else {
        put(s, "Meridian OS | install ["); decimal(s, s->install_mode - INSTALL_DISK + 1);
        put(s, "/5]\n\n");
    }
    const unsigned last = last_row(s);
    switch (s->install_mode) {
    case INSTALL_DISK:
        install_msg(s, s->upgrading ? "Select an installed system\n\n" : "Select a target disk\n\n");
        for (unsigned i = 0; i < last; ++i) {
            marker(s, i);
            installer_row(s, i);
        }
        break;
    case INSTALL_MODE:
        install_msg(s, "Select boot mode\n\n");
        marker(s, 0); put(s, "Legacy BIOS (MBR)\n");
        marker(s, 1); put(s, "UEFI (GPT)\n");
        break;
    case INSTALL_LANGUAGE:
        install_msg(s, "Select the installed system language\n\n");
        for (unsigned i = 0; i < last; ++i) {
            marker(s, i); put(s, install_languages[i + 1]); put(s, "\n");
        }
        break;
    case INSTALL_REVIEW:
    case INSTALL_CONFIRM: {
        char name[4];
        os_shell_disk_name_v1(&s->install_disks[s->install_index], name);
        const bool review = s->install_mode == INSTALL_REVIEW;
        if (s->upgrading)
            install_msg(s, review ? "Review system upgrade\n\n" : "Confirm system upgrade\n\n");
        else
            install_msg(s, review ? "Confirm disk replacement\n\n" : "Confirm installation\n\n");
        install_summary(s);
        marker(s, 0); install_msg(s, "Back\n");
        marker(s, 1);
        if (s->upgrading)
            install_msg(s, review ? "Confirm upgrade on " : "Upgrade now on ");
        else
            install_msg(s, review ? "Confirm data loss on " : "Repartition and install on ");
        put(s, name); put(s, "\n");
        break;
    }
    }
    if (s->install_mode < INSTALL_REVIEW) {
        marker(s, last);
        install_msg(s, s->install_mode == INSTALL_DISK ? "Cancel\n" : "Back\n");
    }
    install_msg(s, "\nUp/Down: move   Enter: select   Esc: back   Ctrl+C: cancel\n");
}

static void install_step(struct os_shell *s, unsigned step) {
    s->install_mode = step;
    switch (step) {
    case INSTALL_DISK: s->install_cursor = s->install_index; break;
    case INSTALL_MODE: s->install_cursor = s->install_uefi ? 1 : 0; break;
    case INSTALL_LANGUAGE: s->install_cursor = s->install_target_language - 1; break;
    default: s->install_cursor = 0; /* never remember an armed confirmation */
    }
    install_draw(s);
}

static void install_finish(struct os_shell *s, bool confirmed) {
    const bool closed = os_tty_menu_v1(&s->device, false);
    (void)os_tty_clear(&s->device);
    if (!confirmed || s->install_mode != INSTALL_CONFIRM || !closed || !eligible(s, s->install_index)) {
        (void)installer_cancel(s);
        return;
    }
    s->install_mode = 0;
    install_summary(s);
    install_msg(s, "Checking the target disk.\n");
    /* Present the completed summary before synchronous disk I/O; its
     * progress callback must remain visible while the input pump waits. */
    os_tty_frame_v1(&s->device, false);
    (void)installer_result(s, installer_confirmed(s));
}

static void install_event(struct os_shell *s, int event) {
    unsigned i = s->install_cursor;
    const unsigned last = last_row(s);
    if (event == OS_TTY_MENU_UP || event == OS_TTY_MENU_DOWN) {
        /* Skip protected inventory rows. Stop at either end instead of
         * wrapping from Back onto the destructive action. */
        do {
            if (event == OS_TTY_MENU_UP) {
                if (!i) return;
                --i;
            } else {
                if (i == last) return;
                ++i;
            }
        } while (s->install_mode == INSTALL_DISK && i < last && !eligible(s, i));
        s->install_cursor = i;
        install_draw(s);
    } else if (event == OS_TTY_INTR) {
        install_finish(s, false);
    } else if (event == OS_TTY_MENU_BACK ||
               (event == OS_TTY_MENU_ENTER && i == (s->install_mode >= INSTALL_REVIEW ? 0 : last))) {
        if (s->install_mode == INSTALL_DISK) install_finish(s, false);
        else if (s->upgrading && s->install_mode == INSTALL_REVIEW) install_step(s, INSTALL_DISK);
        else install_step(s, s->install_mode - 1);
    } else if (event == OS_TTY_MENU_ENTER) {
        switch (s->install_mode) {
        case INSTALL_DISK:
            if (!eligible(s, i)) { install_finish(s, false); return; }
            s->install_index = i;
            if (s->upgrading) { install_step(s, INSTALL_REVIEW); return; }
            break;
        case INSTALL_MODE: s->install_uefi = i == 1; break;
        case INSTALL_LANGUAGE: s->install_target_language = i + 1; break;
        case INSTALL_REVIEW:
            if (i != 1) { install_finish(s, false); return; }
            break;
        case INSTALL_CONFIRM: install_finish(s, i == 1); return;
        }
        install_step(s, s->install_mode + 1);
    } else if (s->install_mode >= INSTALL_REVIEW) {
        /* A VT switch or unexpected key invalidates BOTH approvals. */
        install_step(s, INSTALL_REVIEW);
    } else if (event == OS_TTY_MENU_RESUME) {
        install_draw(s);
    }
}

static bool install_command(struct os_shell *s, const char *line) {
    if (s->install_mode == INSTALL_AUTO_UEFI || s->install_mode == INSTALL_AUTO_BIOS) {
        const bool uefi = s->install_mode == INSTALL_AUTO_UEFI;
        if (!equal(line, "ERASE vd0")) return installer_cancel(s);
        s->install_mode = 0;
        return installer_result(s, installer_test(s, true, uefi) ? OS_INSTALL_OK : OS_INSTALL_FAILED);
    }
    const char *arg = argument(line, "install");
    const bool upgrade = !arg;
    if (upgrade) arg = argument(line, "upgrade");
    if (!arg) return false;
    s->upgrading = upgrade;
    const unsigned language = language_id();
    s->install_language = os_language_valid_v1(language) ? language : OS_LANG_EN;
    s->install_target_language = s->install_language;
    if (s->upgrading && *arg) {
        install_msg(s, "Usage: upgrade\n");
        return true;
    }
    if (!*arg) {
        bool live;
        const uint32_t found = installer_disks(s, &live);
        if (!live) {
            install_msg(s, s->upgrading ? "Boot from newer Live media to upgrade.\n" :
                                          "Boot from installation media to start the installer.\n");
            return true;
        }
        if (!found) {
            install_msg(s, "No disk detected. Connect a supported disk and reboot.\n");
            return true;
        }
        if (found > OS_INSTALL_DISK_LIMIT) {
            for (unsigned i = 0; i < OS_INSTALL_DISK_LIMIT; ++i)
                os_shell_disk_row_v1(s, &s->install_disks[i], true);
            install_msg(s, "Too many disks. Disconnect extra disks and reboot.\n");
            return true;
        }
        s->install_count = found;
        s->install_index = 0;
        while (s->install_index < s->install_count && !eligible(s, s->install_index))
            ++s->install_index;
        if (s->install_index == found) {
            for (unsigned i = 0; i < s->install_count; ++i) installer_row(s, i);
            if (!s->upgrading)
                install_msg(s, "No eligible install target. Attach a writable disk: Virtio 64/128 MiB or SATA 128 MiB to 64 GiB.\n");
        } else if (!os_tty_menu_v1(&s->device, true)) {
            install_msg(s, "TTY busy: settings unchanged.\n");
        } else {
            s->install_uefi = false;
            install_step(s, INSTALL_DISK);
        }
        return true;
    }

    /* Historical, explicitly marked automation path. Not advertised to
     * normal installations and never accepts an unmarked device. */
    if (equal(arg, "--test-target")) {
        install_msg(s, installer_test(s, false, false) ?
            "Available target: vd0 (marked 64/128 MiB disposable virtio disk)\n" :
            "No eligible install target. Boot live media and attach a marked disposable disk.\n");
        return true;
    }
    const bool uefi = equal(arg, "vd0 uefi");
    if (!uefi && !equal(arg, "vd0 legacy")) {
        install_msg(s, "Usage: install\n");
        return true;
    }
    if (installer_test(s, false, false)) {
        s->install_mode = uefi ? INSTALL_AUTO_UEFI : INSTALL_AUTO_BIOS;
        install_msg(s, "All data on vd0 will be erased. Type ERASE vd0 to continue or Ctrl+C to cancel.\n");
    } else {
        install_msg(s, "No eligible install target. Boot live media and attach a marked disposable disk.\n");
    }
    return true;
}
#endif

static void command(struct os_shell *s, const char *line, size_t len, struct os_termios attrs, bool ascii) {
    (void)ascii; /* the history module is optional */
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
    /* The current history editor can replay only printable ASCII. */
    if (ascii && (attrs.flags & OS_TTY_ECHO) && !equal(line, "history")) {
#ifdef OS_SHELL_HOST_TEST
        os_shell_tools_record_v1(s, line);
#else
        struct os_module_ref_v1 ref;
        if (os_module_acquire_v1(OS_MOD_TOOLS, OS_MODULE_ABI_V1,
                                 offsetof(struct os_tools_module_v1, echo_expand), &ref) == OS_MODULE_OK) {
            ((const struct os_tools_module_v1 *)ref.iface)->record(s, line);
            (void)os_module_release_v1(ref.token);
        }
#endif
    }
#endif
    const char *text = echo_argument(line);
    if (text) { echo_command(s, line, text, attrs); return; }
    const char *query = argument(line, "help");
    if (query) { show_help(s, query); return; }
#if OS_SHELL_INSTALLER
    if (install_command(s, line)) return;
#endif
#if OS_SHELL_RAMFS || OS_SHELL_FAT32
#if OS_RAMFS_WATCH_SHELL && !defined(OS_SHELL_HOST_TEST)
    const char *watch = argument(line, "watchfile");
    if (watch) { watchfile(s, watch); return; }
#endif
    if (os_shell_file_commands_v1(s, line, language_id(), write_span, s) ||
        os_shell_files_command_v1(s->index, line, len, language_id(), write_span, s)) return;
#endif
#if OS_SHELL_LOCALE
    const char *lang_arg = argument(line, "lang");
    if (lang_arg) {
#ifdef OS_SHELL_HOST_TEST
        put(s, os_locale_command_v1(lang_arg));
#else
        struct os_module_ref_v1 ref;
        if (os_module_acquire_v1(OS_MOD_LOCALE, OS_MODULE_ABI_V1,
                                 offsetof(struct os_locale_module_v1, translate_for), &ref) == OS_MODULE_OK) {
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
                             offsetof(struct os_tools_module_v1, echo_expand), &ref) == OS_MODULE_OK) {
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
static enum os_tty_reply_v1 edit_line(void *client, enum os_tty_request_v1 request,
                                      struct os_tty_line_v1 *line) {
    struct os_shell *s = client;
    if (request == OS_TTY_RESET) {
#if OS_SHELL_TOOLS
        s->history_depth = 0;
#endif
        return OS_TTY_EDIT;
    }
    if (s->install_mode) return OS_TTY_LITERAL;
#if OS_SHELL_FAT32
    /* Keep history and completion out of a still-visible edit prompt. */
    if (s->fat_edit_prompt) return OS_TTY_LITERAL;
#endif
#if OS_SHELL_RAMFS || OS_SHELL_FAT32
    if (os_shell_files_editing_v1(s->index)) return OS_TTY_LITERAL;
#endif
    if (request == OS_TTY_COMPLETE) {
        if (!complete(s, line)) return OS_TTY_EDIT;
        prompt(s);
        return OS_TTY_REPRINT;
    }
#if OS_SHELL_TOOLS
    if (!module_active(OS_MOD_TOOLS)) return OS_TTY_EDIT;
    if (request == OS_TTY_PREVIOUS) {
        if (s->history_depth == s->history_count) return OS_TTY_EDIT;
        if (!s->history_depth) s->draft = *line;
        ++s->history_depth;
    } else {
        if (!s->history_depth) return OS_TTY_EDIT;
        if (!--s->history_depth) {
            *line = s->draft;
            return OS_TTY_EDIT;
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
    return OS_TTY_EDIT;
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
#if OS_SHELL_TOOLS && !defined(OS_SHELL_HOST_TEST)
    s->disk.step = 0;
#endif
#if OS_SHELL_TOOLS
    s->history_head = s->history_count = s->history_depth = 0;
    for (unsigned i = 0; i < OS_SHELL_ENV_SLOTS; ++i) s->env[i] = (struct os_shell_variable){0};
#endif
    s->install_mode = 0;
#if OS_SHELL_INSTALLER
    s->upgrading = false;
#endif
#if OS_SHELL_RAMFS || OS_SHELL_FAT32
    s->remove.phase = 0;
    tty->resume_prompt = resume_prompt;
    os_shell_files_open_v1(index);
#endif
    os_tty_frame_v1(&s->device, true);
    put(s, "Meridian OS | "); tty_name(s);
    msg(s, "\nSwitch: Alt+F1/F2 or serial Ctrl+] then 1/2.\nType help for commands.\n");
#if OS_SHELL_RAMFS || OS_SHELL_FAT32
    if (os_shell_files_ready_v1())
        msg(s, os_shell_files_persistent_v1() ? "Files: FAT32 DATA (persistent).\n" :
                                              "Files: RAMFS (lost on reboot).\n");
#endif
    prompt(s);
    os_tty_frame_v1(&s->device, false);
    return true;
}

static void command_input_error(struct os_shell *s, const char *key) {
#if OS_SHELL_INSTALLER
    if (s->install_mode) {
        s->install_mode = 0;
        install_msg(s, key);
        return;
    }
#endif
    msg(s, key);
}

static bool consume_event(struct os_shell *s) {
    struct os_termios attrs;
    if (!s || !os_tty_getattr(&s->device, &attrs)) return false;
    char input[OS_TTY_LINE_MAX];
    const int n = os_chardev_read(&s->device, input, s->raw ? 1 : sizeof input);
    if (!n || n == OS_CHARDEV_INVALID) return false;
    os_tty_frame_v1(&s->device, true);
#if OS_SHELL_RAMFS || OS_SHELL_FAT32
    s->shown.len = 0; /* Re-armed only after printing an ordinary prompt. */
    if (s->remove.phase) {
        os_shell_remove_event_v1(s, n, language_id(), write_span, s);
        if (!s->remove.phase) prompt(s);
        return true;
    }
#endif
#if OS_SHELL_TOOLS && !defined(OS_SHELL_HOST_TEST)
    if (s->disk.step) {
        os_shell_disk_event_v1(s, n);
        if (!s->disk.step) prompt(s);
        return true;
    }
#endif
#if OS_SHELL_INSTALLER
    if (s->install_mode >= INSTALL_DISK) {
        install_event(s, n);
        if (!s->install_mode) prompt(s);
        return true;
    }
#endif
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
#if OS_SHELL_FAT32
        /* A local save or cancel redraws the prompt before the next read;
         * an active edit blocks unmount. DATA going offline on another
         * request can drop this draft without updating this terminal.
         * Consume the stale edit record before history or command dispatch. */
        if (s->fat_edit_prompt && !os_shell_files_editing_v1(s->index)) {
            msg(s, "FAT32 DATA went offline. Edit cancelled without saving.\n");
        } else
#endif
        if (n == OS_TTY_INTR) {
#if OS_SHELL_INSTALLER
            if (s->install_mode) {
                (void)installer_cancel(s);
            } else
#endif
            {
#if OS_SHELL_RAMFS || OS_SHELL_FAT32
                os_shell_files_cancel_v1(s->index);
#endif
                msg(s, "Interrupted\n");
            }
        } else if (n == OS_TTY_OVERFLOW) {
            command_input_error(s, "Input too long. Line discarded.\n");
        } else {
            // Never turn malformed input into an executable prefix.
            bool valid = n > 0 && input[n - 1] == '\n';
            bool ascii = true;
            for (int i = 0; valid && i < n - 1; ++i) {
                const unsigned byte = (unsigned char)input[i];
                if (byte < ' ' || byte == 127) valid = false;
                if (byte > '~') ascii = false;
            }
            if (valid) {
                input[n - 1] = 0;
                if (!ascii) {
                    const char *start = input;
                    while (*start == ' ') ++start;
                    const char *text = echo_argument(start);
#if OS_SHELL_TOOLS
                    if (!text) text = env_value_tail(start);
#endif
                    valid = !s->install_mode && text && shell_text_valid(text);
#if OS_SHELL_RAMFS || OS_SHELL_FAT32
                    if (os_shell_files_editing_v1(s->index)) valid = false;
#endif
                }
            }
            if (valid) {
                command(s, input, (size_t)n - 1, attrs, ascii);
            } else {
                command_input_error(s, "Invalid command input.\n");
            }
        }
    }
#if OS_SHELL_INSTALLER
    if (s->install_mode >= INSTALL_DISK) return true;
#endif
#if OS_SHELL_TOOLS && !defined(OS_SHELL_HOST_TEST)
    if (s->disk.step) return true;
#endif
#if OS_SHELL_RAMFS || OS_SHELL_FAT32
    if (s->remove.phase) return true;
#endif
#if OS_RAMFS_WATCH_SHELL && !defined(OS_SHELL_HOST_TEST)
    /* A notice belongs before the next ordinary prompt, not in a
     * half-typed line, a completion redraw, a wizard or the editor. */
    if (!s->raw && !s->install_mode && !os_shell_files_editing_v1(s->index))
        os_shell_files_notice_v1(s);
#endif
    if (!s->raw) prompt(s);
    return true;
}

bool os_shell_poll(struct os_shell *s) {
#if OS_IPC_CLOCK_QUERY && !defined(OS_SHELL_HOST_TEST)
    if (s) os_ipc_clock_poll_v1(s->index);
#endif
    if (!consume_event(s)) return false;
    /* Include the new prompt on every exit path, including cancellation. */
    os_tty_frame_v1(&s->device, false);
    return true;
}
