#include <os/shell.h>
#if OS_SHELL_RAMFS || OS_SHELL_FAT32
#include <os/shell_file_commands.h>
#include <os/shell_files.h>
#include <os/console.h>
#include <os/locale.h>
#include "shell_output.h"

struct span { const char *p; size_t n; };
typedef void (*output_fn)(void *, const char *, size_t);
#define msg os_shell_message_v1

static struct span word(const char **p) {
    while (**p == ' ') ++*p;
    const char *start = *p;
    while (**p && **p != ' ') ++*p;
    return (struct span){start, (size_t)(*p - start)};
}

static size_t length(const char *s) {
    size_t n = 0;
    while (s[n]) ++n;
    return n;
}

static bool same(struct span a, const char *b) {
    size_t i = 0;
    while (i < a.n && b[i] && a.p[i] == b[i]) ++i;
    return i == a.n && b[i] == 0;
}

struct buffer { char text[OS_TTY_LINE_MAX]; size_t used; bool overflow; };

static void append(void *ptr, const char *p, size_t n) {
    struct buffer *b = ptr;
    if (n >= sizeof b->text - b->used) { b->overflow = true; return; }
    for (size_t i = 0; i < n; ++i) b->text[b->used++] = p[i];
    b->text[b->used] = 0;
}

static void literal(struct buffer *b, const char *s) {
    append(b, s, length(s));
}

static void print_span(struct os_shell *s, struct span path) {
    (void)os_chardev_write(&s->device, path.p, path.n);
}

static bool expand(struct os_shell *s, struct span path, struct os_glob_v1 *result, bool *matched) {
    enum os_glob_result_v1 status = os_shell_glob_expand_v1(s->index, path.p, path.n, result);
    *matched = status == OS_GLOB_OK;
    if (status == OS_GLOB_OK) return true;
    if (status == OS_GLOB_NO_MATCH) {
        msg(s, "No wildcard match; keeping literal: ");
        print_span(s, path);
        put(s, "\n");
        return true;
    }
    msg(s, status == OS_GLOB_OVERFLOW ? "Wildcard result is too large. Nothing was run.\n"
                                     : "Unable to expand wildcard. Nothing was run.\n");
    return false;
}

static bool run_file(struct os_shell *s, const struct buffer *line, unsigned lang,
                     output_fn emit, void *ctx) {
    if (line->overflow) {
        msg(s, "Expanded command is too long. Nothing was run.\n");
        return false;
    }
    return os_shell_files_command_v1(s->index, line->text, line->used, lang, emit, ctx);
}

static void remove_line(struct buffer *b, const struct os_shell_remove_v1 *r, const char *p) {
    literal(b, "rm");
    if (r->recursive || r->force) {
        literal(b, " -");
        if (r->recursive) literal(b, "r");
        if (r->force) literal(b, "f");
    }
    literal(b, " -- ");
    literal(b, p);
}

static const char *egg_text(unsigned lang, const char *en, const char *cn, const char *tw) {
    return lang == OS_LANG_ZH_CN ? cn : lang == OS_LANG_ZH_TW ? tw : en;
}

static void egg_note(struct os_shell *s, unsigned lang,
                     const char *en, const char *cn, const char *tw) {
    put(s, egg_text(lang, en, cn, tw));
}

static bool can_clear_root(void) {
    for (unsigned tty = 0; tty < OS_CONSOLE_COUNT; ++tty) {
        struct buffer cwd = {0};
        if (os_shell_files_editing_v1(tty) ||
            !os_shell_files_write_cwd_v1(tty, append, &cwd) ||
            cwd.overflow || cwd.used != 1 || cwd.text[0] != '/') return false;
    }
    return true;
}

struct root_scan { char first[OS_TTY_LINE_MAX]; unsigned count; bool invalid; };

