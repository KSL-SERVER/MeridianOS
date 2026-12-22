#ifndef OS_EDU_MSI_H
#define OS_EDU_MSI_H
#include <os/module.h>

/* Optional QEMU EDU diagnostic driver, not a PCI configuration interface.
 * The cooperative service thread can request one device notification.
 * A HELD result means no retry this boot: some hardware state is uncertain. */
enum { OS_EDU_UNAVAILABLE, OS_EDU_DELIVERED, OS_EDU_HELD };
struct os_edu_result_v1 {
    uint32_t vector;     /* observation only, never an active lease */
    uint64_t delivered;  /* cumulative message row dispatches */
};
struct os_edu_module_v1 {
    struct os_module_iface_v1 abi;
    unsigned (*signal)(struct os_edu_result_v1 *result);
};

bool os_edu_init_v1(void);
unsigned os_edu_signal_v1(struct os_edu_result_v1 *result);
#endif
