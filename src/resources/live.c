/* The loader owns a transient source. The existing PE reservation owns
 * the snapshot and all returned pointers for the life of this Live boot. */
#include "live.h"
#include <os/log.h>
#include <os/shell_modules.h>
#include "../kernel/shell_glyphs.h"
#include "../kernel/locale_catalog.h"
#include <mrd_header_v1.inc>

#define COUNT(a) (sizeof(a) / sizeof *(a))
enum { PREFIX = 64, FONT = 21386, STRINGS = PREFIX + FONT };
_Static_assert(sizeof expected_header == PREFIX && sizeof shell_font == FONT, "RSC v1 tables");
_Static_assert(MRD_DATA_BYTES > STRINGS && MRD_DATA_BYTES <= 65536, "RSC v1 size");

/* Private BSS, not file-backed PE data. Only the loader writes this, once,
 * before the scheduler or any consumer is started. Fixed build sizes only;
 * no length, position or pointer from a file determines an access. */
static struct live_snapshot {
    uint8_t header[PREFIX];
    char license[4250];
    struct shell_glyph glyphs[504];
    char strings[MRD_DATA_BYTES - STRINGS];
} snapshot;
_Static_assert(offsetof(struct live_snapshot, glyphs) == PREFIX + 4250 &&
               offsetof(struct live_snapshot, strings) == STRINGS, "RSC v1 packed glyphs");
static struct message translated[COUNT(messages)];
static enum { UNSEEN, BUILTIN, PRELOADED } source_kind;

size_t os_live_data_size_v1(void) { return MRD_DATA_BYTES; }

static bool match(unsigned char const *a, unsigned char const *b, size_t bytes) {
    for (size_t i = 0; i < bytes; ++i) if (a[i] != b[i]) return false;
    return true;
}

/* Compare through the trusted NUL, not strlen() on untrusted input. */
static const char *take(size_t *offset, const char *trusted) {
    const size_t first = *offset;
    do {
        if (*offset >= sizeof snapshot.strings ||
            snapshot.strings[(*offset)++] != *trusted) return NULL;
    } while (*trusted++);
    return snapshot.strings + first;
}

static const char *mismatch(void) {
    /* The offline verifier pins every byte of this build's v1 header
     * (including lengths, version, counts and cksums), font and messages.
     * Neither unchecked bytes nor a checksum alone are ever sufficient. */
    if (!match(snapshot.header, expected_header, PREFIX)) return "header mismatch";
    if (!match((const uint8_t *)&snapshot + PREFIX, (const uint8_t *)&shell_font, FONT))
        return "font mismatch";
    size_t next = 0;
    for (size_t i = 0; i < COUNT(messages); ++i) {
        const struct message *m = &messages[i];
        struct message *t = &translated[i];
        if (!(t->english = take(&next, m->english)) ||
            !(t->simplified = take(&next, m->simplified)) ||
            !(t->traditional = take(&next, m->traditional))) return "language mismatch";
    }
    return next == sizeof snapshot.strings ? NULL : "language mismatch";
}

bool os_live_data_preload_v1(const uint8_t *source, size_t bytes) {
    if (source_kind != UNSEEN) return false;
    source_kind = BUILTIN;
    const char *why = source ? "size mismatch" : "unavailable";
    if (source && bytes == MRD_DATA_BYTES) {
        __builtin_memcpy(&snapshot, source, bytes);
        why = mismatch();
        if (!why) {
            source_kind = PRELOADED;
            os_log("RSC v1: media copy verified; font+locale bytes=");
            os_log_uint(bytes);
            os_log("\n");
            return true;
        }
        /* Legacy clears byte zero when it cannot hand off a usable copy.
         * A zero initial byte does not identify a particular read failure. */
        if (!snapshot.header[0]) why = "unavailable";
    }
    os_log("RSC v1: built-in fallback; no verified copy: ");
    os_log(why);
    os_log("\n");
    return false;
}

/* Report the table actually returned on first use, not just a successful
 * read. Latch before the ASCII-only diagnostic, so even a re-entered
 * renderer cannot recursively report it. No output goes into the TTY. */
static void report_first(bool *seen, const char *line) {
    if (source_kind != UNSEEN && !__atomic_load_n(seen, __ATOMIC_RELAXED) &&
        !__atomic_exchange_n(seen, true, __ATOMIC_RELAXED)) os_log(line);
}

const struct shell_glyph *os_live_glyphs_v1(size_t *count) {
    static bool seen;
    *count = COUNT(shell_font.glyphs);
    const struct shell_glyph *p = source_kind == PRELOADED ? snapshot.glyphs : shell_font.glyphs;
    report_first(&seen, p == snapshot.glyphs ? "RSC v1: glyphs=media\n" : "RSC v1: glyphs=builtin\n");
    return p;
}

const struct message *os_live_messages_v1(size_t *count) {
    static bool seen;
    *count = COUNT(messages);
    const struct message *p = source_kind == PRELOADED ? translated : messages;
    report_first(&seen, p == translated ? "RSC v1: messages=media\n" : "RSC v1: messages=builtin\n");
    return p;
}

#if OS_EXT4_RSC_CHECK
uint32_t os_live_rsc_verified_size_v1(void) {
    return source_kind == PRELOADED ? MRD_DATA_BYTES : 0;
}

bool os_live_rsc_matches_v1(uint32_t offset, const uint8_t *block, uint32_t bytes) {
    if (source_kind != PRELOADED || !block || !bytes || bytes > 4096 ||
        offset > MRD_DATA_BYTES || bytes > MRD_DATA_BYTES - offset) return false;
    return match((const uint8_t *)&snapshot + offset, block, bytes);
}
#endif

#ifdef OS_LIVE_RESOURCE_READ_V1
int os_live_data_read_v1(enum os_live_entry_v1 entry, uint32_t offset,
                         uint8_t *dst, size_t capacity) {
    if (!dst || !capacity || capacity > OS_LIVE_CHUNK_V1) return OS_LIVE_RANGE_V1;
    size_t first, length;
    switch (entry) {
    case OS_LIVE_FONT_V1: first = PREFIX; length = FONT; break; /* includes OFL */
    case OS_LIVE_LANG_V1: first = STRINGS; length = sizeof snapshot.strings; break;
    default: return OS_LIVE_RANGE_V1;
    }
    /* Failed preload may leave untrusted bytes in BSS. Don't expose those
     * or reconstruct a substitute file from the built-in TTY tables. */
    if (source_kind != PRELOADED) return OS_LIVE_UNAVAILABLE_V1;
    if (offset > length) return OS_LIVE_RANGE_V1;
    if (offset == length) return 0;
    if (capacity > length - offset) capacity = length - offset;
    __builtin_memcpy(dst, (const uint8_t *)&snapshot + first + offset, capacity);
    return (int)capacity;
}
#endif