static void root_entry(void *ctx, const char *name, size_t len, bool directory, bool folded_name) {
    (void)directory; (void)folded_name;
    struct root_scan *scan = ctx;
    if (scan->invalid) return;
    if (!name || !len || len >= sizeof scan->first ||
        same((struct span){name, len}, ".") || same((struct span){name, len}, "..") ||
        scan->count == 32) { scan->invalid = true; return; }
    for (size_t i = 0; i < len; ++i) {
        if (name[i] <= ' ' || name[i] > '~' || name[i] == '/') {
            scan->invalid = true; return;
        }
        if (!scan->count) scan->first[i] = name[i];
    }
    ++scan->count;
}

static bool read_root(struct os_shell *s, struct root_scan *scan) {
    *scan = (struct root_scan){0};
    return os_shell_files_read_dir_v1(s->index, "/", 1, root_entry, scan) && !scan->invalid;
}

static bool clear_root(struct os_shell *s, unsigned lang, output_fn emit, void *ctx) {
    struct root_scan scan;
    if (!read_root(s, &scan)) return false;
    struct os_shell_remove_v1 *r = &s->remove;
    r->recursive = true; r->force = false;
    while (scan.count) {
        const unsigned previous = scan.count;
        struct buffer line = {0};
        literal(&line, "rm -r -- /");
        literal(&line, scan.first);
        /* The old command ABI reports dispatch, not operation success.
         * Verify the directory changed before starting another deletion. */
        if (!run_file(s, &line, lang, emit, ctx) || !read_root(s, &scan) ||
            scan.count != previous - 1) return false;
    }
    return true;
}

static void runaway_prompt(struct os_shell *s, unsigned lang) {
    const struct os_shell_remove_v1 *r = &s->remove;
    put(s, "["); decimal(s, r->phase); put(s, "/3] ");
    if (r->persistent) {
        egg_note(s, lang, "Permanently delete every file on the mounted FAT32 DATA volume (/). ",
                         "永久删除当前 FAT32 DATA 分区（/）的全部文件。",
                         "永久刪除目前 FAT32 DATA 分割區（/）的全部檔案。");
    } else {
        egg_note(s, lang, "Delete every file in RAMFS (/). No disk will be touched. ",
                         "清空 RAMFS（/），不写入硬盘。",
                         "清空 RAMFS（/），不寫入硬碟。");
    }
    egg_note(s, lang, "\nType y then Enter to continue; any other input cancels: ",
                     "\n输入 y 再按 Enter 继续，其他输入取消：",
                     "\n輸入 y 並按 Enter 繼續，其他輸入取消：");
}

static void command_runaway(struct os_shell *s, unsigned lang) {
    if (!can_clear_root()) {
        egg_note(s, lang, "Close editors and return both TTYs to / first. Nothing was deleted.\n",
                         "请退出编辑，并在两个终端返回 /。没有删除任何文件。\n",
                         "請退出編輯，並在兩個終端返回 /。沒有刪除任何檔案。\n");
        return;
    }
    struct root_scan scan;
    if (!read_root(s, &scan)) {
        egg_note(s, lang, "Could not safely read /. Nothing was deleted.\n",
                         "无法安全读取 /。没有删除任何文件。\n",
                         "無法安全讀取 /。沒有刪除任何檔案。\n");
        return;
    }
    if (!os_tty_confirm_y_v1(&s->device)) {
        msg(s, "TTY busy: settings unchanged.\n");
        return;
    }
    struct os_shell_remove_v1 *r = &s->remove;
    r->runaway = true;
    r->typed_y = false;
    r->persistent = os_shell_files_persistent_v1();
    r->phase = 1;
    runaway_prompt(s, lang);
}

