; Read-only source embedded in the Live ISO only. The normal EFI image
; and installed kernel never include this object (no recursive packaging).
bits 64
section .rdata align=16
global os_install_pe_size, os_install_pe, os_install_mbr, os_install_stage2
os_install_pe_size: dd pe_end - os_install_pe
os_install_pe: incbin PE_FILE
pe_end:
os_install_mbr: incbin MBR_FILE
times 512 - ($ - os_install_mbr) db 0
os_install_stage2: incbin STAGE2_FILE
times 16384 - ($ - os_install_stage2) db 0
