; Only the opt-in Live image includes this reader. It may read one file
; from its own boot drive, never resolve a disk or follow an input LBA.
; The packer checks this fixed, contiguous FAT profile before publication.
; A failed read clears the header; C still verifies all bytes on success.
%if MRD_LIVE_BOUNCE != BOUNCE || MRD_DATA_BYTES <= 21450 || MRD_DATA_BYTES > 65536
    %error Invalid Live data scratch or length
%endif
%ifdef INSTALL_LBA
    %error Installed media must not include Live data reads
%endif
%define MRD_CLUSTERS ((MRD_DATA_BYTES + 511) / 512)
%define MRD_BLOCKS ((MRD_DATA_BYTES + BLOCK_BYTES - 1) / BLOCK_BYTES)
%if MRD_BLOCKS * BLOCK_BYTES > BOUNCE_END - BOUNCE
    %error Live data does not fit the existing bounce buffer
%endif
%ifdef BOOT_CD
    ; 16 MiB FAT16, ESP immediately after the padded optical boot file.
    %define MRD_VOLUME 8192
    %define MRD_ROOT 255
    %define MRD_DIR 287
    %define MRD_DIR_CLUSTER 2
%else
    ; 63 MiB FAT32, same partition as the removable EFI filesystem.
    %if MRD_USB_BASE != 2048 || MRD_USB_SECTORS != 129024
        %error Unexpected removable FAT32 geometry
    %endif
    %define MRD_VOLUME MRD_USB_SECTORS
    %define MRD_ROOT 2018
    %define MRD_DIR 2019
    %define MRD_DIR_CLUSTER 3
%endif
%define MRD_FILE ((MRD_DIR + 1) * 512 / BLOCK_BYTES)
%if ((MRD_DIR + 1) * 512) % BLOCK_BYTES || MRD_FILE + MRD_BLOCKS > MRD_VOLUME
    %error Live resource alignment or extent outside the ESP
%endif

%macro mrd_fetch 2
    mov eax, %1
    mov bx, (BOUNCE + %2) >> 4
    call .read
    jc .invalid
%endmacro

mrd_live_data:
    pushad
    push es
    mov ax, BOUNCE >> 4
    mov es, ax
%ifdef BOOT_CD
    mov eax, [packet + 8]       ; first block after the final PE read
    test eax, eax
    jz .invalid
    cmp eax, 0xffffffff - (MRD_VOLUME - 1)
    ja .invalid
%else
    mov eax, MRD_USB_BASE
%endif
    mov [mrd_base], eax
    mrd_fetch 0, 0
    cmp word [es:510], 0xaa55
    jne .invalid
    cmp word [es:11], 512
    jne .invalid
    cmp byte [es:13], 1
    jne .invalid
    cmp byte [es:16], 2
    jne .invalid
%ifdef BOOT_CD
    cmp word [es:14], 1
    jne .invalid
    cmp word [es:17], 512
    jne .invalid
    cmp word [es:19], 32768
    jne .invalid
    cmp word [es:22], 127
    jne .invalid
    cmp dword [es:28], 0
    jne .invalid
    ; FAT1 begins in block 0; FAT2 at sector 128.
    mrd_fetch 32, 4096
    mov si, 512
    mov cx, 256
%else
    cmp word [es:14], 32
    jne .invalid
    cmp word [es:17], 0
    jne .invalid
    cmp word [es:19], 0
    jne .invalid
    cmp word [es:22], 0
    jne .invalid
    cmp dword [es:28], MRD_USB_BASE
    jne .invalid
    cmp dword [es:32], MRD_USB_SECTORS
    jne .invalid
    cmp dword [es:36], 993
    jne .invalid
    cmp dword [es:40], 0        ; mirrored, FAT32 version zero
    jne .invalid
    cmp dword [es:44], 2
    jne .invalid
    mrd_fetch 32, 0
    mrd_fetch 33, 512
    mrd_fetch 1025, 4096
    mrd_fetch 1026, 4608
    xor si, si
    mov cx, 512
%endif
    ; Compare all mirror sectors used below. No untrusted FAT link
    ; contributes to an address; only the packer's exact chain is valid.
    mov di, 4096
    push ds
    push es
    pop ds
    cld
    repe cmpsw
    pop ds
    jne .invalid
    mov cx, MRD_CLUSTERS - 1
%ifdef BOOT_CD
    cmp word [es:512 + 4], 0xffff    ; /MERIDIAN
    jne .invalid
    mov di, 512 + 6
    mov ax, 4
.next_cluster:
    cmp [es:di], ax
    jne .invalid
    inc ax
    add di, 2
    loop .next_cluster
    cmp word [es:di], 0xffff
    jne .invalid
%else
    cmp dword [es:8], 0x0ffffff8     ; /
    jne .invalid
    cmp dword [es:12], 0x0fffffff    ; /MERIDIAN
    jne .invalid
    mov di, 16
    mov eax, 5
.next_cluster:
    cmp [es:di], eax
    jne .invalid
    inc eax
    add di, 4
    loop .next_cluster
    cmp dword [es:di], 0x0fffffff
    jne .invalid
%endif
    ; Profile: the first root entry is MERIDIAN, and the first child
    ; after "." and ".." is the exact 8.3 filename MERIDIAN.RSC.
    mrd_fetch MRD_ROOT * 512 / BLOCK_BYTES, 0
    mov di, (MRD_ROOT * 512) % BLOCK_BYTES
    cmp dword [es:di], 'MERI'
    jne .invalid
    cmp dword [es:di + 4], 'DIAN'
    jne .invalid
    cmp dword [es:di + 8], 0x10202020
    jne .invalid
    cmp word [es:di + 20], 0
    jne .invalid
    cmp word [es:di + 26], MRD_DIR_CLUSTER
    jne .invalid
    cmp dword [es:di + 28], 0
    jne .invalid
    mrd_fetch MRD_DIR * 512 / BLOCK_BYTES, 0
    mov di, (MRD_DIR * 512) % BLOCK_BYTES
    cmp byte [es:di], '.'
    jne .invalid
    cmp word [es:di + 32], '..'
    jne .invalid
    add di, 64
    cmp dword [es:di], 'MERI'
    jne .invalid
    cmp dword [es:di + 4], 'DIAN'
    jne .invalid
    cmp dword [es:di + 8], 'RSC '
    jne .invalid
    cmp word [es:di + 20], 0
    jne .invalid
    cmp word [es:di + 26], MRD_DIR_CLUSTER + 1
    jne .invalid
    cmp dword [es:di + 28], MRD_DATA_BYTES
    jne .invalid

    mov eax, MRD_FILE
    mov bx, BOUNCE >> 4
    mov cx, MRD_BLOCKS
.next_block:
    call .read
    jc .invalid
    inc eax
    add bx, BLOCK_BYTES / 16
    loop .next_block
    jmp .done
.invalid:
    mov byte [es:0], 0
.done:
    pop es
    popad
    ret

.read:
    ; EAX = compile-time bounded block index, BX = scratch segment.
    pushad
    push ds
    push es
    mov word [packet + 2], 1
    mov word [packet + 4], 0
    mov [packet + 6], bx
    add eax, [mrd_base]
    mov [packet + 8], eax
    mov dword [packet + 12], 0
    mov dl, [drive]
    mov si, packet
    mov ah, 0x42
    stc
    int 0x13
    pop es
    pop ds
    popad
    cld
    jc .error
    cmp word [packet + 2], 1
    jne .error
    clc
    ret
.error:
    stc
    ret
mrd_base: dd 0
