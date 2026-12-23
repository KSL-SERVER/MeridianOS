#include <os/arch.h>
#include <os/interrupts.h>
#include <os/irq.h>
#include <os/pci_io.h>
#include <os/rp_msix.h>
#include <os/scheduler.h>
#include "rp_profile.h"
#include "rp_registers.h"

/* QEMU TCG only: no hotplug, peers, passthrough or migration. A Slot
 * Control write generates Command Completed synchronously. There is no
 * guest buffer, queue, or other device DMA. See docs/design.md. */
enum {
    MSIX = 0x48, MSIX_ENABLE = 1u << 15, FUNCTION_MASK = 1u << 14,
    MASTER = 4, INTX_DISABLE = 1u << 10, ASSERT_EDGE = 1u << 14,
    ADDRESS = 0, UPPER = 4, DATA = 8, CONTROL = 12, VECTOR_MASK = 1,
    INACTIVE = 0, WAITING, RECEIVED
};

static const struct os_pci_match_v1 target = {
    .fields = OS_PCI_MATCH_BDF | OS_PCI_MATCH_VENDOR | OS_PCI_MATCH_DEVICE |
              OS_PCI_MATCH_CLASS | OS_PCI_MATCH_SUBCLASS | OS_PCI_MATCH_PROG_IF,
    .value = {.device = 6, .vendor_id = 0x1b36, .device_id = 0x000c, .class_code = 6, .subclass = 4}
};
static struct {
    struct os_pci_io_lease_v1 window;
    os_irq_token_v1 lease;
    uint32_t page, vector, state;
    uint16_t command;
    bool initialized, ready;
} port;

static uint32_t config(uint8_t offset) {
    return os_pci_read32(&target.value, offset);
}

static bool same_port(void) {
    uint32_t aer;
    const uint32_t status = config(4);
    const uint32_t paused = 0x100000u | ((port.command | INTX_DISABLE) & ~MASTER);
    return (status == (0x100000u | port.command) || status == paused || status == (paused | MASTER)) &&
           rp_profile(&target.value, port.page) &&
           os_pcie_read32_v1(&target.value, 0x100, &aer) == OS_PCI_CAPS_OK && aer == 0x14820001 &&
           os_pcie_read32_v1(&target.value, 0x12c, &aer) == OS_PCI_CAPS_OK && !aer &&
           os_pcie_read32_v1(&target.value, 0x130, &aer) == OS_PCI_CAPS_OK && !aer;
}

static void child(const struct os_pci_function *f, void *occupied) {
    if (f->bus == 1) *(bool *)occupied = true;
}

/* Admit only the one-bus empty bridge seen both in the inventory and
 * live. Check every function even when function zero is absent. */
static bool empty_bus(void) {
    bool occupied = false;
    os_pci_walk(child, &occupied);
    if (occupied || config(0x18) != 0x00010100) return false;
    for (unsigned dev = 0; dev < 32; ++dev) {
        for (unsigned fn = 0; fn < 8; ++fn) {
            struct os_pci_function f = {.bus = 1, .device = dev, .function = fn};
            if (os_pci_read32(&f, 0) != UINT32_MAX) return false;
        }
    }
    return true;
}

static bool pba(uint32_t bit) {
    return rp_read(port.page, RP_PBA) == bit && !rp_read(port.page, RP_PBA + 4);
}

static bool entry(uint32_t address, uint32_t data, uint32_t mask) {
    return rp_read(port.page, ADDRESS) == address && !rp_read(port.page, UPPER) &&
           rp_read(port.page, DATA) == data && rp_read(port.page, CONTROL) == mask;
}

static bool initial_config(void) {
    return same_port() && config(4) == (0x100000u | port.command) &&
           config(MSIX) == 0x4011 && config(RP_SLOT) == RP_IDLE;
}

static bool restored(void) {
    return initial_config() && entry(0, 0, VECTOR_MASK) && pba(0);
}