static void runaway_event(struct os_shell *s, int event, unsigned lang, output_fn emit, void *ctx) {
    struct os_shell_remove_v1 *r = &s->remove;
    if (event == OS_TTY_CONFIRM_Y && !r->typed_y) {
        r->typed_y = true;
        put(s, "y");
        return;
    }
    const bool accepted = event == OS_TTY_MENU_ENTER && r->typed_y;
    put(s, "\n");
    if (accepted && r->phase < 3 && os_tty_confirm_y_v1(&s->device)) {
        r->typed_y = false;
        ++r->phase;
        runaway_prompt(s, lang);
        return;
    }
    const bool confirmed = accepted && r->phase == 3;
    r->phase = 0;
    r->runaway = r->typed_y = false;
    const bool closed = os_tty_menu_v1(&s->device, false);
    if (!confirmed || !closed || os_shell_files_persistent_v1() != r->persistent || !can_clear_root()) {
        egg_note(s, lang, "Runaway canceled. Nothing was deleted.\n",
                         "清空取消。没有删除任何文件。\n",
                         "清空取消。沒有刪除任何檔案。\n");
    } else if (!clear_root(s, lang, emit, ctx)) {
        egg_note(s, lang, "Deletion stopped. Some files may already be gone. Check the volume.\n",
                         "删除已停止。部分文件可能已删除，请检查当前文件系统。\n",
                         "刪除已停止。部分檔案可能已刪除，請檢查目前的檔案系統。\n");
    } else {
        egg_note(s, lang, "Runaway complete. The files are gone; the OS stayed behind.\n",
                         "清空完成。文件已删除，系统还在。\n",
                         "清空完成。檔案已刪除，系統還在。\n");
    }
}

/* GNU-compatible option policy is implemented in the Shell. Globs are
 * expanded once, before deletion, and expanded names are never reparsed
 * as options. The provider owns all filesystem mutations. */

static bool path_structural(const char *path) {
    const char *last = path;
    for (const char *p = path; *p; ++p) if (*p == '/') last = p + 1;
    size_t n = length(last);
    return (n == 1 && last[0] == '.') ||
           (n == 2 && last[0] == '.' && last[1] == '.');
}

/* Identity of / in the current single-root Stage 2 namespace. This does
 * not rewrite a target supplied to the filesystem. */
static bool root_target(struct os_shell *s, const char *path) {
    unsigned depth = 0;
    if (*path != '/') {
        struct buffer cwd = {0};
        if (!os_shell_files_write_cwd_v1(s->index, append, &cwd) || cwd.overflow)
            return false;
        for (size_t i = 0; i < cwd.used; ++i)
            if (cwd.text[i] == '/' && cwd.text[i + 1] && cwd.text[i + 1] != '/')
                ++depth;
    }
    for (const char *p = path; *p;) {
        while (*p == '/') ++p;
        if (!*p) break;
        const char *part = p;
        while (*p && *p != '/') ++p;
        size_t n = (size_t)(p - part);
        if (n == 1 && part[0] == '.') continue;
        if (n == 2 && part[0] == '.' && part[1] == '.') {
            if (depth) --depth;
        } else {
            ++depth;
        }
    }
    return depth == 0;
}

static bool remove_target(struct os_shell *s, const char *path, unsigned lang,
                          output_fn emit, void *ctx) {
    struct os_shell_remove_v1 *r = &s->remove;
    if (path_structural(path)) {
        msg(s, "rm: refusing to remove '.' or '..' directory\n");
        return false;
    }
    if (root_target(s, path)) {
        if (r->preserve_root) {
            msg(s, "rm: it is dangerous to operate recursively on '/'\n");
            msg(s, "rm: use --no-preserve-root to override this failsafe\n");
            return false;
        }
        if (!r->recursive) {
            msg(s, "rm: cannot remove '/': Is a directory\n");
            return false;
        }
        if (!can_clear_root()) {
            msg(s, "rm: cannot remove '/': another terminal uses the volume\n");
            return false;
        }
        if (!clear_root(s, lang, emit, ctx)) {
            msg(s, "rm: failed to remove all root entries; partial deletion is possible\n");
            return false;
        }
        if (r->verbose) msg(s, "removed contents of directory '/'\n");
        return true;
    }
    unsigned result = os_shell_files_remove_path_v1(
        s->index, path, length(path), r->recursive, r->force, r->directory,
        lang, emit, ctx);
    if (result == 1 && r->verbose) {
        put(s, "removed '"); put(s, path); put(s, "'\n");
    }
    if (!result) {
        msg(s, "rm: failed to remove '"); put(s, path); put(s, "'\n");
    }
    return result != 0;
}

