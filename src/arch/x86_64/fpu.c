#include <os/log.h>
#include <stdint.h>

/*
 * Architectural FXSAVE64 image. FCW=037f, MXCSR=1f80; the status, abridged
 * tag, pointers, all eight x87/MMX slots and XMM0..15 start at zero.
 * FNINIT alone would leave the previous owner's register payloads intact.
 * Only trusted kernel frames and this image are ever restored.
 */
_Alignas(16) const uint32_t os_x86_clean_fx_v1[128] = {
    [0] = 0x037f, [6] = 0x1f80
};

/* After firmware handoff, before installing any gate that uses FXSAVE64. */
void os_x86_fp_init_v1(void) {
    uint32_t leaf = 1, caps;
    const uint32_t required = 1u | (1u << 24) | (1u << 25) | (1u << 26);
    __asm__ volatile("cpuid" : "+a"(leaf), "=d"(caps) :: "rbx", "rcx");
    if ((caps & required) != required)
        os_panic("x86-64 requires x87 FXSR SSE SSE2");

    /* Eager ownership: set MP/NE, clear EM/TS. Set OSFXSR/OSXMMEXCPT.
     * Do not advertise XSAVE/AVX state inherited from a loader: this
     * context format deliberately covers only the x86-64 baseline. */
    uint64_t cr0, cr4;
    __asm__ volatile("mov %%cr0, %0" : "=r"(cr0));
    __asm__ volatile("mov %%cr4, %0" : "=r"(cr4));
    cr0 = (cr0 | (1ull << 1) | (1ull << 5)) & ~((1ull << 2) | (1ull << 3));
    cr4 = (cr4 | (1ull << 9) | (1ull << 10)) & ~(1ull << 18);
    __asm__ volatile("mov %0, %%cr0" :: "r"(cr0) : "memory");
    __asm__ volatile("mov %0, %%cr4" :: "r"(cr4) : "memory");

    /* AMD fast FXSAVE at CPL0 skips XMM. Never rely on firmware defaults. */
    const uint32_t efer = 0xc0000080, ffxsr = 1u << 14;
    uint32_t lo, hi;
    __asm__ volatile("rdmsr" : "=a"(lo), "=d"(hi) : "c"(efer));
    if (lo & ffxsr)
        __asm__ volatile("wrmsr" :: "c"(efer), "a"(lo & ~ffxsr), "d"(hi) : "memory");

    __asm__ volatile("fninit; fxrstor64 %0" :: "m"(os_x86_clean_fx_v1) : "memory");
}