bool os_rp_init_v1(void) {
    if (port.initialized) return port.ready;
    port.initialized = true;
    if (!os_pci_inventory_init_v1()->cached || os_pci_probe_v1(&target, NULL, NULL) != 1 ||
        os_pci_parent_v1(&target.value).kind != OS_PCI_ROOT_V1) return false;
    port.page = config(0x10);
    port.command = (uint16_t)config(4);
    struct os_pci_caps_v1 caps;
    if ((port.command != 0x103 && port.command != 7) || !initial_config() ||
        os_pci_capabilities_v1(&target.value, &caps) != OS_PCI_CAPS_OK ||
        caps.count != 3 || caps.pcie_offset != 0x54 || caps.msix_offset != MSIX ||
        caps.msix_control || caps.msix_vectors != 1 || caps.msix_table || caps.msix_pba != RP_PBA ||
        !empty_bus()) return false;
    port.window = os_pci_io_acquire_v1(&target.value, &port, 0, port.page);
    port.ready = port.window.token && restored();
    return port.ready;
}

static bool command(uint16_t value) {
    os_pci_set_command(&target.value, value);
    return config(4) == (0x100000u | value);
}

static bool control(uint16_t value) {
    rp_config(MSIX + 2, value);
    return config(MSIX) == ((uint32_t)value << 16 | 0x4011);
}

static bool vector_mask(uint32_t value) {
    rp_write(port.page, CONTROL, value);
    return rp_read(port.page, CONTROL) == value;
}

static bool prepared(uint32_t mask) {
    return entry(os_apic_message_address_v1(), ASSERT_EDGE | port.vector, mask);
}

static bool arm(uint16_t stopped) {
    if (!command(stopped) || !control(MSIX_ENABLE | FUNCTION_MASK) ||
        !entry(0, 0, VECTOR_MASK) || !pba(0)) return false;
    rp_write(port.page, ADDRESS, os_apic_message_address_v1());
    rp_write(port.page, DATA, ASSERT_EDGE | port.vector);
    return prepared(VECTOR_MASK) && vector_mask(0) && command(stopped | MASTER) &&
           same_port() && prepared(0) && pba(0) && config(RP_SLOT) == RP_IDLE &&
           config(MSIX) == 0xc0004011;
}

/* The HAL bitmap excludes local IRR/ISR, before the registry subtracts
 * software owners. The device must be pending, the LAPIC must not be. */
static bool lapic_idle(void) {
    uint32_t base;
    const uint32_t free = os_arch_irq_pool_v1(OS_IRQ_MESSAGE_V1, &base);
    return free && port.vector - base < 32 && (free & (1u << (port.vector - base)));
}

static bool held_pending(void) {
    return lapic_idle() && pba(1);
}

static bool complete(uint16_t slot) {
    if (config(RP_SLOT) != (slot | (RP_CC << 16)) || !held_pending()) return false;
    rp_config(RP_SLOT + 2, RP_CC); // W1C only this command, never another event.
    return config(RP_SLOT) == slot && held_pending();
}

/* First the function mask alone holds the message. Acknowledge the slot
 * and turn its event source off before unmasking. Restoring Slot Control
 * is itself a command; clear its non-interrupting completion too. The PBA
 * must survive both acknowledgements and transfer to the vector mask. */
static bool post(void) {
    rp_config(RP_SLOT, RP_IDLE | RP_NOTIFY);
    if (!complete(RP_IDLE | RP_NOTIFY)) return false;
    rp_config(RP_SLOT, RP_IDLE);
    return complete(RP_IDLE) && vector_mask(VECTOR_MASK) && control(MSIX_ENABLE) &&
           same_port() && prepared(VECTOR_MASK) && held_pending();
}

static uint32_t receive(void *owner, uint32_t line) {
    if (owner != &port || line != OS_IRQ_MESSAGE_V1 ||
        __atomic_load_n(&port.state, __ATOMIC_ACQUIRE) != WAITING ||
        !os_apic_in_service_v1(port.vector) || !prepared(0) || !pba(0) ||
        !vector_mask(VECTOR_MASK)) return OS_IRQ_NOT_MINE;
    __atomic_store_n(&port.state, RECEIVED, __ATOMIC_RELEASE);
    return OS_IRQ_HANDLED;
}

