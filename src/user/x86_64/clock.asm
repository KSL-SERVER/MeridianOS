; Meridian native v1: sample an eight-tick interval on the monotonic clock.
; No handles, system-specific resources or writable image. A zero result
; means the clock sample is unavailable, never a successful measurement.
bits 64
default rel
%define BASE 0x8000000000
%define V1   0x4d52000100000000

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

%macro query 1
    xor edx, edx
    mov rax, V1 | %1
    syscall
    test rax, rax
    jnz unavailable
%endmacro

entry:
    mov r12, [rdi + 16]      ; PID from our own startup record
    xor edi, edi
    xor esi, esi
    xor r10d, r10d
    query 0                   ; INFO
    and edx, 15
    cmp edx, 15
    jne unavailable
    query 1                   ; PID
    cmp rdx, r12
    jne unavailable
    query 2                   ; TICKS
    movq xmm0, rdx             ; baseline SSE2: private starting sample
    mov r14d, 256             ; bound retries even if the clock stalls
sample:
    mov ecx, 1048576
.delay:
    dec ecx
    jnz .delay
    query 2
    movq r13, xmm0
    sub rdx, r13
    cmp rdx, 8
    jae measured
    dec r14d
    jnz sample
unavailable:
    xor edx, edx
measured:
    mov edi, edx
    cmp rdi, rdx
    jne unavailable
    xor edx, edx
    mov rax, V1 | 3           ; EXIT
    syscall
    ud2                       ; EXIT never returns
end:
