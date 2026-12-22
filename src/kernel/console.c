#include <os/console.h>
#include <os/interrupts.h>
#include <os/log.h>
#include <os/text.h>

static struct vt {
    struct os_tty tty;
    struct os_chardev handle;
    struct os_text screen;
    bool composing;
} vt[OS_CONSOLE_COUNT];
/* The BSP input pump and its consumers serialize access to a single
 * scanout. Only a full replacement snapshots it, not ordinary output. */
static struct os_text_frame scanout;
static unsigned active;
static bool serial_first, serial_cr, serial_prefix;
static int pending = -1;
static bool pending_serial, pending_menu;
static uint64_t (*clock_ticks)(void);
static uint64_t last_serial;
/* At least one tick, even on a platform with a coarser timer. */
enum { MENU_GAP = (OS_TICKS_PER_SECOND * 120u + 999u) / 1000u };

/* The first Shell gets to replace the boot log with its complete greeting.
 * A direct console client without Shell framing takes over at its first
 * write, clear or poll. A pending menu resume still belongs to its consumer. */
static void present_direct(struct vt *plane) {
    if (scanout.pending && !plane->composing && !plane->tty.menu)
        os_text_present(&scanout, &plane->screen);
}

static void emit(void *context, char ch) {
    struct vt *plane = context;
    os_text_put(&plane->screen, ch);
    if (plane == &vt[active]) {
        present_direct(plane);
        if (ch == '\n') os_serial_putchar('\r');
        os_serial_putchar(ch);
    }
}

static void frame(void *context, bool begin) {
    struct vt *plane = context;
    plane->composing = begin;
    if (!begin && plane == &vt[active]) os_text_present(&scanout, &plane->screen);
}

static void clear(void *context) {
    struct vt *plane = context;
    if (plane->composing && plane == &vt[active])
        os_text_begin_frame(&scanout, &plane->screen);
    os_text_clear(&plane->screen);
    if (plane == &vt[active]) {
        present_direct(plane);
        const char *seq = "\033[2J\033[H";
        while (*seq) os_serial_putchar(*seq++);
    }
}

static void mark_vt(unsigned index) {
    const char *mark = index == 0 ? "\r\n[VT1]\r\n" : "\r\n[VT2]\r\n";
    while (*mark) os_serial_putchar(*mark++);
}

static void select_vt(unsigned index) {
    /* CRLF belongs to the UART even if a keyboard switch intervenes. */
    serial_prefix = false;
    if (vt[active].tty.menu) os_tty_menu_focus_v1(&vt[active].tty, false);
    else os_tty_cancel_escape_v1(&vt[active].tty);
    os_text_begin_frame(&scanout, &vt[active].screen);
    active = index;
    /* A menu's resume event disarms its last dangerous choice. Commit
     * that result directly, never an intermediate stale selection. */
    present_direct(&vt[index]);
    /* Serial is a transcript: mark the switch and resume the input line.
     * The framebuffer, not COM1, replays the full display. */
    mark_vt(index);
    if (vt[index].tty.menu) {
        /* Menus need a full redraw on COM1, not just the last line. */
        os_tty_menu_focus_v1(&vt[index].tty, true);
        return;
    }
    os_text_replay_line(&vt[index].screen, os_serial_putchar);
    os_tty_replay_tail_v1(&vt[index].tty, os_serial_putchar);
}

void os_console_reset_v1(void) {
    scanout.pending = false;
    for (unsigned i = 0; i < OS_CONSOLE_COUNT; ++i) {
        os_text_hide(&vt[i].screen);
        vt[i].handle = (struct os_chardev){0};
    }
    serial_first = serial_cr = serial_prefix = false;
    active = 0;
    pending = -1;
    clock_ticks = 0;
}

bool os_console_init(const struct os_framebuffer *fb) {
    return os_console_init_timed_v1(fb, 0);
}

