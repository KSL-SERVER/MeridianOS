#ifndef MERIDIAN_SHELL_PRIVATE_H
#define MERIDIAN_SHELL_PRIVATE_H

#include <meridian/native.h>
#include <meridian/start_pack.h>

/* Private user-space component, not a kernel interface. Read README.md for
 * the borrowing rules, especially the retained state across WAIT/CLOSE. */
enum { MSH_REPLACE_V1 = 1, MSH_APPEND_V1 = 2 };
enum {
    MSH_OK_V1, MSH_SYNTAX_V1, MSH_LIMIT_V1, MSH_IMAGE_V1, MSH_OPEN_V1,
    MSH_SPAWN_V1, MSH_WAIT_V1, MSH_WRITE_V1, MSH_ECHO_V1, MSH_PROTOCOL_V1,
#ifdef MRD_INSTALLED_HOSTNAME
    MSH_HOSTNAME_V1,
#endif
#ifdef MRD_INSTALLED_MONOTONIC
    MSH_UPTIME_V1,
#endif
    MSH_DRAFT_EOF_V1, MSH_PROBLEM_COUNT_V1,
};
struct msh_command_v1 {
    uint32_t code, problem;
    uint64_t detail, close_error, finish_error;
    struct meridian_native_exit_v1 child;
};

struct msh_ops_v1 {
    void *context;
    struct meridian_native_reply_v1 (*call)(void *, struct meridian_native_call_v1);
    /* Success returns a fresh owned, nonzero handle. No ownership on error.
     * The staged writer is private until finish, never a truncating open. */
    struct meridian_native_reply_v1 (*image)(void *, const uint8_t *, size_t);
    struct meridian_native_reply_v1 (*stage)(void *, const uint8_t *, size_t, uint32_t);
    /* Consumes the stage even on failure. Never publish on error or abort. */
    uint64_t (*finish)(void *, uint64_t writer, int publish);
    uint64_t (*set_echo)(void *, uint64_t input, int enabled);
    /* Once per nonblank command, after cleanup. Route diagnostics to error. */
    void (*report)(void *, uint64_t error, const struct msh_command_v1 *);
};

/* A visible interactive line is retained in full or not at all. */
enum { MSH_HISTORY_ROWS_V1 = 16, MSH_HISTORY_BYTES_V1 = 127 };
struct msh_line_v1 {
    uint8_t length, text[MSH_HISTORY_BYTES_V1];
};
/* While editing, no line is passed to the lexer. Reuse its idle argv
 * block for the draft and its normal output scratch for previews. */
enum { MSH_DRAFT_ROWS_V1 = 16 };
struct msh_draft_v1 {
    uint8_t count;
    struct msh_line_v1 rows[MSH_DRAFT_ROWS_V1];
};
struct msh_scratch_v1 {
    union {
        uint8_t block[MERIDIAN_START_BYTES_V1];
        struct msh_draft_v1 draft;
    };
    uint8_t words[MERIDIAN_START_BYTES_V1];
};
struct msh_history_v1 {
    uint8_t interactive, muted, next, count;
    struct msh_line_v1 rows[MSH_HISTORY_ROWS_V1];
};
struct msh_session_v1 {
    /* Caller-owned workspace. Do not edit, copy or reenter a live session. */
    struct msh_ops_v1 ops;
    struct meridian_native_handles_v1 streams;
    struct msh_command_v1 command;
    uint64_t image, writer, pid;
#ifdef MRD_INSTALLED_COMMAND
    /* One session-owned reference, not the per-command image above. */
    uint64_t command_image;
#ifdef MRD_INSTALLED_COMMAND_IPC
    uint64_t mail_delegate, mail_inbox, mail_expected;
#endif
#ifdef MRD_INSTALLED_OUTPUT
    uint64_t output_sequence;
    uint32_t output_stopped;
#endif
#endif
    uint32_t last, envc, used, overflow, eof, ready;
    uint8_t env[MERIDIAN_START_BYTES_V1];
    uint8_t line[MERIDIAN_START_BYTES_V1 + 1]; /* allow CR before LF */
    struct msh_scratch_v1 parse;
    struct msh_history_v1 history;
    uint8_t editing;
};

enum {
    MSH_SLICE_V1, MSH_EOF_V1, MSH_EXIT_V1, MSH_BAD_SESSION_V1,
    MSH_INPUT_V1, MSH_CLOSE_PENDING_V1, MSH_WAIT_PENDING_V1,
};
struct msh_stop_v1 {
    uint32_t reason, code; /* last completed command or explicit exit */
    uint64_t detail;       /* native operation error, NOT a child exit */
};

#ifdef __cplusplus
extern "C" {
#endif
/* Supply a fresh session and an aligned, readable entry including its
 * contiguous payload. Both inputs must be disjoint from session storage. */
int msh_start_v1(struct msh_session_v1 *session, const struct msh_ops_v1 *ops,
                 const struct meridian_native_entry_v1 *entry, uint32_t bytes);
/* Explicit streams-only profile. Not a fallback from failed authorization.
 * Only call and report may be set; no service or IPC bindings. */
enum {
    MSH_START_OK_V1, MSH_START_ENTRY_V1, MSH_START_ABI_V1,
    MSH_START_PID_V1, MSH_START_STREAMS_V1,
};
uint32_t msh_start_streams_v1(struct msh_session_v1 *session, const struct msh_ops_v1 *ops,
                              const struct meridian_native_entry_v1 *entry, uint32_t bytes);
#ifdef MRD_INSTALLED_OUTPUT
/* Explicit control pair or no output rights. Never fall back on errors. */
uint32_t msh_start_output_v1(struct msh_session_v1 *, const struct msh_ops_v1 *,
                             const struct meridian_native_entry_v1 *, uint32_t);
struct meridian_native_reply_v1 msh_output_stage_v1(void *, const uint8_t *, size_t, uint32_t);
uint64_t msh_output_finish_v1(void *, uint64_t, int);
#endif
/* Each call uses at most read_budget one-byte READs. On a pending operation
 * resume this exact session; never reopen, respawn, or substitute a stream. */
struct msh_stop_v1 msh_run_v1(struct msh_session_v1 *session, uint32_t read_budget);
#ifdef __cplusplus
}
#endif
#endif
