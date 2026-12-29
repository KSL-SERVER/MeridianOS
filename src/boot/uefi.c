#include "uefi.h"
#ifdef OS_LIVE_RESOURCE_PRELOAD_V1
#include "uefi_live_data.h"
#endif
#include "loader.h"
#if OS_AHCI
#include "uefi_vmware.h"
#endif
#if OS_UEFI_ROOT_OBSERVE
#include "uefi_root_observe.h"
#endif
#include <os/log.h>
#include <os/memory.h>
#include <os/x86_power.h>

static const struct efi_guid loaded_image_id = {
    0x5b1b31a1, 0x9562, 0x11d2, {0x8e, 0x3f, 0x00, 0xa0, 0xc9, 0x69, 0x72, 0x3b}
};
static const struct efi_guid graphics_output_id = {
    0x9042a9de, 0x23dc, 0x4a38, {0x96, 0xfb, 0x7a, 0xde, 0xd0, 0x80, 0x51, 0x6a}
};

_Alignas(16) static uint8_t map_buffer[UEFI_MAP_BYTES];

enum { RUNTIME_CODE = 5, RUNTIME_DATA = 6, ACPI_RECLAIM = 9, ACPI_NVS = 10, MMIO = 11 };
static size_t map_size_bytes, descriptor_stride;
#if OS_SHELL_TOOLS
static uintptr_t runtime_address;
static efi_reset_system reset;
#endif

/* Only read complete objects inside a validated descriptor. No firmware
 * protocols survive ExitBootServices. The map itself lives in the image. */
static struct efi_memory_descriptor descriptor(size_t offset) {
    struct efi_memory_descriptor d;
    __builtin_memcpy(&d, map_buffer + offset, sizeof d);
    return d;
}

/* The handoff decoder has already checked these bounds. Recheck the final
 * raw map before consuming it in the optional runtime and ACPI paths. */
static bool valid_descriptor(struct efi_memory_descriptor d) {
    return d.pages && d.physical_start % OS_PAGE_SIZE == 0 &&
           d.pages <= (UINT64_MAX - d.physical_start) / OS_PAGE_SIZE;
}

static bool contains(struct efi_memory_descriptor d, uint64_t address, size_t n) {
    if (!valid_descriptor(d)) return false;
    const uint64_t bytes = d.pages * OS_PAGE_SIZE;
    return address >= d.physical_start && n <= bytes && address - d.physical_start <= bytes - n;
}

static const uint8_t *uefi_view(const void *unused, uint64_t address, size_t n) {
    (void)unused;
    if (address < OS_PAGE_SIZE || address >= (UINT64_C(1) << 47) ||
        n > (UINT64_C(1) << 47) - address) return NULL;
    for (size_t i = 0; i < map_size_bytes; i += descriptor_stride) {
        struct efi_memory_descriptor d = descriptor(i);
        if ((d.type == ACPI_RECLAIM || d.type == ACPI_NVS || d.type == RUNTIME_DATA) &&
            !(d.attributes & 0x2000u) && contains(d, address, n)) // EFI_MEMORY_RP
            return (const uint8_t *)(uintptr_t)address;
    }
    return NULL;
}

// Never borrow loader, boot-services, ACPI or runtime memory as ECAM.
static bool uefi_mmio(const void *unused, uint64_t start, uint64_t end) {
    (void)unused;
    for (size_t i = 0; i < map_size_bytes; i += descriptor_stride) {
        const struct efi_memory_descriptor d = descriptor(i);
        if (!valid_descriptor(d)) return false;
        const uint64_t limit = d.physical_start + d.pages * OS_PAGE_SIZE;
        if (d.physical_start < end && start < limit &&
            ((d.type != 0 && d.type != MMIO) || (d.attributes & EFI_MEMORY_RUNTIME) ||
             d.physical_start > start || limit < end)) return false;
    }
    return true;
}

#if OS_AHCI
static bool vmware_sata;

/* A reserved or runtime descriptor is a conflict too. Keep only the
 * decision, computed against the map which actually exited firmware. */
