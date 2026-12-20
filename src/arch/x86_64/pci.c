#include <os/arch.h>
#include <os/pci.h>

// Legacy configuration mechanism 1, segment 0 only. The boot CPU is the only
// caller; interrupt handlers must not access the shared address/data ports.
static void select_register(uint8_t bus, uint8_t dev, uint8_t fn, uint8_t reg) {
    const uint32_t address = 0x80000000u | ((uint32_t)bus << 16) |
                             ((uint32_t)dev << 11) | ((uint32_t)fn << 8) | (reg & 0xfcu);
    os_out32(0xcf8, address);
}

static uint32_t config(uint8_t bus, uint8_t dev, uint8_t fn, uint8_t reg) {
    select_register(bus, dev, fn, reg);
    return os_in32(0xcfc);
}

uint32_t os_pci_read32(const struct os_pci_function *f, uint8_t reg) {
    const uint32_t previous = os_in32(0xcf8);
    const uint32_t value = config(f->bus, f->device, f->function, reg);
    os_out32(0xcf8, previous);
    return value;
}

void os_pci_set_command(const struct os_pci_function *f, uint16_t command) {
    const uint32_t previous = os_in32(0xcf8);
    select_register(f->bus, f->device, f->function, 4);
    os_out16(0xcfc, command); // Do not write back adjacent write-one-to-clear status.
    os_out32(0xcf8, previous);
}

size_t os_pci_walk(os_pci_visit visit, void *context) {
    size_t count = 0;
    const uint32_t previous = os_in32(0xcf8);
    for (unsigned bus = 0; bus < 256; ++bus) {
        for (unsigned dev = 0; dev < 32; ++dev) {
            const uint32_t zero = config(bus, dev, 0, 0);
            if ((uint16_t)zero == UINT16_MAX) continue;
            const unsigned limit = config(bus, dev, 0, 0x0c) & 0x00800000u ? 8 : 1;
            for (unsigned fn = 0; fn < limit; ++fn) {
                const uint32_t ids = fn ? config(bus, dev, fn, 0) : zero;
                if ((uint16_t)ids == UINT16_MAX) continue;
                const uint32_t cls = config(bus, dev, fn, 8);
                const struct os_pci_function f = {
                    .bus = bus, .device = dev, .function = fn,
                    .class_code = cls >> 24, .subclass = cls >> 16, .prog_if = cls >> 8,
                    .vendor_id = ids, .device_id = ids >> 16,
                };
                ++count;
                if (visit) visit(&f, context);
            }
        }
    }
    os_out32(0xcf8, previous);
    return count;
}
