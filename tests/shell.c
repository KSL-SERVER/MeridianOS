#include <assert.h>
#include <stdlib.h>
#include <string.h>
#include <os/interrupts.h>
#include <os/memory.h>
#include <os/pci.h>
#include <os/scheduler.h>
#include <os/shell.h>
#include <os/virtio_blk.h>

/* Only the kernel services are test doubles. The Shell, character device
 * and line discipline used here are the same ones linked into the image. */
uint64_t os_ticks(void) { return UINT64_MAX; }
uint64_t os_page_root(void) { return 0xdeadbeef; }
uint64_t os_pages_total(void) { return 77; }
uint64_t os_pages_free(void) { return 42; }

size_t os_pci_walk(os_pci_visit visit, void *context) {
    const struct os_pci_function f = {.device = 2, .vendor_id = 0x1af4, .device_id = 0x1001};
    visit(&f, context);
    return 1;
}

uint64_t os_scheduler_walk(os_thread_visit visit, void *context) {
    const struct os_thread_info info = {3, "worker", "sleeping", 4};
    visit(&info, context);
    return 33;
}

bool os_scheduler_demo(struct os_sched_result *result) {
    *result = (struct os_sched_result){"ABABAB", 2, 1, 2};
    return true;
}

static unsigned disk_calls;

bool os_virtio_blk_test(const char **error) {
    ++disk_calls;
    *error = "fixture rejected";
    return false;
}

_Noreturn void os_test_exception(void) { abort(); } // Never run a truncated command.

struct session {
    struct os_shell shell;
    struct os_tty tty;
    char output[1024];
    size_t used;
};

static void capture(void *context, char ch) {
    struct session *s = context;
    assert(s->used + 1 < sizeof s->output);
    s->output[s->used++] = ch;
    s->output[s->used] = 0;
}

static void init(struct session *s, unsigned index) {
    assert(os_tty_init(&s->tty, capture, s));
    assert(os_shell_init(&s->shell, &s->tty, index));
    assert(strstr(s->output, index ? "TTY2 OS> " : "TTY1 OS> "));
}

static void input(struct session *s, const char *bytes, size_t size) {
    s->used = 0;
    s->output[0] = 0;
    for (size_t i = 0; i < size; ++i) {
        assert(os_tty_receive(&s->tty, (uint8_t)bytes[i]));
        (void)os_shell_poll(&s->shell);
        assert(!os_shell_poll(&s->shell));
    }
}

/* Preserve embedded zeros in test input. */
#define send(s, literal) input(&(s), literal, sizeof(literal) - 1)

int main(void) {
    struct session a = {0}, b = {0};
    init(&a, 0);
    init(&b, 1);
    send(a, "me");
    send(b, "helx\bp\n");
    assert(strstr(b.output, "help - commands\n"));
    assert(!strcmp(a.output, "me"));
    send(a, "m\n");
    assert(strstr(a.output, "MEM total_pages=77 free_pages=42 cr3=0x00000000deadbeef\nTTY1 OS> "));

    send(a, "echo off\n");
    send(a, "fault\003");
    assert(!strcmp(a.output, "\nInterrupted\nTTY1 OS> "));
    send(a, "raw\n");
    assert(!strcmp(a.output, "\nRAW ready: type one byte\n"));
    send(b, "fault\003");
    assert(!strcmp(b.output, "fault^C\nInterrupted\nTTY2 OS> "));
    send(a, "\003");
    assert(!strcmp(a.output, "RAW byte=0x03\nTTY1 OS> "));
    send(a, "tty\n");
    assert(!strcmp(a.output, "\nTTY1 canonical echo=off intr=on\nTTY1 OS> "));
    send(a, "echo on\n");
    assert(!strcmp(a.output, "\nECHO on\nTTY1 OS> "));
    send(a, "raw\n\xff");
    assert(strstr(a.output, "RAW byte=0xff\nTTY1 OS> "));
    send(a, "raw\n\0");
    assert(strstr(a.output, "RAW byte=0x00\nTTY1 OS> "));

    // Neither embedded NULs, unsupported bytes, nor overflow can turn
    // malformed input into an executable prefix.
    send(a, "fault\0junk\n");
    assert(strstr(a.output, "Invalid command input.\n"));
    send(a, "disk\0\n");
    assert(strstr(a.output, "Invalid command input.\n"));
    send(a, "disk\x80\n");
    assert(strstr(a.output, "Invalid command input.\n"));
    char huge[OS_TTY_LINE_MAX * 2];
    memset(huge, 'x', sizeof huge);
    huge[sizeof huge - 1] = '\n';
    input(&a, huge, sizeof huge);
    assert(strstr(a.output, "Input too long. Line discarded.\nTTY1 OS> "));

    // A producer can queue multiple raw bytes before returning to Shell.
    // These must all stay raw, even if they look like a complete command.
    send(a, "raw\n");
    const char batch[] = "disk\n";
    for (size_t i = 0; i < sizeof batch - 1; ++i) assert(os_tty_receive(&a.tty, batch[i]));
    while (os_shell_poll(&a.shell)) {}
    assert(!disk_calls);
    send(a, "disk\n");
    assert(disk_calls == 1 && strstr(a.output, "VIRTIO-BLK: FAIL fixture rejected\n"));

    send(a, "ticks\n");
    assert(strstr(a.output, "TICKS 18446744073709551615\n"));
    send(a, "pci\n");
    assert(strstr(a.output, "00:02.0 1af4:1001 class=000000\nPCI functions=1\n"));
    send(a, "threads\n");
    assert(strstr(a.output, "THREAD worker id=3 state=sleeping runs=4\nSCHED cooperative reclaimed=33\n"));
    send(a, "sched\n");
    assert(strstr(a.output, "SCHED trace=ABABAB reclaimed=2 idle=1 ticks=2\nSCHED demo PASS\n"));
    return 0;
}
