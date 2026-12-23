; Temporary transport only. The ordinary and Live PE each carry the same
; standalone ELF. No relocated pointers, section padding or header in it.
bits 64
section .early rdata align=16
global os_early_begin, os_early_end
os_early_begin: incbin EARLY_IMAGE
os_early_end:

section .rdata align=4
global os_early_sum
os_early_sum: dd EARLY_SUM
