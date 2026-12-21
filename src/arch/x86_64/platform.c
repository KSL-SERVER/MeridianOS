#include <os/platform.h>
#ifndef OS_SHELL_HOST_TEST
#include <os/arch.h>
#include <os/interrupts.h>
#include <os/x86_power.h>
#include <os/log.h>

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

static struct os_acpi_power_v1 acpi;

void os_x86_power_init_v1(const struct os_acpi_power_v1 *power) {
    acpi = *power;
}

/* Shell process context only, with the PIT running and IRQs enabled. */
static void wait_for_power(void) {
    const uint64_t start = os_ticks();
    while (os_ticks() - start < OS_TICKS_PER_SECOND) os_cpu_idle();
}

static void reset_pc(void) {
    // Pulse the CPU reset line only when the 8042 input buffer is free.
    for (unsigned i = 0; i < 100000; ++i) {
        uint8_t status = os_in8(0x64);
        if (status == 0xff) break;
        if (!(status & 2)) {
            os_log("Power: 8042 reset\n");
            os_out8(0x64, 0xfe);
            wait_for_power();
            break;
        }
        __asm__ volatile("pause");
    }
    if (acpi.reset_cf9) {
        os_log("Power: FADT reset register\n");
        os_out8(0xcf9, acpi.reset_cf9);
        wait_for_power();
    }
}

static bool enable_acpi(void) {
    if (os_in16(acpi.pm1a) & 1) return true;
    if (!acpi.enable) return true; // firmware specifies no ACPI mode switch
    os_out8(0xb2, acpi.enable);
    const uint64_t start = os_ticks();
    while (os_ticks() - start < 3 * OS_TICKS_PER_SECOND) {
        if (os_in16(acpi.pm1a) & 1) return true;
        os_cpu_idle();
    }
    return false;
}

static uint16_t sleep_value(uint16_t control, uint8_t type) {
    // Preserve unrelated PM1 bits. Do not echo write-only GBL_RLS or SLP_EN.
    return (uint16_t)((control & ~0x3c04u) | (type << 10));
}

static void poweroff_pc(void) {
    if (!acpi.pm1a || os_in16(acpi.pm1a) == 0xffff ||
        (acpi.pm1b && os_in16(acpi.pm1b) == 0xffff) || !enable_acpi()) return;
    const uint16_t a = sleep_value(os_in16(acpi.pm1a), acpi.type_a);
    const uint16_t b = acpi.pm1b ? sleep_value(os_in16(acpi.pm1b), acpi.type_b) : 0;
    os_log("Power: ACPI S5 PM1a=");
    os_log_hex(acpi.pm1a); os_log(" PM1b="); os_log_hex(acpi.pm1b); os_log("\n");
    // Program both sleep types before asserting SLP_EN.
    os_out16(acpi.pm1a, a);
    if (acpi.pm1b) os_out16(acpi.pm1b, b);
    os_out16(acpi.pm1a, a | 0x2000u);
    if (acpi.pm1b) os_out16(acpi.pm1b, b | 0x2000u);
    wait_for_power();
}

bool os_platform_power_v1(bool reboot) {
    os_uefi_reset_v1(reboot);
    if (reboot) reset_pc();
    else poweroff_pc();
    return false;
}
#else
bool os_platform_clock_v1(struct os_calendar *out) { (void)out; return false; }
bool os_platform_power_v1(bool reboot) { (void)reboot; return false; }
#endif
