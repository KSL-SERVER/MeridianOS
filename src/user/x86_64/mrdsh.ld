/* D-028 variant of sdk/targets/x86_64/layout.ld for a private workspace.
 * Only zero-initialized state is writable. No section headers, interpreter,
 * initialized data, implicit constructors, TLS or dynamic relocations. */
OUTPUT_FORMAT(binary)
OUTPUT_ARCH(i386:x86-64)
SECTIONS {
    . = 0x8000000000;
    .profile : {
        LONG(0x464c457f) LONG(0x00010102) QUAD(0)
        SHORT(2) SHORT(62) LONG(1)
        QUAD(_start) QUAD(64) QUAD(0) LONG(0)
        SHORT(64) SHORT(56) SHORT(3) SHORT(0) SHORT(0) SHORT(0)

        LONG(1) LONG(4)
        QUAD(0) QUAD(ADDR(.profile)) QUAD(0)
        QUAD(SIZEOF(.profile)) QUAD(SIZEOF(.profile)) QUAD(4096)

        LONG(1) LONG(5)
        QUAD(ADDR(.text) - ADDR(.profile)) QUAD(ADDR(.text)) QUAD(0)
        QUAD(code_end - ADDR(.text)) QUAD(code_end - ADDR(.text)) QUAD(4096)

        /* RW: offset at EOF, no file bytes. The loader clears every page. */
        LONG(1) LONG(6)
        QUAD(ADDR(.workspace) - ADDR(.profile)) QUAD(ADDR(.workspace)) QUAD(0)
        QUAD(0) QUAD(SIZEOF(.workspace)) QUAD(4096)

        INPUT_SECTION_FLAGS (SHF_ALLOC & !SHF_WRITE & !SHF_EXECINSTR & !SHF_TLS)
            *(.rodata .rodata.*)
        "<internal>"(.got)
    }
    .text ALIGN(4096) : {
        INPUT_SECTION_FLAGS (SHF_ALLOC & SHF_EXECINSTR & !SHF_WRITE & !SHF_TLS)
            *(.text .text.*)
        code_end = .;
        . = ALIGN(4096);
    }
    .workspace ALIGN(4096) (NOLOAD) : {
        INPUT_SECTION_FLAGS (SHF_ALLOC & SHF_WRITE & !SHF_EXECINSTR & !SHF_TLS)
            *(.bss .bss.*)
    }
    .symtab 0 : { "<internal>"(.symtab) }
    .shstrtab 0 : { "<internal>"(.shstrtab) }
    .strtab 0 : { "<internal>"(.strtab) }
    /DISCARD/ : { INPUT_SECTION_FLAGS (!SHF_ALLOC) *(.comment .note.GNU-stack .llvm_addrsig) }
}
ASSERT(_start >= ADDR(.text) && _start < code_end, "mrdsh entry must be in code")
ASSERT(ADDR(.workspace) - ADDR(.profile) <= 65536, "mrdsh exceeds 64 KiB")
ASSERT(SIZEOF(.workspace) > 0 && SIZEOF(.workspace) <= 5 * 4096, "mrdsh workspace")
