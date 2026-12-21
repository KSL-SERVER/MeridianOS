#include <os/platform.h>
#ifndef OS_SHELL_HOST_TEST
#include <os/arch.h>
#include <os/interrupts.h>
#include <os/pci.h>

static uint8_t rtc(unsigned index) {
    /* The kernel runs on one CPU and no interrupt handler accesses CMOS. */
    os_out8(0x70, (uint8_t)index);
    return os_in8(0x71);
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
        if (!sample(&a) || !sample(&b) || a.year != b.year || a.month != b.month ||
            a.day != b.day || a.hour != b.hour || a.minute != b.minute ||
            a.sec != b.sec || a.status != b.status) continue;
        const bool binary = (b.status & 4) != 0, h24 = (b.status & 2) != 0;
        unsigned y = decode(b.year, binary), m = decode(b.month, binary);
        unsigned d = decode(b.day, binary), h = decode(b.hour & 0x7f, binary);
        unsigned min = decode(b.minute, binary), sec = decode(b.sec, binary);
        static const uint8_t days[] = {31,28,31,30,31,30,31,31,30,31,30,31};
        if (y > 99 || !m || m > 12 || !d || d > days[m - 1] + (unsigned)(m == 2 && y % 4 == 0) ||
            min > 59 || sec > 59 || (h24 ? h > 23 : !h || h > 12)) return false;
        if (!h24) h = h % 12 + ((b.hour & 0x80) ? 12u : 0u);
        *out = (struct os_calendar){2000 + y, m, d, h, min, sec};
        return true;
    }
    return false;
}

static bool qemu_virtual_cpu(void) {
    uint32_t a,b,c,d;
    __asm__ volatile("cpuid" : "=a"(a), "=b"(b), "=c"(c), "=d"(d) : "a"(1), "c"(0));
    if (!(c & (UINT32_C(1) << 31))) return false;
    __asm__ volatile("cpuid" : "=a"(a), "=b"(b), "=c"(c), "=d"(d) : "a"(0x40000000), "c"(0));
    return (b == 0x54474354 && c == 0x43544743 && d == 0x47435447) ||
           (b == 0x4b4d564b && c == 0x564b4d56 && d == 0x0000004d);
}

static void find_ich9(const struct os_pci_function *f, void *out) {
    if (f->vendor_id == 0x8086 && f->device_id == 0x2918 &&
        f->bus == 0 && f->device == 31 && f->function == 0)
        *(bool *)out = true;
}

bool os_platform_power_v1(bool reboot) {
    bool ich9 = false;
    if (!qemu_virtual_cpu()) return false;
    (void)os_pci_walk(find_ich9, &ich9);
    if (!ich9) return false; /* Supported power backend: QEMU q35 only. */
    if (reboot) os_out8(0xcf9, 0x06);
    else os_out16(0x604, 0x2000); /* QEMU ICH9 PM1a S5 */
    const uint64_t start = os_ticks();
    while (os_ticks() - start < OS_TICKS_PER_SECOND) os_cpu_idle();
    return false;
}
#else
bool os_platform_clock_v1(struct os_calendar *out) { (void)out; return false; }
bool os_platform_power_v1(bool reboot) { (void)reboot; return false; }
#endif
