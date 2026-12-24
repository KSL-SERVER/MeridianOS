#include <os/shell.h>
#if OS_SHELL_RAMFS || OS_SHELL_FAT32
#include <os/shell_file_commands.h>
#include <os/shell_files.h>
#include <os/console.h>
#include <os/locale.h>
#include "shell_output.h"
#ifdef OS_LIVE_RESOURCE_READ_V1
#include "../resources/live.h"
#endif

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

/*
 * Stage 2 GNU-style rm. The single selected RAMFS/FAT32 volume is the
 * complete namespace at this stage. Multi-mount device boundaries, POSIX
 * status codes, symlinks and user permissions are reserved for S3-VFS/USER.
 * Recursive -i and -v are walked here, not reported as a successful
 * top-level unlink. Never call another FS operation from a directory
 * enumeration callback.
 */
enum { RM_PROMPT_ONCE = 1, RM_PROMPT_DELETE = 2, RM_PROMPT_DESCEND = 3 };

static bool last_dot_component(const char *path) {
    size_t end = length(path);
    while (end && path[end - 1] == '/') --end;
    size_t start = end;
    while (start && path[start - 1] != '/') --start;
    size_t n = end - start;
    return (n == 1 && path[start] == '.') ||
           (n == 2 && path[start] == '.' && path[start + 1] == '.');
}

/* Only an actual slash-only pathname is the root operand. Resolving
 * "missing/.." lexically would be unsafe: the filesystem must validate
 * every intermediate component, not the Shell's string arithmetic. */
static bool root_operand(const char *path) {
    if (*path != '/') return false;
    while (*path == '/') ++path;
    return *path == 0;
}

/* Retained filesystem-integrity constraint, not a confirmation UI.
 * An active editor or terminal CWD within a removed tree cannot be
 * invalidated by a root-wide deletion. */
static bool root_available(void) {
    for (unsigned tty = 0; tty < OS_CONSOLE_COUNT; ++tty) {
        struct buffer cwd = {0};
        if (os_shell_files_editing_v1(tty) ||
            !os_shell_files_write_cwd_v1(tty, append, &cwd) ||
            cwd.overflow || cwd.used != 1 || cwd.text[0] != '/') return false;
    }
    return true;
}

struct rm_child {
    unsigned cursor, seen;
    size_t len;
    bool found, invalid;
    char name[OS_TTY_LINE_MAX];
};

static void rm_collect(void *context, const char *name, size_t len,
                       bool directory, bool folded_name) {
    (void)directory;
    (void)folded_name;
    struct rm_child *c = context;
    if (c->invalid) return;
    if (!name || !len || len >= sizeof c->name) { c->invalid = true; return; }
    if ((len == 1 && name[0] == '.') ||
        (len == 2 && name[0] == '.' && name[1] == '.')) return;
    for (size_t i = 0; i < len; ++i) {
        if (name[i] <= ' ' || name[i] > '~' || name[i] == '/') {
            c->invalid = true; return;
        }
    }
    if (c->seen++ != c->cursor || c->found) return;
    for (size_t i = 0; i < len; ++i) c->name[i] = name[i];
    c->name[len] = 0;
    c->len = len;
    c->found = true;
}

static void rm_pop(struct os_shell_remove_v1 *r, bool removed) {
    if (!r->depth) return;
    --r->depth;
    if (!r->depth) {
        ++r->next;
        r->root_current = false;
        r->path[0] = 0;
    } else {
        struct os_shell_rm_frame_v1 *parent = &r->frames[r->depth - 1];
        r->path[parent->length] = 0;
        /* A declined/failed child remains in the directory. Skip that
         * unchanged slot; a removed child shifts the next live entry
         * into the same enumeration position. */
        if (!removed) ++parent->cursor;
    }
}

static void rm_abort(struct os_shell_remove_v1 *r) {
    r->failed = true;
    r->depth = 0;
    r->next = r->targets.count;
    r->phase = 0;
}

static bool rm_prompt(struct os_shell *s, unsigned phase, const char *verb) {
    struct os_shell_remove_v1 *r = &s->remove;
    if (!os_tty_confirm_y_v1(&s->device)) {
        msg(s, "rm: unable to request TTY confirmation; operation stopped\n");
        rm_abort(r);
        return false;
    }
    r->phase = phase;
    r->typed_y = false;
    put(s, "rm: "); put(s, verb); put(s, " '");
    put(s, r->path); put(s, "'? y + Enter: ");
    return true;
}

/* Returns whether the existing entry was removed or already absent under
 * -f. A zero provider result is an error, not a successful verbose event. */
