#include <os/tty_input.h>
#include <limits.h>
#include <os/tty.h>

static bool valid(const struct os_chardev *dev, const void *buffer, size_t size) {
    return dev && dev->device && dev->ops && dev->ops->version == OS_CHARDEV_VERSION &&
           dev->ops->size >= sizeof *dev->ops && (buffer || !size) && size <= INT_MAX;
}

int os_chardev_read(const struct os_chardev *dev, void *dst, size_t capacity) {
    if (!valid(dev, dst, capacity) || !dev->ops->read) return OS_CHARDEV_INVALID;
    return capacity ? dev->ops->read(dev->device, dst, capacity) : 0;
}

int os_chardev_write(const struct os_chardev *dev, const void *src, size_t size) {
    if (!valid(dev, src, size) || !dev->ops->write) return OS_CHARDEV_INVALID;
    return size ? dev->ops->write(dev->device, src, size) : 0;
}

static void enqueue(struct os_tty *tty, int16_t item) {
    tty->ready[(tty->head + tty->count) % OS_TTY_QUEUE_MAX] = item;
    ++tty->count;
}

static int tty_read(void *device, void *dst, size_t capacity) {
    struct os_tty *tty = device;
    uint8_t *bytes = dst;
    size_t n = 0;
    while (n < capacity && tty->count) {
        const int16_t item = tty->ready[tty->head];
        if (item < 0 && n) break; /* deliver previous bytes before the event */
        tty->head = (tty->head + 1) % OS_TTY_QUEUE_MAX;
        --tty->count;
        if (item < 0) return item;
        bytes[n++] = (uint8_t)item;
        if (item == '\n' && (tty->attrs.flags & OS_TTY_ICANON)) break;
    }
    return (int)n;
}

static int tty_write(void *device, const void *src, size_t size) {
    struct os_tty *tty = device;
    const char *bytes = src;
    for (size_t i = 0; i < size; ++i) tty->emit(tty->context, bytes[i]);
    return (int)size;
}

static const struct os_chardev_ops tty_ops = {
    .version = OS_CHARDEV_VERSION, .size = sizeof tty_ops,
    .read = tty_read, .write = tty_write,
};

#define TTY_FLAGS (OS_TTY_ICANON | OS_TTY_ECHO | OS_TTY_ISIG | OS_TTY_ICRNL)
_Static_assert(sizeof(struct os_termios) == 16, "termios v1 layout");
_Static_assert(OS_TTY_LINE_MAX <= OS_TTY_QUEUE_MAX, "a full record must fit");

bool os_tty_init(struct os_tty *tty, os_tty_emit emit, void *context) {
    if (!tty || !emit) return false;
    *tty = (struct os_tty){
        .emit = emit, .context = context,
        .attrs = {
            .version = OS_TERMIOS_VERSION, .size = sizeof(struct os_termios),
            .flags = TTY_FLAGS, .erase = '\b', .erase2 = 127, .kill = 21, .intr = 3,
        },
    };
    return true;
}

bool os_tty_open(struct os_tty *tty, struct os_chardev *out) {
    if (!out) return false;
    if (!tty || !tty->emit) {
        *out = (struct os_chardev){0};
        return false;
    }
    *out = (struct os_chardev){ .ops = &tty_ops, .device = tty };
    return true;
}

bool os_tty_clear(const struct os_chardev *dev) {
    if (!dev || dev->ops != &tty_ops || !dev->device) return false;
    struct os_tty *tty = dev->device;
    if (!tty->clear) return false;
    tty->clear(tty->context);
    return true;
}

void os_tty_frame_v1(const struct os_chardev *dev, bool begin) {
    if (!dev || dev->ops != &tty_ops || !dev->device) return;
    struct os_tty *tty = dev->device;
    if (tty->frame) tty->frame(tty->context, begin);
}

bool os_tty_getattr(const struct os_chardev *dev, struct os_termios *out) {
    if (!out || !dev || dev->ops != &tty_ops || !dev->device) return false;
    const struct os_tty *tty = dev->device;
    *out = tty->attrs;
    return true;
}

