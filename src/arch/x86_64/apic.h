#ifndef OS_X86_APIC_H
#define OS_X86_APIC_H

#include <stdbool.h>
#include <stdint.h>

enum { ISA_LINES = 16, ISA_VECTOR = 32, ISA_CASCADE = 2, APIC_SPURIOUS = 255 };
/* One priority class, separate from exceptions, PIC, software entry and
 * the spurious vector. The PIT retains the vector tested at takeover. */
enum { APIC_POOL = 0x40, APIC_COUNT = 16 };
#define PC_LAPIC_BASE UINT32_C(0xfee00000)
#define PC_IOAPIC_BASE UINT32_C(0xfec00000)

/* Fixed-address, single-BSP profile only. Never map firmware-selected MMIO
 * or retain firmware pointers. Fields are valid only on a successful parse. */
struct os_pc_madt_v1 {
    uint8_t cpu, io_id, pin[ISA_LINES];
    uint16_t active_low, level;
    bool vmware_efi;
};
const struct os_pc_madt_v1 *os_x86_pc_madt_v1(void);
bool os_x86_legacy_pic_v1(void);

/* Called with IF clear and both PICs masked, after programming the PIT.
 * Initially masked ISA vectors mirror the PIC; never enable both paths. */
bool os_apic_init_v1(void);
bool os_apic_active_v1(void);
uint32_t os_apic_message_address_v1(void);
bool os_apic_in_service_v1(uint32_t vector);
void os_apic_end_v1(void);

#endif
