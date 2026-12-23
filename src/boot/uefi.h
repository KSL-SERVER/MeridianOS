#ifndef OS_UEFI_H
#define OS_UEFI_H

#include <stddef.h>
#include <stdint.h>

// Minimal original declarations for the 64-bit ABI in UEFI 2.11 §§4, 7, 9
// and 12. Only the prefixes accessed by this loader are described. Unused
// service slots keep their ABI positions; do not pack the structures.
typedef uint64_t efi_status;
#define EFI_ERROR(n) ((UINT64_C(1) << 63) | (n))
#define EFI_LOAD_ERROR EFI_ERROR(1)
#define EFI_INVALID_PARAMETER EFI_ERROR(2)
#define EFI_UNSUPPORTED EFI_ERROR(3)
#define EFI_BUFFER_TOO_SMALL EFI_ERROR(5)
#define EFI_NOT_FOUND EFI_ERROR(14)

// Version 1 prefix. The actual descriptor stride may include padding.
#define EFI_CONVENTIONAL_MEMORY 7u
#define EFI_MEMORY_RUNTIME (UINT64_C(1) << 63)
struct efi_memory_descriptor {
    uint32_t type, reserved;
    uint64_t physical_start, virtual_start, pages, attributes;
};
_Static_assert(sizeof(struct efi_memory_descriptor) == 40, "EFI_MEMORY_DESCRIPTOR");

struct efi_guid {
    uint32_t a;
    uint16_t b, c;
    uint8_t d[8];
};

struct efi_table_header {
    uint64_t signature;
    uint32_t revision, size, crc32, reserved;
};

struct efi_boot_services {
    struct efi_table_header header;
    void *tpl_and_pages[4];
    efi_status (*get_memory_map)(size_t *size, void *map, size_t *key,
                                 size_t *descriptor_size, uint32_t *version);
    void *pool_events_and_protocols[11];
    efi_status (*handle_protocol)(void *handle, const struct efi_guid *guid, void **result);
    void *reserved_notify[2];
    efi_status (*locate_handle)(uint32_t search_type, const struct efi_guid *protocol,
                                 void *search_key, size_t *bytes, void **handles);
    void *path_and_image_services[6];
    efi_status (*exit_boot_services)(void *image, size_t key);
    void *misc_and_driver_services[10];
    efi_status (*locate_protocol)(const struct efi_guid *guid, void *registration, void **result);
};

// UEFI §8.5.1. The PE target uses the Microsoft x64 calling convention.
typedef void (__attribute__((ms_abi)) *efi_reset_system)(uint32_t, efi_status, size_t, void *);

struct efi_runtime_services {
    struct efi_table_header header;
    void *time_address_variable_and_monotonic_services[10];
    efi_reset_system reset_system;
};

struct efi_config_table {
    struct efi_guid guid;
    void *table;
};

struct efi_system_table {
    struct efi_table_header header;
    void *vendor;
    uint32_t firmware_revision;
    void *console_handles_and_protocols[6];
    struct efi_runtime_services *runtime_services;
    struct efi_boot_services *boot_services;
    size_t table_count;
    const struct efi_config_table *configuration;
};

struct efi_loaded_image {
    uint32_t revision;
    void *parent, *system_table, *device, *file_path, *reserved;
    uint32_t load_options_size;
    void *load_options;
    void *base;
    uint64_t size;
};

struct efi_mode_info {
    uint32_t version, width, height, pixel_format;
    uint32_t pixel_masks[4];
    uint32_t pixels_per_scanline;
};

struct efi_mode {
    uint32_t max_mode, current_mode;
    struct efi_mode_info *info;
    size_t info_size;
    uint64_t framebuffer_base;
    size_t framebuffer_size;
};

struct efi_gop {
    void *query_mode, *set_mode, *blt;
    struct efi_mode *mode;
};

_Static_assert(sizeof(size_t) == 8, "64-bit UEFI required");
_Static_assert(offsetof(struct efi_system_table, runtime_services) == 88, "RuntimeServices");
_Static_assert(offsetof(struct efi_system_table, configuration) == 112, "ConfigurationTable");
_Static_assert(offsetof(struct efi_runtime_services, reset_system) == 104, "ResetSystem");
_Static_assert(offsetof(struct efi_system_table, boot_services) == 96, "BootServices");
_Static_assert(offsetof(struct efi_boot_services, get_memory_map) == 56, "GetMemoryMap");
_Static_assert(offsetof(struct efi_boot_services, handle_protocol) == 152, "HandleProtocol");
_Static_assert(offsetof(struct efi_boot_services, locate_handle) == 176, "LocateHandle");
_Static_assert(offsetof(struct efi_boot_services, exit_boot_services) == 232, "ExitBootServices");
_Static_assert(offsetof(struct efi_boot_services, locate_protocol) == 320, "LocateProtocol");
_Static_assert(offsetof(struct efi_loaded_image, base) == 64, "ImageBase");
_Static_assert(offsetof(struct efi_gop, mode) == 24, "Mode");
_Static_assert(offsetof(struct efi_mode, framebuffer_base) == 24, "FrameBufferBase");
_Static_assert(offsetof(struct efi_mode_info, pixels_per_scanline) == 32, "PixelsPerScanLine");

efi_status efi_main(void *image, struct efi_system_table *table);

#endif
