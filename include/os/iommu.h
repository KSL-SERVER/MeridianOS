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

#endif
