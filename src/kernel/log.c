#include <os/log.h>
#include <os/surface.h>

void os_serial_putchar(char ch);
_Noreturn void os_arch_halt(void);

// Original 5×7 diagnostic alphabet. Lowercase input is drawn in uppercase;
// the serial stream keeps the original case.
static const uint8_t letters[26][7] = {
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
static const uint8_t digits[10][7] = {
    {14,17,19,21,25,17,14}, {4,12,4,4,4,4,14}, {14,17,1,2,4,8,31},
    {30,1,1,14,1,1,30}, {2,6,10,18,31,2,2}, {31,16,16,30,1,1,30},
    {14,16,16,30,17,17,14}, {31,1,2,4,8,8,8}, {14,17,17,14,17,17,14},
    {14,17,17,15,1,1,14},
};
static const uint8_t punctuation[][8] = {
    {'.',0,0,0,0,0,4,4}, {':',0,4,4,0,4,4,0}, {'-',0,0,0,31,0,0,0},
    {'>',16,8,4,2,4,8,16}, {'=',0,0,31,0,31,0,0}, {'/',1,1,2,4,8,16,16},
    {'[',14,8,8,8,8,8,14}, {']',14,2,2,2,2,2,14}, {'?',14,17,1,2,4,0,4},
    {'(',2,4,8,8,8,4,2}, {')',8,4,2,2,2,4,8}, {'_',0,0,0,0,0,0,31},
    {'+',0,4,4,31,4,4,0}, {'!',4,4,4,4,4,0,4},
};

enum { COLS = 160, ROWS = 64, CW = 8, CH = 12, PAD = 8 };
static const uint32_t bg = 0x101b29, ink = 0xe0edff;
static struct os_surface screen;
static char lines[ROWS][COLS];
static unsigned cols, rows, row, col, origin;

static const uint8_t *glyph(char ch) {
    if ('a' <= ch && ch <= 'z') ch -= 'a' - 'A';
    if ('A' <= ch && ch <= 'Z') return letters[ch - 'A'];
    if ('0' <= ch && ch <= '9') return digits[ch - '0'];
    for (unsigned i = 0; i < sizeof punctuation / sizeof *punctuation; ++i) {
        if (punctuation[i][0] == ch) return &punctuation[i][1];
    }
    return 0;
}

static void draw(unsigned x, unsigned y, char ch) {
    const unsigned sx = PAD + x * CW, sy = PAD + y * CH;
    os_surface_fill(&screen, sx, sy, CW, CH, bg);
    const uint8_t *g = glyph(ch);
    if (!g) return;
    for (unsigned j = 0; j < 7; ++j) {
        for (unsigned i = 0; i < 5; ++i) {
            if (g[j] & (16u >> i)) os_surface_fill(&screen, sx + 1 + i, sy + 2 + j, 1, 1, ink);
        }
    }
}

void os_log_screen_init(const struct os_framebuffer *fb) {
    if (!os_surface_init(&screen, fb) || screen.width < 2 * PAD + CW ||
        screen.height < 2 * PAD + CH) return;
    cols = (screen.width - 2 * PAD) / CW;
    rows = (screen.height - 2 * PAD) / CH;
    if (cols > COLS) cols = COLS;
    if (rows > ROWS) rows = ROWS;
    os_surface_fill(&screen, 0, 0, screen.width, screen.height, bg);
}

static void next_line(void) {
    col = 0;
    if (row + 1 < rows) {
        ++row;
        return;
    }
    origin = (origin + 1) % rows;
    for (unsigned x = 0; x < cols; ++x) lines[(origin + row) % rows][x] = 0;
    for (unsigned y = 0; y < rows; ++y)
        for (unsigned x = 0; x < cols; ++x) draw(x, y, lines[(origin + y) % rows][x]);
}

void os_log_char(char ch) {
    if (ch == '\n') os_serial_putchar('\r');
    os_serial_putchar(ch);
    if (!rows) return;
    if (ch == '\n') { next_line(); return; }
    if (ch == '\b') {
        if (col) --col;
        return;
    }
    if (ch < ' ' || ch > '~') return;
    // Wrap only on the next character, so trailing newline isn't doubled.
    if (col >= cols) next_line();
    lines[(origin + row) % rows][col] = ch;
    draw(col++, row, ch);
}

void os_log(const char *s) {
    while (*s) os_log_char(*s++);
}

void os_log_hex(uint64_t value) {
    const char *hex = "0123456789abcdef";
    os_log("0x");
    for (int i = 60; i >= 0; i -= 4) os_log_char(hex[(value >> i) & 15]);
}

void os_log_uint(uint64_t value) {
    char buf[20];
    unsigned n = 0;
    do {
        buf[n++] = (char)('0' + value % 10);
        value /= 10;
    } while (value);
    while (n) os_log_char(buf[--n]);
}

_Noreturn void os_panic(const char *reason) {
    __asm__ volatile("cli" ::: "memory");
    os_log("\nPANIC: ");
    os_log(reason);
    os_log("\n");
    os_arch_halt();
}