static void rm_continue(struct os_shell *s, unsigned lang, output_fn emit, void *ctx) {
    struct os_shell_remove_v1 *r = &s->remove;
    while (r->next < r->targets.count) {
        if (r->interactive == 1 || r->interactive == 2) {
            if (!os_tty_confirm_y_v1(&s->device)) {
                msg(s, "rm: unable to request confirmation\n");
                r->failed = true;
                break;
            }
            r->phase = r->interactive == 1 ? 1 : 2;
            r->typed_y = false;
            if (r->phase == 1) msg(s, "rm: remove all selected files? y + Enter: ");
            else {
                msg(s, "rm: remove '");
                put(s, r->targets.paths[r->next]);
                put(s, "'? y + Enter: ");
            }
            return;
        }
        if (!remove_target(s, r->targets.paths[r->next], lang, emit, ctx))
            r->failed = true;
        ++r->next;
    }
    r->phase = 0;
    r->targets.count = 0;
    (void)os_tty_menu_v1(&s->device, false);
}

void os_shell_remove_event_v1(struct os_shell *s, int event, unsigned lang,
                             output_fn emit, void *ctx) {
    struct os_shell_remove_v1 *r = &s->remove;
    if (r->runaway) {
        runaway_event(s, event, lang, emit, ctx);
        return;
    }
    if (event == OS_TTY_CONFIRM_Y && !r->typed_y) {
        r->typed_y = true;
        put(s, "y");
        return;
    }
    const bool accepted = event == OS_TTY_MENU_ENTER && r->typed_y;
    const unsigned phase = r->phase;
    r->phase = 0;
    r->typed_y = false;
    put(s, "\n");
    if (phase == 1) {
        if (accepted) r->interactive = 0;
        else r->next = r->targets.count;
    } else if (phase == 2) {
        if (accepted && !remove_target(s, r->targets.paths[r->next], lang, emit, ctx))
            r->failed = true;
        ++r->next;
    }
    rm_continue(s, lang, emit, ctx);
}

