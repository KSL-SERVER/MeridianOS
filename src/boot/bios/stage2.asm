; Meridian OS: BIOS second stage for raw disks, installed FAT32 and CD.
; EDD always runs in real mode. Between reads we briefly enter protected
; mode to move a bounded batch above 1 MiB, never through the EBDA/VGA gap.
bits 16
; ORG and the final size check keep all real-mode symbols below 64 KiB.
%if __?NASM_VERSION_ID?__ >= 0x02100300
    [warning -reloc-abs-word]
    [warning -reloc-abs-dword]
%endif
org 0x8000

%include "bios-kernel.inc"
%if KERNEL_LBA != 33 || KERNEL_SECTORS < 1 || KERNEL_SECTORS * 512 > KERNEL_RAW_LIMIT
    %error Invalid BIOS disk layout or oversized raw payload
%endif

; The installed FAT32 image stores KERNEL.BIN in a fixed contiguous extent.
; Raw disk and optical builds retain their existing layout.
%ifdef BOOT_GPT
    %include "gpt.inc"
    %undef KERNEL_LBA
    %define KERNEL_LBA GPT_FILE_LBA
    %if KERNEL_RAW_LIMIT != 1031680 || KERNEL_LBA + KERNEL_SECTORS > 129024
        %error Invalid GPT ESP payload range
    %endif
%elifdef INSTALL_LBA
    %undef KERNEL_LBA
    %define KERNEL_LBA INSTALL_LBA
%endif

%ifdef BOOT_CD
    %define BLOCK_BYTES 2048
    %define KERNEL_BLOCKS ((KERNEL_SECTORS + 3) / 4)
%else
    %define BLOCK_BYTES 512
    %define KERNEL_BLOCKS KERNEL_SECTORS
%endif

%define BOUNCE 0x10000
%define BOUNCE_END (BOUNCE + 0x10000)
%define STAGING_END (KERNEL_STAGING + KERNEL_BLOCKS * BLOCK_BYTES)
%define IMAGE_END (KERNEL_IMAGE_BASE + KERNEL_IMAGE_SIZE)
; Include the last (possibly padded) optical block, not just the PE bytes.
%if KERNEL_STAGING != 0x100000 || KERNEL_IMAGE_BASE != 0x200000 || STAGING_END > KERNEL_IMAGE_BASE
    %error BIOS staging overlaps reserved memory or the loaded image
%endif
%define MAP_CAPACITY 128
%define E820_SIZE 24
%define SMAP 0x534d4150
%define PML4 0x1000
%define PDPT 0x2000
%define PD   0x3000
%define CODE32 8
%define DATA32 16
%define CODE64 24
%define CODE16 32
%define DATA16 40

    cli
    xor ax, ax
    mov ss, ax
    mov sp, 0x7c00
    mov ds, ax
    mov es, ax
    mov [drive], dl
%ifdef BOOT_CD
    mov [packet + 8], ebx
%endif
    cld
    sti
    call serial_init
    mov si, msg_start
    call serial_write

    int 0x12                     ; Low bounce buffer and stack below 0x80000.
    cmp ax, 512
    jb memory_error
    call check_cpu
    call memory_map              ; Check both high ranges before any high writes.
    call read_kernel
    call set_video
%ifdef MRD_DATA_BYTES
    call mrd_live_data
%endif
    call enable_a20
    mov si, msg_ready
    call serial_write

    cli
    cld
    lgdt [gdtr]
    mov eax, cr0
    or eax, 1                   ; PE
    mov cr0, eax
    jmp dword CODE32:protected_entry

%ifdef MRD_DATA_BYTES
    %include "src/boot/bios/live_data.inc"
%endif

