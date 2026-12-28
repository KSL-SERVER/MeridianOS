#include "shell.h"
#ifdef MRD_INSTALLED_COMMAND_IPC
#include "../args/receipt.h"
#endif
#include <meridian/bytes.h>
#include <meridian/decimal.h>

typedef struct msh_session_v1 Session;
typedef struct meridian_native_reply_v1 Reply;
typedef struct meridian_start_field_v1 Field;
typedef struct msh_stop_v1 Stop;

/* Private binding to the shared Rust lexer. Success gives argv only.
 * The target is a counted slice of the original line, not of argv. */
enum { PARSE_LIMIT = 3 };
struct target { uint32_t mode, offset, length; };
struct plan { uint32_t status, size; struct target target; };
_Static_assert(sizeof(struct plan) == 20 && offsetof(struct plan, target) == 8, "command v1");
_Static_assert(sizeof(struct msh_draft_v1) <= MERIDIAN_START_BYTES_V1 &&
               offsetof(struct msh_scratch_v1, words) == MERIDIAN_START_BYTES_V1 &&
               sizeof(struct msh_scratch_v1) == 2 * MERIDIAN_START_BYTES_V1, "workspace");
_Static_assert(offsetof(Session, editing) % _Alignof(Session) != 0, "use session tail padding");
_Static_assert(sizeof(struct meridian_native_entry_v1) == 64, "native entry v1");
extern struct plan msh_parse_status_v1(const uint8_t *, size_t, const Field *, size_t,
                                       struct msh_scratch_v1 *, uint32_t);

/* Share request construction across builtins so even the combined
 * foreground, IPC and query profile fits its four executable pages. */
__attribute__((noinline))
static Reply call(Session *s, uint32_t op, uint64_t a, uint64_t b, uint64_t c, uint64_t d)
{
    return s->ops.call(s->ops.context, meridian_native_request_v1(op, a, b, c, d));
}

/* Only walk a block already validated in full by the SDK. Both startup
 * and subsequent assignment store an argv-free block in session.env. */
static void fields(const uint8_t *block, size_t skip, Field *dst, size_t count)
{
    const uint8_t *p = block + 8;
    for (size_t i = 0; i < skip + count; ++i) {
        size_t n = p[0] | (size_t)p[1] << 8;
        if (i >= skip) dst[i - skip] = (Field){p + 2, n};
        p += n + 2;
    }
}

static int equal(Field f, const char *word, size_t n)
{
    return f.length == n && !meridian_memcmp_v1(f.data, word, n);
}
#define IS(f, word) equal((f), (word), sizeof(word) - 1)

static uint32_t start(Session *s, const struct msh_ops_v1 *ops,
                      const struct meridian_native_entry_v1 *entry, uint32_t bytes,
                      int streams_only)
{
    if (!s) return MSH_START_ENTRY_V1;
    meridian_memset_v1(s, 0, sizeof *s);
    if (!ops || !ops->call || !ops->report || bytes < sizeof *entry ||
        (streams_only && ((uintptr_t)entry & 15)) ||
        !meridian_native_entry_valid_v1(entry, bytes)) return MSH_START_ENTRY_V1;
    if (streams_only) {
        if (ops->image || ops->stage || ops->finish || ops->set_echo) return MSH_START_ENTRY_V1;
    } else if (!ops->image || !ops->stage || !ops->finish || !ops->set_echo) {
        return MSH_START_ENTRY_V1;
    }

    const uint8_t *block = (const uint8_t *)entry + sizeof *entry;
    const struct meridian_start_result_v1 first =
        meridian_start_arg_v1(block, bytes - sizeof *entry, 0);
    if (first.status || !first.length || !first.argc || first.argc > MERIDIAN_START_ARGS_V1 ||
        first.envc > MERIDIAN_START_VARS_V1) return MSH_START_ENTRY_V1;
    const struct meridian_native_handles_v1 *h = &entry->handles;
#ifndef MRD_INSTALLED_OUTPUT
    if (!h->input || !h->output || !h->error || (streams_only &&
        (h->input == h->output || h->input == h->error || h->send || h->recv)))
        return MSH_START_STREAMS_V1;
#else
    if (!h->input || !h->output || !h->error || (streams_only &&
        (h->input == h->output || h->input == h->error)) ||
        (streams_only == 1 && (h->send || h->recv))) return MSH_START_STREAMS_V1;
    int output = streams_only == 2 && (h->send || h->recv);
    if (output && (!h->send || !h->recv || h->send == h->recv ||
        h->send == h->input || h->send == h->output || h->send == h->error ||
        h->recv == h->input || h->recv == h->output || h->recv == h->error))
        return MSH_START_STREAMS_V1;
#endif
    /* Never start a session that could launch a child but could not wait
     * for it, close the image, or route the streams. Ignore future bits. */
    Reply info = ops->call(ops->context, meridian_native_request_v1(MERIDIAN_NATIVE_INFO_V1,
                                                                   0, 0, 0, 0));
    const uint64_t spawn = UINT64_C(1) << MERIDIAN_NATIVE_SPAWN_V1;
    const uint64_t wait = UINT64_C(1) << MERIDIAN_NATIVE_WAIT_V1;
    uint64_t required = (UINT64_C(1) << (MERIDIAN_NATIVE_WRITE_V1 + 1)) - 1;
    if (streams_only) required &= ~(spawn | wait | (UINT64_C(1) << MERIDIAN_NATIVE_CLOSE_V1));
#ifdef MRD_INSTALLED_OUTPUT
    if (output) required |= (UINT64_C(1) << MERIDIAN_NATIVE_SEND_V1) |
                            (UINT64_C(1) << MERIDIAN_NATIVE_RECV_V1) |
                            (UINT64_C(1) << MERIDIAN_NATIVE_CLOSE_V1);
#endif
    if (info.status || (info.value & required) != required ||
        ((info.value & spawn) && !(info.value & wait))) return MSH_START_ABI_V1;
    if (streams_only) {
        Reply pid = ops->call(ops->context, meridian_native_request_v1(MERIDIAN_NATIVE_PID_V1,
                                                                      0, 0, 0, 0));
        if (pid.status || pid.value != entry->pid) return MSH_START_PID_V1;
    }
    Field env[MERIDIAN_START_VARS_V1];
    fields(block, first.argc, env, first.envc);
    if (meridian_start_pack_v1(s->env, sizeof s->env, NULL, 0, env, first.envc).status)
        return MSH_START_ENTRY_V1;
    s->envc = first.envc;
    /* Only an explicit -i requests interactive input. Never infer this
     * from the streams, the budget, or a later echo-mode change. */
    if (first.argc > 1) {
        Field mode;
        fields(block, 1, &mode, 1);
        s->history.interactive = IS(mode, "-i");
    }
    s->ops = *ops;
    s->streams = entry->handles;
#ifdef MRD_INSTALLED_OUTPUT
    if (output) {
        s->ops.stage = msh_output_stage_v1;
        s->ops.finish = msh_output_finish_v1;
    }
#endif
    s->ready = 1;
    return MSH_START_OK_V1;
}

