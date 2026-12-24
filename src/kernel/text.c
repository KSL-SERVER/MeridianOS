#include <os/text.h>
#include <stddef.h>
#include <os/shell_modules.h>
#ifdef OS_LIVE_RESOURCE_PRELOAD_V1
#include "../resources/live.h"
#elif OS_SHELL_LOCALE
#include "shell_glyphs.h"
#endif

/* Shared by logs and TTYs. In a 6x10 cell the baseline is the boundary
 * after row 6. Lowercase bowls occupy rows 2..6, descenders 7..8.
 * Keep row 9 exclusively for the cursor, including at the right edge.
 * The 16px CJK face has 14px above that baseline and 2px below it. */
enum {
    CW = 6, PAD = 8, ASCENT = 7, DESCENT = 2,
    INK_ROWS = ASCENT + DESCENT, CH = INK_ROWS + 1,
    WIDE_SIZE = 16, WIDE_ASCENT = 14
};
_Static_assert(WIDE_ASCENT <= 2 * ASCENT && WIDE_SIZE - WIDE_ASCENT <= 2 * DESCENT,
               "CJK bitmap must fit above the cursor");

static const uint8_t letters[26][INK_ROWS] = {
    {14,17,17,31,17,17,17}, {30,17,17,30,17,17,30}, {14,17,16,16,16,17,14},
    {30,17,17,17,17,17,30}, {31,16,16,30,16,16,31}, {31,16,16,30,16,16,16},
    {14,17,16,23,17,17,15}, {17,17,17,31,17,17,17}, {14,4,4,4,4,4,14},
    {7,2,2,2,18,18,12}, {17,18,20,24,20,18,17}, {16,16,16,16,16,16,31},
    {17,27,21,21,17,17,17}, {17,25,21,19,17,17,17}, {14,17,17,17,17,17,14},
    {30,17,17,30,16,16,16}, {14,17,17,17,21,18,13}, {30,17,17,30,20,18,17},
    {15,16,16,14,1,1,30}, {31,4,4,4,4,4,4}, {17,17,17,17,17,17,14},
    {17,17,17,17,17,10,4}, {17,17,17,21,21,27,17}, {17,17,10,4,10,17,17},
    {17,17,10,4,4,4,4}, {31,1,2,4,8,16,31},
};
static const uint8_t lower[26][INK_ROWS] = {
    {0,0,14,1,15,17,15}, {16,16,30,17,17,17,30}, {0,0,14,17,16,17,14},
    {1,1,15,17,17,17,15}, {0,0,14,17,31,16,14}, {6,9,8,28,8,8,8},
    {0,0,15,17,17,17,15,1,14}, {16,16,30,17,17,17,17}, {4,0,12,4,4,4,14},
    {2,0,6,2,2,2,2,18,12}, {16,16,18,20,24,20,18}, {12,4,4,4,4,4,14},
    {0,0,26,21,21,21,21}, {0,0,30,17,17,17,17}, {0,0,14,17,17,17,14},
    {0,0,30,17,17,17,30,16,16}, {0,0,15,17,17,17,15,1,1}, {0,0,22,25,16,16,16},
    {0,0,15,16,14,1,30}, {8,8,30,8,8,9,6}, {0,0,17,17,17,17,15},
    {0,0,17,17,17,10,4}, {0,0,17,17,21,21,10}, {0,0,17,10,4,10,17},
    {0,0,17,17,17,17,15,1,14}, {0,0,31,2,4,8,31},
};
static const uint8_t digits[10][INK_ROWS] = {
    {14,17,19,21,25,17,14}, {4,12,4,4,4,4,14}, {14,17,1,2,4,8,31},
    {30,1,1,14,1,1,30}, {2,6,10,18,31,2,2}, {31,16,16,30,1,1,30},
    {14,16,16,30,17,17,14}, {31,1,2,4,8,8,8}, {14,17,17,14,17,17,14},
    {14,17,17,15,1,1,14},
};
static const uint8_t punctuation[][1 + INK_ROWS] = {
    {'.',0,0,0,0,0,4,4}, {':',0,4,4,0,4,4,0}, {'-',0,0,0,31,0,0,0},
    {'>',16,8,4,2,4,8,16}, {'=',0,0,31,0,31,0,0}, {'/',1,1,2,4,8,16,16},
    {'[',14,8,8,8,8,8,14}, {']',14,2,2,2,2,2,14}, {'?',14,17,1,2,4,0,4},
    {'(',2,4,8,8,8,4,2}, {')',8,4,2,2,2,4,8}, {'_',0,0,0,0,0,0,0,31},
    {'+',0,4,4,31,4,4,0}, {'!',4,4,4,4,4,0,4},
    {'^',4,10,17,0,0,0,0}, {'|',4,4,4,4,4,4,4}, {',',0,0,0,0,0,4,4,8},
    {'<',1,2,4,8,4,2,1}, {';',0,4,4,0,0,4,4,8}, {'~',0,0,8,21,2,0,0},
    {'%',24,25,2,4,8,19,3}, {'@',14,17,23,21,23,16,14}, {'*',0,21,14,31,14,21,0},
    {'#',10,10,31,10,31,10,10}, {'$',4,15,20,14,5,30,4}, {'&',12,18,20,8,21,18,13},
    {'{',3,4,4,8,4,4,3}, {'}',24,4,4,2,4,4,24}, {'\\',16,8,8,4,2,2,1},
    {'\'',4,4,8,0,0,0,0}, {'"',10,10,10,0,0,0,0}, {'\x60',8,4,0,0,0,0,0},
};

