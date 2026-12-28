#include "apic.h"
#include "apic_registers.h"
#include "pic.h"
#include <os/arch.h>
#include <os/irq.h>
#include <os/log.h>
#include <stddef.h>

/* Single BSP, xAPIC MMIO mode and one PC I/O APIC. Every access to the
 * select/data pair is serialized by IF=0. Never enter x2APIC or write an
 * MSR on a firmware/CPU mismatch. The two UC mappings are boot-lifetime. */
enum {
    ID = 0x20, VERSION = 0x30, TPR = 0x80, EOI = 0xb0, SVR = 0xf0,
    ISR = 0x100, IRR = 0x200, LVT_TIMER = 0x320, LINT0 = 0x350,
    LINT1 = 0x360, LVT_ERROR = 0x370, MASK = 1u << 16, ENABLE = 1u << 8,
    IO_ID = 0, IO_VERSION = 1, REDIR = 0x10,
    DELIVERY_BUSY = 1u << 12, REMOTE_IRR = 1u << 14, STATUS = DELIVERY_BUSY | REMOTE_IRR,
};
_Static_assert((unsigned)ISA_LINES == PIC_LINES && (unsigned)ISA_VECTOR == PIC_VECTOR_BASE,
               "both controllers use the same fallback ISA vectors");
_Static_assert(APIC_POOL % 32 == 0 && APIC_COUNT < 32 &&
               APIC_POOL >= ISA_VECTOR + ISA_LINES && APIC_POOL + APIC_COUNT <= 0x80,
               "one IRR/ISR bank, no reserved or fixed vectors");

static const struct os_pc_madt_v1 *route;

static bool controllers_idle(const struct os_pc_madt_v1 *m, unsigned *actual_id) {
    uint32_t version = read_reg(VERSION);
    unsigned max_lvt = (version >> 16) & 0xff;
    if ((read_reg(ID) >> 24) != m->cpu || (version & 0xf0) != 0x10 ||
        max_lvt < 3 || max_lvt > 6 || read_reg(TPR) != 0 ||
        !(read_reg(SVR) & ENABLE) || !(read_reg(LVT_TIMER) & MASK) ||
        !(read_reg(LVT_ERROR) & MASK)) return false;
    // Only switch from an idle PC virtual wire. Do not disturb NMI delivery.
    uint32_t lint1 = read_reg(LINT1);
    if ((read_reg(LINT0) & (MASK | 0x700)) != 0x700 ||
        (!(lint1 & MASK) && (lint1 & 0x700) != 0x400)) return false;
    if ((max_lvt >= 4 && !(read_reg(0x340) & MASK)) || // performance counter
        (max_lvt >= 5 && !(read_reg(0x330) & MASK)) || // thermal
        (max_lvt >= 6 && !(read_reg(0x2f0) & MASK))) return false; // CMCI
    for (unsigned i = 0; i < 8; ++i)
        if (read_reg(ISR + 16*i) || read_reg(IRR + 16*i)) return false;
    uint32_t io_version = io_read(IO_VERSION);
    unsigned count = ((io_version >> 16) & 0xff) + 1;
    const uint32_t id = io_read(IO_ID);
    // Workstation EFI can leave the sole I/O APIC's ID register at zero.
    // Never rewrite it. Physical delivery addresses the verified BSP.
    if ((id >> 24) != m->io_id && !(m->vmware_efi && !id && io_version == 0x00170020))
        return false;
    if ((io_version & 0xff) < 0x10 ||
        (io_version & 0xff) == 0xff || count < ISA_LINES || count > 120) return false;
    for (unsigned pin = 0; pin < count; ++pin) {
        // No preexisting unmasked routes, remote IRR or pending delivery.
        if ((io_read(REDIR + 2*pin) & (MASK | STATUS)) != MASK) return false;
    }
    *actual_id = id >> 24;
    return io_read(IO_ID) == id && io_read(IO_VERSION) == io_version;
}

static uint32_t delivery(const struct os_pc_madt_v1 *m, unsigned line, uint32_t vector) {
    uint32_t bit = 1u << line;
    return vector | ((m->active_low & bit) ? 1u << 13 : 0) |
           ((m->level & bit) ? 1u << 15 : 0);
}

static bool pending(unsigned vector, unsigned bank) {
    return !!(read_reg(bank + 16 * (vector / 32)) & (1u << (vector % 32)));
}