static bool rm_delete(struct os_shell *s, unsigned lang, output_fn emit,
                      void *ctx, bool recursive, bool directory) {
    struct os_shell_remove_v1 *r = &s->remove;
    unsigned result = os_shell_files_remove_path_v1(
        s->index, r->path, length(r->path), recursive, r->force,
        directory, lang, emit, ctx);
    if (result == 1 && r->verbose) {
        put(s, "removed '"); put(s, r->path); put(s, "'\n");
    }
    if (!result) {
        msg(s, "rm: failed to remove '"); put(s, r->path); put(s, "'\n");
        r->failed = true;
    }
    return result != 0;
}

/* For -r -i/-v, descend one entry at a time so each removal can be
 * prompted/reported. The provider is only asked to remove single entries
 * at the leaves, and must refuse nonempty directories or busy entries.
 * Its own recursive operation is used only for the silent fast path. */
static void rm_continue(struct os_shell *s, unsigned lang, output_fn emit, void *ctx) {
    struct os_shell_remove_v1 *r = &s->remove;
    while (r->next < r->targets.count || r->depth) {
        if (r->interactive == 1) {
            if (!os_tty_confirm_y_v1(&s->device)) {
                msg(s, "rm: unable to request TTY confirmation; operation stopped\n");
                rm_abort(r);
                break;
            }
            r->phase = RM_PROMPT_ONCE;
            r->typed_y = false;
            msg(s, "rm: remove selected operands recursively or in bulk? y + Enter: ");
            return;
        }
        if (!r->depth) {
            const char *operand = r->targets.paths[r->next];
            if (last_dot_component(operand)) {
                msg(s, "rm: refusing to remove '.' or '..' directory\n");
                r->failed = true;
                ++r->next;
                continue;
            }
            bool is_root = root_operand(operand);
            if (is_root) {
                if (!r->recursive) {
                    msg(s, "rm: cannot remove '/': Is a directory\n");
                    r->failed = true;
                    ++r->next;
                    continue;
                }
                if (r->preserve_root) {
                    msg(s, "rm: it is dangerous to operate recursively on '/'\n");
                    msg(s, "rm: use --no-preserve-root to override this failsafe\n");
                    r->failed = true;
                    ++r->next;
                    continue;
                }
                if (!root_available()) {
                    msg(s, "rm: cannot clear '/': an editor or terminal uses the volume\n");
                    r->failed = true;
                    ++r->next;
                    continue;
                }
            }
            size_t n = length(operand);
            if (!n || n >= sizeof r->path) {
                msg(s, "rm: pathname too long\n");
                r->failed = true;
                ++r->next;
                continue;
            }
            for (size_t i = 0; i <= n; ++i) r->path[i] = operand[i];
            r->frames[0] = (struct os_shell_rm_frame_v1){ .length = (unsigned)n };
            r->root_current = is_root;
            r->depth = 1;
        }
        /* Recursive traversal is needed for per-entry -i/-v or root clear.
         * On the plain path the provider can validate/delete atomically. */
        bool walk = r->recursive &&
                    (r->interactive == 2 || r->verbose || r->root_current);
        if (!walk) {
            if (r->interactive == 2) {
                (void)rm_prompt(s, RM_PROMPT_DELETE, "remove");
                return;
            }
            bool done = rm_delete(s, lang, emit, ctx, r->recursive, r->directory);
            rm_pop(r, done);
            continue;
        }
        struct os_shell_rm_frame_v1 *frame = &r->frames[r->depth - 1];
        struct rm_child child = { .cursor = frame->cursor };
        bool is_directory = os_shell_files_read_dir_v1(
            s->index, r->path, length(r->path), rm_collect, &child);
        if (child.invalid) {
            msg(s, "rm: invalid directory entry; traversal stopped for '");
            put(s, r->path); put(s, "'\n");
            r->failed = true;
            rm_pop(r, false);
            continue;
        }
        if (is_directory && !frame->entered) {
            frame->entered = true;
            if (child.found && r->interactive == 2) {
                (void)rm_prompt(s, RM_PROMPT_DESCEND, "descend into directory");
                return;
            }
        }
        if (is_directory && child.found) {
            unsigned parent_length = frame->length;
            unsigned slash = parent_length && r->path[parent_length - 1] != '/' ? 1 : 0;
            if (r->depth == OS_RM_DEPTH_MAX ||
                parent_length + slash + child.len >= sizeof r->path) {
                msg(s, "rm: directory depth or pathname limit reached for '");
                put(s, r->path); put(s, "'\n");
                r->failed = true;
                rm_pop(r, false);
                continue;
            }
            if (slash) r->path[parent_length] = '/';
            for (size_t i = 0; i < child.len; ++i)
                r->path[parent_length + slash + i] = child.name[i];
            unsigned len = parent_length + slash + (unsigned)child.len;
            r->path[len] = 0;
            r->frames[r->depth] = (struct os_shell_rm_frame_v1){ .length = len };
            ++r->depth;
            continue;
        }
        if (r->root_current && r->depth == 1 && is_directory) {
            /* The Stage 2 mounted volume root is an internal sentinel and
             * cannot be unlinked. --no-preserve-root allows clearing its
             * contents without pretending to remove the mount itself. */
            rm_pop(r, true);
            continue;
        }
        if (r->interactive == 2) {
            (void)rm_prompt(s, RM_PROMPT_DELETE, is_directory ?
                           "remove directory" : "remove");
            return;
        }
        /* A failed directory enumeration is treated as a non-directory
         * single-file attempt, never a recursive provider unlink. This
         * avoids bypassing -i/-v on unreadable subtrees. */
        bool done = rm_delete(s, lang, emit, ctx, false, is_directory);
        rm_pop(r, done);
    }
    r->phase = 0;
    r->depth = 0;
    r->targets.count = 0;
    (void)os_tty_menu_v1(&s->device, false);
}

