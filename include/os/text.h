#ifndef OS_TEXT_H
#define OS_TEXT_H

#include <os/surface.h>

/* A text plane owns its scroll ring, soft wraps and cursor, not its pixels.
 * Only a visible plane draws. All planes may share one scanout surface. */
enum { OS_TEXT_COLS = 160, OS_TEXT_ROWS = 64 };
struct os_text {
    struct os_surface surface;
    struct {
        uint16_t cells[OS_TEXT_COLS];
        bool continued;
    } lines[OS_TEXT_ROWS];
    unsigned cols, rows, row, col, origin, scale;
    bool visible, cursor;
    uint16_t utf8;
    uint8_t remaining;
};

/* One caller-owned snapshot per scanout, initially zeroed. A repaint
 * suspends direct drawing on the old plane. Repeated begins coalesce; the
 * final plane (possibly another VT) is made visible at presentation. */
struct os_text_frame {
    struct os_text previous;
    bool pending;
};
void os_text_begin_frame(struct os_text_frame *frame, struct os_text *current);
void os_text_present(struct os_text_frame *frame, struct os_text *next);

bool os_text_init(struct os_text *text, const struct os_framebuffer *fb, bool cursor);
void os_text_show(struct os_text *text);
void os_text_clear(struct os_text *text);
void os_text_hide(struct os_text *text);
void os_text_put(struct os_text *text, char ch);
/* Replay only displayed text through the cursor, never private input bytes. */
void os_text_replay_line(const struct os_text *text, void (*emit)(char ch));

#endif
