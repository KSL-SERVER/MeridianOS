#include <os/interrupts.h>
#include <os/memory.h>
#include <os/pci.h>
#include <os/scheduler.h>
#include <os/shell.h>
#include <os/virtio_blk.h>

static bool equal(const char *a, const char *b) {
    while (*a && *a == *b) { ++a; ++b; }
    return *a == *b;
}

/* TTY writes synchronously consume the whole span. These helpers have no
 * global destination; even callbacks write only to the requesting session. */
static void put(struct os_shell *s, const char *text) {
    size_t n = 0;
    while (text[n]) ++n;
    (void)os_chardev_write(&s->device, text, n);
}

static void number(struct os_shell *s, uint64_t value, unsigned base, unsigned width) {
    char digits[20]; // enough for uint64_t in decimal or hexadecimal
    unsigned n = 0;
    do {
        digits[sizeof digits - ++n] = "0123456789abcdef"[value % base];
        value /= base;
    } while (value || n < width);
    (void)os_chardev_write(&s->device, digits + sizeof digits - n, n);
}

static void decimal(struct os_shell *s, uint64_t value) {
    number(s, value, 10, 1);
}

static void tty_name(struct os_shell *s) {
    put(s, "TTY"); decimal(s, s->index + 1);
}

static void prompt(struct os_shell *s) {
    tty_name(s); put(s, " OS> ");
}

static void print_pci(const struct os_pci_function *f, void *context) {
    struct os_shell *s = context;
    number(s, f->bus, 16, 2); put(s, ":"); number(s, f->device, 16, 2);
    put(s, "."); number(s, f->function, 16, 1); put(s, " ");
    number(s, f->vendor_id, 16, 4); put(s, ":"); number(s, f->device_id, 16, 4);
    put(s, " class="); number(s, f->class_code, 16, 2); number(s, f->subclass, 16, 2);
    number(s, f->prog_if, 16, 2); put(s, "\n");
}

static void print_thread(const struct os_thread_info *t, void *context) {
    struct os_shell *s = context;
    put(s, "THREAD "); put(s, t->name);
    put(s, " id="); decimal(s, t->id);
    put(s, " state="); put(s, t->state);
    put(s, " runs="); decimal(s, t->dispatches); put(s, "\n");
}