int msh_start_v1(Session *s, const struct msh_ops_v1 *ops,
                 const struct meridian_native_entry_v1 *entry, uint32_t bytes)
{
    return start(s, ops, entry, bytes, 0) == MSH_START_OK_V1;
}

uint32_t msh_start_streams_v1(Session *s, const struct msh_ops_v1 *ops,
                              const struct meridian_native_entry_v1 *entry, uint32_t bytes)
{
    return start(s, ops, entry, bytes, 1);
}

#ifdef MRD_INSTALLED_OUTPUT
uint32_t msh_start_output_v1(Session *s, const struct msh_ops_v1 *ops,
                             const struct meridian_native_entry_v1 *entry, uint32_t bytes)
{
    if (!ops || ops->context != s) return MSH_START_ENTRY_V1;
    return start(s, ops, entry, bytes, 2);
}
#endif

/* Share the error path so additional reply checks need no extra code page. */
__attribute__((noinline))
static void fail(Session *s, uint32_t code, uint32_t problem, uint64_t detail)
{
    s->command.code = code;
    s->command.problem = problem;
    s->command.detail = detail;
}

static size_t key_length(Field f)
{
    size_t n = 0;
    while (n < f.length && f.data[n] != '=') ++n;
    return n;
}

/* Only a literal NAME= prefix can be an assignment. Never reinterpret the
 * result of expanding an environment variable as assignment syntax. */
static int assignment(const Session *s)
{
    size_t i = 0;
    while (i < s->used && (s->line[i] == ' ' || s->line[i] == '\t')) ++i;
    const size_t start = i;
    for (; i < s->used; ++i) {
        uint8_t c = s->line[i];
        if (c == '=') return i > start;
        if (c != '_' && !(c >= 'a' && c <= 'z') && !(c >= 'A' && c <= 'Z') &&
            !(i > start && c >= '0' && c <= '9')) return 0;
    }
    return 0;
}

/* Build the replacement in disjoint scratch. A full table still permits
 * updates; invalid names and size errors leave the previous bytes intact. */
static void assign(Session *s, Field *env, size_t n, Field next)
{
    size_t key = key_length(next), pos = 0;
    if (key > MERIDIAN_START_NAME_V1) {
        fail(s, 2, MSH_LIMIT_V1, 0);
        return;
    }
    int replace = 0;
    for (; pos < n; ++pos) {
        size_t k = key_length(env[pos]);
        int cmp = meridian_memcmp_v1(env[pos].data, next.data, k < key ? k : key);
        if (cmp > 0 || (!cmp && k >= key)) {
            replace = !cmp && k == key;
            break;
        }
    }
    if (!replace) {
        if (n == MERIDIAN_START_VARS_V1) {
            fail(s, 2, MSH_LIMIT_V1, 0);
            return;
        }
        for (size_t i = n++; i > pos; --i) env[i] = env[i - 1];
    }
    env[pos] = next;
    struct meridian_start_pack_result_v1 r =
        meridian_start_pack_v1(s->parse.words, sizeof s->parse.words, NULL, 0, env, n);
    if (r.status) {
        fail(s, 2, MSH_LIMIT_V1, 0);
        return;
    }
    meridian_memcpy_v1(s->env, s->parse.words, r.size);
    meridian_memset_v1(s->env + r.size, 0, sizeof s->env - r.size);
    s->envc = (uint32_t)n;
}

