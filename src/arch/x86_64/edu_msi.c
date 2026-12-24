#include <os/arch.h>
#include <os/edu_msi.h>
#include <os/interrupts.h>
#include <os/irq.h>
#include <os/pci_io.h>
#include <os/scheduler.h>
#include "apic.h"
#include "edu_registers.h"
#include "message_lease.h"

/* QEMU EDU, fixed slot on a dedicated single-BSP Q35 TCG guest. No
 * hotplug, device sharing, interrupt remapping or DMA transfers.
 * Register semantics: https://www.qemu.org/docs/master/specs/edu.html */
enum {
    ID = 0x00, STATUS = 0x20, INTERRUPT = 0x24, RAISE = 0x60, ACK = 0x64,
    DMA_COMMAND = 0x98, SIGNAL = 0x20, SIZE = 1u << 20,
    MASTER = 4, INTX_DISABLE = 1u << 10,
    MSI_64 = 0x80, MSI_ENABLE = 1, MSI_ASSERT = 1u << 14,
    INACTIVE = 0, WAITING, ACKNOWLEDGED
};

static const struct os_pci_match_v1 target = {
    .fields = OS_PCI_MATCH_BDF | OS_PCI_MATCH_VENDOR | OS_PCI_MATCH_DEVICE |
              OS_PCI_MATCH_CLASS | OS_PCI_MATCH_SUBCLASS | OS_PCI_MATCH_PROG_IF,
    .value = {.device = 5, .vendor_id = 0x1234, .device_id = 0x11e8, .subclass = 0xff}
};
static struct {
    uint32_t page, state;
    uint16_t command;
    os_irq_token_v1 lease;
    struct os_pci_io_lease_v1 window;
    bool initialized, ready;
} device;

static uint32_t config(uint8_t offset) {
    return os_pci_read32(&target.value, offset);
}

static bool same_device(void) {
    return os_apic_message_address_v1() && os_x86_q35_msi_allowed_v1(device.page, SIZE) &&
           config(0) == 0x11e81234 && config(8) == 0x00ff0010 &&
           !(config(0x0c) & 0xff0000) && config(0x10) == device.page &&
           config(0x2c) == 0x11001af4 && (uint8_t)config(0x34) == 0x40 &&
           (config(0x40) & ~0x10000u) == 0x00800005;
}

static bool quiet(void) {
    return edu_read(device.page, ID) == 0x010000ed && !edu_read(device.page, STATUS) &&
           !edu_read(device.page, DMA_COMMAND) && !edu_read(device.page, INTERRUPT);
}

static bool message(bool enabled, uint32_t address, uint16_t data) {
    return config(0x40) == (enabled ? 0x00810005 : 0x00800005) &&
           config(EDU_ADDRESS) == address && !config(EDU_ADDRESS + 4) && config(EDU_DATA) == data;
}

static bool pristine(void) {
    return same_device() && config(4) == (0x00100000u | device.command) &&
           message(false, 0, 0);
}

bool os_edu_init_v1(void) {
    if (device.initialized) return device.ready;
    device.initialized = true;
    if (!os_apic_active_v1() || !edu_tcg() || !os_pci_inventory_init_v1()->cached ||
        os_pci_probe_v1(&target, NULL, NULL) != 1) return false;
    device.page = config(0x10);
    device.command = (uint16_t)config(4);
    // SeaBIOS and OVMF differ on the initial Bus Master bit. Accept only
    // these two reset profiles, both already decoding the MMIO BAR.
    struct os_pci_caps_v1 caps;
    if ((device.command != 0x103 && device.command != 7) ||
        device.page < 0x80000000 || device.page > PC_IOAPIC_BASE - SIZE ||
        device.page % SIZE || !pristine() ||
        os_pci_capabilities_v1(&target.value, &caps) != OS_PCI_CAPS_OK ||
        caps.count != 1 || caps.msi_offset != 0x40 || caps.msi_control != MSI_64) return false;
    device.window = os_pci_io_acquire_v1(&target.value, &device, 0, device.page);
    if (!device.window.token || !pristine() || !quiet()) return false;
    device.ready = true;
    return true;
}

