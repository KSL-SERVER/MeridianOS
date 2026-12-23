; One self-contained, static ELF64. This is the entire early image, not a
; Linux program. No imports, stack assumptions, system calls or kernel ABI.
bits 64
default rel
%define BASE 0x8000000000
%define PAGE 4096
%define HEADER 64
%define PHDR 56

db 0x7f, 'ELF', 2, 1, 1, 0
dq 0
dw 2, 62                      ; ET_EXEC, EM_X86_64
dd 1
dq BASE + (entry - $$), HEADER, 0
dd 0
dw HEADER, PHDR, 2, 0, 0, 0

dd 1, 5                       ; PT_LOAD, PF_R | PF_X
dq 0, BASE, 0
dq code_end - $$, code_end - $$, PAGE
dd 1, 6                       ; PT_LOAD, PF_R | PF_W
dq inputs - $$, BASE + (inputs - $$), 0
dq file_end - inputs, result + 8 - inputs, PAGE

; Sum the two inputs into the zero-fill tail and park. An eventual process
; launcher must provide a way to finish; the kernel never calls this entry.
entry:
    mov rax, [inputs]
    add rax, [inputs + 8]
    mov [result], rax
.park:
    pause
    jmp .park
code_end:

times PAGE - ($ - $$) db 0
inputs: dq 17, 25
file_end:
result equ file_end
