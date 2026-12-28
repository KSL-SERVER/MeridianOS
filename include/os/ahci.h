#ifndef OS_AHCI_H
#define OS_AHCI_H

#include <stdbool.h>
#include <stdint.h>
#include <os/pci.h>

/* Private synchronous transport for the disk policy provider. Zero-based
 * local slot numbers; no hotplug. Only direct ATA DMA disks with 512-byte
 * logical sectors are usable. Never pass raw write access to the shell. */
struct os_ahci_disk_v1 {
    struct os_pci_function pci;
    uint64_t sectors;
    char model[41];
    uint8_t port;
    bool supports_flush;
};

/* Call once, on the BSP with the PIT running. A return larger than limit
 * denotes overflow: the caller must not offer a partial target inventory. */
unsigned os_ahci_probe_v1(struct os_ahci_disk_v1 *out, unsigned limit);
/* No skipped controller or unidentified attached disk in this snapshot. */
bool os_ahci_inventory_complete_v1(unsigned expected_controllers);
/* AHCI_STATE_DIAG=1: serialized BSP maintenance after storage init.
 * Only inspect cached lifecycle evidence. Port masks use SATA port numbers:
 * a recorded port is not necessarily identified; masks confer no access.
 * No PCI, MMIO or command issue, allocation, or identifier disclosure. */
enum os_ahci_state_v1 {
    OS_AHCI_NOT_MATCH, OS_AHCI_UNOBSERVED, OS_AHCI_DMA_SKIPPED, OS_AHCI_LIMIT,
    OS_AHCI_NOT_SURVEYED, OS_AHCI_SURVEYED, OS_AHCI_QUARANTINED,
};
struct os_ahci_report_v1 {
    enum os_ahci_state_v1 state;
    uint32_t recorded, identified, online, flush;
};
struct os_ahci_report_v1 os_ahci_report_v1(const struct os_pci_function *f);
bool os_ahci_same_v1(unsigned index);
/* Serialized BSP block-policy caller only. Cached software availability,
 * not proof of current media, a hardware probe or permission to do I/O. */
bool os_ahci_cached_online_v1(unsigned index);
/* Last accepted boot IDENTIFY word 106; zero if no cached IDENTIFY.
 * Pure metadata; does not inspect this port or issue a command. */
uint16_t os_ahci_cached_word106_v1(unsigned index);
/* A failed IDENTIFY is an I/O error, not evidence of changed media. */
bool os_ahci_recheck_v1(unsigned index, bool *changed);
bool os_ahci_read_v1(unsigned index, uint64_t lba, unsigned blocks, void *data); /* 1..64 */
bool os_ahci_write_v1(unsigned index, uint64_t lba, const void *data); /* one sector */
bool os_ahci_flush_v1(unsigned index);
bool os_ahci_blank_v1(unsigned index); /* Complete read-only scan. */
void os_ahci_quarantine_v1(unsigned index);

#endif
