#ifndef OS_RP_MSIX_H
#define OS_RP_MSIX_H
#include <os/module.h>

/* One Command Completed notification from a dedicated empty QEMU PCIe
 * root port. No hotplug support. HELD permanently blocks another request. */
enum { OS_RP_UNAVAILABLE, OS_RP_DELIVERED, OS_RP_HELD };
struct os_rp_result_v1 {
    uint32_t vector;    /* observation only; already released */
    uint64_t delivered; /* cumulative dispatches on the shared message row */
};
struct os_rp_module_v1 {
    struct os_module_iface_v1 abi;
    unsigned (*signal)(struct os_rp_result_v1 *result);
};
bool os_rp_init_v1(void);
unsigned os_rp_signal_v1(struct os_rp_result_v1 *result);
#endif