bool os_tty_setattr(const struct os_chardev *dev, const struct os_termios *attrs) {
    if (!dev || dev->ops != &tty_ops || !dev->device || !attrs ||
        attrs->version != OS_TERMIOS_VERSION || attrs->size != sizeof *attrs ||
        (attrs->flags & ~TTY_FLAGS)) return false;
    struct os_tty *tty = dev->device;
    if (tty->menu || tty->count || tty->line.length || tty->overflow || tty->bad_key || tty->escape)
        return false;
    const uint8_t controls[] = { attrs->erase, attrs->erase2, attrs->kill, attrs->intr };
    for (unsigned i = 0; i < sizeof controls; ++i) {
        if (controls[i] == '\n' || controls[i] == '\r') return false;
        for (unsigned j = 0; j < i; ++j)
            if (controls[i] == controls[j]) return false;
    }
    tty->attrs = *attrs;
    return true;
}

/* Echo printable ASCII as one cell and control bytes as caret pairs, never
 * replaying arbitrary escape sequences into the output backend. */
static bool caret(uint8_t byte) {
    return byte < ' ' || byte == 127;
}

static char display_byte(uint8_t byte) {
    if (caret(byte)) return (char)(byte ^ 0x40);
    return byte < 128 ? (char)byte : '?';
}

static void echo_byte(struct os_tty *tty, uint8_t byte) {
    if (!(tty->attrs.flags & OS_TTY_ECHO)) return;
    if (byte != '\n' && caret(byte)) tty->emit(tty->context, '^');
    tty->emit(tty->context, byte == '\n' ? '\n' : display_byte(byte));
}

static unsigned width(const struct os_tty_line_v1 *line, unsigned from, unsigned to) {
    unsigned n = 0;
    for (unsigned i = from; i < to; ++i) n += caret(line->bytes[i]) ? 2 : 1;
    return n;
}

void os_tty_replay_tail_v1(const struct os_tty *tty, void (*emit)(char)) {
    if (!(tty->attrs.flags & OS_TTY_ECHO)) return;
    const struct os_tty_line_v1 *line = &tty->line;
    for (unsigned i = line->cursor; i < line->length; ++i) {
        if (caret(line->bytes[i])) emit('^');
        emit(display_byte(line->bytes[i]));
    }
    for (unsigned n = width(line, line->cursor, line->length); n; --n) emit('\b');
}

static void back(struct os_tty *tty, unsigned cells) {
    while (cells--) tty->emit(tty->context, '\b');
}

/* Use the same soft-wrap-aware operations as ordinary console echo. Never
 * output user-provided control bytes or use CR to seek across display rows. */
static void seek(struct os_tty *tty, unsigned at) {
    struct os_tty_line_v1 *line = &tty->line;
    if (tty->attrs.flags & OS_TTY_ECHO) {
        back(tty, width(line, at, line->cursor));
        for (unsigned i = line->cursor; i < at; ++i) echo_byte(tty, line->bytes[i]);
    }
    line->cursor = at;
}

static void redraw(struct os_tty *tty, const struct os_tty_line_v1 *next) {
    if (!(tty->attrs.flags & OS_TTY_ECHO)) return;
    const struct os_tty_line_v1 *old = &tty->line;
    unsigned start = 0;
    while (start < old->length && start < next->length &&
           old->bytes[start] == next->bytes[start]) ++start;
    if (start == old->length && start == next->length) {
        seek(tty, next->cursor);
        return;
    }
    /* Keep the standard BS space BS transcript for trailing erasure. */
    if (start == next->length && next->cursor == start && old->cursor == old->length) {
        for (unsigned n = width(old, start, old->length); n; --n) tty_write(tty, "\b \b", 3);
        return;
    }
    seek(tty, start);
    for (unsigned i = start; i < next->length; ++i) echo_byte(tty, next->bytes[i]);
    unsigned before = width(old, start, old->length), after = width(next, start, next->length);
    unsigned padding = before > after ? before - after : 0;
    for (unsigned i = 0; i < padding; ++i) tty->emit(tty->context, ' ');
    back(tty, padding + width(next, next->cursor, next->length));
}

_Static_assert(sizeof(struct os_tty_line_v1) == 136 && OS_TTY_LINE_MAX == 128,
               "TTY editor ABI v1 changed");

static bool printable(const struct os_tty_line_v1 *line) {
    if (line->length >= OS_TTY_LINE_MAX || line->cursor > line->length ||
        line->bytes[line->length]) return false;
    for (unsigned i = 0; i < line->length; ++i)
        if (line->bytes[i] < ' ' || line->bytes[i] > '~') return false;
    return true;
}

