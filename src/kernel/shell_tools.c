#include <os_build_version.h>
#include <os/interrupts.h>
#include <os/locale.h>
#include <os/memory.h>
#include <os/pci.h>
#include <os/platform.h>
#include <os/scheduler.h>
#include <os/shell_files.h>
#include <os/shell_tools.h>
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

static void msg(struct os_shell *s, const char *key) { os_shell_message_v1(s, key); }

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

void os_shell_tools_record_v1(struct os_shell *s, const char *line) {
    unsigned i = s->history_head;
    size_t n = 0;
    do { s->history[i][n] = line[n]; } while (line[n++] && n < OS_TTY_LINE_MAX);
    s->history_head = (i + 1) % OS_SHELL_HISTORY;
    if (s->history_count < OS_SHELL_HISTORY) ++s->history_count;
}

static void show_history(struct os_shell *s) {
    msg(s, "History (this terminal):\n");
    for (unsigned i = 0; i < s->history_count; ++i) {
        decimal(s, i + 1); put(s, "  ");
        put(s, s->history[(s->history_head + OS_SHELL_HISTORY - s->history_count + i) %
                          OS_SHELL_HISTORY]); put(s, "\n");
    }
}

static void show_clock(struct os_shell *s) {
    struct os_calendar dt;
    if (!os_platform_clock_v1(&dt)) { msg(s, "RTC clock unavailable.\n"); return; }
    number(s, dt.year, 10, 4); put(s, "-"); number(s, dt.month, 10, 2);
    put(s, "-"); number(s, dt.day, 10, 2); put(s, " ");
    number(s, dt.hour, 10, 2); put(s, ":"); number(s, dt.minute, 10, 2);
    put(s, ":"); number(s, dt.second, 10, 2); put(s, " (RTC)\n");
}

bool os_shell_tools_command_v1(struct os_shell *s, const char *line) {
    if (equal(line, "version")) {
        put(s, "Meridian OS " OS_BUILD_VERSION " (TTY ABI v1)\n");
    } else if (equal(line, "clear")) {
        if (!os_tty_clear(&s->device)) put(s, "\033[2J\033[H");
    } else if (equal(line, "uptime")) {
        uint64_t total = os_ticks() / OS_TICKS_PER_SECOND;
        decimal(s, total / 3600); put(s, ":"); number(s, total / 60 % 60, 10, 2);
        put(s, ":"); number(s, total % 60, 10, 2); put(s, "\n");
    } else if (equal(line, "date")) {
        show_clock(s);
    } else if (equal(line, "uname")) {
        put(s, "Meridian OS x86_64\n");
    } else if (equal(line, "whoami")) {
        put(s, "kernel-shell\n");
    } else if (equal(line, "hostname")) {
        put(s, "meridian\n");
    } else if (equal(line, "env")) {
        put(s, "HOSTNAME=meridian\nUSER=kernel-shell\nLANG=");
        put(s, os_shell_language_v1()); put(s, "\nTTY="); tty_name(s); put(s, "\n");
    } else if (equal(line, "history")) {
        show_history(s);
    } else if (equal(line, "free")) {
        const uint64_t total = os_pages_total(), available = os_pages_free();
        put(s, "KiB total="); decimal(s, total * 4);
        put(s, " used="); decimal(s, (total - available) * 4);
        put(s, " free="); decimal(s, available * 4); put(s, "\n");
    } else if (equal(line, "reboot") || equal(line, "shutdown")) {
        const bool reboot = equal(line, "reboot");
        msg(s, reboot ? "Rebooting...\n" : "Shutting down...\n");
        if (!os_platform_power_v1(reboot)) msg(s, "Power operation unavailable on this machine.\n");
    } else if (equal(line, "mem")) {
        put(s, "MEM total_pages="); decimal(s, os_pages_total());
        put(s, " free_pages="); decimal(s, os_pages_free());
        put(s, " cr3=0x"); number(s, os_page_root(), 16, 16); put(s, "\n");
    } else if (equal(line, "pci")) {
        const size_t count = os_pci_walk(print_pci, s);
        put(s, "PCI functions="); decimal(s, count); put(s, "\n");
    } else if (equal(line, "ticks")) {
        put(s, "TICKS "); decimal(s, os_ticks()); put(s, "\n");
    } else if (equal(line, "threads") || equal(line, "ps")) {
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
#ifndef OS_SHELL_HOST_TEST
        const bool found = os_shell_list_disks_v1(s);
#else
        const bool found = false;
#endif
        const char *error;
        if (os_virtio_blk_test(&error)) {
            put(s, "VIRTIO-BLK: PASS lba=2 bytes=512 write/read/compare/restore\n");
        } else if (error) {
            put(s, "VIRTIO-BLK: FAIL "); put(s, error); put(s, "\n");
        } else {
            msg(s, found ? "No data was written.\n" : "No disk available for this check. No data was written.\n");
#if OS_SHELL_RAMFS || OS_SHELL_FAT32
            if (os_shell_files_ready_v1()) {
                msg(s, os_shell_files_persistent_v1() ? "Files: FAT32 DATA (persistent).\n"
                                                       : "Files: RAMFS (lost on reboot).\n");
            } else
#endif
                msg(s, "Files: unavailable.\n");
        }
    } else if (equal(line, "fault")) {
        os_test_exception();
    } else return false;
    return true;
}
