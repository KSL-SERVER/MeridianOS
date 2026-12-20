#include <assert.h>
#include <string.h>
#include <os/console.h>
#include <os/interrupts.h>
#include <os/log.h>

/* Synthetic keyboard/serial sources, actual input pump, TTY and renderer. */
static int key = -1, uart = -1;
static char output[4096];
static unsigned length;
static bool detached;

void os_log_detach(void) { detached = true; }

void os_serial_putchar(char ch) {
    assert(detached && length + 1 < sizeof output);
    output[length++] = ch;
    output[length] = 0;
}

int os_keyboard_pop(void) {
    int value = key;
    key = -1;
    return value;
}

int os_serial_getchar(void) {
    int value = uart;
    uart = -1;
    return value;
}

static void inject(int *source, int event) {
    *source = event;
    assert(os_console_poll() && *source == -1);
}

static void serial(const char *s) {
    while (*s) inject(&uart, (uint8_t)*s++);
}

int main(void) {
    /* Tiny 8x3 cell grid forces both soft wraps and scrolling. */
    static uint8_t pixels[64 * 46 * 4], saved[sizeof pixels];
    struct os_framebuffer fb = {
        .base = (uintptr_t)pixels, .size = sizeof pixels, .width = 64,
        .height = 46, .pitch = 64 * 4, .format = OS_PIXEL_RGBX,
    };
    struct os_chardev a, b;
    struct os_termios attrs;
    uint8_t bytes[OS_TTY_QUEUE_MAX];
    assert(!os_console_init(NULL) && !detached);
    assert(os_console_init(&fb) && detached && os_console_active() == 0);
    assert(!os_console_tty(OS_CONSOLE_COUNT) && !os_console_poll());
    assert(os_tty_open(os_console_tty(0), &a) && os_tty_open(os_console_tty(1), &b));
    serial("abc\ndef\nghi\n");
    for (unsigned i = 0; i < 3; ++i)
        assert(os_chardev_read(&a, bytes, sizeof bytes) == 4);
    serial("123456789");
    inject(&key, '\b');
    inject(&key, '\b');
    inject(&key, 'x');
    serial("yz");
    memcpy(saved, pixels, sizeof pixels);
    unsigned offset = length;
    assert(os_chardev_write(&b, "second> ", 8) == 8);
    assert(offset == length && !memcmp(pixels, saved, sizeof pixels));
    inject(&key, OS_KEY_ALT_F2);
    assert(os_console_active() == 1 && memcmp(pixels, saved, sizeof pixels));
    assert(!strcmp(output + offset, "\r\n[VT2]\r\nsecond> "));
    assert(os_tty_getattr(&b, &attrs));
    attrs.flags &= ~OS_TTY_ECHO;
    assert(os_tty_setattr(&b, &attrs));
    offset = length;
    serial("private");
    assert(length == offset);
    serial("\0351");
    assert(os_console_active() == 0 && !memcmp(pixels, saved, sizeof pixels));
    assert(!strcmp(output + offset, "\r\n[VT1]\r\n1234567xyz"));
    serial("\r\n");
    assert(os_chardev_read(&a, bytes, sizeof bytes) == 11);
    assert(!memcmp(bytes, "1234567xyz\n", 11) && !os_chardev_read(&a, bytes, sizeof bytes));
    offset = length;
    serial("\0352");
    assert(!strcmp(output + offset, "\r\n[VT2]\r\nsecond> "));
    inject(&key, '\n');
    assert(os_chardev_read(&b, bytes, sizeof bytes) == 8);
    assert(!memcmp(bytes, "private\n", 8) && !strstr(output, "private"));

    /* A console switch between serial CR and LF must not submit another
     * line, especially not one belonging to the newly selected VT. */
    serial("split\r");
    assert(os_chardev_read(&b, bytes, sizeof bytes) == 6);
    inject(&key, OS_KEY_ALT_F1);
    serial("\n");
    assert(os_chardev_read(&a, bytes, sizeof bytes) == 0);
    /* Mode changes on CR may precede its paired LF. Subsequent raw CRLF
     * must remain two independent bytes. No reserved switch prefix in raw. */
    assert(os_console_active() == 0);
    serial("raw\r");
    assert(os_chardev_read(&a, bytes, sizeof bytes) == 4);
    assert(os_tty_getattr(&a, &attrs));
    attrs.flags = 0;
    assert(os_tty_setattr(&a, &attrs));
    serial("\n\r\n\0352");
    inject(&uart, 0);
    inject(&uart, 0xff);
    assert(os_console_active() == 0);
    assert(os_chardev_read(&a, bytes, sizeof bytes) == 6);
    assert(!memcmp(bytes, "\r\n\0352\0\xff", 6));

    /* Don't discard the input event which encountered a full receive queue. */
    for (unsigned i = 0; i < sizeof bytes; ++i) inject(&key, 'x');
    inject(&uart, 'y');
    assert(!os_console_poll());
    assert(os_chardev_read(&a, bytes, sizeof bytes) == (int)sizeof bytes);
    assert(os_console_poll() && os_chardev_read(&a, bytes, sizeof bytes) == 1);
    assert(bytes[0] == 'y' && !os_console_poll());
    return 0;
}
