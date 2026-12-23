#include "uefi_root_observe.h"
#include <os/log.h>

/* UEFI 2.11 §§7.3.6, 7.3.7 and 14.2. No root or PCI mutation calls. */
static const struct efi_guid root_bridge = {
    0x2f707ebb, 0x4a1a, 0x11d4, {0x9a, 0x38, 0x00, 0x90, 0x27, 0x3f, 0xc1, 0x4d}
};
enum { BY_PROTOCOL = 2 };

enum os_uefi_root_status_v1 os_uefi_root_probe_v1(struct efi_boot_services *services) {
    if (!services || !services->locate_handle || !services->handle_protocol)
        return OS_UEFI_ROOT_UNAVAILABLE;
    void *handle = 0;
    size_t bytes = sizeof(handle); // this buffer, unlike Resources, has a known bound
    const efi_status found = services->locate_handle(BY_PROTOCOL, &root_bridge, 0, &bytes, &handle);
    if (found == EFI_NOT_FOUND) return OS_UEFI_ROOT_ABSENT;
    if (found == EFI_BUFFER_TOO_SMALL && bytes > sizeof(handle) && bytes % sizeof(handle) == 0)
        return OS_UEFI_ROOT_MULTIPLE;
    if (found != 0 || bytes != sizeof(handle) || !handle) return OS_UEFI_ROOT_UNAVAILABLE;
    void *iface = 0;
    if (services->handle_protocol(handle, &root_bridge, &iface) != 0 ||
        !iface || (uintptr_t)iface % _Alignof(struct efi_pci_root_bridge_io))
        return OS_UEFI_ROOT_UNAVAILABLE;
    struct efi_pci_root_bridge_io *root = iface;
    if (root->segment != 0) return OS_UEFI_ROOT_OTHER_SEGMENT;
    void *resources = 0;
    if (!root->configuration || root->configuration(root, &resources) != 0 || !resources)
        return OS_UEFI_ROOT_UNAVAILABLE;
    // EndTag describes the shape, not the independently readable byte count.
    // GetMemoryMap cannot identify the allocation extent. Do not dereference
    // even the first byte, scan for an EndTag, retain, or free this pointer.
    return OS_UEFI_ROOT_NO_BOUNDED_SPAN;
}

void os_uefi_root_observe_v1(struct efi_boot_services *services) {
    switch (os_uefi_root_probe_v1(services)) {
    case OS_UEFI_ROOT_ABSENT:
        os_log("RBIO: UEFI root bridge protocol absent; no window observed\n"); break;
    case OS_UEFI_ROOT_MULTIPLE:
        os_log("RBIO: multiple UEFI root bridges; no unambiguous selection\n"); break;
    case OS_UEFI_ROOT_OTHER_SEGMENT:
        os_log("RBIO: UEFI root bridge not segment 0; no window observed\n"); break;
    case OS_UEFI_ROOT_NO_BOUNDED_SPAN:
        os_log("RBIO: UEFI segment 0 Configuration succeeded; no bounded payload, no window observed\n"); break;
    case OS_UEFI_ROOT_UNAVAILABLE:
        os_log("RBIO: UEFI root bridge Configuration unavailable; no window observed\n"); break;
    }
}