check_cpu:
    pushfd
    pop eax
    mov ecx, eax
    xor eax, 1 << 21            ; EFLAGS.ID is writable with CPUID.
    push eax
    popfd
    pushfd
    pop eax
    push ecx
    popfd
    xor eax, ecx
    test eax, 1 << 21
    jz .error
    mov eax, 1
    cpuid
    and edx, (1 << 5) | (1 << 6) | (1 << 16)    ; MSRs, PAE, PAT
    cmp edx, (1 << 5) | (1 << 6) | (1 << 16)
    jne .error
    mov eax, 0x80000000
    cpuid
    cmp eax, 0x80000001
    jb .error
    mov eax, 0x80000001
    cpuid
    test edx, 1 << 29           ; Long mode
    jz .error
    ret
.error:
    mov si, msg_cpu
    jmp fatal

; Each EDD request is a single 512- or 2048-byte sector wholly inside
; one physical 64 KiB window. The last batch can be shorter than 64 KiB.
read_kernel:
    cmp dword [packet + 8], 0xffffffff - (KERNEL_BLOCKS - 1)
    ja .error
.batch:
    mov word [packet + 6], BOUNCE >> 4
.next:
    mov dl, [drive]
    mov si, packet
    mov ah, 0x42
    stc
    int 0x13
    jc .error
    cmp word [packet + 2], 1
    jne .error
    add word [packet + 6], BLOCK_BYTES / 16
    inc dword [packet + 8]
    dec word [kernel_blocks_left]
    jz .flush
    cmp word [packet + 6], BOUNCE_END >> 4
    jb .next
.flush:
    ; Do not assume BIOS calls preserve A20, a flat segment or the GDTR.
    call enable_a20
    cli
    cld
    movzx ecx, word [packet + 6]
    sub ecx, BOUNCE >> 4
    shl ecx, 2                  ; paragraphs -> dwords
    mov esi, BOUNCE
    mov edi, [staging_next]
    lgdt [gdtr]
    mov eax, cr0
    or eax, 1
    mov cr0, eax
    jmp CODE16:.copy
.copy:
    mov ax, DATA16
    mov ss, ax
    mov ax, DATA32
    mov ds, ax
    mov es, ax
    a32 rep movsd
%ifdef BOOT_GPT
    ; Still in the flat data segment. Hash just this batch in staging,
    ; never the bounce buffer or bytes beyond the one verified PE.
    mov esi, [staging_next]
    mov ecx, edi
    sub ecx, esi
    mov ebx, [running_crc]
    GPT_CRC
    mov [running_crc], ebx
%endif
    ; Restore real-mode limits before leaving PE. No firmware interrupts
    ; or stack traffic while the flat data descriptors are installed.
    mov ax, DATA16
    mov ds, ax
    mov es, ax
    mov eax, cr0
    and eax, ~1
    mov cr0, eax
    jmp 0:.real
.real:
    xor ax, ax
    mov ss, ax
    mov ds, ax
    mov es, ax
    mov [staging_next], edi
    sti
    cmp word [kernel_blocks_left], 0
    jne .batch
%ifdef BOOT_GPT
    mov eax, [running_crc]
    not eax
    cmp eax, [pe_crc]
    jne .error
%endif
    ret
.error:
    mov si, msg_disk
    jmp fatal

; Each requested interval must fit inside one usable E820 row. Any
; overlapping reserved or persistent row vetoes it, even if covered by
; another row. EDX:EAX = row end (exclusive); row base is below 4 GiB.
%macro check_region 3
    cmp dword [di], %2
    jae %%skip
    test edx, edx
    jnz %%overlap
    cmp eax, %1
    jbe %%skip
%%overlap:
    cmp dword [di + 16], 1
    jne memory_error
    test byte [di + 20], 2
    jnz memory_error
    cmp dword [di], %1
    ja %%skip
    test edx, edx
    jnz %%covers
    cmp eax, %2
    jb %%skip
%%covers:
    mov byte [%3], 1
%%skip:
%endmacro

; Collect active E820 records. Never silently truncate a map. A few BIOSes
; terminate with CF on the following request instead of returning EBX=0.
; One spare row allows that final probe even with a full map.
memory_map:
    xor ebx, ebx
    mov di, map
.next:
    dec word [map_calls]
    jz memory_error
    mov dword [di + 20], 1
    mov eax, 0xe820
    mov edx, SMAP
    mov ecx, E820_SIZE
    push di
    stc
    int 0x15
    pop di
    jc .done
    cmp eax, SMAP
    jne memory_error
    cmp ecx, 20
    je .legacy
    cmp ecx, E820_SIZE
    jne memory_error
    test byte [di + 20], 1
    jz .continue
    jmp .length
.legacy:
    mov dword [di + 20], 1
.length:
    mov eax, [di + 8]
    mov edx, [di + 12]
    mov ecx, eax
    or ecx, edx
    jz .continue
    cmp dword [map_count], MAP_CAPACITY
    jae memory_error
    add eax, [di]
    adc edx, [di + 4]
    jc memory_error

    cmp dword [di + 4], 0
    jne .keep
    check_region KERNEL_STAGING, STAGING_END, staging_usable
    check_region KERNEL_IMAGE_BASE, IMAGE_END, image_usable
.keep:
    inc dword [map_count]
    add di, E820_SIZE
.continue:
    test ebx, ebx
    jnz .next
.done:
    cmp byte [staging_usable], 1
    jne memory_error
    cmp byte [image_usable], 1
    jne memory_error
    ret

memory_error:
    mov si, msg_memory
    jmp fatal

; VBE 2.0+ direct-color linear mode. Use the firmware's far mode list,
; not hardcoded mode numbers; VBE 3 has separate linear pitch and masks.
set_video:
    mov di, controller
    mov ax, 0x4f00
    int 0x10
    cmp ax, 0x004f
    jne .error
    cmp dword [controller], 'VESA'
    jne .error
    cmp word [controller + 4], 0x0200
    jb .error
.next:
    dec word [modes_left]
    jz .select
    mov fs, [controller + 16]
    mov si, [controller + 14]
    add word [controller + 14], 2
    jc .select
    mov cx, [fs:si]
    cmp cx, 0xffff
    je .select
    test cx, 0xfe00             ; Mode number must fit bits 0..8.
    jnz .next
    mov [candidate], cx
    mov di, mode
    mov ax, 0x4f01
    int 0x10
    cmp ax, 0x004f
    jne .next
    mov al, [mode]
    and al, 0x99                ; Supported, color, graphics, LFB
    cmp al, 0x99
    jne .next
    cmp byte [mode + 25], 32
    jne .next
    cmp byte [mode + 27], 6     ; Direct color
    jne .next
    movzx ecx, word [mode + 18]
    movzx edx, word [mode + 20]
    cmp ecx, 640
    jb .next
    cmp edx, 480
    jb .next
    cmp ecx, 1280
    ja .next
    cmp edx, 1024
    ja .next
    movzx ebx, word [mode + 16]
    mov si, mode + 31
    cmp word [controller + 4], 0x0300
    jb .layout
    movzx ebx, word [mode + 50]
    mov si, mode + 54
.layout:
    lea eax, [ecx * 4]
    cmp ebx, eax
    jb .next
    test bl, 3
    jnz .next
    cmp word [si + 2], 0x0808  ; Green: 8 bits at bit 8
    jne .next
    xor ebp, ebp                ; OS_PIXEL_RGBX
    cmp word [si], 0x0008
    jne .bgr
    cmp word [si + 4], 0x1008
    jne .next
    jmp .extent
.bgr:
    cmp word [si], 0x1008
    jne .next
    cmp word [si + 4], 0x0008
    jne .next
    inc ebp                     ; OS_PIXEL_BGRX
.extent:
    mov eax, ebx
    imul eax, edx               ; pitch * height
    movzx edi, word [controller + 18]
    shl edi, 16                 ; Reported video memory, in 64 KiB units
    cmp eax, edi
    ja .next
    mov edi, [mode + 40]
    cmp edi, IMAGE_END
    jb .next
    test edi, 3
    jnz .next
    dec eax
    add eax, edi                ; Last address must fit the initial map.
    jc .next
    sub eax, edi
    inc eax

    ; Prefer 1024x768; otherwise use the largest supported bounded surface.
    mov esi, ecx
    imul esi, edx
    cmp ecx, 1024
    jne .rank
    cmp edx, 768
    je .save
.rank:
    cmp esi, [best_area]
    jbe .next
.save:
    mov [best_area], esi
    mov [fb], edi
    mov [fb + 8], eax
    mov [fb + 16], ecx
    mov [fb + 20], edx
    mov [fb + 24], ebx
    mov [fb + 28], ebp
    mov ax, [candidate]
    mov [selected], ax
    cmp ecx, 1024
    jne .next
    cmp edx, 768
    jne .next
.select:
    mov bx, [selected]
    cmp bx, 0xffff
    je .error
    or bx, 0x4000               ; Linear framebuffer
    mov ax, 0x4f02
    int 0x10
    cmp ax, 0x004f
    jne .error
    ret
.error:
    mov si, msg_video
    jmp fatal

; Verify A20 after the BIOS service and after the fast gate fallback.
enable_a20:
    call a20_test
    jne .done
    mov ax, 0x2401
    int 0x15
    call a20_test
    jne .done
    in al, 0x92
    and al, 0xfe                ; Do not pulse reset.
    or al, 2
    out 0x92, al
    call a20_test
    jne .done
    mov si, msg_a20
    jmp fatal
.done:
    ret

a20_test:
    cli
    push es
    mov ax, 0xffff
    mov es, ax
    mov al, [0x500]
    mov ah, [es:0x510]          ; 0x100500: aliases 0x500 if A20 is off
    mov byte [0x500], 0
    mov byte [es:0x510], 0xff
    cmp byte [0x500], 0xff
    mov [es:0x510], ah
    mov [0x500], al
    pop es
    sti
    ret

serial_init:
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
    mov dx, 0x3f9
    xor al, al
    out dx, al                  ; Disable UART interrupts.
    ret

serial_write:
    cld
    lodsb
    test al, al
    jz .done
    mov ah, al
    mov dx, 0x3fd
    mov cx, 0xffff
.wait:
    in al, dx
    test al, 0x20
    loopz .wait
    jz .done                    ; Do not hang on a missing/busy UART.
    mov dx, 0x3f8
    mov al, ah
    out dx, al
    jmp serial_write
.done:
    ret

fatal:
    push si
    call serial_write
    pop si
.next:
    cld
    lodsb
    test al, al
    jz .halt
    mov ah, 0x0e
    mov bx, 7
    int 0x10
    jmp .next
.halt:
    cli
    hlt
    jmp .halt

bits 32
protected_entry:
    mov ax, DATA32
    mov ds, ax
    mov es, ax
    mov ss, ax
    mov fs, ax
    mov gs, ax
    mov esp, 0x7c00

    ; The disk image builder validates all section bounds and entry RVA.
    ; Zero the virtual image first (including uninitialized .bss), then
    ; expand headers and sections from the non-overlapping staging buffer.
    xor eax, eax
    mov edi, KERNEL_IMAGE_BASE
    mov ecx, KERNEL_IMAGE_SIZE
    rep stosb
copy_start:
    COPY_KERNEL_SECTIONS
copy_end:

    ; Bootstrap only: one PML4, one PDPT, four page directories. Replace
    ; this 0..4 GiB identity map in the kernel after leaving low memory.
    xor eax, eax
    mov edi, PML4
    mov ecx, 6 * 4096 / 4
    rep stosd
    mov dword [PML4], PDPT | 3
    mov edi, PDPT
    mov eax, PD | 3
    mov ecx, 4
.pdpt:
    mov [edi], eax
    add eax, 4096
    add edi, 8
    loop .pdpt
    mov edi, PD
    mov eax, 0x83               ; Present, writable, 2 MiB leaf
    mov ecx, 2048
