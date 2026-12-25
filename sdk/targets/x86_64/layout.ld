/* Offline format preview for ld.lld 19, not an application entry ABI.
 * Use -static --orphan-handling=error --fatal-warnings and a closed
 * x86-64 component. The caller selects a text address for inspection.
 * Write the two program headers directly: this profile has no sections,
 * physical load addresses or bytes beyond the final PT_LOAD. */
OUTPUT_FORMAT(binary)
OUTPUT_ARCH(i386:x86-64)
SECTIONS {
    . = 0x8000000000;
    .profile : {
        /* ELF64 little-endian, ET_EXEC, EM_X86_64. */
        LONG(0x464c457f) LONG(0x00010102) QUAD(0)
        SHORT(2) SHORT(62) LONG(1)
        QUAD(MERIDIAN_LAYOUT_ENTRY) QUAD(64) QUAD(0) LONG(0)
        SHORT(64) SHORT(56) SHORT(2) SHORT(0) SHORT(0) SHORT(0)

        /* R: headers, constants and statically resolved GOT entries. */
        LONG(1) LONG(4)
        QUAD(0) QUAD(ADDR(.profile)) QUAD(0)
        QUAD(SIZEOF(.profile)) QUAD(SIZEOF(.profile)) QUAD(4096)

        /* RX: code only, starting on a separate page. */
        LONG(1) LONG(5)
        QUAD(ADDR(.text) - ADDR(.profile)) QUAD(ADDR(.text)) QUAD(0)
        QUAD(SIZEOF(.text)) QUAD(SIZEOF(.text)) QUAD(4096)

        INPUT_SECTION_FLAGS (SHF_ALLOC & !SHF_WRITE & !SHF_EXECINSTR & !SHF_TLS)
            *(.rodata .rodata.*)
        "<internal>"(.got)
    }
    .text ALIGN(4096) : {
        INPUT_SECTION_FLAGS (SHF_ALLOC & SHF_EXECINSTR & !SHF_WRITE & !SHF_TLS)
            *(.text .text.*)
    }

    /* Account for LLD's own non-allocated tables under strict orphan checks. */
    .symtab 0 : { "<internal>"(.symtab) }
    .shstrtab 0 : { "<internal>"(.shstrtab) }
    .strtab 0 : { "<internal>"(.strtab) }
    /DISCARD/ : { INPUT_SECTION_FLAGS (!SHF_ALLOC) *(.comment .note.GNU-stack .llvm_addrsig) }
}
ASSERT(DEFINED(MERIDIAN_LAYOUT_ENTRY) && MERIDIAN_LAYOUT_ENTRY >= ADDR(.text) &&
       MERIDIAN_LAYOUT_ENTRY < ADDR(.text) + SIZEOF(.text),
       "SDK layout entry must be inside text")
ASSERT(ADDR(.text) + SIZEOF(.text) - ADDR(.profile) <= 65536,
       "SDK layout exceeds 64 KiB")
