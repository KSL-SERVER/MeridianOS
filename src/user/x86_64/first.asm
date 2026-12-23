; One self-contained, static ELF64. This is the entire early image, not a
; Linux program. Only the experimental boot launcher understands this exit.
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

; Use the writable zero-fill tail and the private descending stack.
; The private gate terminates this launch; there is no return to the caller.
entry:
    mov rax, [inputs]
    add rax, [inputs + 8]
    mov [result], rax
    ; The trusted boot caller supplied different bytes to each private
    ; stack; first and third mailbox bytes occupy different pages.
    movzx ecx, byte [rsp - 4097]
    movzx edx, byte [rsp - 4096]
    mov r8d, ecx
    add ecx, edx
    xor r8d, edx
    mov byte [rsp - 4097], cl
    mov byte [rsp - 4095], r8b
    push qword [result]
    pop rdx
    mov rax, 0x100000001       ; private v1 / exit, unsigned byte in RDX
    int 0x81
    ud2
code_end:

times PAGE - ($ - $$) db 0
inputs: dq 17, 25
file_end:
result equ file_end