static const uint32_t bg = 0x101b29, ink = 0xe0edff, accent = 0x63dfd1;

static const uint8_t *glyph(char ch) {
    if ('a' <= ch && ch <= 'z') return lower[ch - 'a'];
    if ('A' <= ch && ch <= 'Z') return letters[ch - 'A'];
    if ('0' <= ch && ch <= '9') return digits[ch - '0'];
    for (unsigned i = 0; i < sizeof punctuation / sizeof *punctuation; ++i) {
        if (punctuation[i][0] == ch) return &punctuation[i][1];
    }
    return 0;
}

static unsigned slot(const struct os_text *text, unsigned row) {
    return (text->origin + row) % text->rows;
}

/* Two cells per CJK glyph. Tail and soft-wrap padding are never emitted
 * by serial replay; all glyphs live in the plane and survive VT changes. */
enum { WIDE_TAIL = 0xffff, WRAP_PAD = 0xfffe };
static const uint16_t *wide_glyph(uint16_t code) {
#if OS_SHELL_LOCALE
#ifdef OS_LIVE_RESOURCE_PRELOAD_V1
    size_t lo = 0, hi;
    const struct shell_glyph *glyphs = os_live_glyphs_v1(&hi);
#else
    size_t lo = 0, hi = sizeof shell_font.glyphs / sizeof shell_font.glyphs[0];
    const struct shell_glyph *glyphs = shell_font.glyphs;
#endif
    while (lo < hi) {
        size_t mid = lo + (hi - lo) / 2;
        const struct shell_glyph *g = &glyphs[mid];
        if (code == g->code) return g->rows;
        if (code < g->code) hi = mid;
        else lo = mid + 1;
    }
#else
    (void)code;
#endif
    return NULL;
}

/* The 1x diagnostic font is an area average, not every other bit:
 * thin strokes on odd rows or columns must not disappear. */
static uint32_t compact_ink(const uint16_t *rows, unsigned x) {
    unsigned n = 0;
    for (unsigned i = 0; i < 2; ++i) {
        n += (rows[i] >> (15 - x)) & 1u;
        n += (rows[i] >> (14 - x)) & 1u;
    }
    uint32_t color = 0;
    for (unsigned shift = 0; shift < 24; shift += 8) {
        unsigned a = (bg >> shift) & 255u, b = (ink >> shift) & 255u;
        color |= ((a * (4 - n) + b * n) / 4) << shift;
    }
    return color;
}

/* Compose each scanline before touching scanout. A changed glyph replaces
 * the preceding one in a single pass, never as a blank cell followed by ink.
 * Adjacent pixels of one colour share the same clipped surface operation. */
static void draw_runs(const struct os_surface *s, unsigned x, unsigned y,
                      const uint32_t *colors, unsigned count, unsigned scale) {
    for (unsigned i = 0; i < count;) {
        unsigned end = i + 1;
        while (end < count && colors[end] == colors[i]) ++end;
        os_surface_fill(s, x + i * scale, y, (end - i) * scale, scale, colors[i]);
        i = end;
    }
}

/* Glyphs never touch the cursor scanline. Its old and new positions can
 * differ even when both logical rows have identical text (including tails). */
static void draw(const struct os_text *text, unsigned x, unsigned y, uint16_t ch) {
    unsigned k = text->scale;
    unsigned sx = PAD + x * CW * k, sy = PAD + y * CH * k;
    const struct os_surface *s = &text->surface;
    const uint16_t *rows = ch > 127 ? wide_glyph(ch) : NULL;
    if (rows) {
        unsigned step = 2 / k;
        unsigned top = sy + ASCENT * k - WIDE_ASCENT / step;
        unsigned width = 2 * CW * k;
        uint32_t row[2 * CW * 2]; /* two cells, at most 2x */
        for (unsigned i = 0; i < width; ++i) row[i] = bg;
        os_surface_fill(s, sx, sy, width, top - sy, bg);
        for (unsigned j = 0; j < WIDE_SIZE; j += step) {
            for (unsigned i = 0; i < WIDE_SIZE; i += step) {
                row[2*k + i/step] = step == 2 ? compact_ink(rows + j, i)
                                              : (rows[j] & (0x8000u >> i) ? ink : bg);
            }
            draw_runs(s, sx, top + j/step, row, width, 1);
        }
        unsigned bottom = top + WIDE_SIZE / step;
        os_surface_fill(s, sx, bottom, width, sy + INK_ROWS * k - bottom, bg);
        return;
    }
    const uint8_t *g = ch > ' ' && ch < 128 ? glyph((char)ch) : NULL;
    if (!g) {
        os_surface_fill(s, sx, sy, CW * k, INK_ROWS * k, bg);
        return;
    }
    for (unsigned j = 0; j < INK_ROWS; ++j) {
        uint32_t row[CW];
        for (unsigned i = 0; i < CW; ++i)
            row[i] = g[j] & (16u >> i) ? ink : bg;
        draw_runs(s, sx, sy + j*k, row, CW, k);
    }
}

enum { NO_CURSOR = OS_TEXT_COLS };

static unsigned cursor_x(const struct os_text *text, unsigned y) {
    if (!text->cursor || text->row != y) return NO_CURSOR;
    return text->col == text->cols ? text->cols - 1 : text->col;
}

static void cursor_mark(const struct os_text *text, unsigned x, unsigned y, bool on) {
    if (x == NO_CURSOR) return;
    unsigned k = text->scale;
    os_surface_fill(&text->surface, PAD + x * CW * k, PAD + ((y + 1) * CH - 1) * k,
                    5 * k, k, on ? accent : bg);
}

static void cursor(const struct os_text *text, bool on) {
    if (text->visible) cursor_mark(text, cursor_x(text, text->row), text->row, on);
}

bool os_text_init(struct os_text *text, const struct os_framebuffer *fb, bool show_cursor) {
    *text = (struct os_text){0};
    if (!fb || !os_surface_init(&text->surface, fb) ||
        fb->width < 2 * PAD + CW || fb->height < 2 * PAD + CH) return false;
    unsigned k = fb->width >= 2 * PAD + 80 * CW * 2 &&
                 fb->height >= 2 * PAD + 25 * CH * 2 ? 2 : 1;
    text->scale = k;
    text->cols = (fb->width - 2 * PAD) / (CW * k);
    text->rows = (fb->height - 2 * PAD) / (CH * k);
    if (text->cols > OS_TEXT_COLS) text->cols = OS_TEXT_COLS;
    if (text->rows > OS_TEXT_ROWS) text->rows = OS_TEXT_ROWS;
    text->cursor = show_cursor;
    return true;
}

/* Space, an unused cell and a soft wrap have the same visible ink.
 * A new wide head writes both halves. An old tail that becomes a blank
 * is NOT interchangeable with a space: its former ink must disappear. */
static uint16_t cell(uint16_t ch) {
    return ch == WRAP_PAD || ch <= ' ' ? ' ' : ch;
}

static void paint_row(const struct os_text *text, unsigned y, const uint16_t *old,
                      const uint16_t *next) {
    for (unsigned x = 0; x < text->cols; ++x) {
        uint16_t ch = next ? cell(next[x]) : ' ';
        if (ch != WIDE_TAIL && (!old || cell(old[x]) != ch)) draw(text, x, y, ch);
    }
}

