#ifndef OS_X86_RP_PROFILE_H
#define OS_X86_RP_PROFILE_H
#include <os/memory.h>
#include <os/pci.h>
#include "apic.h"
#include "pci_config.h"
#include "tcg.h"

/* QEMU 10 pcie-root-port, port 86, slot 93, power controller absent.
 * Dedicated 4 KiB BAR0: table [0,16), pending bits [0x800,0x808).
 * The type-1 header routes only bus 1. SSVID, MSI-X, PCIe v2 and
 * Link/Slot capabilities below are a fixed signature, not templates.
 * Only MSI-X enable/function mask and the CC/HPIE bits can vary during
 * a request; Presence Detect and Data Link Layer Active must stay clear.
 * Neither offset nor table size is supplied by an unverified function. */
enum { RP_SLOT = 0x6c, RP_IDLE = 0x03c0, RP_CC = 1u << 4,
       RP_NOTIFY = RP_CC | (1u << 5), RP_PBA = 0x800 };
_Static_assert(16 <= RP_PBA && RP_PBA + 8 <= OS_PAGE_SIZE && OS_PAGE_SIZE == 4096,
               "MSI-X entry and PBA must fit the exclusive page");

/* Private x86 HAL check shared by BAR admission and the opt-in driver. */
bool os_x86_rp_profile_v1(const struct os_pci_function *f, uint32_t page);
#endif