static bool deliver(void) {
    __atomic_store_n(&port.state, WAITING, __ATOMIC_RELEASE);
    if (vector_mask(0) && pba(0)) {
        const uint64_t start = os_ticks();
        os_arch_interrupts_enable_v1();
        for (unsigned i = 0; i < 100000 && os_ticks() - start < 5; ++i) {
            if (__atomic_load_n(&port.state, __ATOMIC_ACQUIRE) == RECEIVED) break;
            __asm__ volatile("pause");
        }
        os_interrupts_disable();
    }
    const bool received = __atomic_load_n(&port.state, __ATOMIC_ACQUIRE) == RECEIVED;
    __atomic_store_n(&port.state, INACTIVE, __ATOMIC_RELEASE);
    return received;
}

/* On an uncertain post, preserve the PBA and its destination, mask the
 * function and entry, and retain the owner. Never erase a pending message
 * or re-enable INTx to recover. Before the first slot write, verified
 * setup rollback can instead return a reusable, pristine device. */
static bool stop(uint16_t stopped, bool drained) {
    if (!same_port()) return false;
    const bool paused = command(stopped);
    const bool masked = !(config(MSIX) >> 31) || control(MSIX_ENABLE | FUNCTION_MASK);
    if (!vector_mask(VECTOR_MASK) || !paused || !masked || !drained ||
        config(RP_SLOT) != RP_IDLE || !pba(0) || !lapic_idle() || !control(0)) return false;
    rp_write(port.page, DATA, 0);
    rp_write(port.page, ADDRESS, 0);
    return entry(0, 0, VECTOR_MASK) && pba(0) && command(port.command) && restored();
}

static unsigned signal_locked(struct os_rp_result_v1 *out) {
    if (!restored()) return OS_RP_UNAVAILABLE;
    port.lease = os_irq_claim_message_v1(&port, receive);
    if (!port.lease) return OS_RP_UNAVAILABLE;
    struct os_irq_info_v1 before, after;
    if (!os_irq_query_v1(OS_IRQ_MESSAGE_V1, &before)) return OS_RP_HELD;
    port.vector = before.vector;
    if (before.delivered == UINT64_MAX) {
        if (!os_irq_release_v1(OS_IRQ_MESSAGE_V1, &port, port.lease)) return OS_RP_HELD;
        port.lease = 0;
        return OS_RP_UNAVAILABLE;
    }
    const uint16_t stopped = (port.command | INTX_DISABLE) & ~MASTER;
    const bool armed = arm(stopped);
    const bool completed = armed && post() && deliver();
    const bool drained = (!armed || completed) &&
        os_irq_query_v1(OS_IRQ_MESSAGE_V1, &after) && after.vector == before.vector &&
        after.unclaimed == before.unclaimed && after.delivered == before.delivered + (unsigned)armed;
    if (!stop(stopped, drained) ||
        !os_irq_release_v1(OS_IRQ_MESSAGE_V1, &port, port.lease)) return OS_RP_HELD;
    port.lease = 0;
    if (!completed) return OS_RP_UNAVAILABLE;
    *out = (struct os_rp_result_v1){after.vector, after.delivered};
    return OS_RP_DELIVERED;
}

unsigned os_rp_signal_v1(struct os_rp_result_v1 *out) {
    if (!out || (uintptr_t)out % _Alignof(struct os_rp_result_v1) ||
        !os_scheduler_service_context_v1()) return OS_RP_UNAVAILABLE;
    if (port.lease) return OS_RP_HELD;
    if (!port.ready || !initial_config() || !empty_bus() || !os_arch_irq_lock_v1())
        return OS_RP_UNAVAILABLE;
    const unsigned status = signal_locked(out);
    os_arch_interrupts_enable_v1();
    return status;
}