/* On first ownership (also panic) no other plane is trusted. Paint the
 * disjoint margins and final cell pixels, never a background underlay.
 * No heap, framebuffer reads or dependency on a pending console frame. */
static void margins(const struct os_text *text) {
    unsigned width = text->cols * CW * text->scale, height = text->rows * CH * text->scale;
    const struct os_surface *s = &text->surface;
    os_surface_fill(s, 0, 0, s->width, PAD, bg);
    os_surface_fill(s, 0, PAD, PAD, height, bg);
    os_surface_fill(s, PAD + width, PAD, s->width - PAD - width, height, bg);
    os_surface_fill(s, 0, PAD + height, s->width, s->height - PAD - height, bg);
}

static void paint(struct os_text *text, const struct os_text *old) {
    if (!text->rows) return;
    if (!old) margins(text);
    for (unsigned y = 0; y < text->rows; ++y) {
        const uint16_t *before = old ? old->lines[slot(old, y)].cells : NULL;
        paint_row(text, y, before, text->lines[slot(text, y)].cells);
        unsigned x = cursor_x(text, y);
        if (old) {
            unsigned was = cursor_x(old, y);
            if (was == x) continue;
            cursor_mark(text, was, y, false);
        } else {
            /* First paint also owns all unused pixels of the cursor row. */
            unsigned k = text->scale, sy = PAD + ((y + 1) * CH - 1) * k;
            unsigned left = (x == NO_CURSOR ? text->cols : x) * CW * k;
            os_surface_fill(&text->surface, PAD, sy, left, k, bg);
            if (x != NO_CURSOR) {
                unsigned right = left + 5 * k;
                os_surface_fill(&text->surface, PAD + right, sy, text->cols * CW * k - right, k, bg);
            }
        }
        cursor_mark(text, x, y, true);
    }
    text->visible = true;
}

void os_text_show(struct os_text *text) {
    paint(text, NULL);
}

void os_text_begin_frame(struct os_text_frame *frame, struct os_text *current) {
    if (frame->pending) return;
    frame->previous = *current;
    frame->pending = true;
    current->visible = false;
}

void os_text_present(struct os_text_frame *frame, struct os_text *next) {
    if (!frame->pending) return;
    const struct os_text *old = &frame->previous;
    const struct os_surface *a = &old->surface, *b = &next->surface;
    bool compatible = old->visible && old->cols == next->cols && old->rows == next->rows &&
                      old->scale == next->scale && a->pixels == b->pixels &&
                      a->width == b->width && a->height == b->height &&
                      a->pitch == b->pitch && a->format == b->format;
    paint(next, compatible ? old : NULL);
    frame->pending = false;
}

void os_text_clear(struct os_text *text) {
    bool move = text->visible && text->cursor && (text->row || cursor_x(text, 0) != 0);
    if (move) cursor(text, false);
    for (unsigned y = 0; y < text->rows; ++y) {
        unsigned i = slot(text, y);
        if (text->visible) paint_row(text, y, text->lines[i].cells, NULL);
        text->lines[i].continued = false;
        for (unsigned x = 0; x < text->cols; ++x) text->lines[i].cells[x] = 0;
    }
    text->row = text->col = text->origin = 0;
    text->utf8 = text->remaining = 0;
    if (move) cursor(text, true);
}

void os_text_hide(struct os_text *text) {
    text->visible = false;
}

/* Old and incoming rows are still in RAM before rotating the ring. */
static void scroll_up(const struct os_text *text) {
    for (unsigned y = 1; y < text->rows; ++y)
        paint_row(text, y - 1, text->lines[slot(text, y - 1)].cells,
                  text->lines[slot(text, y)].cells);
}

static void next_line(struct os_text *text, bool wrapped) {
    text->col = 0;
    bool scroll = text->row + 1 == text->rows;
    /* A rightward seek replays existing cells. If it crosses a soft wrap
     * previously traversed by Backspace, do not erase the rest of that
     * same logical line. A hard newline always starts a fresh row. */
    if (wrapped && !scroll && text->lines[slot(text, text->row + 1)].continued) {
        ++text->row;
        return;
    }
    if (scroll) {
        if (text->visible) scroll_up(text);
        text->origin = (text->origin + 1) % text->rows;
    } else ++text->row;
    unsigned i = slot(text, text->row);
    text->lines[i].continued = wrapped;
    for (unsigned x = 0; x < text->cols; ++x) text->lines[i].cells[x] = 0;
    if (text->visible)
        os_surface_fill(&text->surface, PAD, PAD + text->row * CH * text->scale,
                        text->cols * CW * text->scale, CH * text->scale, bg);
}