/* Never treat a borrowed stream or another live handle as newly owned. */
static int fresh(const Session *s, uint64_t h)
{
    return h && h != s->streams.input && h != s->streams.output &&
           h != s->streams.error && h != s->streams.send && h != s->streams.recv &&
#ifdef MRD_INSTALLED_COMMAND_IPC
           h != s->command_image && h != s->mail_delegate && h != s->mail_inbox &&
#endif
           h != s->image;
}

static int redirect(Session *s, struct target t)
{
    if (!t.mode) return 1;
    if ((t.mode != MSH_REPLACE_V1 && t.mode != MSH_APPEND_V1) ||
        !t.length || t.offset > s->used || t.length > s->used - t.offset) {
        fail(s, 125, MSH_PROTOCOL_V1, 0);
        return 0;
    }
    if (!s->ops.stage) {
        fail(s, 1, MSH_OPEN_V1, MERIDIAN_NATIVE_UNAVAILABLE_V1);
        return 0;
    }
    Reply r = s->ops.stage(s->ops.context, s->line + t.offset, t.length, t.mode);
    if (r.status) fail(s, 1, MSH_OPEN_V1, r.status);
    else if (!fresh(s, r.value)) fail(s, 125, MSH_PROTOCOL_V1, 0);
    else s->writer = r.value;
    return s->writer != 0;
}

/* Only after matching a literal-only builtin or an echo control.
 * Before a parsed redirect their source must contain nothing but literal
 * lowercase words and separators: no quoting, escapes or expansion. */
static int literal_builtin(const Session *s)
{
    for (size_t i = 0; i < s->used; ++i) {
        uint8_t c = s->line[i];
        if (c == '>') break;
        if (c != ' ' && c != '\t' && (c < 'a' || c > 'z')) return 0;
    }
    return 1;
}

/* D-028 v1: only a defined nonzero status with no payload describes
 * an operation error. Check both full register values before reporting it. */
static int valid_error(Reply r)
{
    return r.status && r.status <= MERIDIAN_NATIVE_RETRY_V1 && !r.value;
}

static void write_output(Session *s, size_t n)
{
    const uint64_t out = s->writer ? s->writer : s->streams.output;
    const uint8_t *buf = s->parse.words;
    for (size_t pos = 0; pos < n;) {
        size_t size = n - pos;
        if (size > MERIDIAN_NATIVE_IO_BYTES_V1) size = MERIDIAN_NATIVE_IO_BYTES_V1;
        Reply r = call(s, MERIDIAN_NATIVE_WRITE_V1, out, (uintptr_t)(buf + pos),
                       size, MERIDIAN_NATIVE_FOREVER_V1);
        if (r.status || !r.value || r.value > size) {
            if (valid_error(r)) fail(s, 1, MSH_WRITE_V1, r.status);
            else fail(s, 125, MSH_PROTOCOL_V1, 0);
            return;
        }
        pos += r.value;
    }
}

/* Borrow the source line, never expanded argv, the environment or child
 * input. Leading space opts out. Do not retain a prefix of a long line. */
static void remember(Session *s)
{
    struct msh_history_v1 *h = &s->history;
    const uint32_t n = s->used;
    if (!h->interactive || h->muted || s->command.problem || !n ||
        n > MSH_HISTORY_BYTES_V1 || s->line[0] == ' ') return;
    for (size_t i = 0; i < n; ++i)
        if (s->line[i] < ' ' || s->line[i] > '~') return;

    struct msh_line_v1 *row = &h->rows[h->next];
    row->length = (uint8_t)n;
    /* Clear the evicted suffix even when the new line is shorter. */
    for (size_t i = 0; i < sizeof row->text; ++i)
        row->text[i] = i < n ? s->line[i] : 0;
    h->next = (h->next + 1) % MSH_HISTORY_ROWS_V1;
    if (h->count < MSH_HISTORY_ROWS_V1) ++h->count;
}

#ifdef MRD_INSTALLED_HOSTNAME
/* Only the immutable boot label of this deployed session. Do not
 * interpret argv or any shell variable as a configuration source. */
static void hostname(Session *s)
{
    _Static_assert(MERIDIAN_NATIVE_HOSTNAME_BYTES_V1 == 64 &&
                   sizeof s->parse.words >= MERIDIAN_NATIVE_HOSTNAME_BYTES_V1, "hostname v1");
    Reply r = call(s, MERIDIAN_NATIVE_INFO_V1, 0, 0, 0, 0);
    if (r.status || !(r.value & (UINT64_C(1) << MERIDIAN_NATIVE_HOSTNAME_V1)))
        goto unavailable;
    uint8_t *label = s->parse.words;
    for (unsigned i = 0; i < MERIDIAN_NATIVE_HOSTNAME_BYTES_V1 / 8; ++i) {
        r = call(s, MERIDIAN_NATIVE_HOSTNAME_V1, i, 0, 0, 0);
        if (r.status) goto unavailable;
        for (unsigned j = 0; j < 8; ++j) label[i * 8 + j] = (uint8_t)(r.value >> (8 * j));
    }
    /* Validate across word boundaries and reject truncation, empty
     * names and a nonzero tail. No output until all eight requests pass. */
    size_t n = 0;
    for (size_t i = 0; i < MERIDIAN_NATIVE_HOSTNAME_BYTES_V1; ++i) {
        uint8_t c = label[i];
        if (!c) continue;
        if (i != n || !((c >= 'a' && c <= 'z') || (c >= '0' && c <= '9') || c == '-'))
            goto malformed;
        ++n;
    }
    if (!n || n == MERIDIAN_NATIVE_HOSTNAME_BYTES_V1 || label[0] == '-' || label[n - 1] == '-')
        goto malformed;
    label[n++] = '\n';
    write_output(s, n);
    return;
malformed:
    fail(s, 125, MSH_PROTOCOL_V1, 0);
    return;
unavailable:
    fail(s, 1, MSH_HOSTNAME_V1, MERIDIAN_NATIVE_UNAVAILABLE_V1);
}
#endif

