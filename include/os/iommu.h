#ifndef OS_IOMMU_H
#define OS_IOMMU_H

#include <stdbool.h>
#include <stdint.h>

struct os_boot_info;

/* BSP boot inventory, initialized from the first scheduler thread and
 * frozen before any DMA clients. The text is for
 * diagnostics only. Only direct is an admission decision, and only for
 * trusted built-ins with coherent memory. No isolation backend exists.
 * A nonzero host_bits identifies the single segment-zero DRHD profile;
 * scopes counts table records, not isolated functions or domains. */
struct os_iommu_info_v1 {
    const char *status;
    uint16_t scopes;
    uint8_t host_bits;
    bool direct;
};

void os_iommu_init_v1(const struct os_boot_info *boot);
const struct os_iommu_info_v1 *os_iommu_query_v1(void);

#if OS_EDU_VTD_PLAN
/* Frozen diagnostic copy, never authority to map a device. Only a
 * nonzero levels count denotes a checked offline layout. All backing
 * pages have then been scrubbed and returned; no physical pointers live.
 * Requesters describe the boot snapshot, not the current master bits. */
struct os_iommu_plan_v1 {
    const char *status;
    uint32_t read_iova, write_iova;
    uint16_t target, domain;
    uint8_t levels, count;
    struct { uint16_t rid; bool master; } requester[7];
};
const struct os_iommu_plan_v1 *os_iommu_plan_query_v1(void);
#endif

#endif
