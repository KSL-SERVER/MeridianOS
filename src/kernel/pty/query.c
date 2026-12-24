#include <os/pty.h>
#include <os/tty.h>
#include "../tty_identity.h"

/* Private TTY ABI adapter, not a console. Echo, signals, history, menu and
 * escape decoding are all off. No borrowed tty, caller callback or Shell. */
static void quiet(void *unused, char byte) { (void)unused; (void)byte; }

_Static_assert(OS_TTY_LINE_MAX == OS_PTY_RING_V1 &&
               sizeof OS_TTY_VERSION_REPLY - 1 <= OS_PTY_RING_V1 &&
               sizeof OS_TTY_UNAME_REPLY - 1 <= OS_PTY_RING_V1, "PTY query record size");

static bool same(const uint8_t *line, int n, const char *key) {
    int i = 0;
    while (i < n && key[i] && line[i] == (uint8_t)key[i]) ++i;
    return i == n && !key[i];
}

/* The private ring copy supplies a complete, validated record. Reuse its
 * 128 bytes for the edited line and the answer; zero means no commit. */
uint32_t os_pty_query_answer_v1(uint8_t *record, uint32_t n) {
    struct os_tty tty;
    struct os_chardev dev;
    struct os_termios attrs;
    if (!record || !n || n > OS_TTY_LINE_MAX ||
        !os_tty_init(&tty, quiet, NULL) ||
        !os_tty_open(&tty, &dev) || !os_tty_getattr(&dev, &attrs)) return 0;
    attrs.flags = OS_TTY_ICANON | OS_TTY_ICRNL;
    if (!os_tty_setattr(&dev, &attrs)) return 0;
    for (uint32_t i = 0; i < n; ++i)
        if (!os_tty_receive(&tty, record[i])) return 0;

    const int count = os_chardev_read(&dev, record, OS_TTY_LINE_MAX);
    if (count <= 0 || record[count - 1] != '\n' || os_tty_input_pending_v1(&tty)) return 0;
    const char *text = same(record, count, "uname\n") ? OS_TTY_UNAME_REPLY :
                       same(record, count, "version\n") ? OS_TTY_VERSION_REPLY :
                       "Use uname or version.\n";
    uint32_t size = 0;
    while (size < OS_PTY_RING_V1 && text[size]) { record[size] = (uint8_t)text[size]; ++size; }
    return text[size] ? 0 : size;
}
