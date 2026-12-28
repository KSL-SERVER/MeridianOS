; Only for the fixed read-only GPT carrier. No alternate partition table,
; installer slots, Live payload or optical block numbering.
%if BOOT_GPT != 1
    %error BOOT_GPT must be 1
%endif
%ifdef BOOT_CD
    %error GPT and CD are mutually exclusive
%endif
%ifdef BOOT_USB
    %error GPT and Live USB are mutually exclusive
%endif
%ifdef UPGRADE_STAGE
    %error GPT has no installer boot slots
%endif
%ifdef INSTALL_LBA
    %error GPT does not accept a payload override
%endif
%ifdef MRD_DATA_BYTES
    %error GPT has no separate Live data
%endif

%define GPT_STAGE_LBA 64
%define GPT_FILE_LBA (2048 + 32 + 2 * 1024 + 3)

; Accumulate CRC-32 over DS:ESI, ECX positive bytes. Caller starts with
; EBX = -1, complements once at the end. Detects read errors, not forgery.
%macro GPT_CRC 0
    cld
%%byte:
    a32 lodsb
    xor bl, al
    mov dl, 8
%%bit:
    shr ebx, 1
    jnc %%next
    xor ebx, 0xedb88320
%%next:
    dec dl
    jnz %%bit
    a32 loop %%byte
%endmacro
