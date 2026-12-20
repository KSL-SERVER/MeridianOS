; Meridian OS: raw, 512-byte-sector hard disk (not a partition boot sector).
; LBA 0: MBR. LBAs 1..32: stage 2. Payload begins at LBA 33.
bits 16
; ORG and the final size check keep all real-mode symbols below 64 KiB.
%if __?NASM_VERSION_ID?__ >= 0x02100300
    [warning -reloc-abs-word]
%endif
org 0x7c00

    cli
    jmp 0:start                 ; Both 07c0:0000 and 0000:7c00 are valid.

start:
    xor ax, ax
    mov ss, ax
    mov sp, 0x7c00
    mov ds, ax
    mov es, ax
    cld
    mov [drive], dl
    sti

    ; Require the extended disk access functions on the actual boot drive.
    mov bx, 0x55aa
    mov ah, 0x41
    stc
    int 0x13
    jc error
    cmp bx, 0xaa55
    jne error
    test cx, 1
    jz error

    mov dl, [drive]
    mov si, packet
    mov ah, 0x42
    stc
    int 0x13
    jc error
    cmp word [packet + 2], 32
    jne error
    mov dl, [drive]
    jmp 0:0x8000

error:
    ; Serial and text-mode diagnostics even if no second stage can run.
    mov dx, 0x3fb
    mov al, 0x80
    out dx, al
    mov dx, 0x3f8
    mov al, 1
    out dx, al
    inc dx
    xor al, al
    out dx, al
    mov dx, 0x3fb
    mov al, 3
    out dx, al                  ; COM1, 115200 8N1
    mov si, message
.next:
    cld
    lodsb
    test al, al
    jz .halt
    mov ah, al
    mov dx, 0x3fd
    mov cx, 0xffff
.wait:
    in al, dx
    test al, 0x20
    loopz .wait
    mov dx, 0x3f8
    mov al, ah
    out dx, al
    mov ah, 0x0e
    mov bx, 7
    int 0x10
    jmp .next
.halt:
    cli
    hlt
    jmp .halt

drive: db 0
message: db 'Meridian OS: BIOS EDD/stage 2 read failed', 13, 10, 0

align 4, db 0
packet:
    db 16, 0
    dw 32
    dw 0, 0x0800               ; 0x8000..0xbfff, no 64 KiB boundary crossing
    dq 1

times 440 - ($ - $$) db 0
times 70 db 0                   ; Signature/reserved and partition table space
dw 0xaa55
