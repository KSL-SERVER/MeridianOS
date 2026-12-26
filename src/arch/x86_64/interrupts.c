#include <os/arch.h>
#include <os/interrupts.h>
#include <os/irq.h>
#include <os/log.h>
#include <os/scheduler.h>
#include <os/tty_input.h>
#include "apic.h"
#include "clock.h"
#include "interrupt_frame.h"
#if OS_NATIVE_GATE
#include "native_gate.h"
#endif
#include "pic.h"
#include <stdbool.h>
#include <stddef.h>

struct __attribute__((packed)) table_ptr {
    uint16_t limit;
    uint64_t address;
};

struct __attribute__((packed)) task_state {
    uint32_t reserved0;
    uint64_t rsp[3], reserved1, ist[7], reserved2;
    uint16_t reserved3, io_map;
};

struct __attribute__((packed)) gate {
    uint16_t offset_low, selector;
    uint8_t ist, type;
    uint16_t offset_mid;
    uint32_t offset_high, reserved;
};

_Static_assert(sizeof(struct task_state) == 104, "invalid long-mode TSS");
_Static_assert(sizeof(struct gate) == 16, "invalid IDT gate");
_Static_assert(sizeof(struct interrupt_frame) == 56 &&
               offsetof(struct interrupt_frame, cs) == 24, "interrupt entry ABI");

static uint64_t gdt[] = {
    0, 0x00af9a000000ffffULL, 0x00cf92000000ffffULL, 0, 0,
#if OS_EARLY_RUN || OS_NATIVE_GATE
    0x00cff2000000ffffULL, 0x00affa000000ffffULL, /* user data, long code */
#endif
};
static struct task_state tss;
static _Alignas(16) uint8_t fault_stack[16384];
static _Alignas(16) struct gate idt[256];
#if OS_NATIVE_GATE
/* In particular a nonmaskable arrival in the SYSCALL stack-pivot
 * window must not use the interrupted RSP even though CS is now 0x08. */
static _Alignas(16) uint8_t emergency[3][16384];
static const uint8_t special[3] = {1, 2, 18}; // #DB, NMI, #MC; #DF already uses IST1
#endif

extern void os_x86_fp_init_v1(void);
extern void os_load_gdt(const struct table_ptr *table);
extern const uint8_t os_interrupt_vectors[256][16];

void os_interrupts_prepare(void) {
    __asm__ volatile("cli" ::: "memory");
    os_x86_fp_init_v1();
    /* IST1 lets #DF report a fault even if the normal stack failed. */
    tss.ist[0] = (uintptr_t)(fault_stack + sizeof fault_stack);
    tss.io_map = sizeof tss; /* no I/O bitmap */
    uintptr_t base = (uintptr_t)&tss;
    gdt[3] = (sizeof tss - 1) | ((base & 0xffffff) << 16) |
             (0x89ULL << 40) | ((base & 0xff000000) << 32);
    gdt[4] = base >> 32;

    for (unsigned i = 0; i < 256; ++i) {
        uintptr_t handler = (uintptr_t)os_interrupt_vectors[i];
        idt[i] = (struct gate){
            .offset_low = (uint16_t)handler, .selector = 0x08,
            .ist = i == 8 ? 1 : 0, .type = 0x8e,
            .offset_mid = (uint16_t)(handler >> 16),
            .offset_high = (uint32_t)(handler >> 32)
        };
    }
#if OS_NATIVE_GATE
    for (unsigned i = 0; i < 3; ++i) {
        tss.ist[i + 1] = (uintptr_t)(emergency[i] + sizeof emergency[i]);
        idt[special[i]].ist = (uint8_t)(i + 2);
    }
#endif
    const struct table_ptr gdtr = {sizeof gdt - 1, (uintptr_t)gdt};
    const struct table_ptr idtr = {sizeof idt - 1, (uintptr_t)idt};
    os_load_gdt(&gdtr);
    __asm__ volatile("lidt %0" :: "m"(idtr) : "memory");
}

enum { IRQ_TIMER = 0, IRQ_KEYBOARD = 1, KBD_DATA = 0x60, KBD_CONTROL = 0x64 };

static uint64_t ticks;

uint64_t os_ticks(void) {
    return __atomic_load_n(&ticks, __ATOMIC_RELAXED);
}

#if !OS_INSTALLED_PS2
/* The 8042 is optional. Never hang the serial console if it is absent. */
static bool ps2_write(uint16_t port, uint8_t byte) {
    for (unsigned i = 0; i < 100000; ++i) {
        if (!(os_in8(KBD_CONTROL) & 2)) {
            os_out8(port, byte);
            return true;
        }
    }
    return false;
}

