#include "loader.h"
#include <os/memory.h>
#include <os/serial.h>
#include <os/surface.h>

_Noreturn void os_boot_handoff(const struct os_boot_info *info, void *stack_top);
extern const uint8_t __ImageBase[]; // COFF linker symbol, relocated with the image.

static struct os_boot_info boot;
// Carve guards out of our own image, never out of an adjacent PE object.
// The launcher uses the data area only; guards take effect on kernel CR3.
_Alignas(OS_PAGE_SIZE) static struct {
    uint8_t lower[OS_PAGE_SIZE], data[64 * 1024], upper[OS_PAGE_SIZE];
} boot_stack;

_Static_assert(sizeof(struct os_boot_info) == 112 &&
               offsetof(struct os_boot_info, memory_map) == 96 &&
               sizeof(struct os_memory_descriptor) == 24, "boot ABI v1");

_Noreturn void os_boot_enter(const struct os_boot_info *info) {
    boot = *info;
    boot.version = OS_BOOT_INFO_VERSION;
    boot.size = sizeof boot;
    boot.stack_base = (uintptr_t)boot_stack.data;
    boot.stack_size = sizeof boot_stack.data;
    os_boot_handoff(&boot, boot_stack.data + sizeof boot_stack.data);
}

static struct os_boot_sections_v1 sections;

const struct os_boot_sections_v1 *os_boot_get_sections_v1(const struct os_boot_info *info) {
    return info == &boot && sections.code_start ? &sections : NULL;
}

static bool writable(const struct os_boot_sections_v1 *s, const void *p, uint64_t bytes) {
    const uintptr_t start = (uintptr_t)p;
    return start >= s->data_start && start < s->data_end && bytes <= s->data_end - start;
}

const char *os_boot_validate_v1(const struct os_boot_info *info) {
    sections = (struct os_boot_sections_v1){0};
    // The in-image copy is the sole legal owner. Do not follow an unchecked
    // address or allow an ABI mismatch to reinterpret a firmware pointer.
    if (info != &boot || boot.version != OS_BOOT_INFO_VERSION || boot.size != sizeof boot ||
        (boot.firmware != OS_FIRMWARE_UEFI && boot.firmware != OS_FIRMWARE_BIOS))
        return "invalid boot handoff header";
    if (boot.serial.base != os_boot_serial.base || boot.serial.baud != os_boot_serial.baud)
        return "invalid boot serial configuration";

    // Legacy's bootstrap identity map ends at 4 GiB. The kernel replacement
    // on both paths uses the lower half of a four-level address space.
    const uint64_t limit = UINT64_C(1) << (boot.firmware == OS_FIRMWARE_BIOS ? 32 : 47);
    struct os_boot_sections_v1 image;
    if (boot.image_base != (uintptr_t)__ImageBase ||
        !os_boot_pe_sections_v1(__ImageBase, &boot, &image) ||
        !writable(&image, &boot, sizeof boot) || !writable(&image, &sections, sizeof sections) ||
        (uintptr_t)os_kernel_main < image.code_start || (uintptr_t)os_kernel_main >= image.code_end ||
        (uintptr_t)os_paging_init < image.code_start || (uintptr_t)os_paging_init >= image.code_end)
        return "invalid resident boot image or section permissions";
    if (boot.stack_base != (uintptr_t)boot_stack.data || boot.stack_size != sizeof boot_stack.data ||
        !writable(&image, &boot_stack, sizeof boot_stack))
        return "invalid boot stack";
    const struct os_framebuffer *fb = &boot.framebuffer;
    struct os_surface scanout;
    if (fb->base < OS_PAGE_SIZE || fb->base % 4 || fb->pitch % 4 ||
        !os_surface_init(&scanout, fb) || fb->base + fb->size > limit ||
        (fb->base < boot.image_base + boot.image_size &&
         fb->base + fb->size > boot.image_base))
        return "invalid boot framebuffer";
    if (!os_boot_map_valid_v1(&boot) ||
        !writable(&image, boot.memory_map, boot.descriptor_count * sizeof *boot.memory_map))
        return "invalid boot memory map";
    sections = image;
    return NULL;
}
