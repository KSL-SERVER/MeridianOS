/* For ld.lld -m elf_x86_64 -r -static. No program entry, segment layout
 * or load addresses. Reject implicit hooks rather than discarding them. */
OUTPUT_FORMAT(elf64-x86-64)
OUTPUT_ARCH(i386:x86-64)
SECTIONS {
    .preinit_array : { *(.preinit_array .preinit_array.*) }
    .init_array    : { *(.init_array .init_array.*) }
    .fini_array    : { *(.fini_array .fini_array.*) }
    .ctors         : { *(.ctors .ctors.*) }
    .dtors         : { *(.dtors .dtors.*) }
    .init          : { *(.init) }
    .fini          : { *(.fini) }
}
ASSERT(SIZEOF(.preinit_array) + SIZEOF(.init_array) + SIZEOF(.fini_array) +
       SIZEOF(.ctors) + SIZEOF(.dtors) + SIZEOF(.init) + SIZEOF(.fini) == 0,
       "SDK components require explicit initialization and cleanup")