#ifdef MRD_INSTALLED_MONOTONIC
/* Sample once, before opening any output. The nominal tick rate in
 * the entry record is not a clock; zero elapsed nanoseconds is valid. */
static void uptime(Session *s, struct target t)
{
    struct meridian_native_call_v1 request;
    uint64_t ns;
    Reply r = call(s, MERIDIAN_NATIVE_INFO_V1, 0, 0, 0, 0);
    if (!meridian_native_monotonic_ns_request_v1(r, MERIDIAN_NATIVE_MONOTONIC_NOW_V1, &request)) {
        if (!r.status && !(r.value & (UINT64_C(1) << MERIDIAN_NATIVE_MONOTONIC_NS_V1)))
            goto unavailable;
        goto bad_reply;
    }
    r = s->ops.call(s->ops.context, request);
    if (!meridian_native_unpack_monotonic_ns_v1(request.a, r, &ns)) goto bad_reply;
    if (!redirect(s, t)) return;

    /* Match the maintenance display: elapsed H:MM:SS, not a time of day. */
    _Static_assert(sizeof s->parse.words >= 20 + 7, "uptime display");
    const uint64_t total = ns / UINT64_C(1000000000);
    uint64_t hours = total / 3600;
    uint8_t *buf = s->parse.words;
    size_t n = 1;
    for (uint64_t h = hours; h >= 10; h /= 10) ++n;
    for (size_t i = n; i; hours /= 10) buf[--i] = '0' + hours % 10;
    for (unsigned unit = 60; unit; unit /= 60) {
        unsigned part = total / unit % 60;
        buf[n++] = ':';
        buf[n++] = '0' + part / 10;
        buf[n++] = '0' + part % 10;
    }
    buf[n++] = '\n';
    write_output(s, n);
    return;

bad_reply:
    if (!valid_error(r)) {
        fail(s, 125, MSH_PROTOCOL_V1, 0);
        return;
    }
unavailable:
    fail(s, 1, MSH_UPTIME_V1, MERIDIAN_NATIVE_UNAVAILABLE_V1);
}
#endif

#ifdef MRD_INSTALLED_COMMAND
/* Read exactly the environment block used to prepare the next child.
 * The lookup lends bytes only; never return a pointer or dump all values. */
static void environment(Session *s, Field key)
{
    size_t size = s->env[2] | (size_t)s->env[3] << 8;
    struct meridian_start_result_v1 value =
        meridian_start_env_v1(s->env, size, key.data, key.length);
    if (value.status == MERIDIAN_START_MISSING_V1) s->command.code = 1;
    else if (value.status) fail(s, 2, MSH_SYNTAX_V1, 0);
    else {
        meridian_memcpy_v1(s->parse.words, s->env + value.offset, value.length);
        s->parse.words[value.length] = '\n';
        write_output(s, value.length + 1);
    }
}
#endif

static void history(Session *s, struct target t)
{
    /* Two digits, two spaces, original input and LF fit in parse scratch. */
    _Static_assert(MSH_HISTORY_ROWS_V1 <= 99 && MSH_HISTORY_BYTES_V1 <= UINT8_MAX &&
                   MSH_HISTORY_ROWS_V1 * (MSH_HISTORY_BYTES_V1 + 5) <= MERIDIAN_START_BYTES_V1,
                   "history display");
    const struct msh_history_v1 *h = &s->history;
    /* An empty listing has no bytes to commit. Do not stage or truncate
     * an output file for it; the HOME writer requires new data. */
    if (t.mode && !h->count) {
        fail(s, 1, MSH_WRITE_V1, MERIDIAN_NATIVE_INVALID_V1);
        return;
    }
    if (!redirect(s, t)) return;
    uint8_t *buf = s->parse.words;
    size_t n = 0;
    unsigned slot = h->next + MSH_HISTORY_ROWS_V1 - h->count;
    for (unsigned i = 1; i <= h->count; ++i) {
        const struct msh_line_v1 *row = &h->rows[slot++ % MSH_HISTORY_ROWS_V1];
        if (i >= 10) buf[n++] = '0' + i / 10;
        buf[n++] = '0' + i % 10;
        buf[n++] = ' ';
        buf[n++] = ' ';
        meridian_memcpy_v1(buf + n, row->text, row->length);
        n += row->length;
        buf[n++] = '\n';
    }
    write_output(s, n);
}