static void command(struct os_shell *s, const char *line, struct os_termios attrs) {
    if (!*line) return;
    if (equal(line, "help")) {
        put(s, "help - commands\nmem - physical allocator and page root\n"
               "pci - enumerate PCI functions\nticks - PIT interrupt counter\n"
               "threads - show kernel thread states\nsched - run two kernel threads\n"
               "disk - test and restore a sector on the marked virtio disk\n"
               "tty - terminal settings\necho on / echo off - input echo\n"
               "raw - read one unedited byte and restore terminal settings\n"
               "Ctrl+C - cancel input    Ctrl+U - erase line\n"
               "fault - halt this VM with a diagnostic exception\n");
    } else if (equal(line, "mem")) {
        put(s, "MEM total_pages="); decimal(s, os_pages_total());
        put(s, " free_pages="); decimal(s, os_pages_free());
        put(s, " cr3=0x"); number(s, os_page_root(), 16, 16); put(s, "\n");
    } else if (equal(line, "pci")) {
        const size_t count = os_pci_walk(print_pci, s);
        put(s, "PCI functions="); decimal(s, count); put(s, "\n");
    } else if (equal(line, "ticks")) {
        put(s, "TICKS "); decimal(s, os_ticks()); put(s, "\n");
    } else if (equal(line, "threads")) {
        const uint64_t reclaimed = os_scheduler_walk(print_thread, s);
        put(s, "SCHED cooperative reclaimed="); decimal(s, reclaimed); put(s, "\n");
    } else if (equal(line, "sched")) {
        struct os_sched_result result;
        const bool ok = os_scheduler_demo(&result);
        put(s, "SCHED trace="); put(s, result.trace);
        put(s, " reclaimed="); decimal(s, result.reclaimed);
        put(s, " idle="); decimal(s, result.idle_runs);
        put(s, " ticks="); decimal(s, result.ticks); put(s, "\n");
        put(s, ok ? "SCHED demo PASS\n" : "SCHED demo FAIL\n");
    } else if (equal(line, "disk")) {
        const char *error;
        if (os_virtio_blk_test(&error)) {
            put(s, "VIRTIO-BLK: PASS lba=2 bytes=512 write/read/compare/restore\n");
        } else {
            put(s, "VIRTIO-BLK: FAIL "); put(s, error); put(s, "\n");
        }
    } else if (equal(line, "tty")) {
        tty_name(s);
        put(s, attrs.flags & OS_TTY_ICANON ? " canonical" : " raw");
        put(s, attrs.flags & OS_TTY_ECHO ? " echo=on" : " echo=off");
        put(s, attrs.flags & OS_TTY_ISIG ? " intr=on\n" : " intr=off\n");
    } else if (equal(line, "echo on") || equal(line, "echo off")) {
        const bool on = equal(line, "echo on");
        if (on) attrs.flags |= OS_TTY_ECHO;
        else attrs.flags &= ~OS_TTY_ECHO;
        if (os_tty_setattr(&s->device, &attrs))
            put(s, on ? "ECHO on\n" : "ECHO off\nType echo on to restore input echo.\n");
        else
            put(s, "TTY busy: settings unchanged.\n");
    } else if (equal(line, "raw")) {
        s->saved = attrs;
        attrs.flags = 0;
        s->raw = os_tty_setattr(&s->device, &attrs);
        put(s, s->raw ? "RAW ready: type one byte\n" : "TTY busy: settings unchanged.\n");
    } else if (equal(line, "fault")) {
        os_test_exception();
    } else {
        put(s, "Unknown command. Type help.\n");
    }
}

bool os_shell_init(struct os_shell *s, struct os_tty *tty, unsigned index) {
    if (!s || !os_tty_open(tty, &s->device)) return false;
    s->index = index;
    s->raw = false;
    put(s, "Meridian OS | "); tty_name(s);
    put(s, "\nSwitch: Alt+F1/F2 or serial Ctrl+] then 1/2.\nType help for commands.\n");
    prompt(s);
    return true;
}

bool os_shell_poll(struct os_shell *s) {
    struct os_termios attrs;
    if (!s || !os_tty_getattr(&s->device, &attrs)) return false;
    char input[OS_TTY_LINE_MAX];
    const int n = os_chardev_read(&s->device, input, s->raw ? 1 : sizeof input);
    if (!n || n == OS_CHARDEV_INVALID) return false;
    if (s->raw) {
        // Never interpret buffered raw bytes as commands. If a producer
        // batched input, stay in byte mode until the queue drains.
        if (n == 1) {
            put(s, "RAW byte=0x"); number(s, (uint8_t)input[0], 16, 2); put(s, "\n");
        }
        if (!os_tty_setattr(&s->device, &s->saved)) return true;
        s->raw = false;
    } else {
        if (!(attrs.flags & OS_TTY_ECHO)) put(s, "\n");
        if (n == OS_TTY_INTR) {
            put(s, "Interrupted\n");
        } else if (n == OS_TTY_OVERFLOW) {
            put(s, "Input too long. Line discarded.\n");
        } else {
            // A NUL or other control byte must not shorten the command,
            // especially for destructive diagnostics like fault or disk.
            bool valid = n > 0 && input[n - 1] == '\n';
            for (int i = 0; i < n - 1; ++i)
                if (input[i] < ' ' || input[i] > '~') valid = false;
            if (valid) {
                input[n - 1] = 0;
                command(s, input, attrs);
            } else {
                put(s, "Invalid command input.\n");
            }
        }
    }
    if (!s->raw) prompt(s);
    return true;
}