static bool range_overlaps(uint64_t base, uint64_t size,
                           uint64_t start, uint64_t end) {
    /* A malformed wrapping range is treated as occupied. The handoff
     * validator normally rejects it, but this check is intentionally
     * independent because the firmware map is consumed after ExitBootServices. */
    if (!size || base > UINT64_MAX - size) return size != 0;
    return base < end && start < base + size;
}

static bool sata_page_clear(const struct os_boot_info *boot) {
    const uint64_t start = VMWARE_SATA_PAGE, end = start + OS_PAGE_SIZE;
    if (!map_size_bytes || map_size_bytes > sizeof map_buffer ||
        descriptor_stride < sizeof(struct efi_memory_descriptor) ||
        map_size_bytes % descriptor_stride) return false;
    if (!boot || range_overlaps(boot->image_base, boot->image_size, start, end) ||
        range_overlaps(boot->framebuffer.base, boot->framebuffer.size, start, end)) return false;
    for (size_t i = 0; i < map_size_bytes; i += descriptor_stride) {
        struct efi_memory_descriptor d = descriptor(i);
        if (!valid_descriptor(d) ||
            (d.physical_start < end && start < d.physical_start + d.pages * OS_PAGE_SIZE))
            return false;
    }
    return true;
}

bool os_uefi_vmware_sata_v1(void) { return vmware_sata; }
#endif

/* Prefer ACPI 2.0+. Interrupt discovery is independent of Shell tools. */
static void find_acpi(const struct efi_system_table *table) {
    static const struct efi_guid ids[] = {
        {0x8868e871,0xe4f1,0x11d3,{0xbc,0x22,0,0x80,0xc7,0x3c,0x88,0x81}},
        {0xeb9d2d30,0x2d88,0x11d3,{0x9a,0x16,0,0x90,0x27,0x3f,0xc1,0x4d}}
    };
    size_t count = table->table_count;
    const struct efi_config_table *cfg = table->configuration;
    if (!count || count > 256 || (uintptr_t)cfg % _Alignof(struct efi_config_table) ||
        !uefi_view(NULL, (uintptr_t)cfg, count * sizeof *cfg)) return;
    bool have_root = false;
    for (unsigned j = 0; j < 2; ++j) {
        for (size_t i = 0; i < count; ++i) {
            const uint8_t *p = (const uint8_t *)&cfg[i].guid, *id = (const uint8_t *)&ids[j];
            size_t k = 0;
            while (k < sizeof ids[j] && p[k] == id[k]) ++k;
            if (k != sizeof ids[j]) continue;
            uintptr_t rsdp = (uintptr_t)cfg[i].table;
            if (!have_root) {
                have_root = os_x86_capture_madt_v1(uefi_view, NULL, rsdp);
                if (have_root) {
                    os_x86_capture_mcfg_v1(uefi_view, NULL, rsdp, uefi_mmio);
                    os_x86_capture_iommu_v1(uefi_view, NULL, rsdp, uefi_mmio);
                }
            }
            if (!have_root) continue;
#if OS_SHELL_TOOLS
            struct os_acpi_power_v1 power;
            if (!os_x86_acpi_power_v1(&power, uefi_view, NULL, rsdp)) continue;
            os_x86_power_init_v1(&power);
#endif
            return;
        }
    }
}

#if OS_SHELL_TOOLS
/* UEFI §4.2: the table CRC covers HeaderSize bytes, treating CRC32 as zero.
 * Never modify the live firmware table or call boot services to compute it. */
static bool runtime_crc(const struct efi_runtime_services *rt) {
    const uint8_t *p = (const uint8_t *)rt;
    const size_t crc_offset = offsetof(struct efi_table_header, crc32);
    uint32_t crc = UINT32_MAX;
    for (size_t i = 0; i < rt->header.size; ++i) {
        if (i < crc_offset || i >= crc_offset + sizeof(uint32_t)) crc ^= p[i];
        for (unsigned b = 0; b < 8; ++b)
            crc = (crc >> 1) ^ ((crc & 1u) ? 0xedb88320u : 0);
    }
    return ~crc == rt->header.crc32;
}