static void echo(Session *s, Field *args, size_t argc, struct target t)
{
    if (argc == 2 && (IS(args[1], "on") || IS(args[1], "off")) && literal_builtin(s)) {
        if (t.mode) {
            fail(s, 2, MSH_SYNTAX_V1, 0);
            return;
        }
        if (!s->ops.set_echo) {
            fail(s, 1, MSH_ECHO_V1, MERIDIAN_NATIVE_UNAVAILABLE_V1);
            return;
        }
        int on = IS(args[1], "on");
        uint64_t err = s->ops.set_echo(s->ops.context, s->streams.input, on);
        /* A failed change cannot confirm that input is visible. */
        s->history.muted = err || !on;
        if (err) fail(s, 1, MSH_ECHO_V1, err);
        return;
    }
    if (!redirect(s, t)) return;
    const size_t first = argc > 1 && IS(args[1], "--") ? 2 : 1;
    /* argc length words in the validated block leave room for separators
     * and the final newline, even when all arguments are empty. */
    size_t n = 0;
    uint8_t *buf = s->parse.words;
    for (size_t i = first; i < argc; ++i) {
        if (i != first) buf[n++] = ' ';
        meridian_memcpy_v1(buf + n, args[i].data, args[i].length);
        n += args[i].length;
    }
    buf[n++] = '\n';
    write_output(s, n);
    remember(s);
}

static void launch(Session *s, Field *args, size_t argc, Field *env, size_t envc,
                   struct target t)
{
    struct meridian_start_pack_result_v1 start =
        meridian_start_pack_v1(s->parse.words, sizeof s->parse.words, args, argc, env, envc);
    if (start.status) {
        fail(s, 2, MSH_LIMIT_V1, 0);
        return;
    }
#ifdef MRD_INSTALLED_COMMAND
    /* The trusted launcher lent the session one reusable reference.
     * Never pass the name as the authority, nor grant stdin to a writer.
     * The per-command image/close transaction below stays independent. */
#ifdef MRD_INSTALLED_COMMAND_IPC
    int mail = IS(args[0], "mrdargs-ipc");
    if (mail && (t.mode || !s->mail_delegate || !s->mail_inbox)) {
        fail(s, 126, MSH_SPAWN_V1, MERIDIAN_NATIVE_DENIED_V1);
        return;
    }
#endif
    if (s->command_image && (IS(args[0], "mrdargs") || IS(args[0], "/bin/mrdargs")
#ifdef MRD_INSTALLED_COMMAND_IPC
        || mail
#endif
        )) {
        if (!redirect(s, t)) return;
        const struct meridian_native_handles_v1 output = {
            .output = s->writer ? s->writer : s->streams.output,
#ifdef MRD_INSTALLED_COMMAND_IPC
            .send = mail ? s->mail_delegate : 0,
#endif
        };
        Reply child = call(s, MERIDIAN_NATIVE_SPAWN_V1, s->command_image,
                           (uintptr_t)s->parse.words, start.size, (uintptr_t)&output);
        if (child.status) fail(s, 126, MSH_SPAWN_V1, child.status);
        else if (!child.value) fail(s, 125, MSH_PROTOCOL_V1, 0);
        else {
            s->pid = child.value;
#ifdef MRD_INSTALLED_COMMAND_IPC
            if (mail) {
                uint16_t bytes = 0;
                for (size_t i = 1; i < argc; ++i) bytes += args[i].length + 1;
                s->mail_expected = mrd_args_receipt_v1(argc - 1, bytes);
            }
#endif
        }
        return;
    }
#endif
    if (!s->ops.image) {
        fail(s, 127, MSH_IMAGE_V1, MERIDIAN_NATIVE_UNAVAILABLE_V1);
        return;
    }
    Reply image = s->ops.image(s->ops.context, args[0].data, args[0].length);
    if (image.status) {
        fail(s, 127, MSH_IMAGE_V1, image.status);
        return;
    }
    if (!fresh(s, image.value)) {
        fail(s, 125, MSH_PROTOCOL_V1, 0);
        return;
    }
    s->image = image.value;
    if (!redirect(s, t)) return;
    const struct meridian_native_handles_v1 inherit = {
        .input = s->streams.input,
        .output = s->writer ? s->writer : s->streams.output,
        .error = s->streams.error,
    };
    Reply r = call(s, MERIDIAN_NATIVE_SPAWN_V1, s->image, (uintptr_t)s->parse.words,
                   start.size, (uintptr_t)&inherit);
    if (r.status) fail(s, 126, MSH_SPAWN_V1, r.status);
    else if (!r.value) fail(s, 125, MSH_PROTOCOL_V1, 0);
    else s->pid = r.value;
}

/* Parsed argv must already be exactly "edit", "-". A variable, quote or
 * escape may never turn an ordinary line into a request for more input. */
static int literal_edit(const Session *s)
{
    for (size_t i = 0; i < s->used; ++i) {
        uint8_t c = s->line[i];
        if (c != ' ' && c != '\t' && c != '-' && (c < 'a' || c > 'z')) return 0;
    }
    return 1;
}

