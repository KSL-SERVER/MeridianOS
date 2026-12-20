#include <stdbool.h>
#include <os/boot.h>
#include <os/log.h>
#include <os/memory.h>
#include <os/interrupts.h>
#include <os/pci.h>
#include <os/scheduler.h>
#include <os/virtio_blk.h>

static bool equal(const char *a, const char *b) {
    while (*a && *a == *b) { ++a; ++b; }
    return *a == *b;
}

static void print_memory(void) {
    os_log("MEM total_pages="); os_log_uint(os_pages_total());
    os_log(" free_pages="); os_log_uint(os_pages_free());
    os_log(" cr3="); os_log_hex(os_page_root()); os_log("\n");
}

static void hex_width(uint32_t value, unsigned digits) {
    const char *hex = "0123456789abcdef";
    while (digits) os_log_char(hex[(value >> (--digits * 4)) & 15]);
}

static void print_pci(const struct os_pci_function *f, void *context) {
    (void)context;
    hex_width(f->bus, 2); os_log(":"); hex_width(f->device, 2); os_log(".");
    hex_width(f->function, 1); os_log(" ");
    hex_width(f->vendor_id, 4); os_log(":"); hex_width(f->device_id, 4);
    os_log(" class="); hex_width(f->class_code, 2); hex_width(f->subclass, 2);
    hex_width(f->prog_if, 2); os_log("\n");
}

static void command(const char *line) {
    if (!*line) return;
    if (equal(line, "help")) {
        os_log("help - commands\nmem - physical allocator and page root\n");
        os_log("pci - enumerate PCI functions\nticks - PIT interrupt counter\n");
        os_log("threads - show kernel thread states\nsched - run two kernel threads\n");
        os_log("disk - test and restore a sector on the marked virtio disk\n");
        os_log("fault - halt this VM with a diagnostic exception\n");
    } else if (equal(line, "mem")) {
        print_memory();
    } else if (equal(line, "pci")) {
        const size_t count = os_pci_walk(print_pci, 0);
        os_log("PCI functions="); os_log_uint(count); os_log("\n");
    } else if (equal(line, "ticks")) {
        os_log("TICKS "); os_log_uint(os_ticks()); os_log("\n");
    } else if (equal(line, "threads")) {
        os_scheduler_status();
    } else if (equal(line, "sched")) {
        (void)os_scheduler_demo();
    } else if (equal(line, "disk")) {
        (void)os_virtio_blk_test();
    } else if (equal(line, "fault")) {
        os_test_exception();
    } else {
        os_log("Unknown command. Type help.\n");
    }
}

_Noreturn static void console(void) {
    char line[64];
    unsigned used = 0;
    bool serial_cr = false;
    os_log("Type help for commands.\nOS> ");
    for (;;) {
        int ch = os_keyboard_pop();
        if (ch < 0) {
            ch = os_serial_getchar();
            if (ch >= 0) {
                const bool skip_lf = serial_cr && ch == '\n';
                serial_cr = ch == '\r';
                if (skip_lf) continue;
            }
        }
        if (ch < 0) {
            // Leave the CPU to runnable threads or idle until the next PIT tick.
            os_scheduler_wait();
        } else if (ch == '\r' || ch == '\n') {
            os_log("\n");
            line[used] = 0;
            command(line);
            used = 0;
            os_log("OS> ");
        } else if (ch == '\b' || ch == 127) {
            if (used) { --used; os_log("\b \b"); }
        } else if (ch >= 32 && ch < 127 && used + 1 < sizeof line) {
            line[used++] = (char)ch;
            os_log_char((char)ch);
        }
    }
}

_Noreturn void os_kernel_main(const struct os_boot_info *info) {
    os_serial_init(&info->serial);
    os_interrupts_prepare();
    os_log_screen_init(&info->framebuffer);
    const bool bios = info->firmware == OS_FIRMWARE_BIOS;
    os_log("Meridian OS | x86-64\n");
    os_log(bios ? "BIOS: long mode handoff complete\n" : "UEFI: ExitBootServices complete\n");
    os_log(bios ? "VBE " : "GOP "); os_log_uint(info->framebuffer.width); os_log("x");
    os_log_uint(info->framebuffer.height); os_log(" pitch=");
    os_log_uint(info->framebuffer.pitch); os_log("\n");
    os_log("Image base="); os_log_hex(info->image_base); os_log("\n");
    os_log(bios ? "BIOS memory map entries=" : "UEFI memory map entries=");
    os_log_uint(info->descriptor_count); os_log("\n");
    if (!os_memory_init(info)) os_panic("physical allocator initialization failed");
    if (!os_paging_init(info)) os_panic("page table initialization failed");
    if (!os_memory_test()) os_panic("memory self-test failed");
    os_log("MM: self-test passed\n");
    print_memory();
    os_interrupts_init();
    const size_t count = os_pci_walk(0, 0);
    os_log("PCI functions="); os_log_uint(count); os_log("\n");
    os_scheduler_init();
    // The test device is optional. Boot never writes to disk.
    (void)os_virtio_blk_init();
    console();
}
