#ifndef OS_X86_VMWARE_H
#define OS_X86_VMWARE_H
#include <os/pci.h>
#include <stdbool.h>
#include <stdint.h>

/* Select a device profile only. CPUID is not a trust boundary. */
static inline bool vmware_guest(void) {
    uint32_t a = 1, b, c, d;
    __asm__ volatile("cpuid" : "+a"(a), "=b"(b), "=c"(c), "=d"(d));
    if (!(c & (1u << 31))) return false;
    a = 0x40000000;
    __asm__ volatile("cpuid" : "+a"(a), "=b"(b), "=c"(c), "=d"(d));
    return a >= 0x40000000 && b == 0x61774d56 && c == 0x4d566572 &&
           d == 0x65726177; // VMwareVMware
}

static inline bool vmware_host(void) {
    static const struct os_pci_function host = {0};
    return vmware_guest() && os_pci_read32(&host, 0) == 0x71908086 &&
           os_pci_read32(&host, 8) >> 8 == 0x060000 &&
           !(os_pci_read32(&host, 0x0c) & 0x007f0000);
}

#if OS_AHCI
/* Fixed Workstation EFI profile only. No general high PCI window. */
#define VMWARE_SATA_PAGE UINT32_C(0xff818000)
#define VMWARE_SATA_ID UINT32_C(0x07e015ad)
enum { VMWARE_SATA_SLOT = 0x10 };
/* Bus zero. The bridge uses a type-1 header and 07.0 is multifunction.
 * Only the SATA revision is part of the register access contract. */
static const struct vmware_function {
    uint8_t device, function;
    uint32_t id, class_code;
} vmware_minimal[] = {
    {0x00, 0, 0x71908086, 0x060000},
    {0x01, 0, 0x71918086, 0x060400},
    {0x07, 0, 0x71108086, 0x060100},
    {0x07, 1, 0x71118086, 0x01018a},
    {0x07, 3, 0x71138086, 0x068000},
    {0x0f, 0, 0x040515ad, 0x030000},
    {VMWARE_SATA_SLOT, 0, VMWARE_SATA_ID, 0x010601},
};
enum { VMWARE_MINIMAL_FUNCTIONS = sizeof vmware_minimal / sizeof vmware_minimal[0] };

static inline bool vmware_identifies(const struct vmware_function *expected,
                                     uint32_t id, uint32_t cls, uint32_t header) {
    return id == expected->id && cls >> 8 == expected->class_code &&
           ((header >> 16) & 0x7f) == (expected->class_code == 0x060400);
}

static inline bool vmware_sata_registers(uint32_t command, uint32_t cls, uint32_t header,
                                         uint32_t bar4, uint32_t bar5, uint32_t subsystem) {
    return (uint16_t)command == 6 && cls == 0x01060100 && !(header & 0xff0000) &&
           !bar4 && bar5 == VMWARE_SATA_PAGE && subsystem == VMWARE_SATA_ID;
}
bool os_uefi_vmware_sata_v1(void);
bool os_x86_vmware_sata_ready_v1(void);
bool os_x86_map_vmware_sata_v1(void);
#endif
#endif
