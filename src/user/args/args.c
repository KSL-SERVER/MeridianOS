/* A standalone D-028 ordinary program. Write each argument after argv[0]
 * as a separate line. No stdin, stderr, path or file privileges. */
#ifdef MRD_INSTALLED_COMMAND_IPC
#include "receipt.h"
#endif
#include <meridian/native.h>
#include <meridian/start_data.h>

typedef struct meridian_native_call_v1 Call;
typedef struct meridian_native_reply_v1 Reply;
typedef struct meridian_native_entry_v1 Entry;
extern Reply mrd_args_call_v1(const Call *);

static int write_all(uint64_t out, const uint8_t *p, size_t n)
{
    while (n) {
        size_t count = n > MERIDIAN_NATIVE_IO_BYTES_V1 ? MERIDIAN_NATIVE_IO_BYTES_V1 : n;
        Call call = meridian_native_request_v1(MERIDIAN_NATIVE_WRITE_V1, out, (uintptr_t)p,
                                                count, MERIDIAN_NATIVE_FOREVER_V1);
        Reply reply = mrd_args_call_v1(&call);
        if (reply.status || !reply.value || reply.value > count) return 0;
        p += reply.value;
        n -= reply.value;
    }
    return 1;
}

uint32_t mrd_args_v1(const Entry *entry, uint32_t bytes)
{
    if (((uintptr_t)entry & 15) || !meridian_native_entry_valid_v1(entry, bytes)) return 125;
    const struct meridian_native_handles_v1 *h = &entry->handles;
#ifdef MRD_INSTALLED_COMMAND_IPC
    if (!h->output || h->input || h->error || h->recv || h->send == h->output) return 125;
    uint16_t written = 0;
#else
    if (!h->output || h->input || h->error || h->send || h->recv) return 125;
#endif
    const uint8_t *data = (const uint8_t *)(entry + 1);
    size_t size = bytes - sizeof *entry;
    const struct meridian_start_result_v1 head = meridian_start_arg_v1(data, size, 0);
    if (head.status || !head.length) return 125;

    Call call = meridian_native_request_v1(MERIDIAN_NATIVE_INFO_V1, 0, 0, 0, 0);
    Reply r = mrd_args_call_v1(&call);
    uint64_t required = 15 | (UINT64_C(1) << MERIDIAN_NATIVE_WRITE_V1);
#ifdef MRD_INSTALLED_COMMAND_IPC
    if (h->send) required |= (UINT64_C(1) << MERIDIAN_NATIVE_SEND_V1) |
                             (UINT64_C(1) << MERIDIAN_NATIVE_CLOSE_V1);
#endif
    if (r.status || (r.value & required) != required) return 125;
    call = meridian_native_request_v1(MERIDIAN_NATIVE_PID_V1, 0, 0, 0, 0);
    r = mrd_args_call_v1(&call);
    if (r.status || r.value != entry->pid) return 125;

    const uint8_t lf = '\n';
    for (size_t i = 1; i < head.argc; ++i) {
        const struct meridian_start_result_v1 arg = meridian_start_arg_v1(data, size, i);
        if (arg.status || !write_all(h->output, data + arg.offset, arg.length) ||
            !write_all(h->output, &lf, 1)) return 1;
#ifdef MRD_INSTALLED_COMMAND_IPC
        written += arg.length + 1;
#endif
    }
#ifdef MRD_INSTALLED_COMMAND_IPC
    if (h->send) {
        const uint64_t data = mrd_args_receipt_v1(head.argc - 1, written);
        call = meridian_native_request_v1(MERIDIAN_NATIVE_SEND_V1, h->send, (uintptr_t)&data,
                                          sizeof data, 0);
        r = mrd_args_call_v1(&call);
        if (r.status || r.value != sizeof data) return 125;
        call = meridian_native_request_v1(MERIDIAN_NATIVE_CLOSE_V1, h->send, 0, 0, 0);
        r = mrd_args_call_v1(&call);
        if (r.status || r.value) return 125;
    }
#endif
    return 0;
}
