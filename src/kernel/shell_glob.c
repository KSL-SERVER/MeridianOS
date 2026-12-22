#include <os/shell_glob.h>
#include <os/shell_modules.h>

#if OS_SHELL_RAMFS || OS_SHELL_FAT32
#include <os/shell_files.h>

bool os_shell_glob_pattern_v1(const char *path, size_t len) {
    if (!path || len >= OS_TTY_LINE_MAX) return false;
    for (size_t i = 0; i < len; ++i)
        if (path[i] == '*' || path[i] == '?') return true;
    return false;
}

static char letter(char c, bool fold) {
    return fold && c >= 'a' && c <= 'z' ? (char)(c - 'a' + 'A') : c;
}

/* Match one component. The most recent '*' grows one byte on mismatch;
 * no recursion or exponential exploration of alternative star lengths. */
static bool matches(const char *pattern, size_t n, const char *name, size_t len, bool fold) {
    size_t p = 0, i = 0, star = 0, retry = 0;
    while (i < len) {
        if (p < n && pattern[p] == '*') {
            star = ++p;
            retry = i;
        } else if (p < n && (pattern[p] == '?' || letter(pattern[p], fold) == letter(name[i], fold))) {
            ++p;
            ++i;
        } else if (star) {
            p = star;
            i = ++retry;
        } else {
            return false;
        }
    }
    while (p < n && pattern[p] == '*') ++p;
    return p == n;
}

static bool dot_path(const char *name, size_t len) {
    return (len == 1 || (len == 2 && name[1] == '.')) && name[0] == '.';
}

struct scan {
    struct os_glob_v1 *next;
    const char *prefix, *pattern;
    size_t base, length, slashes;
    enum os_glob_result_v1 status;
};

static void append(struct scan *s, const char *name, size_t len) {
    if (s->next->count == OS_GLOB_LIMIT || s->base + len + s->slashes >= OS_TTY_LINE_MAX) {
        s->status = OS_GLOB_OVERFLOW;
        return;
    }
    char *dst = s->next->paths[s->next->count++];
    for (size_t i = 0; i < s->base; ++i) *dst++ = s->prefix[i];
    for (size_t i = 0; i < len; ++i) *dst++ = name[i];
    for (size_t i = 0; i < s->slashes; ++i) *dst++ = '/';
    *dst = 0;
}

static void collect(void *context, const char *name, size_t len, bool dir, bool fold) {
    struct scan *s = context;
    if (s->status != OS_GLOB_OK) return;
    if (!name || !len || len >= OS_TTY_LINE_MAX) { s->status = OS_GLOB_ERROR; return; }
    for (size_t i = 0; i < len; ++i) {
        if (name[i] <= ' ' || name[i] > '~' || name[i] == '/') {
            s->status = OS_GLOB_ERROR;
            return;
        }
    }
    if ((s->slashes && !dir) || dot_path(name, len)) return;
    if (matches(s->pattern, s->length, name, len, fold)) append(s, name, len);
}

/* Walk one component at a time so even a wildcard in a directory prefix
 * never holds an iterator over a second FS call. Literal . and .. are
 * forwarded to the FS, not simplified (missing/.. must not become ".").
 * The console pump is synchronous; cap total scans as well as output. */
static enum os_glob_result_v1 expand(unsigned tty, const char *path, size_t len,
                                     struct os_glob_v1 *out) {
    struct os_glob_v1 scratch;
    struct os_glob_v1 *current = out, *next = &scratch;
    unsigned budget = 256;
    size_t start = 0;
    while (start < len && path[start] == '/') {
        current->paths[0][start] = '/';
        ++start;
    }
    current->paths[0][start] = 0;
    current->count = 1;
    while (start < len) {
        size_t end = start;
        while (end < len && path[end] != '/') ++end;
        size_t after = end;
        while (after < len && path[after] == '/') ++after;
        next->count = 0;
        struct scan s = {.next = next, .pattern = path + start,
                         .length = end - start, .slashes = after - end};
        for (unsigned i = 0; i < current->count; ++i) {
            s.prefix = current->paths[i];
            s.base = 0;
            while (s.prefix[s.base]) ++s.base;
            if (dot_path(s.pattern, s.length)) {
                append(&s, s.pattern, s.length);
            } else {
                if (!budget--) return OS_GLOB_OVERFLOW;
                if (!os_shell_files_read_dir_v1(tty, s.base ? s.prefix : ".",
                                                s.base ? s.base : 1, collect, &s))
                    return OS_GLOB_ERROR;
            }
            if (s.status != OS_GLOB_OK) return s.status;
        }
        if (!next->count) return OS_GLOB_NO_MATCH;
        next = current;
        current = s.next;
        start = after;
    }
    if (current != out) {
        out->count = current->count;
        for (unsigned i = 0; i < current->count; ++i) {
            size_t j = 0;
            do { out->paths[i][j] = current->paths[i][j]; } while (current->paths[i][j++]);
        }
    }
    return OS_GLOB_OK;
}

enum os_glob_result_v1 os_shell_glob_expand_v1(unsigned tty, const char *path,
                                             size_t len, struct os_glob_v1 *out) {
    if (!out) return OS_GLOB_ERROR;
    out->count = 0;
    if (!path || !len) return OS_GLOB_ERROR;
    if (len >= OS_TTY_LINE_MAX) return OS_GLOB_OVERFLOW;
    for (size_t i = 0; i < len; ++i)
        if (path[i] <= ' ' || path[i] > '~') return OS_GLOB_ERROR;
    enum os_glob_result_v1 status = OS_GLOB_OK;
    if (os_shell_glob_pattern_v1(path, len)) {
        status = expand(tty, path, len, out);
        if (status == OS_GLOB_OK) return status;
        out->count = 0;
        if (status != OS_GLOB_NO_MATCH) return status;
    }
    for (size_t i = 0; i < len; ++i) out->paths[0][i] = path[i];
    out->paths[0][len] = 0;
    out->count = 1;
    return status;
}
#endif