static uint32_t receive(void *owner, uint32_t line) {
    if (owner != &device || line != OS_IRQ_MESSAGE_V1 ||
        __atomic_load_n(&device.state, __ATOMIC_ACQUIRE) != WAITING ||
        edu_read(device.page, INTERRUPT) != SIGNAL) return OS_IRQ_NOT_MINE;
    edu_write(device.page, ACK, SIGNAL);
    if (edu_read(device.page, INTERRUPT)) return OS_IRQ_NOT_MINE;
    __atomic_store_n(&device.state, ACKNOWLEDGED, __ATOMIC_RELEASE);
    return OS_IRQ_HANDLED;
}

static bool command(uint16_t value) {
    os_pci_set_command(&target.value, value);
    return (uint16_t)config(4) == value;
}

/* IF=0, INTx suppressed, message disabled, lease already published. Only
 * turn bus mastering on for the actual message, after complete readback. */
static bool arm(uint32_t vector, uint16_t masked) {
    uint32_t address = os_apic_message_address_v1();
    uint16_t data = (uint16_t)(MSI_ASSERT | vector);
    if (!command(masked) || !message(false, 0, 0)) return false;
    edu_config(EDU_ADDRESS, address);
    edu_config(EDU_DATA, data);
    if (!message(false, address, data)) return false;
    edu_config(EDU_CONTROL, MSI_64 | MSI_ENABLE);
    return message(true, address, data) && command(masked | MASTER) &&
           same_device() && message(true, address, data) && quiet();
}

static bool disarm(uint16_t masked) {
    // Do not redirect an enabled message or restore INTx with pending work.
    if (!same_device()) return false;
    bool stopped = command(masked);
    edu_config(EDU_CONTROL, MSI_64);
    if (!stopped || config(0x40) != 0x00800005 || !quiet()) return false;
    edu_config(EDU_DATA, 0);
    edu_config(EDU_ADDRESS, 0);
    return message(false, 0, 0) && command(device.command) && pristine();
}

static unsigned signal_locked(struct os_edu_result_v1 *result) {
    if (device.lease) return OS_EDU_HELD;
    if (!device.ready || !pristine() || !quiet()) return OS_EDU_UNAVAILABLE;
    struct os_irq_info_v1 before, after;
    if (!message_begin(&device, receive, &device.lease, &before))
        return device.lease ? OS_EDU_HELD : OS_EDU_UNAVAILABLE;
    uint16_t masked = (device.command | INTX_DISABLE) & ~MASTER;
    bool armed = arm(before.vector, masked), received = false;
    if (armed) {
        // EDU's only producer is this synchronous register write. A bounded
        // wait allows normal IRQ dispatch and EOI, never synthetic dispatch.
        uint64_t start = os_ticks();
        __atomic_store_n(&device.state, WAITING, __ATOMIC_RELEASE);
        edu_write(device.page, RAISE, SIGNAL);
        os_arch_interrupts_enable_v1();
        for (unsigned i = 0; i < 100000 && os_ticks() - start < 5; ++i) {
            if (__atomic_load_n(&device.state, __ATOMIC_ACQUIRE) == ACKNOWLEDGED) break;
            __asm__ volatile("pause");
        }
        os_interrupts_disable();
        received = __atomic_load_n(&device.state, __ATOMIC_ACQUIRE) == ACKNOWLEDGED;
        // Late vectors can still be retired by the LAPIC, never access the BAR.
        __atomic_store_n(&device.state, INACTIVE, __ATOMIC_RELEASE);
    }
    // Even an empty IRR is insufficient proof if the notification never
    // arrived. Retain the static owner and vector until reset on uncertainty.
    if (!disarm(masked) || !os_irq_query_v1(OS_IRQ_MESSAGE_V1, &after) ||
        after.vector != before.vector || after.delivered != before.delivered + (unsigned)armed ||
        after.unclaimed != before.unclaimed ||
        (armed && !received) ||
        !os_irq_release_v1(OS_IRQ_MESSAGE_V1, &device, device.lease)) return OS_EDU_HELD;
    device.lease = 0;
    if (!armed) return OS_EDU_UNAVAILABLE;
    *result = (struct os_edu_result_v1){after.vector, after.delivered};
    return OS_EDU_DELIVERED;
}

unsigned os_edu_signal_v1(struct os_edu_result_v1 *result) {
    if (!result || (uintptr_t)result % _Alignof(struct os_edu_result_v1) ||
        !os_scheduler_service_context_v1() || !os_arch_irq_lock_v1()) return OS_EDU_UNAVAILABLE;
    unsigned status = signal_locked(result);
    os_arch_interrupts_enable_v1();
    return status;
}
