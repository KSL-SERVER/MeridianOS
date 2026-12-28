; Meridian native v1: sample an eight-tick interval on the monotonic clock.
; No handles, system-specific resources or writable image. A zero result
; means the clock sample is unavailable, never a successful measurement.
bits 64
default rel
%define BASE 0x8000000000
%define V1   0x4d52000100000000
%ifndef CLOCK_FX
    %define CLOCK_FX 0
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

%macro query 1
    xor edx, edx
    mov rax, V1 | %1
    syscall
    test rax, rax
    jnz unavailable
%if CLOCK_FX
    call verify_fx
%endif
%endmacro

entry:
    mov r12, [rdi + 16]      ; PID from our own startup record
%if CLOCK_FX
    ; Two aligned 512-byte frames below our start data. Only the CPU
    ; writes the observed state. Build an independent expected image.
    sub rsp, 1024
    lea rdi, [rsp + 512]
    xor eax, eax
    mov ecx, 64
    rep stosq
    mov word [rsp + 512], 0x037f
    mov dword [rsp + 512 + 24], 0x1f80
    mov ebp, 1                ; non-clean initial state
    call verify_fx

    ; Alternate masked rounding directions. Each x87 slot holds a
    ; normal, exact 80-bit value with the PID and slot in the mantissa.
    mov eax, r12d
    and eax, 1
    inc eax
    shl eax, 10
    or [rsp + 512], ax
    shl eax, 3
    or [rsp + 512 + 24], eax
    fldcw [rsp + 512]
    ldmxcsr [rsp + 512 + 24]
    mov byte [rsp + 512 + 4], 0xff
    mov rax, r12
    shl rax, 4
    bts rax, 63
    lea r8, [rsp + 512 + 32 + 7*16]
    mov ecx, 8
.x87:
    mov [r8], rax
    mov word [r8 + 8], 0x3fff
    fld tword [r8]            ; push in reverse order; final TOP is zero
    inc rax
    sub r8, 16
    loop .x87

    ; Give each vector a PID and a distinct high half. Preserve all
    ; sixteen XMM registers through every call and timer entry.
    lea r8, [rsp + 512 + 160]
    mov ecx, 16
.vectors:
    mov [r8], r12
    mov [r8 + 8], rax
    add r8, 16
    inc rax
    loop .vectors
%assign n 0
%rep 16
    movdqa xmm%+n, [rsp + 512 + 160 + 16*n]
%assign n n+1
%endrep
    mov ebp, 2                ; unable to establish the markers
    call verify_fx
    mov ebp, 3                ; mismatch on a resumed sample
%endif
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
%if CLOCK_FX
    mov r13, rdx              ; XMM0 is part of the checked image
%else
    movq xmm0, rdx             ; baseline SSE2: private starting sample
%endif
    mov r14d, 256             ; bound retries even if the clock stalls
sample:
    mov ecx, 1048576
.delay:
    dec ecx
    jnz .delay
    query 2
%if !CLOCK_FX
    movq r13, xmm0
%endif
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
%if CLOCK_FX
verify_fx:
    ; A near call puts the return address immediately below the frames.
    ; Compare only FCW, FSW, abridged FTW, MXCSR, the 80 payload bits
    ; per x87 slot and all of XMM0..15. Ignore reserved bytes, optional
    ; last-op metadata and the implementation's MXCSR_MASK.
    lea r8, [rsp + 8]
    fxsave64 [r8]
    mov eax, [r8]
    cmp eax, [r8 + 512]
    jne .bad
    mov al, [r8 + 4]
    cmp al, [r8 + 512 + 4]
    jne .bad
    mov eax, [r8 + 24]
    cmp eax, [r8 + 512 + 24]
    jne .bad
    add r8, 32
    mov ecx, 8
.st:
    mov rax, [r8]
    cmp rax, [r8 + 512]
    jne .bad
    mov ax, [r8 + 8]
    cmp ax, [r8 + 512 + 8]
    jne .bad
    add r8, 16
    loop .st
    mov ecx, 32
.xmm:
    mov rax, [r8]
    cmp rax, [r8 + 512]
    jne .bad
    add r8, 8
    loop .xmm
    ret
.bad:
    add rsp, 8
    mov edx, ebp              ; 1..3 cannot be elapsed intervals (>= 8)
    jmp measured
%endif
end:
