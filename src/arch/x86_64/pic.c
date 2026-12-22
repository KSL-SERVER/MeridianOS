#include "pic.h"
#include <os/arch.h>
#include <os/interrupts.h>
#include <os/irq.h>

enum { MASTER = 0x20, SLAVE = 0xa0, EOI = 0x20, CASCADE = 2 };
_Static_assert((unsigned)PIC_LINES <= OS_IRQ_LINES_V1, "IRQ registry too small for PIC");

static bool ready;
static uint16_t masked;

extern bool os_arch_interrupts_enabled(void);

bool os_arch_irq_lock_v1(void) {
    bool enabled = os_arch_interrupts_enabled();
    os_interrupts_disable();
    return enabled;
}

void os_pic_init_v1(void) {
    /* Called once with IF clear. Only the IRQ registry may unmask lines. */
    os_out8(MASTER, 0x11);
    os_out8(SLAVE, 0x11);
    os_out8(MASTER + 1, PIC_VECTOR_BASE);
    os_out8(SLAVE + 1, PIC_VECTOR_BASE + 8);
    os_out8(MASTER + 1, 1 << CASCADE);
    os_out8(SLAVE + 1, CASCADE);
    os_out8(MASTER + 1, 1);
    os_out8(SLAVE + 1, 1);
    os_out8(MASTER + 1, 0xff);
    os_out8(SLAVE + 1, 0xff);
    masked = UINT16_MAX;
    ready = true;
}

uint32_t os_arch_irq_vector_v1(uint32_t line) {
    if (!ready || line >= PIC_LINES || line == CASCADE) return UINT32_MAX;
    return PIC_VECTOR_BASE + line;
}

void os_arch_irq_set_enabled_v1(uint32_t line, bool enabled) {
    if (os_arch_irq_vector_v1(line) == UINT32_MAX) return;
    uint16_t bit = (uint16_t)(1u << line);
    uint16_t next = enabled ? masked & ~bit : masked | bit;
    /* Keep the cascade open while ANY slave line is in use. Update the
     * slave first so the parent never exposes an unconfigured child. */
    if ((next >> 8) == 0xff) next |= 1u << CASCADE;
    else next &= ~(1u << CASCADE);
    if ((next ^ masked) & 0xff00) os_out8(SLAVE + 1, (uint8_t)(next >> 8));
    if ((next ^ masked) & 0xff) os_out8(MASTER + 1, (uint8_t)next);
    masked = next;
}

bool os_pic_begin_v1(uint32_t line) {
    if (line != 7 && line != 15) return true;
    uint16_t pic = line == 7 ? MASTER : SLAVE;
    os_out8(pic, 0x0b); /* Read the in-service register. */
    if (os_in8(pic) & 0x80) return true;
    if (pic == SLAVE) os_out8(MASTER, EOI); /* spurious IRQ15: cascade only */
    return false;
}

void os_pic_end_v1(uint32_t line) {
    if (line >= 8) os_out8(SLAVE, EOI);
    os_out8(MASTER, EOI);
}
