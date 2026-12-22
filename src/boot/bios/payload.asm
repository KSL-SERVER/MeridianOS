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

; The two upgrade slots each need their own pair of fixed EDD LBAs.
; Validate the embedded bytes before arming an upgrade transaction.
global os_upgrade_mbr, os_upgrade_stage2, os_upgrade_checksums
os_upgrade_mbr:
    incbin MBR_B
    incbin MBR_C
os_upgrade_stage2:
    incbin STAGE_B
    incbin STAGE_C
os_upgrade_checksums: dd PE_SUM, MBR_B_SUM, MBR_C_SUM, STAGE_B_SUM, STAGE_C_SUM