static void unlink_cell(struct os_text *text, unsigned x) {
    uint16_t *line = text->lines[slot(text, text->row)].cells;
    /* Overwriting either half of a wide glyph removes the other half. */
    unsigned other;
    if (x && line[x] == WIDE_TAIL) other = x - 1;
    else if (x + 1 < text->cols && line[x + 1] == WIDE_TAIL) other = x + 1;
    else return;
    line[other] = 0;
    if (text->visible) draw(text, other, text->row, ' ');
}

static void put_cell(struct os_text *text, uint16_t code) {
    if (code > 127 && (text->cols < 2 || !wide_glyph(code))) code = '?';
    unsigned width = code > 127 ? 2 : 1;
    if (text->col + width > text->cols) {
        if (text->col < text->cols) {
            unlink_cell(text, text->col);
            text->lines[slot(text, text->row)].cells[text->col] = WRAP_PAD;
            if (text->visible) draw(text, text->col, text->row, ' ');
        }
        next_line(text, true);
    }
    uint16_t *line = text->lines[slot(text, text->row)].cells;
    unlink_cell(text, text->col);
    if (width == 2) {
        unlink_cell(text, text->col + 1);
        line[text->col + 1] = WIDE_TAIL;
    }
    line[text->col] = code;
    if (text->visible) draw(text, text->col, text->row, code);
    text->col += width;
}

void os_text_put(struct os_text *text, char ch) {
    if (!text->rows) return; /* Early boot may only have serial output. */
    uint8_t byte = (uint8_t)ch;
    cursor(text, false);
    /* Only ASCII + three-byte BMP glyphs in the bundled subset. Decode
     * incrementally per VT; invalid bytes cannot consume the next ASCII
     * control or leave a wide cell extending past the last column. */
    if (text->remaining && (byte & 0xc0) == 0x80) {
        text->utf8 = (uint16_t)((text->utf8 << 6) | (byte & 63));
        if (!--text->remaining)
            put_cell(text, text->utf8 >= 0x800 ? text->utf8 : '?');
        cursor(text, true);
        return;
    }
    if (text->remaining) {
        text->remaining = 0;
        put_cell(text, '?');
    }
    if (byte >= 0xe0 && byte <= 0xef) {
        text->remaining = 2;
        text->utf8 = byte & 15;
    } else if (ch == '\n') {
        next_line(text, false);
    } else if (ch == '\r') {
        text->col = 0;
    } else if (ch == '\b') {
        /* Only a soft wrap belongs to this logical line. */
        if (!text->col && text->row && text->lines[slot(text, text->row)].continued) {
            --text->row;
            text->col = text->cols;
            if (text->lines[slot(text, text->row)].cells[text->col - 1] == WRAP_PAD)
                --text->col;
        }
        if (text->col) {
            --text->col;
            if (text->col && text->lines[slot(text, text->row)].cells[text->col] == WIDE_TAIL)
                --text->col;
        }
    } else if (byte >= ' ') {
        put_cell(text, byte <= '~' ? byte : '?');
    }
    cursor(text, true);
}

void os_text_replay_line(const struct os_text *text, void (*emit)(char ch)) {
    if (!text->rows) return;
    unsigned first = text->row;
    while (first && text->lines[slot(text, first)].continued) --first;
    for (unsigned y = first; y <= text->row; ++y) {
        const uint16_t *line = text->lines[slot(text, y)].cells;
        unsigned width = y == text->row ? text->col : text->cols;
        for (unsigned x = 0; x < width; ++x) {
            uint16_t code = line[x];
            if (code >= WRAP_PAD) continue;
            if (code < 128) emit(code ? (char)code : ' ');
            else {
                emit((char)(0xe0 | (code >> 12)));
                emit((char)(0x80 | ((code >> 6) & 63)));
                emit((char)(0x80 | (code & 63)));
            }
        }
    }
}
