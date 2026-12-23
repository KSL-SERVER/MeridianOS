#ifndef OS_NVME_PROBE_H
#define OS_NVME_PROBE_H

#include <os/module.h>
#include <os/pci_io.h>

enum os_nvme_probe_status_v1 {
    OS_NVME_PROBE_OK, OS_NVME_PROBE_INVALID, OS_NVME_PROBE_NOT_FOUND,
    OS_NVME_PROBE_UNSUPPORTED, OS_NVME_PROBE_CONFLICT, OS_NVME_PROBE_UNAVAILABLE,
    OS_NVME_PROBE_BAD_SAMPLE, OS_NVME_PROBE_RETAINED
};

struct os_nvme_probe_result_v1 {
    uint64_t bar0_physical, cap;
    uint32_t version, csts;  /* raw NVMe VS and controller status */
    uint32_t mapped_bytes, bar_min_bytes; /* legal minimum, not BAR size */
    uint32_t max_io_queue_entries, doorbell_stride_bytes;
    uint32_t min_host_page_bytes, max_host_page_bytes;
    uint16_t pci_command;   /* observed; never written */
    uint16_t reserved;
    uint32_t reserved2;
};

enum {
    OS_NVME_BAR_CONFIG_LOW_V1 = 1,
    OS_NVME_BAR_CONFIG_HIGH_NEEDS_RESOURCES_V1 = 2,
};
struct os_nvme_bar_config_v1 {
    struct os_pci_mem64_extent_v1 minimum;
    uint32_t placement, physical_bits, mlbar, mubar;
    uint16_t pci_command, reserved;
    uint32_t reserved2;
};

/* Private statically linked OS_MOD_NVME_PROBE v1, NVME_PROBE=1. No probe
 * at boot, no block-device registration. Trusted serialized BSP service
 * callers only; pass a function value from the existing PCI inventory,
 * not an address. Output must be aligned and disjoint; zero on failure.
 * The narrow QEMU Q35 profile checks a firmware-assigned register BAR
 * without sizing it destructively. Only the first page is observed
 * briefly (read-only, UC, NX); no mapping or reference escapes.
 * Values describe a controller, not usable storage, namespace capacity,
 * the number of queues, I/O block size, or permission to drive hardware. */
struct os_nvme_probe_module_v1 {
    struct os_module_iface_v1 abi;
    enum os_nvme_probe_status_v1 (*observe)(const struct os_pci_function *,
                                            struct os_nvme_probe_result_v1 *);
    /* Optional table tail, configuration space only. Neither placement
     * says the interval is assignable or accessible. In particular the
     * high placement remains unsupported by observe(). */
    enum os_nvme_probe_status_v1 (*describe_bar)(const struct os_pci_function *,
                                                 struct os_nvme_bar_config_v1 *);
};

enum os_nvme_probe_status_v1 os_nvme_observe_v1(const struct os_pci_function *,
                                                struct os_nvme_probe_result_v1 *);
enum os_nvme_probe_status_v1 os_nvme_describe_bar_v1(const struct os_pci_function *,
                                                     struct os_nvme_bar_config_v1 *);
#endif
