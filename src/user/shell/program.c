#include "program.h"
#include "shell.h"
#include <meridian/bytes.h>
#ifdef MRD_INSTALLED_COMMAND
#include <meridian/decimal.h>
#endif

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

enum { USAGE = MSH_PROBLEM_COUNT_V1, INPUT_FAILED, STOPPED };
static void diagnostic(uint64_t error, uint32_t id)
{
    static const char messages[][3][64] = {
        [MSH_SYNTAX_V1] = {"mrdsh: syntax error\n", "mrdsh: 语法错误\n", "mrdsh: 語法錯誤\n"},
        [MSH_LIMIT_V1] = {"mrdsh: command limit exceeded\n", "mrdsh: 命令超限\n", "mrdsh: 命令超限\n"},
        [MSH_IMAGE_V1] = {"mrdsh: no program grant\n", "mrdsh: 未获程序启动授权\n", "mrdsh: 未獲程式啟動授權\n"},
#ifdef MRD_INSTALLED_COMMAND
        [MSH_SPAWN_V1] = {"mrdsh: program start failed\n", "mrdsh: 程序启动失败\n", "mrdsh: 程式啟動失敗\n"},
        [MSH_WAIT_V1] = {"mrdsh: child unavailable\n", "mrdsh: 子进程不可用\n", "mrdsh: 子行程不可用\n"},
#endif
        [MSH_OPEN_V1] = {"mrdsh: file service unavailable\n", "mrdsh: 文件服务不可用\n", "mrdsh: 檔案服務無法使用\n"},
        [MSH_ECHO_V1] = {"mrdsh: terminal echo control unavailable\n",
                         "mrdsh: 无法切换终端回显\n", "mrdsh: 無法切換終端回顯\n"},
        [MSH_WRITE_V1] = {"mrdsh: output failed\n", "mrdsh: 输出失败\n", "mrdsh: 輸出失敗\n"},
#ifdef MRD_INSTALLED_HOSTNAME
        [MSH_HOSTNAME_V1] = {"mrdsh: hostname unavailable\n",
                            "mrdsh: 主机名不可用\n", "mrdsh: 主機名稱無法使用\n"},
#endif
#ifdef MRD_INSTALLED_MONOTONIC
        [MSH_UPTIME_V1] = {"mrdsh: uptime unavailable\n",
                           "mrdsh: 运行时间不可用\n", "mrdsh: 運行時間無法使用\n"},
#endif
        [MSH_PROTOCOL_V1] = {"mrdsh: invalid operation result\n",
                             "mrdsh: 操作结果无效\n", "mrdsh: 操作結果無效\n"},
        [MSH_DRAFT_EOF_V1] = {"mrdsh: end of input, draft discarded\n",
                              "mrdsh: 输入结束，草稿已丢弃\n", "mrdsh: 輸入結束，草稿已捨棄\n"},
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
#ifdef MRD_INSTALLED_OUTPUT
    else if (cmd->finish_error) diagnostic(error, MSH_WRITE_V1);
#endif
}

static uint32_t run(const Entry *entry, uint32_t bytes)
{
    struct msh_ops_v1 ops;
    meridian_memset_v1(&ops, 0, sizeof ops);
    ops.call = stream_call;
    ops.report = report;
#ifdef MRD_INSTALLED_OUTPUT
    ops.context = &session;
    uint32_t rc = msh_start_output_v1(&session, &ops, entry, bytes);
#else
    uint32_t rc = msh_start_streams_v1(&session, &ops, entry, bytes);
#endif
    if (rc) return rc; /* No checked error stream yet. */

    const uint64_t error = session.streams.error;
    const uint8_t *args = (const uint8_t *)entry + sizeof *entry;
    struct meridian_start_result_v1 arg = meridian_start_arg_v1(args, bytes - sizeof *entry, 1);
    int interactive = !arg.status && arg.argc == 2 && arg.length == 2 &&
                      !meridian_memcmp_v1(args + arg.offset, "-i", 2);
#ifdef MRD_INSTALLED_COMMAND
    /* The number only locates a slot issued to this actual shell. A
     * normal stream-only session gets no number, even with this build. */
    if (!arg.status && (arg.argc == 3
#ifdef MRD_INSTALLED_COMMAND_IPC
        || arg.argc == 5
#endif
        ) && arg.length == 2 &&
        !meridian_memcmp_v1(args + arg.offset, "-i", 2)) {
        struct meridian_start_result_v1 slot = meridian_start_arg_v1(args, bytes - sizeof *entry, 2);
        if (slot.status || slot.length != 20) return 64;
        struct meridian_decimal_u64_v1 local = meridian_parse_u64_dec_v1(args + slot.offset, slot.length);
        const Call call = meridian_native_request_v1(MERIDIAN_NATIVE_INFO_V1, 0, 0, 0, 0);
        Reply info = mrdsh_call_v1(&call);
        if (info.status || (info.value & 0x1ff) != 0x1ff || local.status || !local.value ||
            local.value == session.streams.input || local.value == session.streams.output ||
            local.value == session.streams.error) return 125;
#ifdef MRD_INSTALLED_OUTPUT
        if (local.value == session.streams.send || local.value == session.streams.recv) return 125;
#endif
#ifdef MRD_INSTALLED_COMMAND_IPC
        if (arg.argc == 5) {
            if (!(info.value & (UINT64_C(1) << MERIDIAN_NATIVE_RECV_V1))) return 125;
            for (unsigned i = 3; i <= 4; ++i) {
                slot = meridian_start_arg_v1(args, bytes - sizeof *entry, i);
                if (slot.status || slot.length != 20) return 64;
                struct meridian_decimal_u64_v1 n = meridian_parse_u64_dec_v1(args + slot.offset, 20);
                if (n.status || !n.value || n.value == local.value || n.value == session.mail_delegate ||
                    n.value == session.streams.input || n.value == session.streams.output ||
                    n.value == session.streams.error || n.value == session.streams.send ||
                    n.value == session.streams.recv) return 125;
                if (i == 3) session.mail_delegate = n.value;
                else session.mail_inbox = n.value;
            }
        }
#endif
        session.command_image = local.value;
        interactive = 1;
    }
#endif
    if (!interactive && arg.status != MERIDIAN_START_MISSING_V1) {
        diagnostic(error, USAGE);
        return 64;
    }

#ifdef MRD_INSTALLED_COMMAND
    uint64_t retried = 0;
#endif
    for (;;) {
        /* An explicit -i requests prompts, not PTY access or authorization.
         * One read per slice detects even empty lines without prefetching. */
        if (interactive && !session.used && !session.overflow &&
#ifdef MRD_INSTALLED_COMMAND
            !session.pid &&
#endif
            !message(error, session.editing ? "edit> " : "mrdsh> "))
            return 125;
        uint32_t budget = interactive ? 1 : 256;
#ifdef MRD_INSTALLED_COMMAND
        if (session.pid) budget = 0; /* retry WAIT only, then show the next prompt */
#endif
        struct msh_stop_v1 stop = msh_run_v1(&session, budget);
        switch (stop.reason) {
        case MSH_SLICE_V1: continue;
#ifdef MRD_INSTALLED_COMMAND
        case MSH_WAIT_PENDING_V1:
            if (stop.detail == MERIDIAN_NATIVE_CANCELLED_V1) continue;
            /* RETRY means detached but not yet reclaimable, not a live
             * child to park on. Retry cleanup once per never-reused PID;
             * leave the unchanged transaction to supervision on exit. */
            if (stop.detail == MERIDIAN_NATIVE_RETRY_V1 && session.pid != retried) {
                retried = session.pid;
                continue;
            }
            diagnostic(error, MSH_WAIT_V1);
            return 125;
#endif
        case MSH_EOF_V1:
        case MSH_EXIT_V1: return stop.code;
        case MSH_INPUT_V1: diagnostic(error, INPUT_FAILED); return 125;
        default: diagnostic(error, STOPPED); return 125;
        }
    }
}

uint32_t mrdsh_entry_v1(const Entry *entry, uint32_t bytes)
{
    uint32_t result = run(entry, bytes);
    /* This one-shot entry cannot resume after a fatal input or prompt
     * error. Forget its history without resetting pending resources. */
    if (session.editing) {
        meridian_memset_v1(&session.parse, 0, sizeof session.parse);
        meridian_memset_v1(session.line, 0, sizeof session.line);
        session.editing = 0;
    }
    meridian_memset_v1(&session.history, 0, sizeof session.history);
    return result;
}
