; D-028 built-ins. NATIVE_WAIT_DIAG only. Calls and replies are the real
; register ABI; neither process borrows a kernel stack or implicit handle.
bits 64
default rel
%define BASE 0x8000000000
%define V1 0x4d52000100000000
%ifndef WAIT_IPC
    %define WAIT_IPC 0
%endif
%ifndef WAIT_IPC_EXIT
    %define WAIT_IPC_EXIT 0
%endif
%if WAIT_IPC_EXIT && !WAIT_IPC
    %error "WAIT_IPC_EXIT needs WAIT_IPC"
%endif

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

%if WAIT_IPC
%macro close_local 0
    mov rdi, rbx
    xor esi, esi
    xor edx, edx
    xor r10d, r10d
    call_ok 6
    test rdx, rdx
    jnz failed
%endmacro
%endif

entry:
    mov r12, [rdi + 16]          ; PID from this process's own startup record
%ifdef PROGRAM_parent
    cmp dword [rdi + 8], 81
    jne failed
    movzx r15d, byte [rdi + 80]  ; argv[1]: local image slot, a single digit
    sub r15d, '0'
    cmp r15d, 9
    ja failed
%if WAIT_IPC
    mov rbx, [rdi + 56]          ; parent's active receiver
    mov rbp, [rdi + 48]          ; its pending, single-use SEND slot
    sub rsp, 64                  ; below this process's startup record
    xor eax, eax
    mov [rsp], rax
    mov [rsp + 8], rax
    mov [rsp + 16], rax
    mov [rsp + 24], rbp
    mov [rsp + 32], rax
    query 0
    cmp rdx, 0x47f               ; INFO/PID/TICKS/EXIT/SPAWN/WAIT/CLOSE/RECV
%else
    query 0                      ; INFO
    and edx, 63
    cmp edx, 63
%endif
    jne failed
    query 1                      ; PID
    cmp rdx, r12
    jne failed
    query 2                      ; TICKS
    lea r14, [rdx + 300]         ; bounded absolute WAIT deadline
    mov rdi, r15
    lea rsi, [args]
    mov edx, args_end - args
%if WAIT_IPC
    mov r10, rsp                 ; exactly 40 bytes; no standard streams
%else
    lea r10, [inherit]
%endif
    call_ok 4                    ; SPAWN
    test rdx, rdx
    jz failed
    cmp rdx, r12
    je failed
    mov r13, rdx                 ; only the successful SPAWN provides this PID
%if WAIT_IPC
%if WAIT_IPC_EXIT
    mov rdi, rsp
    mov ecx, 8
    mov rax, -1
    rep stosq                    ; failed RECV must not modify any of the 64 bytes
%else
    mov qword [rsp + 16], -1     ; a short receive must preserve the tail
%endif
    mov rdi, rbx
    mov rsi, rsp
    mov edx, 64
    mov r10, r14
%if WAIT_IPC_EXIT
    mov rax, V1 | 10
    syscall                      ; no SEND: wait for the child's implicit close
    cmp rax, 13                  ; CLOSED, not timeout, cancellation or zero bytes
    jne failed
    test rdx, rdx
    jnz failed
    mov rdi, rsp
    mov ecx, 8
    mov rax, -1
    repe scasq
    jne failed
%else
    call_ok 10                   ; one bounded RECV on our own stack
    cmp rdx, 16
    jne failed
    cmp [rsp], r13
    jne failed
    mov rax, 'Meridian'
    cmp [rsp + 8], rax
    jne failed
    cmp qword [rsp + 16], -1
    jne failed
%endif
    close_local
%endif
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
%if !WAIT_IPC
inherit: times 5 dq 0            ; no inherited resource
%endif
%elifdef PROGRAM_child
%if WAIT_IPC
    mov rbx, [rdi + 48]          ; child's own newly granted sender
%if WAIT_IPC_EXIT
    test rbx, rbx                ; keep this direction live until EXIT
    jz failed
%endif
    cmp qword [rdi + 56], 0
    jne failed
    xor ebp, ebp
    query 0
    cmp rdx, 0x26f               ; child has SEND but not RECV or SPAWN
    jne failed
%endif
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
%if WAIT_IPC && !WAIT_IPC_EXIT
    test ebp, ebp
    jnz reported
    inc ebp
    sub rsp, 16
    mov [rsp], r12               ; identify the sender using its real PID
    mov rax, 'Meridian'
    mov [rsp + 8], rax
    mov rdi, rbx
    mov rsi, rsp
    mov edx, 16
    xor r10d, r10d
    call_ok 9                    ; commit one complete SEND
    cmp rdx, 16
    jne failed
    close_local
    query 2
    mov r13, rdx                 ; continue working while the parent waits
    mov r14d, 256
    jmp work
reported:
%endif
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
