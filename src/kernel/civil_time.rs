#![no_std]

mod calendar_math;
use calendar_math::{leap, month_days};
use core::mem::size_of;

const SECOND: u64 = 1_000_000_000;
const DAY: i64 = 86_400;
const OFFSET: i32 = 14 * 60;
const OK: u32 = 0;
const UNAVAILABLE: u32 = 1;
const RANGE: u32 = 2;
const INVALID: u32 = 3;

#[repr(C)]
#[derive(Default)]
pub struct Civil {
    status: u32,
    year: u32,
    month: u32,
    day: u32,
    weekday: u32,
    hour: u32,
    minute: u32,
    second: u32,
    nanosecond: u32,
    display_hour: u32,
    meridiem: u32,
    reserved: u32,
}

const _: () = assert!(size_of::<Civil>() == 48);

#[no_mangle]
pub extern "C" fn os_time_civil_v1(utc_ns: u64, offset_minutes: i32, mode: u32) -> Civil {
    let fail = |status| Civil { status, ..Civil::default() };
    if !(-OFFSET..=OFFSET).contains(&offset_minutes) || !matches!(mode, 12 | 24) {
        return fail(INVALID);
    }
    if utc_ns == u64::MAX { return fail(UNAVAILABLE); }
    if utc_ns > i64::MAX as u64 { return fail(RANGE); }

    // The offset has whole minutes. Add it to bounded seconds, not
    // nanoseconds: a late UTC sample may validly enter the next local day.
    let Some(local) = ((utc_ns / SECOND) as i64).checked_add(i64::from(offset_minutes) * 60)
        else { return fail(RANGE); };
    // Euclidean division is important for local times before the epoch.
    let epoch_day = local.div_euclid(DAY);
    let seconds = local.rem_euclid(DAY) as u32;
    let weekday = (epoch_day + 3).rem_euclid(7) as u32 + 1; // epoch was Thursday
    // 1969-01-01 precedes the epoch by 365 days. Given the input bounds,
    // this loop does at most 294 year steps and 11 month steps.
    let mut days = (epoch_day + 365) as u32;
    let mut year = 1969;
    loop {
        let len = 365 + u32::from(leap(year));
        if days < len { break; }
        days -= len;
        year += 1;
    }
    let mut month = 1;
    loop {
        let len = month_days(year, month);
        if days < len { break; }
        days -= len;
        month += 1;
    }
    let hour = seconds / 3600;
    let (display_hour, meridiem) = if mode == 24 { (hour, 0) }
        else { ((hour + 11) % 12 + 1, 1 + u32::from(hour >= 12)) };
    Civil {
        status: OK, year, month, day: days + 1, weekday, hour, minute: seconds / 60 % 60,
        second: seconds % 60, nanosecond: (utc_ns % SECOND) as u32,
        display_hour, meridiem, reserved: 0,
    }
}
