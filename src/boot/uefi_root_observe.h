#ifndef OS_UEFI_ROOT_OBSERVE_H
#define OS_UEFI_ROOT_OBSERVE_H
#include "uefi.h"

/* The protocol object itself has a specified ABI and is borrowed only
 * before ExitBootServices. Configuration's returned descriptor object is
 * different: the standard supplies no readable length. */
struct efi_pci_root_bridge_io {
    void *parent_handle;
    void *poll[2], *access_mem_io_pci[6], *copy_mem, *mapping_and_attributes[7];
    efi_status (*configuration)(struct efi_pci_root_bridge_io *, void **resources);
    uint32_t segment;
};
_Static_assert(offsetof(struct efi_pci_root_bridge_io, configuration) == 136 &&
               offsetof(struct efi_pci_root_bridge_io, segment) == 144, "Root Bridge I/O ABI");

enum os_uefi_root_status_v1 {
    OS_UEFI_ROOT_ABSENT, OS_UEFI_ROOT_MULTIPLE, OS_UEFI_ROOT_UNAVAILABLE,
    OS_UEFI_ROOT_OTHER_SEGMENT, OS_UEFI_ROOT_NO_BOUNDED_SPAN
};
enum os_uefi_root_status_v1 os_uefi_root_probe_v1(struct efi_boot_services *services);
void os_uefi_root_observe_v1(struct efi_boot_services *services);

#endif