void os_uefi_map_power_v1(uint64_t *root, os_runtime_map_v1 map) {
    reset = NULL;
    if (!map || descriptor_stride < sizeof(struct efi_memory_descriptor) ||
        !map_size_bytes || map_size_bytes > sizeof map_buffer ||
        map_size_bytes % descriptor_stride) return;
    const struct efi_runtime_services *rt = (const void *)runtime_address;
    if (!runtime_address || runtime_address % _Alignof(struct efi_runtime_services)) return;
    bool valid_table = false, valid_code = false;
    uint64_t pages = 0;
    for (size_t i = 0; i < map_size_bytes; i += descriptor_stride) {
        struct efi_memory_descriptor d = descriptor(i);
        if (!(d.attributes & EFI_MEMORY_RUNTIME)) continue;
        // Refuse oversized, unreadable, overlapping or unknown ranges without
        // blocking boot. Runtime pages never come from the allocator.
        if (!valid_descriptor(d) || d.physical_start < OS_PAGE_SIZE ||
            d.physical_start + d.pages * OS_PAGE_SIZE > (UINT64_C(1) << 47) ||
            (d.type != RUNTIME_CODE && d.type != RUNTIME_DATA && d.type != MMIO) ||
            (d.attributes & 0x2000u) || (d.type == RUNTIME_CODE && (d.attributes & 0x4000u)) ||
            (d.type != MMIO && !(d.attributes & (1u | 8u))) ||
            (pages += d.pages) > 65536) return;
        if (d.type == RUNTIME_DATA && contains(d, runtime_address, sizeof *rt) &&
            rt->header.size >= sizeof *rt && rt->header.size <= OS_PAGE_SIZE &&
            contains(d, runtime_address, rt->header.size)) valid_table = true;
    }
    if (!valid_table || rt->header.signature != UINT64_C(0x56524553544e5552) ||
        !runtime_crc(rt) || !rt->reset_system) return;
    for (size_t i = 0; i < map_size_bytes; i += descriptor_stride) {
        struct efi_memory_descriptor d = descriptor(i);
        if (!(d.attributes & EFI_MEMORY_RUNTIME)) continue;
        bool code = d.type == RUNTIME_CODE;
        if (code && contains(d, (uintptr_t)rt->reset_system, 1)) valid_code = true;
        if (!map(root, d.physical_start, d.physical_start + d.pages * OS_PAGE_SIZE,
                 code, d.type == MMIO || !(d.attributes & 8u))) return;
    }
    if (valid_code) reset = rt->reset_system;
}

void os_uefi_reset_v1(bool reboot) {
    if (!reset) return;
    os_log(reboot ? "Power: UEFI ResetSystem cold\n" : "Power: UEFI ResetSystem shutdown\n");
    // Single BSP, non-preemptible caller. Keep the kernel's 64 KiB stack and
    // mask device interrupts across the call, restoring IF on broken firmware.
    uint64_t flags;
    __asm__ volatile("pushfq; popq %0; cli; cld" : "=r"(flags) :: "memory");
    reset(reboot ? 0 : 2, 0, 0, NULL);
    if (flags & (1u << 9)) __asm__ volatile("sti" ::: "memory");
    os_log("Power: ResetSystem returned; trying platform fallback\n");
}
#endif

static efi_status get_image(struct efi_boot_services *services, void *handle,
                            struct os_boot_info *boot) {
    void *protocol = NULL;
    efi_status status = services->handle_protocol(handle, &loaded_image_id, &protocol);
    if (status != 0) return status;

    const struct efi_loaded_image *image = protocol;
    if (!image || !image->base || !image->size ||
        image->size > UINT64_MAX - (uintptr_t)image->base)
        return EFI_LOAD_ERROR;
    boot->image_base = (uintptr_t)image->base;
    boot->image_size = image->size;
#ifdef OS_LIVE_RESOURCE_PRELOAD_V1
    /* Before GetMemoryMap and the first ExitBootServices attempt. No
     * retries or objects in the final map depend on this transient file. */
    const bool copied = read_live_data(services, image->device, map_buffer, sizeof map_buffer);
    os_live_data_preload_v1(copied ? map_buffer : NULL, os_live_data_size_v1());
#endif
    return 0;
}

