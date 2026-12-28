/* MHO1 is a private service protocol carried by the shell's two explicit
 * D-028 directions. A request never names a user, directory or child. */
#include "shell.h"
#include <meridian/bytes.h>

typedef struct msh_session_v1 Session;
typedef struct meridian_native_reply_v1 Reply;
enum { ABANDON = 3, COMMIT = 4 };
#define MHO1 UINT32_C(0x314f484d)

struct request {
    uint32_t magic;
    uint8_t op, length;
    uint16_t reserved;
    uint64_t writer, sequence;
    uint8_t name[32];
};
struct answer {
    uint32_t magic, status;
    uint64_t writer, sequence;
    uint8_t padding[40];
};
_Static_assert(sizeof(struct request) == 56 && offsetof(struct request, name) == 24 &&
               sizeof(struct answer) == MERIDIAN_NATIVE_IPC_BYTES_V1 &&
               offsetof(struct answer, padding) == 24, "MHO1 framing");

static Reply exchange(Session *s, struct request *q)
{
    /* One request, one receipt. Never repeat a possibly committed write.
     * A lost or ambiguous acknowledgement ends this session instead. */
    if (s->output_sequence == UINT64_MAX) goto lost;
    q->magic = MHO1;
    q->sequence = ++s->output_sequence;
    Reply r = s->ops.call(s->ops.context, meridian_native_request_v1(
        MERIDIAN_NATIVE_SEND_V1, s->streams.send, (uintptr_t)q, sizeof *q, MERIDIAN_NATIVE_FOREVER_V1));
    if (r.status || r.value != sizeof *q) goto lost;

    struct answer a;
    meridian_memset_v1(&a, 0, sizeof a);
    r = s->ops.call(s->ops.context, meridian_native_request_v1(
        MERIDIAN_NATIVE_RECV_V1, s->streams.recv, (uintptr_t)&a, sizeof a, 0));
    if (r.status || r.value != offsetof(struct answer, padding) ||
        a.magic != MHO1 || a.sequence != q->sequence || a.status > MERIDIAN_NATIVE_RETRY_V1 ||
        (!!a.writer != (!a.status && !q->writer))) goto lost;
    if (a.writer && (a.writer == s->command_image || a.writer == s->streams.input ||
        a.writer == s->streams.output || a.writer == s->streams.error ||
#ifdef MRD_INSTALLED_COMMAND_IPC
        a.writer == s->mail_delegate || a.writer == s->mail_inbox ||
#endif
        a.writer == s->streams.send || a.writer == s->streams.recv)) goto lost;
    return (Reply){a.status, a.writer};
lost:
    s->output_stopped = 1;
    return (Reply){MERIDIAN_NATIVE_IO_V1, 0};
}

static int alnum_ascii(uint8_t b)
{
    return (b >= 'a' && b <= 'z') || (b >= 'A' && b <= 'Z') || (b >= '0' && b <= '9');
}

Reply msh_output_stage_v1(void *context, const uint8_t *name, size_t n, uint32_t mode)
{
    const Reply invalid = {MERIDIAN_NATIVE_INVALID_V1, 0};
    if (!n || n > 31 || (mode != MSH_REPLACE_V1 && mode != MSH_APPEND_V1)) return invalid;
    struct request q;
    meridian_memset_v1(&q, 0, sizeof q);
    q.op = (uint8_t)mode;
    q.length = (uint8_t)n;
    for (size_t i = 0; i < n; ++i) {
        uint8_t b = name[i];
        if (!alnum_ascii(b) && (!i || (b != '.' && b != '-' && b != '_'))) return invalid;
        q.name[i] = b;
    }
    return exchange(context, &q);
}

uint64_t msh_output_finish_v1(void *context, uint64_t writer, int publish)
{
    struct request q;
    meridian_memset_v1(&q, 0, sizeof q);
    q.op = publish ? COMMIT : ABANDON;
    q.writer = writer;
    return exchange(context, &q).status;
}
