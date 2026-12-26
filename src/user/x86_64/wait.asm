; D-028 built-ins. NATIVE_WAIT_DIAG only. Calls and replies are the real
; register ABI; neither process borrows a kernel stack or implicit handle.
bits 64
default rel
%define BASE 0x8000000000
%define V1 0x4d52000100000000

db 0x7f, 'ELF', 2, 1, 1, 0
dq 0
dw 2, 62
dd 1
dq BASE + (entry - $$), 64, 0
dd 0
dw 64, 56, 1, 0, 0, 0
dd 1, 5
dq 0, BASE, 0
dq end - $$, end - $$, 4096

%macro call_ok 1
    mov rax, V1 | %1
    syscall
    test rax, rax
    jnz failed
%endmacro
%macro query 1
    xor edi, edi
    xor esi, esi
    xor edx, edx
    xor r10d, r10d
    call_ok %1
%endmacro

entry:
    mov r12, [rdi + 16]          ; PID from this process's own startup record
%ifdef PROGRAM_parent
    cmp dword [rdi + 8], 81
    jne failed
    movzx r15d, byte [rdi + 80]  ; argv[1]: local image slot, a single digit
    sub r15d, '0'
    cmp r15d, 9
    ja failed
    query 0                      ; INFO
    and edx, 63
    cmp edx, 63
    jne failed
    query 1                      ; PID
    cmp rdx, r12
    jne failed
    query 2                      ; TICKS
    lea r14, [rdx + 300]         ; bounded absolute WAIT deadline
    mov rdi, r15
    lea rsi, [args]
    mov edx, args_end - args
    lea r10, [inherit]
    call_ok 4                    ; SPAWN
    test rdx, rdx
    jz failed
    cmp rdx, r12
    je failed
    mov r13, rdx                 ; only the successful SPAWN provides this PID
    mov rdi, r13
    mov rsi, r14
    xor edx, edx
    xor r10d, r10d
    call_ok 5                    ; WAIT for this child, not for a scheduler ID
    mov r14d, r13d
    bts r14, 31
    bts r14, 32                  ; EXITED + all 32 bits of the child's code
    cmp rdx, r14
    jne failed
    mov rdi, r13
    xor esi, esi
    xor edx, edx
    xor r10d, r10d
    mov rax, V1 | 5              ; a second poll must report CHILD, not success
    syscall
    cmp rax, 9
    jne failed
    test rdx, rdx
    jnz failed
    mov edi, r14d
    jmp finish
args: dw 1, args_end - args, 1, 0, 5
      db 'child'
args_end:
inherit: times 5 dq 0            ; no inherited resource
%elifdef PROGRAM_child
    query 1
    cmp rdx, r12
    jne failed
    query 2
    mov r13, rdx
    mov r14d, 256
work:
    mov ecx, 1048576
.delay:
    dec ecx
    jnz .delay
    query 2
    sub rdx, r13
    cmp rdx, 8
    jae complete
    dec r14d
    jnz work
    jmp failed
complete:
    mov edi, r12d
    bts edi, 31                  ; high-bit exit value proves no sign truncation
    jmp finish
%else
    %error "expected exactly one built-in program"
%endif

failed:
    xor edi, edi
finish:
    xor esi, esi
    xor edx, edx
    xor r10d, r10d
    mov rax, V1 | 3              ; EXIT
    syscall
    ud2
end:
