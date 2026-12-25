#![no_std]

// Public-domain IANA tzdata 2026f: asia, australasia, etcetera, europe,
// northamerica. See docs/design.md for the exact source and time bounds.
// Rules here are reduced to the named regions and years below. There are no
// historical approximations outside that interval, or host-zone fallbacks.
mod calendar_math;
use calendar_math::{leap, month_days};
use core::mem::size_of;

#[repr(C)]
pub struct Name {
    len: u32,
    bytes: [u8; 20],
}

#[repr(C)]
pub struct Offset {
    status: u32,
    offset_minutes: i32,
    is_dst: u32,
}

const _: () = assert!(size_of::<Name>() == 24 && size_of::<Offset>() == 12);
const OK: u32 = 0;
const UNAVAILABLE: u32 = 1;
const RANGE: u32 = 2;
const INVALID: u32 = 3;
const DAY: i32 = 1440;
const FIRST_DAY: i32 = 10957; // 2000-01-01, in Unix days
const END_DAY: i32 = 47482; // 2100-01-01, exclusive

#[derive(Clone, Copy)]
enum Rules { Fixed, Us, Eu, Sydney, LordHowe }

// Keep the small read-only table pointer-free: it is embedded twice in Live.
struct Zone {
    id: [u8; 20],
    len: u8,
    standard: i16,
    rules: Rules,
}

const fn zone(name: &[u8], standard: i16, rules: Rules) -> Zone {
    let mut id = [0; 20];
    let mut i = 0;
    while i < name.len() {
        id[i] = name[i];
        i += 1;
    }
    Zone { id, len: i as u8, standard, rules }
}

fn lookup(name: &Name) -> Option<(i32, Rules)> {
    use Rules::*;
    const ZONES: &[Zone] = &[
        zone(b"Etc/UTC", 0, Fixed),
        zone(b"Asia/Shanghai", 480, Fixed),
        zone(b"Asia/Taipei", 480, Fixed),
        zone(b"Asia/Tokyo", 540, Fixed),
        zone(b"Asia/Kolkata", 330, Fixed),
        zone(b"Asia/Kathmandu", 345, Fixed),
        zone(b"America/New_York", -300, Us),
        zone(b"America/Los_Angeles", -480, Us),
        zone(b"Europe/London", 0, Eu),
        zone(b"Europe/Berlin", 60, Eu),
        zone(b"Europe/Paris", 60, Eu),
        zone(b"Australia/Sydney", 600, Sydney),
        zone(b"Australia/Lord_Howe", 630, LordHowe),
    ];
    let bytes = name.bytes.get(..name.len as usize)?;
    ZONES.iter().find(|z| {
        usize::from(z.len) == bytes.len() && z.id.iter().zip(bytes).all(|(a, b)| a == b)
    }).map(|z| (i32::from(z.standard), z.rules))
}

// UTC midnight of the first Sunday on/after the supplied date. The last
// Sunday in a 31-day month is the first one on/after the 25th.
#[inline(never)]
fn sunday_on_or_after(jan: i32, year: u32, month: u32, day: i32) -> i32 {
    let mut d = jan + day - 1;
    for m in 1..month { d += month_days(year, m) as i32; }
    (d + (10 - d % 7) % 7) * DAY // 1970-01-01 was Thursday.
}

// All boundaries in this subset are exact minutes. A transition is active
// at the first nanosecond of its UTC minute, including the repeated hour.
fn saving(minute: i32, standard: i32, rules: Rules) -> i32 {
    if matches!(rules, Rules::Fixed) { return 0; }
    let mut jan = FIRST_DAY;
    let mut year = 2000;
    loop {
        let next = jan + 365 + i32::from(leap(year));
        if minute < next * DAY { break; }
        year += 1;
        jan = next;
    }
    let sunday = |month, day| sunday_on_or_after(jan, year, month, day);
    match rules {
        Rules::Us => {
            // 02:00 wall time: standard at onset, daylight at end.
            let (start, end) = if year < 2007 { (sunday(4, 1), sunday(10, 25)) }
                               else { (sunday(3, 8), sunday(11, 1)) };
            let interval = (start + 120 - standard)..(end + 60 - standard);
            60 * i32::from(interval.contains(&minute))
        }
        Rules::Eu => {
            let interval = (sunday(3, 25) + 60)..(sunday(10, 25) + 60);
            60 * i32::from(interval.contains(&minute))
        }
        Rules::Sydney | Rules::LordHowe => {
            // AN uses 02:00 standard time. LH uses 02:00 wall time and
            // saves only 30 minutes. Southern summer spans the new year.
            let end = if year == 2006 || year >= 2008 { sunday(4, 1) }
                      else { sunday(3, 25) };
            let start = match year {
                2000 => sunday(8, 25),
                2001..=2007 => sunday(10, 25),
                _ => sunday(10, 1),
            };
            let (amount, before_end) = if matches!(rules, Rules::LordHowe) {
                (30, standard + 30)
            } else { (60, standard) };
            amount * i32::from(minute < end + 120 - before_end || minute >= start + 120 - standard)
        }
        Rules::Fixed => 0,
    }
}

#[no_mangle]
pub extern "C" fn os_time_zone_v1(utc_ns: u64, name: Name) -> Offset {
    let fail = |status| Offset { status, offset_minutes: 0, is_dst: 0 };
    let Some((standard, rules)) = lookup(&name) else { return fail(INVALID); };
    if utc_ns == u64::MAX { return fail(UNAVAILABLE); }
    let minutes = utc_ns / 60_000_000_000;
    if !((FIRST_DAY * DAY) as u64..(END_DAY * DAY) as u64).contains(&minutes) {
        return fail(RANGE);
    }
    let add = saving(minutes as i32, standard, rules);
    Offset { status: OK, offset_minutes: standard + add, is_dst: u32::from(add != 0) }
}

#[repr(C)]
pub struct Local {
    year: u32,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    second: u32,
    nanosecond: u32,
}

#[repr(C)]
#[derive(Default)]
pub struct Matches {
    status: u32,
    count: u32,
    first_utc_ns: u64,
    second_utc_ns: u64,
}

const _: () = assert!(size_of::<Local>() == 28 && size_of::<Matches>() == 24);
const GAP: u32 = 4;

#[no_mangle]
pub extern "C" fn os_time_zone_resolve_v1(local: Local, name: Name) -> Matches {
    let fail = |status| Matches { status, ..Matches::default() };
    let Some((standard, rules)) = lookup(&name) else { return fail(INVALID); };
    if local.year == 0 || local.day == 0 || local.day > month_days(local.year, local.month)
        || local.hour >= 24 || local.minute >= 60 || local.second >= 60
        || local.nanosecond >= 1_000_000_000 {
        return fail(INVALID);
    }
    // UTC endpoints can cross a local year boundary in either direction.
    if !(1999..=2100).contains(&local.year) { return fail(RANGE); }
    let mut day = FIRST_DAY - 365 + local.day as i32 - 1; // 1999 was not leap.
    for year in 1999..local.year { day += 365 + i32::from(leap(year)); }
    for month in 1..local.month { day += month_days(local.year, month) as i32; }
    let base = day * DAY + local.hour as i32 * 60 + local.minute as i32 - standard;
    let start = FIRST_DAY * DAY;
    let end = END_DAY * DAY;
    // Try the larger saving first so a fold is always in UTC order.
    let mut add = match rules { Rules::Fixed => 0, Rules::LordHowe => 30, _ => 60 };
    let mut out = Matches::default();
    loop {
        let utc = base - add;
        if (start..end).contains(&utc) && saving(utc, standard, rules) == add {
            let ns = (utc as u64 * 60 + u64::from(local.second)) * 1_000_000_000
                + u64::from(local.nanosecond);
            if out.count == 0 { out.first_utc_ns = ns; } else { out.second_utc_ns = ns; }
            out.count += 1;
        }
        if add == 0 { break; }
        add = 0;
    }
    if out.count == 0 {
        // Use actual offsets at the UTC endpoints: January can be daylight time.
        let first = start + saving(start, standard, rules);
        let limit = end + saving(end - 1, standard, rules);
        return fail(if (first..limit).contains(&base) { GAP } else { RANGE });
    }
    out
}
