#include <os/clock.h>
#include <os/interrupts.h>

uint64_t os_clock_counter_v1(void) {
    return os_ticks();
}

#ifndef OS_SHELL_HOST_TEST
#include <os/arch.h>
#include <os/log.h>
#include "clock.h"

static uint8_t rtc(unsigned index) {
    /* One BSP. Do not let an interrupt switch readers between the CMOS
     * selector and the data port; preserve IF even during early boot. */
    uint64_t flags;
    __asm__ volatile("pushfq; popq %0; cli" : "=r"(flags) :: "memory");
    os_out8(0x70, (uint8_t)index);
    uint8_t value = os_in8(0x71);
    if (flags & (1u << 9)) __asm__ volatile("sti" ::: "memory");
    return value;
}

struct rtc_time { uint8_t year, month, day, hour, minute, sec, status; };

static bool sample(struct rtc_time *r) {
    unsigned retries = 100000;
    while ((rtc(0x0a) & 0x80) && --retries) __asm__ volatile("pause");
    if (!retries) return false;
    *r = (struct rtc_time){rtc(9), rtc(8), rtc(7), rtc(4), rtc(2), rtc(0), rtc(0x0b)};
    return !(rtc(0x0a) & 0x80);
}

static unsigned decode(uint8_t v, bool binary) {
    if (binary) return v;
    return (v & 15) > 9 || (v >> 4) > 9 ? 256 : (v >> 4) * 10u + (v & 15);
}

bool os_platform_clock_v1(struct os_calendar *out) {
    if (!out || !(rtc(0x0d) & 0x80)) return false;
    struct rtc_time a, b;
    for (unsigned i = 0; i < 4; ++i) {
        if (!sample(&a) || !sample(&b) || (b.status & 0x80) || a.year != b.year || a.month != b.month ||
            a.day != b.day || a.hour != b.hour || a.minute != b.minute ||
            a.sec != b.sec || a.status != b.status) continue;
        const bool binary = (b.status & 4) != 0, h24 = (b.status & 2) != 0;
        unsigned y = decode(b.year, binary), m = decode(b.month, binary);
        unsigned d = decode(b.day, binary), h = decode(b.hour & 0x7f, binary);
        unsigned min = decode(b.minute, binary), sec = decode(b.sec, binary);
        if (y > 99 || (h24 ? (b.hour & 0x80) != 0 : !h || h > 12)) return false;
        if (!h24) h = h % 12 + ((b.hour & 0x80) ? 12u : 0u);
        struct os_calendar dt = {2000 + y, m, d, h, min, sec};
        if (os_clock_calendar_ns_v1(&dt) == OS_CLOCK_UNAVAILABLE) return false;
        *out = dt;
        return true;
    }
    return false;
}

/* Initialize once after configuring the PIC and before unmasking IRQ0.
 * The PC oscillator's nominal rate and the *programmed* integer divisor
 * calibrate the counter. This does not recover IRQs lost while masked. */
void os_x86_clock_init_v1(void) {
    enum {
        PIT_HZ = 1193182, PIT_DIV = (PIT_HZ + OS_TICKS_PER_SECOND / 2) / OS_TICKS_PER_SECOND,
        PIT_CHANNEL0 = 0x40, PIT_COMMAND = 0x43
    };
    _Static_assert(PIT_DIV > 0 && PIT_DIV <= UINT16_MAX, "invalid PIT divisor");
    if (!os_clock_start_v1(PIT_HZ, PIT_DIV)) os_panic("cannot start PIT clock");
    struct os_calendar now;
    bool anchored = os_platform_clock_v1(&now) &&
                    os_clock_set_wall_v1(os_clock_calendar_ns_v1(&now));
    os_log("Clock: PIT Hz="); os_log_uint(PIT_HZ);
    os_log(" divisor="); os_log_uint(PIT_DIV);
    os_log(" resolution_ns="); os_log_uint(os_clock_resolution_ns_v1());
    os_log(anchored ? " wall=RTC (unverified)\n" : " wall=unavailable\n");
    os_out8(PIT_COMMAND, 0x34); /* channel 0, low/high, rate generator */
    os_out8(PIT_CHANNEL0, (uint8_t)PIT_DIV);
    os_out8(PIT_CHANNEL0, (uint8_t)(PIT_DIV >> 8));
}
#else
bool os_platform_clock_v1(struct os_calendar *out) { (void)out; return false; }
#endif
