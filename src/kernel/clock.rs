#![no_std]

// S3-TIME-1. This module has no dependency on the CMOS layout, PIT reload,
// CPU instruction set or a wall clock that may step in either direction.
use core::sync::atomic::{AtomicI64, AtomicU64, Ordering};

const SECOND: u64 = 1_000_000_000;
const INVALID: u64 = u64::MAX;
const NO_ANCHOR: i64 = i64::MIN;
static RATE: AtomicU64 = AtomicU64::new(0);
static WALL_OFFSET: AtomicI64 = AtomicI64::new(NO_ANCHOR);

extern "C" {
    fn os_clock_counter_v1() -> u64;
}

#[no_mangle]
pub extern "C" fn os_clock_start_v1(hz: u32, divider: u32) -> bool {
    if hz == 0 || divider == 0 {
        return false;
    }
    let rate = (u64::from(hz) << 32) | u64::from(divider);
    RATE.compare_exchange(0, rate, Ordering::Release, Ordering::Relaxed).is_ok()
}

fn rate() -> Option<(u64, u64)> {
    let r = RATE.load(Ordering::Acquire);
    let hz = r >> 32;
    (hz != 0).then_some((hz, r & 0xffff_ffff))
}

#[no_mangle]
pub extern "C" fn os_clock_resolution_ns_v1() -> u64 {
    let Some((hz, divider)) = rate() else { return INVALID };
    (divider * SECOND + hz - 1) / hz
}

#[no_mangle]
pub extern "C" fn os_clock_monotonic_ns_v1() -> u64 {
    let Some((hz, divider)) = rate() else { return INVALID };
    // SAFETY: fixed kernel HAL, an atomic counter read without arguments.
    let ticks = unsafe { os_clock_counter_v1() };
    // Scale the full count, not a rounded single tick. Both rational factors
    // fit in 32 bits: fractional products fit in u64, including at rollover.
    let partial = (ticks % hz) * divider;
    let seconds = (ticks / hz).saturating_mul(divider).saturating_add(partial / hz);
    seconds.saturating_mul(SECOND).saturating_add((partial % hz) * SECOND / hz).min(INVALID - 1)
}

#[no_mangle]
pub extern "C" fn os_clock_deadline_after_ns_v1(delay: u64) -> u64 {
    // Saturate to the unavailable sentinel, never to an earlier valid ns.
    os_clock_monotonic_ns_v1().saturating_add(delay)
}

#[no_mangle]
pub unsafe extern "C" fn os_clock_deadline_tick_v1(ns: u64, out: *mut u64) -> bool {
    let Some((hz, divider)) = rate() else { return false };
    if ns == INVALID || divider == 0 || out.is_null() || !out.is_aligned() {
        return false;
    }
    // ceil(ns * hz / (SECOND * divider)), without a wide runtime divide
    // or rounding each tick. Group full seconds by divider first. Rounding
    // fractional cycles up before division by an integer preserves ceil.
    // The residual is <= divider * hz, which fits for two 32-bit factors.
    let seconds = ns / SECOND;
    let Some(base) = (seconds / divider).checked_mul(hz) else { return false };
    let residual = (seconds % divider) * hz + ((ns % SECOND) * hz).div_ceil(SECOND);
    let Some(tick) = base.checked_add(residual.div_ceil(divider)) else { return false };
    if tick == INVALID {
        return false;
    }
    out.write(tick);
    true
}

#[no_mangle]
pub extern "C" fn os_clock_set_wall_v1(epoch_ns: u64) -> bool {
    let mono = os_clock_monotonic_ns_v1();
    if epoch_ns > i64::MAX as u64 || mono > i64::MAX as u64 {
        return false;
    }
    // Both operands are nonnegative signed values. MIN remains reserved.
    WALL_OFFSET.store(epoch_ns as i64 - mono as i64, Ordering::Release);
    true
}

#[no_mangle]
pub extern "C" fn os_clock_realtime_ns_v1() -> u64 {
    // A single offset, not separately updated (seconds, tick) fields. Retry
    // only across a concurrent adjustment and bound work even in IRQ context.
    for _ in 0..3 {
        let offset = WALL_OFFSET.load(Ordering::Acquire);
        if offset == NO_ANCHOR {
            return INVALID;
        }
        let now = os_clock_monotonic_ns_v1();
        if WALL_OFFSET.load(Ordering::Acquire) == offset {
            return now.checked_add_signed(offset).filter(|&n| n <= i64::MAX as u64).unwrap_or(INVALID);
        }
    }
    INVALID
}

#[repr(C)]
pub struct Calendar {
    year: u32,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    second: u32,
}

fn leap(year: u32) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

fn month_days(year: u32, month: u32) -> u32 {
    match month {
        2 => 28 + u32::from(leap(year)),
        4 | 6 | 9 | 11 => 30,
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        _ => 0,
    }
}

// RTC and display operations only. Bounded Gregorian conversion instead of
// performing any calendar work on the scheduler's monotonic hot path.
#[no_mangle]
pub extern "C" fn os_clock_calendar_ns_v1(calendar: Option<&Calendar>) -> u64 {
    let Some(c) = calendar else { return INVALID };
    if !(1970..=2262).contains(&c.year) || c.day == 0 || c.day > month_days(c.year, c.month)
        || c.hour >= 24 || c.minute >= 60 || c.second >= 60 {
        return INVALID;
    }
    let mut days = c.day - 1;
    for y in 1970..c.year { days += 365 + u32::from(leap(y)); }
    for m in 1..c.month { days += month_days(c.year, m); }
    let seconds = u64::from(days) * 86400 + u64::from(c.hour * 3600 + c.minute * 60 + c.second);
    let ns = seconds * SECOND;
    if ns > i64::MAX as u64 { INVALID } else { ns }
}

#[no_mangle]
pub extern "C" fn os_clock_calendar_v1(ns: u64, out: Option<&mut Calendar>) -> bool {
    let Some(c) = out else { return false };
    if ns > i64::MAX as u64 { return false; }
    let seconds = ns / SECOND;
    let mut days = (seconds / 86400) as u32;
    let time = (seconds % 86400) as u32;
    let mut year = 1970;
    while days >= 365 + u32::from(leap(year)) {
        days -= 365 + u32::from(leap(year));
        year += 1;
    }
    let mut month = 1;
    while days >= month_days(year, month) {
        days -= month_days(year, month);
        month += 1;
    }
    *c = Calendar {
        year, month, day: days + 1,
        hour: time / 3600, minute: time / 60 % 60, second: time % 60,
    };
    true
}
