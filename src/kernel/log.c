#include <os/log.h>
#include <os/interrupts.h>
#include <os/text.h>

_Noreturn void os_arch_halt(void);

static struct os_text diagnostic;
static bool detached, fatal;

void os_log_screen_init(const struct os_framebuffer *fb) {
    if (os_text_init(&diagnostic, fb, false)) os_text_show(&diagnostic);
}

void os_log_detach(void) {
    os_text_hide(&diagnostic);
    os_serial_debug_init();
    detached = true;
    os_log("Meridian OS | kernel log\n");
}

/* Only fatal faults may reclaim scanout. Never feed a log line into a TTY. */
void os_log_emergency(void) {
    /* Dump to serial before touching possibly faulting scanout memory. */
    fatal = true;
    os_text_hide(&diagnostic);
}

static void diagnostic_put(char ch) {
    if (detached) os_serial_debug_putchar(ch, fatal);
    else os_serial_putchar(ch);
}

void os_log_char(char ch) {
    if (ch == '\n') diagnostic_put('\r');
    diagnostic_put(ch);
    os_text_put(&diagnostic, ch);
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
    os_interrupts_disable();
    os_log_emergency();
    os_log("\nPANIC: ");
    os_log(reason);
    os_log("\n");
    os_text_show(&diagnostic);
    os_arch_halt();
}