static efi_status get_framebuffer(struct efi_boot_services *services,
                                  struct os_boot_info *boot) {
    void *protocol = NULL;
    efi_status status = services->locate_protocol(&graphics_output_id, NULL, &protocol);
    if (status != 0) return status;

    const struct efi_gop *gop = protocol;
    if (!gop || !gop->mode) return EFI_UNSUPPORTED;
    const struct efi_mode *mode = gop->mode;
    const struct efi_mode_info *info = mode->info;
    if (!info || mode->info_size < sizeof(*info) || !info->width || !info->height ||
        info->pixels_per_scanline < info->width || info->pixels_per_scanline > UINT32_MAX / 4)
        return EFI_UNSUPPORTED;

    // UEFI formats 0 and 1 have a CPU-addressable, fixed 32-bit layout.
    // PixelBitMask and PixelBltOnly cannot use this direct scanout path.
    uint32_t pitch = info->pixels_per_scanline * 4;
    if (info->pixel_format > 1 || !mode->framebuffer_base || (mode->framebuffer_base & 3) ||
        mode->framebuffer_size > UINT64_MAX - mode->framebuffer_base ||
        mode->framebuffer_size < (uint64_t)pitch * info->height)
        return EFI_UNSUPPORTED;
    boot->framebuffer = (struct os_framebuffer){
        .base = mode->framebuffer_base,
        .size = mode->framebuffer_size,
        .width = info->width,
        .height = info->height,
        .pitch = pitch,
        .format = info->pixel_format == 0 ? OS_PIXEL_RGBX : OS_PIXEL_BGRX
    };
    return 0;
}

static efi_status exit_firmware(struct efi_system_table *table, void *image,
                                struct os_boot_info *boot) {
    struct efi_boot_services *services = table->boot_services;
#if OS_AHCI
    const bool sata = vmware_guest() && vmware_sata_config(services);
#endif
    // UEFI 2.11 §7.4.6: the first attempt may partially shut firmware down.
    // After that, only refresh the map and retry. No console, allocations,
    // return to the boot manager, or protocol calls on this path.
    for (unsigned attempt = 0; attempt < 4; ++attempt) {
        size_t map_size = sizeof(map_buffer), key = 0, stride = 0;
        uint32_t version = 0;
        efi_status status = services->get_memory_map(&map_size, map_buffer, &key,
                                                    &stride, &version);
        if (status == 0 && !os_uefi_map(boot, map_buffer, map_size, stride, version))
            status = EFI_UNSUPPORTED;
        if (status != 0) {
            if (!attempt) return status;
            os_panic("UEFI memory map refresh failed");
        }
        status = services->exit_boot_services(image, key);
        if (status == 0) {
            map_size_bytes = map_size;
            descriptor_stride = stride;
#if OS_AHCI
            vmware_sata = sata && sata_page_clear(boot);
#endif
#if OS_SHELL_TOOLS
            runtime_address = (uintptr_t)table->runtime_services;
#endif
            find_acpi(table);
            os_boot_enter(boot);
        }
        if (status != EFI_INVALID_PARAMETER) os_panic("UEFI ExitBootServices failed");
    }
    os_panic("UEFI memory map key unstable");
}

efi_status efi_main(void *image, struct efi_system_table *table) {
    struct os_boot_info boot = {.firmware = OS_FIRMWARE_UEFI, .serial = os_boot_serial};
    os_serial_init(&boot.serial);
    os_log("UEFI: booting x86-64\n");
    if (!table || table->header.signature != UINT64_C(0x5453595320494249) ||
        table->header.size < sizeof(*table) || !table->boot_services)
        return EFI_LOAD_ERROR;
    struct efi_boot_services *services = table->boot_services;
    if (services->header.signature != UINT64_C(0x56524553544f4f42) ||
        services->header.size < sizeof(*services))
        return EFI_UNSUPPORTED;

    efi_status status = get_image(services, image, &boot);
    if (status == 0) status = get_framebuffer(services, &boot);
#if OS_UEFI_ROOT_OBSERVE
    // Before the first ExitBootServices attempt and the final map key.
    if (status == 0) os_uefi_root_observe_v1(services);
#endif
    if (status == 0) status = exit_firmware(table, image, &boot);
    os_log("UEFI: failed before handoff, status=");
    os_log_hex(status);
    os_log("\n");
    return status;
}