static void edit(struct os_tty *tty, unsigned key) {
    if (tty->overflow) return;
    struct os_tty_line_v1 next = tty->line;
    bool literal = true;
    if (tty->editor && (key == OS_TTY_KEY_UP || key == OS_TTY_KEY_DOWN || key == '\t') &&
        !tty->bad_key && (tty->attrs.flags & OS_TTY_ECHO) && printable(&next)) {
        enum os_tty_request_v1 request = key == OS_TTY_KEY_UP ? OS_TTY_PREVIOUS :
                                        key == OS_TTY_KEY_DOWN ? OS_TTY_NEXT : OS_TTY_COMPLETE;
        /* Candidate output must start below the entire wrapped line. */
        if (request == OS_TTY_COMPLETE) seek(tty, tty->line.length);
        enum os_tty_reply_v1 result = tty->editor(tty->client, request, &next);
        if (!printable(&next)) {
            tty->bad_key = true;
            return;
        }
        if (result == OS_TTY_REPRINT) tty->line = (struct os_tty_line_v1){0};
        literal = result == OS_TTY_LITERAL;
    }
    if (literal && (key == OS_TTY_KEY_UP || key == OS_TTY_KEY_DOWN)) return;
    if (literal && !os_tty_edit_v1(&next, key)) {
        tty->overflow = true;
        return;
    }
    redraw(tty, &next);
    tty->line = next;
}

static void reset(struct os_tty *tty) {
    if (tty->editor) (void)tty->editor(tty->client, OS_TTY_RESET, &(struct os_tty_line_v1){0});
    tty->line = (struct os_tty_line_v1){0};
    tty->overflow = tty->bad_key = false;
    tty->escape = 0;
}

static bool submit(struct os_tty *tty) {
    /* Commit the entire record or nothing. Never let a truncated prefix
     * become a valid command, even after backspacing an overlong line. */
    const struct os_tty_line_v1 *line = &tty->line;
    if (tty->overflow || tty->bad_key || tty->escape) {
        if (tty->count == OS_TTY_QUEUE_MAX) return false;
        enqueue(tty, tty->overflow ? OS_TTY_OVERFLOW : OS_TTY_BAD_KEY);
    } else {
        if (OS_TTY_QUEUE_MAX - tty->count < line->length + 1) return false;
        for (unsigned i = 0; i < line->length; ++i) enqueue(tty, (uint8_t)line->bytes[i]);
        enqueue(tty, '\n');
    }
    seek(tty, line->length);
    reset(tty);
    echo_byte(tty, '\n');
    return true;
}

_Static_assert(OS_TTY_ICANON == 1 && OS_TTY_ISIG == 4 && OS_TTY_ICRNL == 8,
               "TTY classifier ABI v1 flags changed");

void os_tty_cancel_escape_v1(struct os_tty *tty) {
    if (tty->escape && !tty->menu) tty->bad_key = true;
    tty->escape = 0;
}

void os_tty_menu_focus_v1(struct os_tty *tty, bool focused) {
    if (!tty || !tty->menu) return;
    /* The input pump drains all VTs, including hidden ones. Drop old
     * confirmations before the next read, even on loss of focus. */
    tty->head = tty->count = 0;
    tty->escape = 0;
    if (focused || tty->confirm_y) enqueue(tty, OS_TTY_MENU_RESUME);
}

bool os_tty_menu_v1(const struct os_chardev *dev, bool enabled) {
    if (!dev || dev->ops != &tty_ops || !dev->device) return false;
    struct os_tty *tty = dev->device;
    if (tty->menu == enabled) return true;
    if (enabled) {
        if (!(tty->attrs.flags & OS_TTY_ICANON) || tty->count || tty->line.length ||
            tty->overflow || tty->bad_key || tty->escape) return false;
    } else {
        tty->confirm_y = false;
        os_tty_menu_focus_v1(tty, false);
    }
    tty->menu = enabled;
    tty->confirm_cr = false;
    return true;
}

bool os_tty_confirm_y_v1(const struct os_chardev *dev) {
    if (!dev || dev->ops != &tty_ops || !dev->device) return false;
    struct os_tty *tty = dev->device;
    if (tty->menu && !tty->confirm_y) return false;
    if (!os_tty_menu_v1(dev, true)) return false;
    tty->confirm_y = true;
    tty->head = tty->count = tty->escape = 0;
    return true;
}

