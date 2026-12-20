#include <assert.h>
#include <string.h>
#include <os/tty.h>

struct fixture {
    struct os_tty tty;
    struct os_chardev dev;
    struct os_termios attrs;
    char output[2048];
    size_t written;
};

static void emit(void *context, char ch) {
    struct fixture *f = context;
    assert(f->written < sizeof f->output);
    f->output[f->written++] = ch;
}

static void setup(struct fixture *f) {
    f->written = 0;
    assert(os_tty_init(&f->tty, emit, f));
    assert(os_tty_open(&f->tty, &f->dev));
    assert(os_tty_getattr(&f->dev, &f->attrs));
}

static void feed(struct fixture *f, const char *s) {
    while (*s) assert(os_tty_receive(&f->tty, (uint8_t)*s++));
}

static void expect(struct fixture *f, const char *s) {
    char buf[OS_TTY_LINE_MAX];
    assert(os_chardev_read(&f->dev, buf, sizeof buf) == (int)strlen(s));
    assert(!memcmp(buf, s, strlen(s)));
}

static void test_interfaces(void) {
    struct fixture a = {0};
    assert(!os_tty_init(&a.tty, NULL, &a));
    assert(!os_tty_open(&a.tty, &a.dev));
    setup(&a);
    struct os_chardev_ops ops = *a.dev.ops;
    struct os_chardev bad = { .ops = &ops, .device = a.dev.device };
    ++ops.version;
    assert(os_chardev_write(&bad, "a", 1) == OS_CHARDEV_INVALID);
    --ops.version;
    --ops.size;
    char ch;
    assert(os_chardev_read(&bad, &ch, 1) == OS_CHARDEV_INVALID);
    assert(os_chardev_read(&a.dev, NULL, 1) == OS_CHARDEV_INVALID);
    assert(os_chardev_write(&a.dev, "a", SIZE_MAX) == OS_CHARDEV_INVALID);
    assert(os_chardev_write(&a.dev, NULL, 0) == 0);
    assert(a.attrs.version == OS_TERMIOS_VERSION && a.attrs.size == sizeof a.attrs);
    assert(a.attrs.flags == (OS_TTY_ICANON | OS_TTY_ECHO | OS_TTY_ISIG | OS_TTY_ICRNL));
    struct os_termios t = a.attrs;
    ++t.version;
    assert(!os_tty_setattr(&a.dev, &t));
    t = a.attrs;
    --t.size;
    assert(!os_tty_setattr(&a.dev, &t));
    t = a.attrs;
    t.flags = UINT32_MAX;
    assert(!os_tty_setattr(&a.dev, &t));
    t = a.attrs;
    t.erase = t.intr;
    assert(!os_tty_setattr(&a.dev, &t));
    t.erase = '\n';
    assert(!os_tty_setattr(&a.dev, &t));
    assert(os_tty_getattr(&a.dev, &t) && !memcmp(&a.attrs, &t, sizeof t));
    assert(!a.written);
    assert(!os_tty_open(NULL, &a.dev));
    assert(os_chardev_read(&a.dev, &ch, 1) == OS_CHARDEV_INVALID);
}

static void test_independent_lines(void) {
    struct fixture a, b;
    setup(&a);
    setup(&b);
    feed(&a, "\bme");
    expect(&a, ""); /* partial line remains private */
    struct os_chardev second;
    assert(os_tty_open(&a.tty, &second));
    a.attrs.flags = 0;
    assert(!os_tty_setattr(&second, &a.attrs));
    feed(&b, "ax\bck\177\r");
    expect(&b, "ac\n");
    assert(b.written == 11 && !memcmp(b.output, "ax\b \bck\b \b\n", b.written));
    feed(&a, "m\rpci\npartial\003ticks\n");
    assert(!os_tty_setattr(&second, &a.attrs));
    char buf[OS_TTY_LINE_MAX];
    assert(os_chardev_read(&second, buf, 2) == 2 && !memcmp(buf, "me", 2));
    expect(&a, "m\n");
    expect(&a, "pci\n");
    assert(os_chardev_read(&a.dev, NULL, 0) == 0);
    assert(os_chardev_read(&a.dev, buf, sizeof buf) == OS_TTY_INTR);
    expect(&a, "ticks\n");
    expect(&a, "");
    const char transcript[] = "mem\npci\npartial^C\nticks\n";
    assert(a.written == sizeof transcript - 1 && !memcmp(a.output, transcript, a.written));
    feed(&b, "\033\b");
    assert(b.written == 19 && !memcmp(b.output + 11, "^[\b \b\b \b", 8));
    feed(&b, "bad\025ok\n");
    expect(&b, "ok\n");
}