void os_shell_remove_event_v1(struct os_shell *s, int event, unsigned lang,
                              output_fn emit, void *ctx) {
    struct os_shell_remove_v1 *r = &s->remove;
    /* A real interrupt or lost TTY focus cancels the entire transaction,
     * not merely the current operand. */
    if (event == OS_TTY_INTR || event == OS_TTY_MENU_BACK ||
        event == OS_TTY_MENU_RESUME) {
        put(s, "\nrm: interrupted; remaining operands were not processed\n");
        r->depth = 0;
        r->next = r->targets.count;
        r->phase = 0;
        r->typed_y = false;
        rm_continue(s, lang, emit, ctx);
        return;
    }
    if (event == OS_TTY_CONFIRM_Y && !r->typed_y) {
        r->typed_y = true;
        put(s, "y");
        return;
    }
    const bool accepted = event == OS_TTY_MENU_ENTER && r->typed_y;
    unsigned phase = r->phase;
    r->phase = 0;
    r->typed_y = false;
    put(s, "\n");
    if (phase == RM_PROMPT_ONCE) {
        if (accepted) r->interactive = 0;
        else { r->depth = 0; r->next = r->targets.count; }
    } else if (phase == RM_PROMPT_DESCEND) {
        if (!accepted) rm_pop(r, false);
    } else if (phase == RM_PROMPT_DELETE) {
        if (accepted) {
            /* For -i -r all descendants were individually processed.
             * Never bypass a declined entry by recursively removing its
             * parent in the provider. */
            bool walk = r->recursive &&
                        (r->interactive == 2 || r->verbose || r->root_current);
            bool dir = walk && os_shell_files_read_dir_v1(
                s->index, r->path, length(r->path), rm_collect,
                &(struct rm_child){0});
            bool done = rm_delete(s, lang, emit, ctx,
                                  walk ? false : r->recursive,
                                  dir || r->directory);
            rm_pop(r, done);
        } else rm_pop(r, false);
    } else {
        msg(s, "rm: invalid confirmation state; operation stopped\n");
        rm_abort(r);
    }
    rm_continue(s, lang, emit, ctx);
}

