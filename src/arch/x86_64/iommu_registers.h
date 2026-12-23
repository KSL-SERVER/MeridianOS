#ifndef OS_X86_IOMMU_REGISTERS_H
#define OS_X86_IOMMU_REGISTERS_H

#include <stdint.h>

/* The default QEMU Q35 VT-d snapshot reads only VER and GSTS. The caller
 * must validate the fixed device page, never a firmware-chosen pointer. */
#define Q35_VTD_PAGE UINT32_C(0xfed90000)
static uint32_t vtd_version(uintptr_t base) {
    return *(const volatile uint32_t *)base;
}
static uint32_t vtd_global_status(uintptr_t base) {
    return *(const volatile uint32_t *)(base + 0x1c);
}

#if OS_EDU_VTD_PLAN
#include "vtd_plan.h"

/* QEMU 10.0.13 Q35, legacy mode only. Require exact capability
 * fingerprints rather than treating unknown features as harmless.
 * The two ECAPs differ in interrupt remapping support. Both put
 * the IOTLB invalidation register at 0xf0 + 8. Read, never poll or
 * acknowledge; no register offset is obtained from the device. */
static enum vtd_profile vtd_profile_read(uintptr_t base, uint8_t bits) {
    const uint64_t expected = bits == 39 ? UINT64_C(0x00d2008c22260206) :
                              bits == 48 ? UINT64_C(0x00d2008c222f0606) : 0;
    const volatile uint64_t *q = (const volatile uint64_t *)base;
    const uint64_t cap = q[1], ecap = q[2];
    if (!expected || cap != expected || (ecap != 0xf42 && ecap != 0xf00f4a) ||
        q[1] != cap || q[2] != ecap) return VTD_UNSUPPORTED;
    for (unsigned i = 0; i < 2; ++i) {
        if (q[0x20 / 8] || q[0x28 / 8] ||                      // RTADDR, CCMD
            *(const volatile uint32_t *)(base + 0x34) ||       // FSTS
            q[0x90 / 8] || (ecap == 0xf00f4a && q[0xb8 / 8]) || // IQA, IRTA
            q[0xf8 / 8]) return VTD_DIRTY;                     // IOTLB
    }
    return VTD_Q35;
}
#endif

#endif