static void test_modes(void) {
    struct fixture a;
    setup(&a);
    uint8_t buf[OS_TTY_QUEUE_MAX + 1];
    a.attrs.flags &= ~OS_TTY_ECHO;
    a.attrs.erase = '#';
    a.attrs.intr = 4;
    assert(os_tty_setattr(&a.dev, &a.attrs));
    feed(&a, "x#a\rno\004");
    expect(&a, "a\n");
    assert(os_chardev_read(&a.dev, buf, sizeof buf) == OS_TTY_INTR);
    a.attrs.flags = 0;
    assert(os_tty_setattr(&a.dev, &a.attrs));
    for (unsigned i = 0; i < OS_TTY_QUEUE_MAX; ++i)
        assert(os_tty_receive(&a.tty, (uint8_t)i)); /* includes NUL, ^C, BS, CR, DEL */
    assert(!os_tty_receive(&a.tty, 'x'));
    a.attrs.flags = OS_TTY_ISIG;
    assert(!os_tty_setattr(&a.dev, &a.attrs));
    assert(os_chardev_read(&a.dev, buf, sizeof buf) == OS_TTY_QUEUE_MAX);
    for (unsigned i = 0; i < OS_TTY_QUEUE_MAX; ++i) assert(buf[i] == (uint8_t)i);
    assert(os_tty_setattr(&a.dev, &a.attrs));
    feed(&a, "a\r\004b");
    expect(&a, "a\r");
    assert(os_chardev_read(&a.dev, buf, sizeof buf) == OS_TTY_INTR);
    expect(&a, "b");
    /* No input echo/secret replay; application writes are independent. */
    assert(!a.written);
    assert(os_chardev_write(&a.dev, "x\0y", 3) == 3);
    assert(a.written == 3 && !memcmp(a.output, "x\0y", 3));
}

static void test_bounds(void) {
    struct fixture a;
    setup(&a);
    char buf[OS_TTY_LINE_MAX + 1];
    memset(buf, 'x', OS_TTY_LINE_MAX - 1);
    buf[OS_TTY_LINE_MAX - 1] = '\n';
    buf[OS_TTY_LINE_MAX] = 0;
    feed(&a, buf);
    feed(&a, "y\n");
    for (unsigned i = 0; i < OS_TTY_LINE_MAX - 1; ++i) feed(&a, "z");
    const size_t before = a.written;
    assert(!os_tty_receive(&a.tty, '\n')); /* cannot fit: atomically retry */
    assert(a.written == before);
    expect(&a, buf);
    feed(&a, "\n");
    expect(&a, "y\n");
    memset(buf, 'z', OS_TTY_LINE_MAX - 1);
    expect(&a, buf);
    buf[OS_TTY_LINE_MAX - 1] = 0;
    feed(&a, buf);
    feed(&a, "x\b\nmem\n");
    assert(os_chardev_read(&a.dev, buf, sizeof buf) == OS_TTY_OVERFLOW);
    expect(&a, "mem\n");
    for (unsigned i = 0; i < OS_TTY_LINE_MAX; ++i) feed(&a, "x");
    feed(&a, "\025pci\n");
    expect(&a, "pci\n");
    for (unsigned i = 0; i < OS_TTY_LINE_MAX; ++i) feed(&a, "x");
    feed(&a, "\003help\n");
    assert(os_chardev_read(&a.dev, buf, sizeof buf) == OS_TTY_INTR);
    expect(&a, "help\n");
}

int main(void) {
    test_interfaces();
    test_independent_lines();
    test_modes();
    test_bounds();
    return 0;
}