static void command_rm(struct os_shell *s, const char *args, unsigned lang,
                       output_fn emit, void *ctx) {
    struct os_shell_remove_v1 *r = &s->remove;
    r->targets.count = r->next = r->interactive = 0;
    r->recursive = r->force = r->directory = r->verbose = r->failed = false;
    r->one_file_system = false;
    r->preserve_root = true;
    r->typed_y = r->runaway = false;
    bool options = true, operand = false;
    static struct os_glob_v1 expanded;
    for (struct span a = word(&args); a.n; a = word(&args)) {
        if (options && same(a, "--")) { options = false; continue; }
        if (options && a.n > 1 && a.p[0] == '-') {
            if (same(a, "--help")) {
                put(s, "Usage: rm [OPTION]... [FILE]...\n");
                put(s, "-f -i -I -r -R -d -v --interactive=WHEN\n");
                put(s, "--preserve-root --no-preserve-root --one-file-system --\n");
                return;
            }
            if (same(a, "--version")) {
                put(s, "MeridianOS rm (GNU-compatible Stage 2 subset)\n");
                return;
            }
            if (same(a, "--no-preserve-root")) { r->preserve_root = false; continue; }
            if (same(a, "--preserve-root") || same(a, "--preserve-root=all")) {
                r->preserve_root = true; continue;
            }
            if (same(a, "--one-file-system")) { r->one_file_system = true; continue; }
            if (same(a, "--interactive") || same(a, "--interactive=always")) {
                r->interactive = 2; r->force = false; continue;
            }
            if (same(a, "--interactive=once")) {
                r->interactive = 1; r->force = false; continue;
            }
            if (same(a, "--interactive=never")) {
                r->interactive = 0; continue;
            }
            if (a.n >= 2 && a.p[1] == '-') goto usage;
            for (size_t i = 1; i < a.n; ++i) {
                switch (a.p[i]) {
                case 'r': case 'R': r->recursive = true; break;
                case 'd': r->directory = true; break;
                case 'v': r->verbose = true; break;
                case 'f': r->force = true; r->interactive = 0; break;
                case 'i': r->interactive = 2; r->force = false; break;
                case 'I': r->interactive = 1; r->force = false; break;
                default: goto usage;
                }
            }
            continue;
        }
        operand = true;
        enum os_glob_result_v1 status = os_shell_glob_expand_v1(
            s->index, a.p, a.n, &expanded);
        if (status != OS_GLOB_OK && status != OS_GLOB_NO_MATCH) {
            msg(s, status == OS_GLOB_OVERFLOW ?
                "rm: too many wildcard matches; nothing removed\n" :
                "rm: unable to expand pathname; nothing removed\n");
            return;
        }
        if (status == OS_GLOB_NO_MATCH && r->force) continue;
        for (unsigned i = 0; i < expanded.count; ++i) {
            if (r->targets.count == OS_GLOB_LIMIT) {
                msg(s, "rm: too many operands; nothing removed\n");
                return;
            }
            const char *p = expanded.paths[i];
            size_t n = length(p);
            if (path_structural(p)) {
                msg(s, "rm: refusing to remove '.' or '..' directory\n");
                return;
            }
            if (n >= OS_TTY_LINE_MAX) {
                msg(s, "rm: pathname too long; nothing removed\n");
                return;
            }
            for (size_t j = 0; j <= n; ++j)
                r->targets.paths[r->targets.count][j] = p[j];
            ++r->targets.count;
        }
    }
    if (!operand && !r->force) goto usage;
    if (r->interactive == 1 && r->targets.count <= 3 && !r->recursive)
        r->interactive = 0;
    rm_continue(s, lang, emit, ctx);
    return;
usage:
    msg(s, "Usage: rm [-fIirdRv] [--no-preserve-root] [--] FILE...\n");
}
bool os_shell_file_commands_v1(struct os_shell *s, const char *line, unsigned lang,
                               output_fn emit, void *ctx) {
    if (!os_shell_files_ready_v1()) return false;
    const char *tail = line;
    const struct span command = word(&tail);
    if (same(command, "runaway")) {
        if (word(&tail).n) put(s, "Usage: runaway\n");
        else command_runaway(s, lang);
        return true;
    }
    if (same(command, "rm")) { command_rm(s, tail, lang, emit, ctx); return true; }
    const bool multiple = same(command, "ls") || same(command, "cat");
    const bool pair = same(command, "cp") || same(command, "mv");
    const bool body = same(command, "write");
    if (!multiple && !pair && !body && !same(command, "cd") && !same(command, "mkdir") &&
        !same(command, "touch") && !same(command, "edit")) return false;
    const struct span a = word(&tail);
    const struct span b = pair ? word(&tail) : (struct span){0};
    const bool pat_a = os_shell_glob_pattern_v1(a.p, a.n);
    const bool pat_b = os_shell_glob_pattern_v1(b.p, b.n);
    if (!pat_a && !pat_b) return false;
    if ((!body && word(&tail).n) || (pair && !b.n)) {
        msg(s, "Wildcard argument syntax is invalid. Nothing was run.\n");
        return true;
    }

    static struct os_glob_v1 left, right; /* No dispatch reentry. */
    bool matched;
    if (!expand(s, a, &left, &matched) || (pair && !expand(s, b, &right, &matched))) return true;
    if ((!multiple && left.count != 1) || (pair && right.count != 1)) {
        msg(s, "This command needs one match per path. Nothing was run.\n");
        return true;
    }
    for (unsigned i = 0; i < left.count; ++i) {
        struct buffer expanded = {0};
        append(&expanded, command.p, command.n);
        literal(&expanded, " ");
        literal(&expanded, left.paths[i]);
        if (pair) { literal(&expanded, " "); literal(&expanded, right.paths[0]); }
        if (body) literal(&expanded, tail);
        if (!run_file(s, &expanded, lang, emit, ctx)) break;
    }
    return true;
}
#endif