static void command_rm(struct os_shell *s, const char *args, unsigned lang,
                       output_fn emit, void *ctx) {
    struct os_shell_remove_v1 *r = &s->remove;
    /* Reset scalar state only. Clearing the complete 32-path transaction
     * would allocate/copy several KiB on the bounded kernel stack. */
    r->phase = r->next = r->interactive = r->depth = 0;
    r->recursive = r->force = r->directory = r->verbose = false;
    r->preserve_root = true;
    r->one_file_system = r->preserve_all_root = false;
    r->failed = r->typed_y = r->root_current = false;
    r->targets.count = 0;
    r->path[0] = 0;
    bool options = true, operand = false;
    static struct os_glob_v1 expanded; /* Console dispatch has no reentry. */
    for (struct span a = word(&args); a.n; a = word(&args)) {
        if (options && same(a, "--")) { options = false; continue; }
        if (options && a.n > 1 && a.p[0] == '-') {
            if (same(a, "--help")) {
                put(s, "Usage: rm [OPTION]... [FILE]...\n");
                put(s, "-f -i -I -r -R -d -v --interactive=WHEN\n");
                put(s, "--preserve-root[=all] --no-preserve-root --one-file-system --\n");
                return;
            }
            if (same(a, "--version")) {
                put(s, "MeridianOS rm (GNU-style single-volume Stage 2 subset)\n");
                return;
            }
            if (same(a, "--no-preserve-root")) {
                r->preserve_root = r->preserve_all_root = false; continue;
            }
            if (same(a, "--preserve-root")) {
                r->preserve_root = true; r->preserve_all_root = false; continue;
            }
            if (same(a, "--preserve-root=all")) {
                r->preserve_root = r->preserve_all_root = true; continue;
            }
            if (same(a, "--one-file-system")) { r->one_file_system = true; continue; }
            if (same(a, "--interactive") || same(a, "--interactive=always")) {
                r->interactive = 2; r->force = false; continue;
            }
            if (same(a, "--interactive=once")) {
                r->interactive = 1; r->force = false; continue;
            }
            if (same(a, "--interactive=never")) { r->interactive = 0; continue; }
            if (same(a, "--force")) {
                r->force = true; r->interactive = 0; continue;
            }
            if (same(a, "--recursive")) { r->recursive = true; continue; }
            if (same(a, "--dir")) { r->directory = true; continue; }
            if (same(a, "--verbose")) { r->verbose = true; continue; }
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
            if (last_dot_component(p)) {
                msg(s, "rm: refusing to remove '.' or '..' directory\n");
                return;
            }
            if (!n || n >= OS_TTY_LINE_MAX) {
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
    /* Single mounted filesystem only: both cross-device options are
     * vacuous in Stage 2. S3-VFS must replace this scope with real device
     * identity checks; never advertise full multi-mount compliance. */
    (void)r->one_file_system;
    (void)r->preserve_all_root;
    rm_continue(s, lang, emit, ctx);
    return;
usage:
    msg(s, "Usage: rm [-fIirdRv] [--no-preserve-root] [--] FILE...\n");
}

#ifdef OS_LIVE_RESOURCE_READ_V1
static bool resource_number(struct span token, uint32_t *out) {
    if (!token.n) return false;
    uint32_t value = 0;
    for (size_t i = 0; i < token.n; ++i) {
        unsigned digit = (unsigned char)token.p[i] - '0';
        if (digit > 9 || value > (UINT32_MAX - digit) / 10) return false;
        value = value * 10 + digit;
    }
    *out = value;
    return true;
}

/* A single operand named "--resource" is still a file. Only consume the
 * otherwise invalid multi-operand form, before wildcard expansion. */
static bool resource_cat(struct os_shell *s, const char *args, unsigned lang) {
    if (!same(word(&args), "--resource")) return false;
    struct span name = word(&args);
    if (!name.n) return false;
    enum os_live_entry_v1 entry = same(name, "FONT") ? OS_LIVE_FONT_V1 :
                                  same(name, "LANG") ? OS_LIVE_LANG_V1 : 0;
    uint32_t offset, count;
    if (!entry || !resource_number(word(&args), &offset) ||
        !resource_number(word(&args), &count) || !count || count > 256 || word(&args).n) {
        put(s, lang == OS_LANG_ZH_CN || lang == OS_LANG_ZH_TW ?
               "用法: cat --resource FONT|LANG 位置 1..256\n" :
               "Usage: cat --resource FONT|LANG OFFSET 1..256\n");
        return true;
    }
    /* Never send raw control bytes or split UTF-8 fragments to a terminal. */
    while (count) {
        uint8_t bytes[OS_LIVE_CHUNK_V1];
        char line[2 * OS_LIVE_CHUNK_V1 + 1];
        const unsigned want = count < sizeof bytes ? count : sizeof bytes;
        const int n = os_live_data_read_v1(entry, offset, bytes, want);
        if (n == OS_LIVE_UNAVAILABLE_V1) {
            put(s, lang == OS_LANG_ZH_CN ? "Live 资源不可用。\n" :
                   lang == OS_LANG_ZH_TW ? "Live 資源無法使用。\n" :
                                          "Live resource unavailable.\n");
            break;
        }
        if (n < 0 || (unsigned)n > want) {
            put(s, lang == OS_LANG_ZH_CN ? "位置无效。\n" :
                   lang == OS_LANG_ZH_TW ? "位置無效。\n" : "Invalid offset.\n");
            break;
        }
        if (n) {
            static const char hex[] = "0123456789abcdef";
            for (int i = 0; i < n; ++i) {
                line[2 * i] = hex[bytes[i] >> 4];
                line[2 * i + 1] = hex[bytes[i] & 15];
            }
            line[2 * n] = '\n';
            if (os_chardev_write(&s->device, line, 2 * n + 1) != 2 * n + 1) break;
        }
        if ((unsigned)n < want) { put(s, "EOF\n"); break; }
        offset += (unsigned)n; /* successful reads cannot exceed the 64 KiB file */
        count -= (unsigned)n;
    }
    return true;
}
#endif

bool os_shell_file_commands_v1(struct os_shell *s, const char *line, unsigned lang,
                               output_fn emit, void *ctx) {
    if (!os_shell_files_ready_v1()) return false;
    const char *tail = line;
    const struct span command = word(&tail);
    if (same(command, "rm")) { command_rm(s, tail, lang, emit, ctx); return true; }
#ifdef OS_LIVE_RESOURCE_READ_V1
    if (same(command, "cat") && resource_cat(s, tail, lang)) return true;
#endif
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