static bool menu_key(struct os_tty *tty, unsigned key, bool serial) {
    if (tty->count == OS_TTY_QUEUE_MAX) return false;
    if ((tty->attrs.flags & OS_TTY_ISIG) && key == tty->attrs.intr) {
        tty->escape = 0;
        enqueue(tty, OS_TTY_INTR);
        return true;
    }
    if (serial) {
        const uint32_t decoded = os_tty_menu_decode_v1(tty->escape, key);
        tty->escape = decoded >> 16;
        key = decoded & 0xffffu;
        if (key == OS_TTY_KEY_WAIT) return true;
    } else {
        /* A PS/2 key is complete, never a continuation of a UART prefix. */
        tty->escape = 0;
    }
    if (tty->confirm_y) {
        /* CRLF is one Enter on COM1. Never treat a line paste as a new prompt. */
        const bool skip_lf = serial && key == '\n' && tty->confirm_cr;
        tty->confirm_cr = serial && key == '\r';
        if (skip_lf) return true;
        if (key == 'y') enqueue(tty, OS_TTY_CONFIRM_Y);
        else if (key == '\r' || key == '\n') enqueue(tty, OS_TTY_MENU_ENTER);
        else enqueue(tty, OS_TTY_BAD_KEY);
        return true;
    }
    switch (key) {
    case OS_TTY_KEY_UP:   enqueue(tty, OS_TTY_MENU_UP); break;
    case OS_TTY_KEY_DOWN: enqueue(tty, OS_TTY_MENU_DOWN); break;
    case '\r': case '\n':  enqueue(tty, OS_TTY_MENU_ENTER); break;
    case 27:              enqueue(tty, OS_TTY_MENU_BACK); break;
    default:              enqueue(tty, OS_TTY_BAD_KEY); break;
    }
    return true;
}

bool os_tty_menu_timeout_v1(struct os_tty *tty) {
    return tty && tty->menu && tty->escape && menu_key(tty, OS_TTY_KEY_WAIT, true);
}

static bool receive(struct os_tty *tty, uint8_t byte, bool serial) {
    const struct os_termios *a = &tty->attrs;
    const uint32_t classified = os_tty_classify_v1(byte, a->flags, a->intr,
                                                    a->kill, a->erase, a->erase2);
    byte = (uint8_t)classified;
    const uint32_t action = classified >> 8;
    if (action == OS_TTY_INPUT_INTERRUPT_V1) {
        if (tty->count == OS_TTY_QUEUE_MAX) return false;
        seek(tty, tty->line.length);
        reset(tty);
        enqueue(tty, OS_TTY_INTR);
        echo_byte(tty, byte);
        echo_byte(tty, '\n');
    } else if (action == OS_TTY_INPUT_RAW_V1) {
        if (tty->count == OS_TTY_QUEUE_MAX) return false;
        enqueue(tty, byte);
        echo_byte(tty, byte);
    } else if (action == OS_TTY_INPUT_SUBMIT_V1) {
        return submit(tty);
    } else if (action == OS_TTY_INPUT_KILL_V1) {
        redraw(tty, &(struct os_tty_line_v1){0});
        reset(tty);
    } else if (action == OS_TTY_INPUT_ERASE_V1) {
        if (serial) os_tty_cancel_escape_v1(tty);
        edit(tty, OS_TTY_KEY_BACKSPACE);
    } else if (serial && tty->editor) {
        const uint32_t decoded = os_tty_decode_v1(tty->escape, byte);
        tty->escape = decoded >> 16;
        const unsigned key = decoded & 0xffffu;
        if (key == OS_TTY_KEY_INVALID) tty->bad_key = true;
        else if (key != OS_TTY_KEY_WAIT) edit(tty, key);
    } else {
        edit(tty, byte);
    }
    return true;
}

bool os_tty_receive(struct os_tty *tty, uint8_t byte) {
    if (!tty || !tty->emit) return false;
    return tty->menu ? menu_key(tty, byte, true) : receive(tty, byte, true);
}

bool os_tty_keyboard_v1(struct os_tty *tty, unsigned key) {
    if (!tty || !tty->emit) return false;
    if (tty->menu) return menu_key(tty, key, false);
    if (key <= 255) return receive(tty, (uint8_t)key, false);
    if (tty->editor && (tty->attrs.flags & OS_TTY_ICANON) &&
        key >= OS_TTY_KEY_UP && key <= OS_TTY_KEY_DELETE) edit(tty, key);
    return true;
}
