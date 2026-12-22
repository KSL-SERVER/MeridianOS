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

static bool resident(const void *p, uint64_t bytes) {
    uint64_t base = (uintptr_t)p;
    return base >= boot.image_base && bytes <= boot.image_size &&
           base - boot.image_base <= boot.image_size - bytes;
}

static uint32_t header_word(size_t offset) {
    uint32_t word;
    __builtin_memcpy(&word, __ImageBase + offset, sizeof word);
    return word;
}

// Read only the trusted first page of the running PE, never the supplied
// physical address. The DOS header points to a signature + 20-byte COFF
// header, then SizeOfImage at byte 56 of the PE32+ optional header.
static bool loaded_image_valid(uint64_t limit) {
    if (boot.image_base != (uintptr_t)__ImageBase || boot.image_base < OS_PAGE_SIZE ||
        boot.image_base % OS_PAGE_SIZE || boot.image_base >= limit ||
        boot.image_size < OS_PAGE_SIZE || boot.image_size > limit - boot.image_base)
        return false;
    const uint32_t pe = header_word(0x3c);
    if ((header_word(0) & 0xffff) != 0x5a4d || pe < 64 || pe > OS_PAGE_SIZE - 84 ||
        header_word(pe) != 0x4550 || (header_word(pe + 20) & 0xffff) < 60 ||
        (header_word(pe + 24) & 0xffff) != 0x20b)
        return false;
    const uint32_t span = header_word(pe + 24 + 56);
    // Stage 2 maps exactly SizeOfImage. EFI reports the actual loaded extent,
    // which can include padding and need not be at the preferred base.
    return span && span % OS_PAGE_SIZE == 0 &&
           (boot.firmware == OS_FIRMWARE_BIOS ? span == boot.image_size : span <= boot.image_size);
}

const char *os_boot_validate_v1(const struct os_boot_info *info) {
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
    if (!loaded_image_valid(limit) || !resident(&boot, sizeof boot))
        return "invalid resident boot image";
    if (boot.stack_base != (uintptr_t)boot_stack.data || boot.stack_size != sizeof boot_stack.data ||
        !resident(&boot_stack, sizeof boot_stack))
        return "invalid boot stack";
    const struct os_framebuffer *fb = &boot.framebuffer;
    struct os_surface scanout;
    if (fb->base < OS_PAGE_SIZE || fb->base % 4 || fb->pitch % 4 ||
        !os_surface_init(&scanout, fb) || fb->base + fb->size > limit ||
        (fb->base < boot.image_base + boot.image_size &&
         fb->base + fb->size > boot.image_base))
        return "invalid boot framebuffer";
    if (!os_boot_map_valid_v1(&boot) ||
        !resident(boot.memory_map, boot.descriptor_count * sizeof *boot.memory_map))
        return "invalid boot memory map";
    return NULL;
}