static int ps2_read(void) {
    for (unsigned i = 0; i < 100000; ++i) {
        if (os_in8(KBD_CONTROL) & 1)
            return os_in8(KBD_DATA);
    }
    return -1;
}

static bool keyboard_init(void) {
    if (!ps2_write(KBD_CONTROL, 0xad) || !ps2_write(KBD_CONTROL, 0xa7))
        return false;
    for (unsigned i = 0; i < 64 && (os_in8(KBD_CONTROL) & 1); ++i)
        (void)os_in8(KBD_DATA);
    if (!ps2_write(KBD_CONTROL, 0x20))
        return false;
    int config = ps2_read();
    /* Enable keyboard IRQ and translation, no auxiliary IRQ or mouse. */
    if (config < 0 || !ps2_write(KBD_CONTROL, 0x60) ||
        !ps2_write(KBD_DATA, (uint8_t)((config | 0x41) & ~0x12)) ||
        !ps2_write(KBD_CONTROL, 0xae))
        return false;

    /* Reset defaults, explicitly choose set 2 (translated to set 1), scan. */
    const uint8_t commands[] = {0xf5, 0xf0, 2, 0xf4};
    for (size_t i = 0; i < sizeof commands; ++i)
        if (!ps2_write(KBD_DATA, commands[i]) || ps2_read() != 0xfa)
            return false;
    return true;
}

/* One IRQ producer, one console consumer. Drop newest on overflow. */
enum { QUEUE_SIZE = 128 };
static uint16_t queue[QUEUE_SIZE];
static unsigned head, tail;

int os_keyboard_pop(void) {
    unsigned pos = __atomic_load_n(&tail, __ATOMIC_RELAXED);
    if (pos == __atomic_load_n(&head, __ATOMIC_ACQUIRE))
        return -1;
    int ch = queue[pos];
    __atomic_store_n(&tail, (pos + 1) % QUEUE_SIZE, __ATOMIC_RELEASE);
    return ch;
}

static void enqueue(uint16_t event) {
    unsigned pos = __atomic_load_n(&head, __ATOMIC_RELAXED);
    unsigned next = (pos + 1) % QUEUE_SIZE;
    if (next != __atomic_load_n(&tail, __ATOMIC_ACQUIRE)) {
        queue[pos] = event;
        __atomic_store_n(&head, next, __ATOMIC_RELEASE);
    }
}

static void keyboard_byte(uint8_t code) {
    static const char normal[] =
        "\0\0331234567890-=\b\tqwertyuiop[]\n\0asdfghjkl;'\x60\0\\zxcvbnm,./\0*\0 ";
    static const char shifted[] =
        "\0\033!@#$%^&*()_+\b\tQWERTYUIOP{}\n\0ASDFGHJKL:\"\x7e\0|ZXCVBNM<>?\0*\0 ";
    static unsigned shift, ctrl, alt, pause_skip;
    static bool extended;

    if (pause_skip) {
        --pause_skip;
        return;
    }
    if (code == 0xe1) {
        pause_skip = 5;
        return;
    }
    if (code == 0xe0) {
        extended = true;
        return;
    }
    bool right = extended;
    extended = false;
    uint8_t key = code & 0x7f;
    if (key == 0x1d || key == 0x38) {
        unsigned *modifier = key == 0x1d ? &ctrl : &alt;
        unsigned bit = right ? 2u : 1u;
        *modifier = code & 0x80 ? *modifier & ~bit : *modifier | bit;
        return;
    }
    if (right && key != 0x1c) {
        /* One event per extended make code. Never split an escape sequence
         * in the IRQ FIFO or interleave it with COM1. Ignore break codes. */
        switch (code) {
        case 0x47: enqueue(OS_TTY_KEY_HOME); break;
        case 0x48: enqueue(OS_TTY_KEY_UP); break;
        case 0x4b: enqueue(OS_TTY_KEY_LEFT); break;
        case 0x4d: enqueue(OS_TTY_KEY_RIGHT); break;
        case 0x4f: enqueue(OS_TTY_KEY_END); break;
        case 0x50: enqueue(OS_TTY_KEY_DOWN); break;
        case 0x53: enqueue(OS_TTY_KEY_DELETE); break;
        }
        return;
    }
    if (key == 0x2a || key == 0x36) {
        unsigned bit = key == 0x2a ? 1u : 2u;
        shift = code & 0x80 ? shift & ~bit : shift | bit;
        return;
    }
    if (alt && (code == 0x3b || code == 0x3c)) {
        enqueue(code == 0x3b ? OS_KEY_ALT_F1 : OS_KEY_ALT_F2);
        return;
    }
    if (code >= sizeof normal - 1) return; /* includes all break codes */
    uint8_t ch = (uint8_t)(shift ? shifted[code] : normal[code]);
    if (!ch) return;
    if (ctrl && ((ch >= 'a' && ch <= 'z') || (ch >= '@' && ch <= '_') || ch == ' '))
        ch &= 0x1f;
    enqueue(ch);
}
#endif