static void draft_print(Session *s, int numbered)
{
    const struct msh_draft_v1 *d = &s->parse.draft;
    _Static_assert(MSH_DRAFT_ROWS_V1 <= 99 && sizeof d->rows[0].text <= UINT8_MAX &&
                   MSH_DRAFT_ROWS_V1 * (sizeof d->rows[0].text + 5) <= sizeof s->parse.words,
                   "draft display");
    uint8_t *buf = s->parse.words;
    size_t n = 0;
    for (unsigned i = 0; i < d->count; ++i) {
        if (numbered) {
            if (i + 1 >= 10) buf[n++] = '0' + (i + 1) / 10;
            buf[n++] = '0' + (i + 1) % 10;
            buf[n++] = ' ';
            buf[n++] = ' ';
        }
        meridian_memcpy_v1(buf + n, d->rows[i].text, d->rows[i].length);
        n += d->rows[i].length;
        buf[n++] = '\n';
    }
    write_output(s, n);
}

/* One complete input line, no expansion or shell dispatch. Check the
 * entire operation before moving any rows. Only :out prints and leaves. */
static void edit_line(Session *s)
{
    struct msh_draft_v1 *d = &s->parse.draft;
    Field line = {s->line, s->used};
    if (s->eof) {
        s->editing = 0;
        fail(s, 1, MSH_DRAFT_EOF_V1, 0);
        return;
    }
    if (s->overflow || line.length > sizeof d->rows[0].text) goto limit;
    for (size_t i = 0; i < line.length; ++i)
        if (line.data[i] < ' ' || line.data[i] > '~') goto syntax;

    unsigned pos = d->count;
    int insert = 1;
    if (line.length && line.data[0] == ':') {
        if (IS(line, ":q")) { s->editing = 0; return; }
        if (IS(line, ":clear")) { meridian_memset_v1(d, 0, sizeof *d); return; }
        if (IS(line, ":p") || IS(line, ":n") || IS(line, ":out")) {
            draft_print(s, IS(line, ":n"));
            if (IS(line, ":out") && !s->command.problem) s->editing = 0;
            return;
        }
        if (line.length < 2) goto syntax;
        uint8_t op = line.data[1];
        if (op == ':') {
            ++line.data;
            --line.length;
        } else {
            if (op != 'i' && op != 'r' && op != 'd') goto syntax;
            insert = op == 'i';
            if (!IS(line, ":d")) {
                if (line.length < 4 || line.data[2] != ' ') goto syntax;
                size_t end = 3;
                while (end < line.length && line.data[end] != ' ') ++end;
                struct meridian_decimal_u64_v1 n =
                    meridian_parse_u64_dec_v1(line.data + 3, end - 3);
                if (n.status || !n.value || n.value > (unsigned)d->count + insert) goto syntax;
                pos = (unsigned)n.value - 1;
                if (end < line.length) {
                    if (op == 'd') goto syntax;
                    ++end;
                }
                line.data += end;
                line.length -= end;
            } else if (!d->count) goto syntax;
            else --pos;
            if (op == 'd') {
                for (unsigned i = pos; i + 1 < d->count; ++i)
                    meridian_memcpy_v1(&d->rows[i], &d->rows[i + 1], sizeof d->rows[i]);
                meridian_memset_v1(&d->rows[--d->count], 0, sizeof d->rows[0]);
                return;
            }
        }
    }
    if (insert) {
        if (d->count == MSH_DRAFT_ROWS_V1) goto limit;
        for (unsigned i = d->count; i > pos; --i)
            meridian_memcpy_v1(&d->rows[i], &d->rows[i - 1], sizeof d->rows[i]);
        ++d->count;
    }
    struct msh_line_v1 *row = &d->rows[pos];
    meridian_memset_v1(row, 0, sizeof *row);
    row->length = (uint8_t)line.length;
    meridian_memcpy_v1(row->text, line.data, line.length);
    return;
syntax:
    fail(s, 2, MSH_SYNTAX_V1, 0);
    return;
limit:
    fail(s, 2, MSH_LIMIT_V1, 0);
}

enum { BLANK, COMMAND, EXIT };