bool os_console_init_timed_v1(const struct os_framebuffer *fb, uint64_t (*ticks)(void)) {
    scanout.pending = false;
    for (unsigned i = 0; i < OS_CONSOLE_COUNT; ++i) {
        if (!os_text_init(&vt[i].screen, fb, true) ||
            !os_tty_init(&vt[i].tty, emit, &vt[i]) ||
            !os_tty_open(&vt[i].tty, &vt[i].handle)) return false;
        vt[i].tty.clear = clear;
        vt[i].tty.frame = frame;
        vt[i].composing = false;
    }
    serial_first = serial_cr = serial_prefix = false;
    clock_ticks = ticks;
    pending = -1;
    os_log_detach();
    active = 0;
    os_text_begin_frame(&scanout, &vt[active].screen);
    mark_vt(active);
    return true;
}

struct os_tty *os_console_tty(unsigned index) {
    return index < OS_CONSOLE_COUNT ? &vt[index].tty : 0;
}

unsigned os_console_active(void) {
    return active;
}

/* Serial Ctrl+] 1/2 selects a VT in canonical mode. Double the prefix to
 * type it literally. Noncanonical mode does not reserve any byte. */
static bool serial_control(uint8_t byte) {
    struct os_termios attrs;
    if (!os_tty_getattr(&vt[active].handle, &attrs)) return false;
    /* Test the previous CR's mode, not the new one: "raw\r\n" may
     * already have changed attributes by the time the LF arrives. */
    const bool skip = serial_cr && byte == '\n';
    serial_cr = byte == '\r' && (attrs.flags & OS_TTY_ICRNL);
    const bool prefix = serial_prefix;
    serial_prefix = false;
    if (skip) return true;
    if (!(attrs.flags & OS_TTY_ICANON)) return false;
    if (prefix && (byte == '1' || byte == '2')) {
        unsigned index = byte - '1';
        if (index != active) select_vt(index);
        return true;
    }
    if (!prefix && byte == 0x1d) {
        serial_prefix = true;
        return true;
    }
    return false;
}

static bool receive(bool serial, int event) {
    struct os_tty *tty = &vt[active].tty;
    if (!serial) return os_tty_keyboard_v1(tty, (unsigned)event);
    if (!os_tty_receive(tty, (uint8_t)event)) return false;
    if (tty->menu && tty->escape && clock_ticks) last_serial = clock_ticks();
    return true;
}

bool os_console_poll(void) {
    present_direct(&vt[active]);
    struct os_tty *tty = &vt[active].tty;
    /* Backpressure preserves the byte and its VT until the consumer reads.
     * Never replay a menu key into the shell after its menu was dismissed. */
    if (pending >= 0) {
        if (pending_menu == tty->menu && !receive(pending_serial, pending)) return false;
        pending = -1;
        return true;
    }

    /* Alternate priority so a busy input device cannot starve the other. */
    bool serial = serial_first;
    int event = serial ? os_serial_getchar() : os_keyboard_pop();
    if (event < 0) {
        serial = !serial;
        event = serial ? os_serial_getchar() : os_keyboard_pop();
    }
    if (event < 0) {
        /* Check time only after draining available input: a slow redraw
         * must not split an arrow already buffered by the UART. */
        if (!tty->menu || !tty->escape) return false;
        if (clock_ticks && clock_ticks() - last_serial < MENU_GAP) return false;
        return os_tty_menu_timeout_v1(tty);
    }
    serial_first = !serial;
    if (event == OS_KEY_ALT_F1 || event == OS_KEY_ALT_F2) {
        unsigned index = event == OS_KEY_ALT_F1 ? 0 : 1;
        if (index != active) select_vt(index);
    } else if (!serial || !serial_control((uint8_t)event)) {
        if (!receive(serial, event)) {
            pending = event;
            pending_serial = serial;
            pending_menu = tty->menu;
        }
    }
    return true;
}
