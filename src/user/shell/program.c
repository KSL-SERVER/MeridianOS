#include "program.h"
#include "shell.h"
#include <meridian/bytes.h>

typedef struct meridian_native_entry_v1 Entry;
typedef struct meridian_native_call_v1 Call;
typedef struct meridian_native_reply_v1 Reply;

_Static_assert(sizeof(Entry) == 64 && offsetof(Entry, bytes) == 8, "entry adapter");
_Static_assert(sizeof(Call) == 40 && offsetof(Call, selector) == 0 &&
               offsetof(Call, a) == 8 && offsetof(Call, b) == 16 &&
               offsetof(Call, c) == 24 && offsetof(Call, d) == 32, "request adapter");
_Static_assert(sizeof(Reply) == 16 && offsetof(Reply, value) == 8, "reply adapter");
_Static_assert(MSH_START_ENTRY_V1 == 1 &&
               (MERIDIAN_NATIVE_TAG_V1 | MERIDIAN_NATIVE_EXIT_V1) == UINT64_C(0x4d52000100000003),
               "exit adapter");

/* Larger than the initial stack. Each process gets its own zero-filled,
 * writable, non-executable segment. Never borrow the startup record. */
static struct msh_session_v1 session;

static Reply stream_call(void *context, Call request)
{
    (void)context;
    return mrdsh_call_v1(&request);
}

/* No command text, environment, identity or handle values in diagnostics.
 * A full error stream must not prevent the process from exiting. */
static int message(uint64_t error, const char *text)
{
    size_t left = meridian_strnlen_v1(text, MERIDIAN_NATIVE_IO_BYTES_V1);
    while (left) {
        const Call q = meridian_native_request_v1(MERIDIAN_NATIVE_WRITE_V1, error,
                                                   (uintptr_t)text, left, 0);
        Reply r = mrdsh_call_v1(&q);
        if (r.status || !r.value || r.value > left) return 0;
        text += r.value;
        left -= r.value;
    }
    return 1;
}

/* Read only the session's validated SDK block. LANG is a presentation
 * preference, never a credential, path or persistent system setting. */
static unsigned language(void)
{
    const uint8_t *env = session.env;
    size_t n = env[2] | (size_t)env[3] << 8;
    if (n > sizeof session.env) return 0;
    struct meridian_start_result_v1 lang =
        meridian_start_env_v1(env, n, (const uint8_t *)"LANG", 4);
    if (lang.status || lang.length != 5) return 0;
    if (!meridian_memcmp_v1(env + lang.offset, "zh-CN", 5)) return 1;
    if (!meridian_memcmp_v1(env + lang.offset, "zh-TW", 5)) return 2;
    return 0;
}

enum { USAGE = MSH_PROTOCOL_V1 + 1, INPUT_FAILED, STOPPED };
static void diagnostic(uint64_t error, uint32_t id)
{
    static const char messages[][3][64] = {
        [MSH_SYNTAX_V1] = {"mrdsh: syntax error\n", "mrdsh: 语法错误\n", "mrdsh: 語法錯誤\n"},
        [MSH_LIMIT_V1] = {"mrdsh: command limit exceeded\n", "mrdsh: 命令超限\n", "mrdsh: 命令超限\n"},
        [MSH_IMAGE_V1] = {"mrdsh: no program grant\n", "mrdsh: 未获程序启动授权\n", "mrdsh: 未獲程式啟動授權\n"},
        [MSH_OPEN_V1] = {"mrdsh: file service unavailable\n", "mrdsh: 文件服务不可用\n", "mrdsh: 檔案服務無法使用\n"},
        [MSH_ECHO_V1] = {"mrdsh: terminal echo control unavailable\n",
                         "mrdsh: 无法切换终端回显\n", "mrdsh: 無法切換終端回顯\n"},
        [MSH_WRITE_V1] = {"mrdsh: output failed\n", "mrdsh: 输出失败\n", "mrdsh: 輸出失敗\n"},
        [MSH_PROTOCOL_V1] = {"mrdsh: invalid operation result\n",
                             "mrdsh: 操作结果无效\n", "mrdsh: 操作結果無效\n"},
        [USAGE] = {"usage: mrdsh [-i]\n", "用法: mrdsh [-i]\n", "用法: mrdsh [-i]\n"},
        [INPUT_FAILED] = {"mrdsh: input failed\n", "mrdsh: 输入失败\n", "mrdsh: 輸入失敗\n"},
        [STOPPED] = {"mrdsh: session stopped\n", "mrdsh: 会话已停止\n", "mrdsh: 工作階段已停止\n"},
    };
    if (id > STOPPED || !messages[id][0][0]) id = MSH_PROTOCOL_V1;
    message(error, messages[id][language()]);
}

static void report(void *context, uint64_t error, const struct msh_command_v1 *cmd)
{
    (void)context;
    if (cmd->problem) diagnostic(error, cmd->problem);
}

uint32_t mrdsh_entry_v1(const Entry *entry, uint32_t bytes)
{
    struct msh_ops_v1 ops;
    meridian_memset_v1(&ops, 0, sizeof ops);
    ops.call = stream_call;
    ops.report = report;
    uint32_t rc = msh_start_streams_v1(&session, &ops, entry, bytes);
    if (rc) return rc; /* No checked error stream yet. */

    const uint64_t error = session.streams.error;
    const uint8_t *args = (const uint8_t *)entry + sizeof *entry;
    struct meridian_start_result_v1 arg = meridian_start_arg_v1(args, bytes - sizeof *entry, 1);
    int interactive = !arg.status && arg.argc == 2 && arg.length == 2 &&
                      !meridian_memcmp_v1(args + arg.offset, "-i", 2);
    if (!interactive && arg.status != MERIDIAN_START_MISSING_V1) {
        diagnostic(error, USAGE);
        return 64;
    }

    for (;;) {
        /* An explicit -i requests prompts, not PTY access or authorization.
         * One read per slice detects even empty lines without prefetching. */
        if (interactive && !session.used && !session.overflow && !message(error, "mrdsh> "))
            return 125;
        struct msh_stop_v1 stop = msh_run_v1(&session, interactive ? 1 : 256);
        switch (stop.reason) {
        case MSH_SLICE_V1: continue;
        case MSH_EOF_V1:
        case MSH_EXIT_V1: return stop.code;
        case MSH_INPUT_V1: diagnostic(error, INPUT_FAILED); return 125;
        default: diagnostic(error, STOPPED); return 125;
        }
    }
}