#if OS_EARLY_RUN
/* The BSP has IRQs masked; both TSS and IDT are supervisor-only. No
 * software vector is callable at CPL3 before arm or after disarm. */
void os_x86_early_gate_v1(uintptr_t top, bool arm) {
    _Static_assert(X86_EARLY_VECTOR >= APIC_POOL + APIC_COUNT &&
                   X86_EARLY_VECTOR < APIC_SPURIOUS, "early vector reserved");
    struct gate *gate = &idt[X86_EARLY_VECTOR];
    if (!top || (top & 15) || tss.rsp[0] != (arm ? 0 : top) ||
        gate->type != (arm ? 0x8e : 0xee))
        os_panic("early privilege stack ownership");
    if (arm) {
        tss.rsp[0] = top;
        __asm__ volatile("" ::: "memory");
        gate->type = 0xee;
    } else {
        gate->type = 0x8e;
        __asm__ volatile("" ::: "memory");
        tss.rsp[0] = 0;
    }
}
#endif

#if OS_NATIVE_GATE
/* No DPL3 software-interrupt vector. Validate the installed descriptors
 * rather than assuming the boot-time private copies still own the CPU. */
bool os_x86_native_stack_v1(uintptr_t top, bool attach) {
    if (!top || top % 16 || tss.rsp[0] != (attach ? 0 : top)) return false;
    if (attach) {
        const uint64_t fixed = ~(UINT64_C(1) << 40); // CPU may set accessed
        if ((gdt[1] & fixed) != 0x00af9a000000ffffULL ||
            (gdt[2] & fixed) != 0x00cf92000000ffffULL ||
            (gdt[5] & fixed) != 0x00cff2000000ffffULL ||
            (gdt[6] & fixed) != 0x00affa000000ffffULL) return false;
        struct table_ptr gdtr, idtr;
        uint16_t tr, ldt;
        __asm__ volatile("sgdt %0; sidt %1; str %2; sldt %3"
                         : "=m"(gdtr), "=m"(idtr), "=r"(tr), "=r"(ldt));
        if (gdtr.address != (uintptr_t)gdt || gdtr.limit != sizeof gdt - 1 ||
            idtr.address != (uintptr_t)idt || idtr.limit != sizeof idt - 1 ||
            tr != 0x18 || ldt || tss.io_map != sizeof tss ||
            idt[8].ist != 1 || tss.ist[0] != (uintptr_t)(fault_stack + sizeof fault_stack))
            return false;
        for (unsigned i = 0; i < 256; ++i)
            if (idt[i].type != 0x8e || idt[i].selector != 8) return false;
        for (unsigned i = 0; i < 3; ++i)
            if (tss.ist[i + 1] != (uintptr_t)(emergency[i] + sizeof emergency[i]) ||
                idt[special[i]].ist != i + 2) return false;
    }
    tss.rsp[0] = attach ? top : 0;
    return true;
}

bool os_x86_native_debug_frame_v1(const struct os_x86_native_frame_v1 *f) {
    return (uintptr_t)f == tss.ist[1] - sizeof *f && f->trap.vector == 1;
}
#endif

static _Noreturn void exception(const struct interrupt_frame *frame) {
    uint64_t cr2;
    __asm__ volatile("mov %%cr2, %0" : "=r"(cr2));
    os_log_emergency();
    os_log("\nEXCEPTION vector=");
    os_log_hex(frame->vector);
    os_log(" error=");
    os_log_hex(frame->error);
    os_log(" rip=");
    os_log_hex(frame->rip);
    os_log(" cs=");
    os_log_hex(frame->cs);
    os_log(" rflags=");
    os_log_hex(frame->rflags);
    os_log(" rsp=");
    os_log_hex(frame->rsp);
    if (frame->vector == 14) {
        os_log(" cr2=");
        os_log_hex(cr2);
    }
    os_log("\n");
    os_panic("unhandled x86-64 exception");
}

static uint32_t timer_irq(void *owner, uint32_t line) {
    (void)owner;
    (void)line;
    /* IRQ0 on this CPU is the sole writer. Do not roll time backwards. */
    uint64_t now = os_ticks();
    if (now != UINT64_MAX) __atomic_store_n(&ticks, now + 1, __ATOMIC_RELAXED);
    return OS_IRQ_HANDLED;
}