static bool pit_arrives(void) {
    // IF is still clear. A real edge must reach the LAPIC's IRR, not just
    // survive RTE readback. Limit both PIT periods and total polling work.
    unsigned wraps = 0;
    uint16_t prior = UINT16_MAX;
    for (unsigned i = 0; i < 200000 && wraps < 8; ++i) {
        if (pending(ISA_VECTOR, IRR)) return true;
        os_out8(0x43, 0); // latch channel 0; do not change mode or divisor
        uint16_t count = os_in8(0x40);
        count |= (uint16_t)os_in8(0x40) << 8;
        if (count > prior) ++wraps;
        prior = count;
        __asm__ volatile("pause");
    }
    return pending(ISA_VECTOR, IRR);
}

bool os_apic_init_v1(void) {
    if (route) return true;
    const struct os_pc_madt_v1 *m = os_x86_pc_madt_v1();
    if (!m) {
        os_log("APIC: no compatible MADT; using PIC\n");
        return false;
    }
    // Require the conventional IA32_APIC_BASE, BSP and enabled bits only.
    // In particular, never access the MMIO window in x2APIC mode (bit 10).
    uint64_t base;
    unsigned io_id;
    if (!read_apic_base(m->cpu, &base) || base != (PC_LAPIC_BASE | (1u << 11) | (1u << 8)) ||
        !os_x86_map_mmio_page_v1(PC_LAPIC_BASE) ||
        !os_x86_map_mmio_page_v1(PC_IOAPIC_BASE) || !controllers_idle(m, &io_id)) {
        os_log("APIC: controller unavailable or busy; using PIC\n");
        return false;
    }

    // Install masked ISA entries high word first. Leave the remaining pins,
    // the external NMI configuration and the LAPIC timer untouched.
    uint32_t old[ISA_LINES][2], saved_lint = read_reg(LINT0), saved_svr = read_reg(SVR);
    bool switched = false;
    unsigned line = 0;
    for (; line < ISA_LINES; ++line) {
        if (line == ISA_CASCADE) continue;
        unsigned reg = REDIR + 2u * m->pin[line];
        old[line][0] = io_read(reg);
        old[line][1] = io_read(reg + 1);
        uint32_t high = (uint32_t)m->cpu << 24, low = delivery(m, line, ISA_VECTOR + line) | MASK;
        io_write(reg + 1, high);
        io_write(reg, low);
        if (io_read(reg + 1) != high || io_read(reg) != low) {
            ++line;
            goto restore;
        }
    }
    switched = true;
    write_reg(LINT0, saved_lint | MASK);
    write_reg(SVR, ENABLE | APIC_SPURIOUS); // EOI broadcast enabled
    if (!(read_reg(LINT0) & MASK) || (read_reg(SVR) & 0x11ff) != (ENABLE | APIC_SPURIOUS))
        goto restore;
    unsigned timer = REDIR + 2u * m->pin[0];
    io_write(timer, ISA_VECTOR);
    bool ok = !(io_read(timer) & MASK) && pit_arrives();
    io_write(timer, ISA_VECTOR | MASK);
    // Drain an in-flight send before deciding whether a late edge arrived.
    unsigned budget = 100000;
    while ((io_read(timer) & DELIVERY_BUSY) && --budget) __asm__ volatile("pause");
    if (!budget || io_read(timer) != (ISA_VECTOR | MASK))
        os_panic("cannot quiesce APIC timer route");
    if (!ok && !pending(ISA_VECTOR, IRR)) goto restore;
    route = m;
    os_log("APIC: xAPIC id="); os_log_uint(m->cpu);
    os_log(" IOAPIC id="); os_log_uint(io_id);
    if (io_id != m->io_id) {
        os_log(" VMware EFI MADT id="); os_log_uint(m->io_id);
    }
    os_log(" PIT GSI="); os_log_uint(m->pin[0]);
    os_log(" verified in IRR; PIC masked\n");
    return true;

restore:
    while (line > 0) {
        if (--line == ISA_CASCADE) continue;
        unsigned reg = REDIR + 2u * m->pin[line];
        io_write(reg + 1, old[line][1]);
        io_write(reg, old[line][0]);
        if (io_read(reg + 1) != old[line][1] || io_read(reg) != old[line][0])
            os_panic("cannot restore masked IOAPIC");
    }
    if (switched) {
        write_reg(SVR, saved_svr);
        write_reg(LINT0, saved_lint);
        if (read_reg(SVR) != saved_svr || read_reg(LINT0) != saved_lint)
            os_panic("cannot restore PIC virtual wire");
    }
    os_log("APIC: route validation failed; restored PIC\n");
    return false;
}

bool os_apic_active_v1(void) { return route != NULL; }

uint32_t os_apic_message_address_v1(void) {
    // xAPIC physical, no destination shorthand or interrupt remapping.
    return route ? PC_LAPIC_BASE | ((uint32_t)route->cpu << 12) : 0;
}

static bool message_line(uint32_t line) {
#if OS_EDU_MSI || OS_RP_MSIX
    return line == OS_IRQ_MESSAGE_V1;
#else
    (void)line;
    return false;
#endif
}