static int execute(Session *s)
{
    Field env[MERIDIAN_START_VARS_V1], args[MERIDIAN_START_ARGS_V1];
    const size_t envc = s->envc;
    meridian_memset_v1(&s->command, 0, sizeof s->command);
    if (s->editing) {
        edit_line(s);
        return s->editing && !s->command.problem ? BLANK : COMMAND;
    }
    fields(s->env, 0, env, envc);
    if (s->overflow || s->used > MERIDIAN_START_BYTES_V1) {
        fail(s, 2, MSH_LIMIT_V1, 0);
        return COMMAND;
    }
    struct plan p = msh_parse_status_v1(s->line, s->used, env, envc, &s->parse, s->last);
    if (p.status) {
        fail(s, 2, p.status == PARSE_LIMIT ? MSH_LIMIT_V1 : MSH_SYNTAX_V1, p.status);
        return COMMAND;
    }
    struct meridian_start_result_v1 first = meridian_start_arg_v1(s->parse.block, p.size, 0);
    if (first.status == MERIDIAN_START_MISSING_V1 && !p.target.mode) return BLANK;
    if (first.status || !first.length || !first.argc ||
        first.argc > MERIDIAN_START_ARGS_V1 || first.envc) {
        fail(s, 2, MSH_SYNTAX_V1, 0);
        return COMMAND;
    }
    fields(s->parse.block, 0, args, first.argc);
    if (assignment(s)) {
        if (first.argc != 1 || p.target.mode) fail(s, 2, MSH_SYNTAX_V1, 0);
        else assign(s, env, envc, args[0]);
    } else if (IS(args[0], "exit")) {
        if (!p.target.mode && first.argc == 1) {
            s->command.code = s->last;
            return EXIT;
        }
        if (!p.target.mode && first.argc == 2) {
            struct meridian_decimal_u64_v1 n =
                meridian_parse_u64_dec_v1(args[1].data, args[1].length);
            if (!n.status && n.value <= UINT32_MAX) {
                s->command.code = (uint32_t)n.value;
                return EXIT;
            }
        }
        fail(s, 2, MSH_SYNTAX_V1, 0);
    } else if (IS(args[0], "echo")) {
        echo(s, args, first.argc, p.target);
    } else if (!s->ops.image && IS(args[0], "edit")) {
        if (!s->history.interactive || first.argc != 2 || !IS(args[1], "-") ||
            p.target.mode || !literal_edit(s)) fail(s, 2, MSH_SYNTAX_V1, 0);
        else if (s->eof) fail(s, 1, MSH_DRAFT_EOF_V1, 0);
        else {
            meridian_memset_v1(&s->parse.draft, 0, sizeof s->parse.draft);
            s->editing = 1;
            return BLANK;
        }
    } else if (!s->ops.image && IS(args[0], "help")) {
        /* All fixed front ends share these builtins. Leave the full
         * adapter's external name resolution alone. */
        static const char names[] =
            "help  echo  history  exit"
#ifdef MRD_INSTALLED_COMMAND
            "  env"
#endif
            "\n";
        static const char editor[] = "edit -   :p  :n  :i N  :r N  :d [N]  :clear  ::  :out  :q\n";
        _Static_assert(sizeof names + sizeof editor - 2 <= sizeof s->parse.words, "help display");
        if (first.argc != 1 || p.target.mode || !literal_builtin(s)) fail(s, 2, MSH_SYNTAX_V1, 0);
        else {
            meridian_memcpy_v1(s->parse.words, names, sizeof names - 1);
            size_t n = sizeof names - 1;
            if (s->history.interactive) {
                meridian_memcpy_v1(s->parse.words + n, editor, sizeof editor - 1);
                n += sizeof editor - 1;
            }
            write_output(s, n);
        }
#ifdef MRD_INSTALLED_HOSTNAME
    } else if (IS(args[0], "hostname")) {
        if (first.argc != 1 || p.target.mode || !literal_builtin(s)) fail(s, 2, MSH_SYNTAX_V1, 0);
        else hostname(s);
#endif
#ifdef MRD_INSTALLED_MONOTONIC
    } else if (IS(args[0], "uptime")) {
        if (first.argc != 1 || !literal_builtin(s)) fail(s, 2, MSH_SYNTAX_V1, 0);
        else uptime(s, p.target);
#endif
#ifdef MRD_INSTALLED_COMMAND
    } else if (!s->ops.image && IS(args[0], "env")) {
        if (first.argc != 2 || p.target.mode) fail(s, 2, MSH_SYNTAX_V1, 0);
        else environment(s, args[1]);
#endif
    } else if (IS(args[0], "history")) {
        if (first.argc != 1 || !literal_builtin(s)) fail(s, 2, MSH_SYNTAX_V1, 0);
        else history(s, p.target);
    } else {
        launch(s, args, first.argc, env, envc, p.target);
        remember(s);
    }
    return COMMAND;
}

static void finish(Session *s)
{
    if (!s->writer) return;
    int publish = !s->command.code && !s->command.close_error;
    s->command.finish_error = s->ops.finish(s->ops.context, s->writer, publish);
    s->writer = 0;
}

/* Only a well-formed error can end a pending operation or request a
 * retry. A reported success may have consumed the result; check its
 * payload separately below rather than replaying it. */
static uint64_t pending_error(Reply r, uint64_t terminal)
{
    if (!r.status) return 0;
    if (!valid_error(r)) return MERIDIAN_NATIVE_INVALID_V1;
    return r.status == terminal ? 0 : r.status;
}

#ifdef MRD_INSTALLED_COMMAND_IPC
/* WAIT has settled. Poll once for the receipt and, only after a
 * reported delivery, once more for CLOSED on the same inbox. */
static void receipt(Session *s)
{
    uint64_t data[MERIDIAN_NATIVE_IPC_BYTES_V1 / sizeof(uint64_t)] = {0};
    struct meridian_native_call_v1 recv;
    if (!meridian_native_ipc_request_v1(MERIDIAN_NATIVE_RECV_V1, s->mail_inbox,
                                        (uintptr_t)data, sizeof data, 0, &recv)) {
        fail(s, 125, MSH_PROTOCOL_V1, MERIDIAN_NATIVE_INVALID_V1);
        return;
    }
    uint32_t bytes;
    Reply msg = s->ops.call(s->ops.context, recv);
    int valid = meridian_native_unpack_ipc_v1(recv, msg, &bytes) &&
                bytes == sizeof data[0] && data[0] == s->mail_expected;
    if (!msg.status) msg = s->ops.call(s->ops.context, recv);
    if ((!s->command.code && !valid) || msg.status != MERIDIAN_NATIVE_CLOSED_V1 || msg.value)
        fail(s, 125, MSH_PROTOCOL_V1, msg.status);
}
#endif

/* Failed spawn unwinds in reverse order. After a successful spawn the
 * child owns its independent references; release our image before waiting,
 * retain the output transaction until the precise child result is consumed. */