#if !OS_INSTALLED_PS2
static uint32_t keyboard_irq(void *owner, uint32_t line) {
    (void)owner;
    (void)line;
    uint8_t status = os_in8(KBD_CONTROL);
    if (!(status & 1)) return OS_IRQ_NOT_MINE;
    uint8_t code = os_in8(KBD_DATA);
    if (!(status & 0xe0)) /* no timeout/parity errors or auxiliary data */
        keyboard_byte(code);
    return OS_IRQ_HANDLED;
}
#endif

/* IRQs masked. An ordinary native trap is delivered here only after
 * restoring the kernel root and disconnecting the privilege stack. */
static bool deliver_timer_or_irq(const struct interrupt_frame *frame, bool *confirmed) {
    uint64_t v = frame->vector;
    bool apic = os_apic_active_v1();
    if (apic && v == APIC_SPURIOUS) return false; // no ISR entry, no EOI
    bool isa = v >= ISA_VECTOR && v < ISA_VECTOR + ISA_LINES;
    if (!isa && !(apic && v >= APIC_POOL && v < APIC_POOL + APIC_COUNT))
        exception(frame);

    uint32_t line;
    if (apic) {
        if (!os_apic_in_service_v1((uint32_t)v)) return false;
        // Never infer a device from the old masked ISA vector. A real
        // unowned interrupt still needs EOI, but cannot run an owner.
        line = os_irq_resolve_v1((uint32_t)v);
    } else {
        line = (uint32_t)(v - ISA_VECTOR);
        if (!os_pic_begin_v1(line)) return false;
    }
    bool handled = line != UINT32_MAX && os_irq_dispatch_v1(line);
    if (apic) os_apic_end_v1();
    else os_pic_end_v1(line);
    if (confirmed) *confirmed = handled; // only after the controller EOI
    return handled && line == IRQ_TIMER;
}

/* No controller service remains outstanding at either scheduler hook. */
void os_interrupt_dispatch(const struct interrupt_frame *frame) {
    if (deliver_timer_or_irq(frame, NULL) && frame->cs == 0x08 && (frame->rflags & (1u << 9)))
        os_scheduler_tick_v1();
}

#if OS_NATIVE_GATE
extern void os_scheduler_native_tick_v1(void);
bool os_x86_native_irq_v1(const struct interrupt_frame *frame, bool *confirmed) {
    if (frame->cs != X86_NATIVE_CODE) os_panic("native IRQ origin");
    *confirmed = false;
    if (!deliver_timer_or_irq(frame, confirmed)) return false;
    os_scheduler_native_tick_v1();
    return true;
}
#endif

void os_interrupts_disable(void) {
    __asm__ volatile("cli" ::: "memory");
}

void os_interrupts_init(void) {
    os_interrupts_disable();
    if (!os_x86_legacy_pic_v1()) os_panic("PC-AT interrupt controller required");
    os_pic_init_v1();
#if !OS_INSTALLED_PS2
    bool keyboard = keyboard_init();
#endif
    os_x86_clock_init_v1();
    bool apic = os_apic_init_v1();
    /* Built-ins have static owner storage and remain bound for this boot.
     * The PIT is mandatory; the optional keyboard degrades to serial. */
    if (!os_irq_claim_v1(IRQ_TIMER, 0, &ticks, timer_irq, NULL))
        os_panic("cannot claim PIT interrupt");
#if !OS_INSTALLED_PS2
    if (keyboard && !os_irq_claim_v1(IRQ_KEYBOARD, 0, queue, keyboard_irq, NULL))
        keyboard = false;
#endif
    struct os_irq_info_v1 info;
    if (!os_irq_query_v1(IRQ_TIMER, &info) || info.owners != 1)
        os_panic("missing PIT interrupt owner");
    os_log(apic ? "IRQ v1: APIC PIT=" : "IRQ v1: PIC PIT="); os_log_uint(info.vector);
#if OS_INSTALLED_PS2
    // No controller access, maintenance FIFO, or serial fallback here.
    os_log("\n");
#else
    if (keyboard && os_irq_query_v1(IRQ_KEYBOARD, &info)) {
        os_log(" PS/2="); os_log_uint(info.vector);
    }
    os_log("\n");
    os_log(keyboard ? "PS/2 keyboard ready\n" : "PS/2 unavailable; use serial\n");
#endif
    __asm__ volatile("sti" ::: "memory");
}

_Noreturn void os_test_exception(void) {
    __asm__ volatile("ud2");
    __builtin_unreachable();
}
