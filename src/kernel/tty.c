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
    if (tty->count || tty->used || tty->overflow) return false;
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

static void echo_byte(struct os_tty *tty, uint8_t byte) {
    if (!(tty->attrs.flags & OS_TTY_ECHO)) return;
    if (byte != '\n' && caret(byte)) {
        tty->emit(tty->context, '^');
        byte ^= 0x40;
    }
    tty->emit(tty->context, byte < 128 ? (char)byte : '?');
}

static void erase_one(struct os_tty *tty) {
    const uint8_t byte = tty->edit[--tty->used];
    if (!(tty->attrs.flags & OS_TTY_ECHO)) return;
    tty_write(tty, "\b \b\b \b", caret(byte) ? 6 : 3);
}

static bool submit(struct os_tty *tty) {
    /* Commit the entire record or nothing. Never let a truncated prefix
     * become a valid command, even after backspacing an overlong line. */
    if (tty->overflow) {
        if (tty->count == OS_TTY_QUEUE_MAX) return false;
        enqueue(tty, OS_TTY_OVERFLOW);
    } else {
        if (OS_TTY_QUEUE_MAX - tty->count < tty->used + 1) return false;
        for (unsigned i = 0; i < tty->used; ++i) enqueue(tty, tty->edit[i]);
        enqueue(tty, '\n');
    }
    tty->used = 0;
    tty->overflow = false;
    echo_byte(tty, '\n');
    return true;
}

_Static_assert(OS_TTY_ICANON == 1 && OS_TTY_ISIG == 4 && OS_TTY_ICRNL == 8,
               "TTY classifier ABI v1 flags changed");

bool os_tty_receive(struct os_tty *tty, uint8_t byte) {
    if (!tty || !tty->emit) return false;
    const struct os_termios *a = &tty->attrs;
    const uint32_t classified = os_tty_classify_v1(byte, a->flags, a->intr,
                                                    a->kill, a->erase, a->erase2);
    byte = (uint8_t)classified;
    const uint32_t action = classified >> 8;
    if (action == OS_TTY_INPUT_INTERRUPT_V1) {
        if (tty->count == OS_TTY_QUEUE_MAX) return false;
        tty->used = 0;
        tty->overflow = false;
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
        while (tty->used) erase_one(tty);
        tty->overflow = false;
    } else if (action == OS_TTY_INPUT_ERASE_V1) {
        if (tty->used && !tty->overflow) erase_one(tty);
    } else if (tty->used == sizeof tty->edit) {
        tty->overflow = true;
    } else {
        tty->edit[tty->used++] = byte;
        echo_byte(tty, byte);
    }
    return true;
}
