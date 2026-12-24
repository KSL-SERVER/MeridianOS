#ifndef OS_TTY_H
#define OS_TTY_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

/* Borrowed handles: open does not allocate, reset input or own the device.
 * V1 is internal to the kernel; pointers must not cross a user ABI boundary. */
#define OS_CHARDEV_VERSION 1u
struct os_chardev_ops {
    uint32_t version, size;
    int (*read)(void *device, void *dst, size_t capacity);
    int (*write)(void *device, const void *src, size_t size);
};
struct os_chardev {
    const struct os_chardev_ops *ops;
    void *device;
};

enum { OS_CHARDEV_INVALID = -1, OS_TTY_INTR = -2, OS_TTY_OVERFLOW = -3, OS_TTY_BAD_KEY = -4 };
/* Only delivered to clients explicitly using os_tty_menu_v1(). */
enum {
    OS_TTY_MENU_UP = -5, OS_TTY_MENU_DOWN = -6,
    OS_TTY_MENU_ENTER = -7, OS_TTY_MENU_BACK = -8,
    OS_TTY_MENU_RESUME = -9, /* redraw and disarm dangerous choices */
    OS_TTY_CONFIRM_Y = -10,
};
/* Byte count, zero if empty/zero length, or a negative error/event. */
int os_chardev_read(const struct os_chardev *dev, void *dst, size_t capacity);
int os_chardev_write(const struct os_chardev *dev, const void *src, size_t size);

#define OS_TERMIOS_VERSION 1u
enum {
    OS_TTY_ICANON = 1u << 0, /* edit and deliver one newline-terminated record */
    OS_TTY_ECHO   = 1u << 1, /* local echo, including visible erasure */
    OS_TTY_ISIG   = 1u << 2, /* deliver OS_TTY_INTR, not a userspace signal */
    OS_TTY_ICRNL  = 1u << 3, /* map incoming CR to LF */
};
struct os_termios {
    uint32_t version, size, flags; /* flags = 0 selects byte-transparent raw mode */
    uint8_t erase, erase2, kill, intr;
};

/* V1 getters fill one complete os_termios. Set rejects incompatible records
 * and changes while input is pending: no implicit flush or reinterpretation. */
bool os_tty_getattr(const struct os_chardev *dev, struct os_termios *out);
bool os_tty_setattr(const struct os_chardev *dev, const struct os_termios *attrs);

#define OS_TTY_LINE_MAX 128u /* including LF; no NUL appended */
#define OS_TTY_QUEUE_MAX 256u
/* Optional canonical line editor. A snapshot excludes LF, is NUL terminated
 * and uses byte offsets (0 <= cursor <= length < OS_TTY_LINE_MAX).
 * The callback runs synchronously in the input pump, never in an IRQ.
 * After writing candidates and a prompt, request reprint. LITERAL passes
 * Tab through unchanged and declines history requests (e.g. an installer
 * confirmation is data, not a command). */
struct os_tty_line_v1 {
    unsigned length, cursor;
    char bytes[OS_TTY_LINE_MAX];
};
enum os_tty_request_v1 {
    OS_TTY_PREVIOUS, OS_TTY_NEXT, OS_TTY_COMPLETE, OS_TTY_RESET,
};
enum os_tty_reply_v1 { OS_TTY_EDIT, OS_TTY_REPRINT, OS_TTY_LITERAL };
typedef enum os_tty_reply_v1 (*os_tty_editor_v1)(
    void *client, enum os_tty_request_v1 request, struct os_tty_line_v1 *line);

typedef void (*os_tty_emit)(void *context, char ch);
/* Private state in caller-owned lifetime storage. Each instance has its own
 * settings, unfinished line and FIFO. Serialize in the input pump, not IRQs;
 * the output callback is synchronous and must not reenter this TTY. */
struct os_tty {
    os_tty_emit emit;
    void (*clear)(void *context);
    void (*frame)(void *context, bool begin);
    void *context;
    struct os_termios attrs;
    os_tty_editor_v1 editor;
    void *client;
    struct os_tty_line_v1 line;
    uint32_t escape;
    bool overflow, bad_key, menu, confirm_y, confirm_cr;
    int16_t ready[OS_TTY_QUEUE_MAX]; /* octets or ordered negative events */
    unsigned head, count;
    /* Optional display-only client hook, used while the plane is hidden.
     * Replace an exact prompt prefix in scratch, or return zero unchanged.
     * Never receives pending input. No TTY output or device I/O here. */
    size_t (*resume_prompt)(void *client, char *prefix, size_t length, size_t capacity);
};

/* A pending command must never cross a shared filesystem root change. */
static inline bool os_tty_input_pending_v1(const struct os_tty *tty) {
    return !tty || tty->confirm_y || tty->line.length || tty->count || tty->overflow || tty->bad_key || tty->escape;
}

bool os_tty_init(struct os_tty *tty, os_tty_emit emit, void *context);
bool os_tty_clear(const struct os_chardev *dev);
/* Optional, non-nesting hint: treat a clear and all subsequent writes in
 * one event as a replacement screen. End before blocking work. Byte sinks
 * stay synchronous; ending a frame twice is harmless. */
void os_tty_frame_v1(const struct os_chardev *dev, bool begin);
bool os_tty_open(struct os_tty *tty, struct os_chardev *out);
/* Enter only at an idle canonical record boundary. Read returns one negative
 * event per key, without echo, history or completion. Unknown keys report
 * OS_TTY_BAD_KEY so clients can disarm destructive choices. Leaving discards
 * any remaining menu events and escape prefix; termios is not changed. */
bool os_tty_menu_v1(const struct os_chardev *dev, bool enabled);
/* Prepare a fresh single-y confirmation; discard queued typeahead on rearm. */
bool os_tty_confirm_y_v1(const struct os_chardev *dev);
/* Discard stale menu keys across a VT switch; never flush ordinary input. */
void os_tty_menu_focus_v1(struct os_tty *tty, bool focused);
/* After a serial idle gap: true only when a pending event was delivered. */
bool os_tty_menu_timeout_v1(struct os_tty *tty);
/* false = backpressure, drain before retrying this byte. An overlong line
 * is rejected as a whole on Enter (OS_TTY_OVERFLOW); ^U or ^C cancels it. */
bool os_tty_receive(struct os_tty *tty, uint8_t byte);
/* Physical keyboard input bypasses the serial escape decoder. */
bool os_tty_keyboard_v1(struct os_tty *tty, unsigned key);
/* COM1 replays the visible prompt through the cursor before this suffix. */
void os_tty_replay_tail_v1(const struct os_tty *tty, void (*emit)(char));
void os_tty_cancel_escape_v1(struct os_tty *tty);

#endif
