; Meridian OS: raw, 512-byte-sector hard disk (not a partition boot sector).
; LBA 0: MBR. LBAs 1..32: stage 2. Payload begins at LBA 33.
bits 16
; ORG and the final size check keep all real-mode symbols below 64 KiB.
%if __?NASM_VERSION_ID?__ >= 0x02100300
    [warning -reloc-abs-word]
%endif
org 0x7c00

%ifdef BOOT_CD
    %define STAGE2_BLOCKS 8
%else
    %define STAGE2_BLOCKS 32
%endif

    cli
    jmp 0:start                 ; Both 07c0:0000 and 0000:7c00 are valid.
%ifdef BOOT_CD
    ; xorriso -boot-info-table writes bytes 8..63 (ISO block units).
    times 8 - ($ - $$) db 0
    dd 0                        ; Primary volume descriptor block
    boot_image_lba: dd 0
    times 64 - ($ - $$) db 0
%endif

start:
    xor ax, ax
    mov ss, ax
    mov sp, 0x7c00
    mov ds, ax
    mov es, ax
    cld
    mov [drive], dl
    sti

%ifdef BOOT_CD
    ; The no-emulation boot drive uses native 2048-byte ISO blocks.
    mov eax, [boot_image_lba]
    test eax, eax
    jz error
    add eax, 9                  ; Shim (1 block) + stage 2 (8 blocks).
    jc error
    sub eax, 8
    mov [packet + 8], eax
%else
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
%endif

    mov dl, [drive]
    mov si, packet
    mov ah, 0x42
    stc
    int 0x13
    jc error
    cmp word [packet + 2], STAGE2_BLOCKS
    jne error
    mov dl, [drive]
%ifdef BOOT_CD
    mov ebx, [packet + 8]
    add ebx, STAGE2_BLOCKS      ; Stage 2 receives the first kernel ISO LBA.
%endif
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
    dw STAGE2_BLOCKS
    dw 0, 0x0800               ; 0x8000..0xbfff, no 64 KiB boundary crossing
%ifdef UPGRADE_STAGE
    dq UPGRADE_STAGE
%else
    dq 1
%endif

; Keep all live code/data below 0x8000, where the stage 2 transfer starts.
times 440 - ($ - $$) db 0
%ifdef BOOT_USB
    %if USB_ESP_LBA != 2048 || USB_ESP_SECTORS != 129024
        %error Unsupported Live USB partition geometry
    %endif
    db 'MRDU'                   ; Disk signature distinct from installed media.
    dw 0
    ; Active MBR ESP. BIOS enters via EDD above, not via the FAT32 VBR.
    db 0x80, 32, 33, 0, 0xef, 0xfe, 0xff, 0xff
    dd USB_ESP_LBA, USB_ESP_SECTORS
    times 48 db 0
%else
    times 70 db 0                ; Signature/reserved and partition table space.
%endif
dw 0xaa55
%ifdef BOOT_CD
times 2048 - ($ - $$) db 0
%endif