static Stop settle(Session *s)
{
    if (!s->pid) finish(s);
    if (s->image) {
        Reply r = call(s, MERIDIAN_NATIVE_CLOSE_V1, s->image, 0, 0, 0);
        uint64_t error = pending_error(r, MERIDIAN_NATIVE_HANDLE_V1);
        if (error) return (Stop){MSH_CLOSE_PENDING_V1, s->last, error};
        s->image = 0;
        if (r.status || r.value)
            s->command.close_error = r.status ? r.status : MERIDIAN_NATIVE_INVALID_V1;
    }
    if (s->pid) {
        Reply r = call(s, MERIDIAN_NATIVE_WAIT_V1, s->pid, MERIDIAN_NATIVE_FOREVER_V1, 0, 0);
        uint64_t error = pending_error(r, MERIDIAN_NATIVE_CHILD_V1);
        if (error) return (Stop){MSH_WAIT_PENDING_V1, s->last, error};
        s->pid = 0;
        if (r.status) fail(s, 125, MSH_WAIT_V1, r.status);
        else if (!meridian_native_unpack_wait_v1(r, &s->command.child))
            fail(s, 125, MSH_PROTOCOL_V1, 0);
        else if (s->command.child.reason == MERIDIAN_NATIVE_EXITED_V1)
            s->command.code = s->command.child.code;
        else s->command.code = s->command.child.reason == MERIDIAN_NATIVE_FAULT_V1 ? 125 : 130;
#ifdef MRD_INSTALLED_COMMAND_IPC
        /* WAIT succeeded (or was terminally rejected). The detached
         * sender cannot add new data. Never restart SPAWN on cancellation. */
        if (s->mail_expected) {
            receipt(s);
            s->mail_expected = 0;
        }
#endif
        finish(s);
    }
    if (!s->command.code && (s->command.close_error || s->command.finish_error))
        s->command.code = 1;
    s->last = s->command.code;
    s->ops.report(s->ops.context, s->streams.error, &s->command);
#ifdef MRD_INSTALLED_OUTPUT
    if (s->output_stopped) {
        s->ready = 0;
        return (Stop){MSH_BAD_SESSION_V1, 125, MERIDIAN_NATIVE_IO_V1};
    }
#endif
    return (Stop){MSH_SLICE_V1, s->last, 0};
}

static Stop end(Session *s, uint32_t reason)
{
    Stop stop = {reason, s->last, 0};
#ifdef MRD_INSTALLED_COMMAND
#ifdef MRD_INSTALLED_COMMAND_IPC
    if (s->mail_delegate) {
        Reply a = call(s, MERIDIAN_NATIVE_CLOSE_V1, s->mail_delegate, 0, 0, 0);
        Reply b = call(s, MERIDIAN_NATIVE_CLOSE_V1, s->mail_inbox, 0, 0, 0);
        if (a.status || a.value || b.status || b.value) stop.code = 125;
    }
#endif
    if (s->command_image) {
        Reply r = call(s, MERIDIAN_NATIVE_CLOSE_V1, s->command_image, 0, 0, 0);
        if (r.status || r.value) {
            /* The terminating process still owns any failed close. */
            stop.code = 125;
        }
    }
#endif
    meridian_memset_v1(s, 0, sizeof *s);
    return stop;
}

Stop msh_run_v1(Session *s, uint32_t read_budget)
{
    if (!s || !s->ready) return (Stop){MSH_BAD_SESSION_V1, 0, 0};
    if (s->pid || s->image) {
        Stop resumed = settle(s);
        if (resumed.reason != MSH_SLICE_V1) return resumed;
    }
    while (!s->eof && read_budget) {
        --read_budget;
        /* Never prefetch a later byte that may belong to the new foreground
         * process. READ(1) returns 0 only for EOF; an error retains the line. */
        uint8_t c = 0;
        Reply r = call(s, MERIDIAN_NATIVE_READ_V1, s->streams.input, (uintptr_t)&c,
                       1, MERIDIAN_NATIVE_FOREVER_V1);
        if (r.status || r.value > 1)
            return (Stop){MSH_INPUT_V1, s->last,
                          valid_error(r) ? r.status : MERIDIAN_NATIVE_INVALID_V1};
        if (!r.value) {
            s->eof = 1;
            if (!s->used && !s->overflow && !s->editing) break;
        } else if (c != '\n') {
            if (s->used < sizeof s->line) s->line[s->used++] = c;
            else s->overflow = 1;
            continue;
        } else if (s->used && s->line[s->used - 1] == '\r') {
            --s->used;
        }
        int action = execute(s);
        s->used = s->overflow = 0;
        meridian_memset_v1(s->line, 0, sizeof s->line);
        if (s->editing) meridian_memset_v1(s->parse.words, 0, sizeof s->parse.words);
        else meridian_memset_v1(&s->parse, 0, sizeof s->parse);
        if (action == BLANK) continue;
        Stop stop = settle(s);
        if (stop.reason != MSH_SLICE_V1) return stop;
        if (action == EXIT) return end(s, MSH_EXIT_V1);
    }
    if (s->eof) return end(s, MSH_EOF_V1);
    return (Stop){MSH_SLICE_V1, s->last, 0};
}