uint32_t os_arch_irq_pool_v1(uint32_t line, uint32_t *base) {
    if (!route || !base || !line || line == ISA_CASCADE ||
        (line >= ISA_LINES && !message_line(line))) return 0;
    *base = APIC_POOL;
    unsigned bank = 16 * (APIC_POOL / 32);
    return ((1u << APIC_COUNT) - 1) & ~(read_reg(IRR + bank) | read_reg(ISR + bank));
}

bool os_apic_in_service_v1(uint32_t vector) {
    return route && vector < APIC_SPURIOUS && pending(vector, ISR);
}

void os_apic_end_v1(void) { write_reg(EOI, 0); }

static bool valid_vector(uint32_t line, uint32_t vector) {
    if (os_arch_irq_vector_v1(line) == UINT32_MAX) return false;
    return vector == ISA_VECTOR + line ||
           (route && line && vector >= APIC_POOL && vector < APIC_POOL + APIC_COUNT);
}

static bool idle(uint32_t vector) {
    return !pending(vector, IRR) && !pending(vector, ISR);
}

static bool message_idle(uint32_t vector) {
    return route && vector >= APIC_POOL && vector < APIC_POOL + APIC_COUNT && idle(vector);
}

// A failed write is recoverable only if the original route is intact.
// Never change vector and unmask in the same transaction. The high word
// (physical destination) remains the one verified at APIC takeover.
static bool change(uint32_t reg, uint32_t from, uint32_t to) {
    if (from == to) return true;
    uint32_t prior = io_read(reg);
    if ((prior & ~STATUS) != from) os_panic("IOAPIC route changed");
    // A mask change must not clear an outstanding level acknowledgement.
    io_write(reg, to | (prior & STATUS));
    uint32_t got = io_read(reg) & ~STATUS;
    if (io_read(reg + 1) != (uint32_t)route->cpu << 24 || (got != to && got != from))
        os_panic("IOAPIC route readback failed");
    return got == to;
}

static void restore(uint32_t reg, uint32_t from, uint32_t to) {
    if (!change(reg, from, to)) os_panic("cannot restore IRQ vector");
}

bool os_arch_irq_bind_v1(uint32_t line, uint32_t vector) {
    if (message_line(line)) return message_idle(vector);
    if (!valid_vector(line, vector)) return false;
    if (!route) {
        os_pic_set_enabled_v1(line, true);
        return true;
    }
    uint32_t reg = REDIR + 2u * route->pin[line];
    uint32_t fixed = delivery(route, line, ISA_VECTOR + line) | MASK;
    uint32_t live = delivery(route, line, vector);
    // The boot PIT already has a verified tick in IRR. All other lines
    // must be quiet at both their fixed route and the proposed vector.
    if (io_read(reg + 1) != (uint32_t)route->cpu << 24 || io_read(reg) != fixed ||
        (line && (!idle(ISA_VECTOR + line) || !idle(vector)))) return false;
    if (!change(reg, fixed, live | MASK)) return false;
    if (change(reg, live | MASK, live)) return true;
    restore(reg, live | MASK, fixed);
    return false;
}

static bool drained(uint32_t reg, uint32_t vector) {
    // Only the I/O APIC send can progress here. Remote IRR needs EOI,
    // and a local interrupt cannot run while the registry holds IF=0.
    for (unsigned i = 0; i < 128; ++i) {
        uint32_t status = io_read(reg);
        if (status & REMOTE_IRR) return false;
        if (!(status & DELIVERY_BUSY)) return idle(vector);
        __asm__ volatile("pause");
    }
    return false;
}

bool os_arch_irq_unbind_v1(uint32_t line, uint32_t vector) {
    // The device owner has disabled and drained its source. Never touch
    // an I/O APIC pin for a message, or retire one still in local IRR/ISR.
    if (message_line(line)) return message_idle(vector);
    if (!valid_vector(line, vector)) return false;
    if (!route) {
        os_pic_set_enabled_v1(line, false);
        return true;
    }
    uint32_t reg = REDIR + 2u * route->pin[line];
    uint32_t fixed = delivery(route, line, ISA_VECTOR + line) | MASK;
    uint32_t live = delivery(route, line, vector);
    if (io_read(reg + 1) != (uint32_t)route->cpu << 24 || (io_read(reg) & ~STATUS) != live ||
        !change(reg, live, live | MASK)) return false;
    if (drained(reg, vector) && change(reg, live | MASK, fixed)) {
        if (idle(vector)) return true;
        restore(reg, fixed, live | MASK);
    }
    // Keep both token and reverse mapping alive until a later retry.
    restore(reg, live | MASK, live);
    return false;
}
