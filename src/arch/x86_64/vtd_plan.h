#ifndef OS_X86_VTD_PLAN_H
#define OS_X86_VTD_PLAN_H

#include <os/iommu.h>

/* Called once on the BSP, after the observation has been retired. */
enum vtd_profile { VTD_UNSUPPORTED, VTD_DIRTY, VTD_Q35 };
struct os_iommu_plan_v1 os_x86_vtd_plan_v1(enum vtd_profile profile, uint8_t bits);

#endif