.pd:
    mov [edi], eax
    add eax, 0x200000
    add edi, 8
    loop .pd

    ; Match the kernel's UC setting for the scanout aperture.
    mov eax, [fb]
    mov ecx, [fb + 8]
    dec ecx
    add ecx, eax
    shr eax, 21
    shr ecx, 21
.uc:
    or byte [PD + eax * 8], 0x18
    inc eax
    cmp eax, ecx
    jbe .uc

    mov eax, 1 << 5             ; CR4.PAE, 4-level mode
    mov cr4, eax
    mov eax, PML4
    mov cr3, eax
    mov ecx, 0xc0000080
    rdmsr
    or eax, 1 << 8              ; EFER.LME
    wrmsr
    mov eax, cr0
    or eax, 1 << 31             ; CR0.PG
    mov cr0, eax
    jmp CODE64:long_entry

bits 64
long_entry:
    ; Temporary Win64 stack below the INT 12h conventional RAM limit.
    mov esp, 0x80000
    sub rsp, 32                 ; Shadow space, 16-byte aligned before CALL
    xor ebp, ebp
    mov ecx, map
    mov edx, [rel map_count]
    mov r8d, fb
    mov r9d, KERNEL_IMAGE_SIZE
    mov eax, KERNEL_ENTRY
    call rax
.halt:
    cli
    hlt
    jmp .halt

align 8, db 0
gdt:
    dq 0
    dq 0x00cf9a000000ffff       ; CODE32
    dq 0x00cf92000000ffff       ; DATA32
    dq 0x00af9a000000ffff       ; CODE64
    dq 0x00009a000000ffff       ; CODE16: base 0, limit 0xffff
    dq 0x000092000000ffff       ; DATA16: base 0, limit 0xffff
gdtr:
    dw gdtr - gdt - 1
    dd gdt

align 4, db 0
packet:
    db 16, 0
    dw 1
    dw 0, BOUNCE >> 4
    dq KERNEL_LBA

staging_next: dd KERNEL_STAGING
kernel_blocks_left: dw KERNEL_BLOCKS
staging_usable: db 0
drive: db 0
image_usable: db 0
map_calls: dw 513
modes_left: dw 513
candidate: dw 0
selected: dw 0xffff
best_area: dd 0
map_count: dd 0

%ifdef BOOT_CD
msg_start:  db 'Meridian OS: BIOS stage 2 (El Torito CD)', 13, 10, 0
%elifdef BOOT_GPT
running_crc: dd -1
msg_start:  db 'Meridian OS: BIOS stage 2 (GPT ESP)', 13, 10, 0
%else
msg_start:  db 'Meridian OS: BIOS stage 2', 13, 10, 0
%endif
msg_ready:  db 'BIOS: kernel read, E820 and VBE ready', 13, 10, 0
msg_cpu:    db 'BIOS: x86-64 with PAE, MSRs and PAT required', 13, 10, 0
msg_disk:   db 'BIOS: kernel read failed', 13, 10, 0
msg_memory: db 'BIOS: invalid E820 map or insufficient memory', 13, 10, 0
msg_video:  db 'BIOS: no usable linear 32-bit VBE mode', 13, 10, 0
msg_a20:    db 'BIOS: A20 unavailable', 13, 10, 0

align 16, db 0
controller: db 'VBE2'
            times 508 db 0
mode:       times 256 db 0
fb:         times 32 db 0       ; struct os_framebuffer
map:        times (MAP_CAPACITY + 1) * E820_SIZE db 0

%ifdef BOOT_GPT
; Host cross-checks the actual EDD request, counter and emitted copies
; against the verified ESP file. Only the last dword varies at packaging.
times 32 * 512 - 20 - ($ - $$) db 0
    dw packet - $$, kernel_blocks_left - $$, copy_start - $$, copy_end - $$
    dd KERNEL_IMAGE_SIZE, KERNEL_ENTRY
pe_crc: dd 0
%else
times 32 * 512 - ($ - $$) db 0
%endif
