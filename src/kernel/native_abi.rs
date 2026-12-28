#![no_std]

// D-028: pure codecs for ordinary processes, not the private early sample.
// No global state, privileged entry, handle lookup or user address access.
use core::{mem::size_of, ptr, slice};

mod native_values;
pub use native_values::{wire, Binding, Plan, Prepared};
use wire::*;

const FROM_USER: u32 = 1;
const TO_USER: u32 = 2;

fn span(address: u64, bytes: u64) -> Result<(), u32> {
    if address == 0 || address.checked_add(bytes).is_none() { Err(RANGE) } else { Ok(()) }
}

fn decode(call: Call) -> Result<Plan, u32> {
    let Call { selector, a, b, c, d } = call;
    if selector >> 32 != TAG >> 32 { return Err(VERSION); }
    let op = selector as u32;
    let mut plan = Plan { operation: op, subject: a, ..Plan::default() };
    match op {
        INFO | PID | TICKS => {
            if a | b | c | d != 0 { return Err(INVALID); }
        }
        #[cfg(os_installed_monotonic)]
        MONOTONIC_NS => {
            if !matches!(a, MONOTONIC_NOW | MONOTONIC_PERIOD_CEIL) || b | c | d != 0 {
                return Err(INVALID);
            }
        }
        #[cfg(os_installed_hostname)]
        HOSTNAME => {
            if a >= (HOSTNAME_BYTES / 8) as u64 || b | c | d != 0 { return Err(INVALID); }
        }
        EXIT => {
            if a > u32::MAX as u64 || b | c | d != 0 { return Err(INVALID); }
        }
        #[cfg(os_installed_sleep)]
        SLEEP_UNTIL => {
            if a == FOREVER || b | c | d != 0 { return Err(INVALID); }
            plan.deadline = a;
            plan.subject = 0;
        }
        WAIT => {
            if a == 0 || c | d != 0 { return Err(INVALID); }
            plan.deadline = b;
        }
        CLOSE => {
            if b | c | d != 0 { return Err(INVALID); }
            if a == 0 { return Err(HANDLE); }
        }
        SPAWN => {
            if a == 0 { return Err(HANDLE); }
            if !(START_MIN as u64..=START_MAX as u64).contains(&c) { return Err(INVALID); }
            span(b, c)?;
            span(d, size_of::<Handles>() as u64)?;
            plan.address = b;
            plan.bytes = c as u32;
            plan.direction = FROM_USER;
            plan.inherit = d;
        }
        READ | WRITE | SEND | RECV => {
            if a == 0 { return Err(HANDLE); }
            let limit = if op == READ || op == WRITE { IO_BYTES } else { IPC_BYTES };
            if c == 0 || c > u64::from(limit) || (op == RECV && c != u64::from(limit)) {
                return Err(INVALID);
            }
            span(b, c)?;
            plan.address = b;
            plan.bytes = c as u32;
            plan.deadline = d;
            plan.direction = if op == READ || op == RECV { TO_USER } else { FROM_USER };
        }
        _ => return Err(UNKNOWN),
    }
    Ok(plan)
}

#[no_mangle]
pub extern "C" fn os_native_decode_v1(call: Call) -> Plan {
    decode(call).unwrap_or_else(|status| Plan { status, ..Plan::default() })
}

#[no_mangle]
pub extern "C" fn os_native_reply_valid_v1(call: Call, reply: Reply) -> bool {
    let plan = match decode(call) {
        Ok(plan) => plan,
        Err(status) => return reply.status == status as u64 && reply.value == 0,
    };
    if reply.status != 0 { return reply.status <= RETRY as u64 && reply.value == 0; }
    let value = reply.value;
    match plan.operation {
        // All implementations have INFO, PID, TICKS and EXIT. Ignore
        // unknown feature bits; SPAWN is not usable without WAIT.
        INFO => value & 15 == 15 && (value & (1 << SPAWN) == 0 || value & (1 << WAIT) != 0),
        PID | SPAWN => value != 0,
        TICKS => true,
        #[cfg(os_installed_monotonic)]
        MONOTONIC_NS => reply.unpack_monotonic_ns(call.a).is_some(),
        #[cfg(os_installed_hostname)]
        HOSTNAME => native_values::hostname_bytes(&value.to_le_bytes(), call.a == 0,
                                                  call.a == (HOSTNAME_BYTES / 8 - 1) as u64),
        WAIT => reply.unpack_wait().is_some(),
        CLOSE => value == 0,
        #[cfg(os_installed_sleep)]
        SLEEP_UNTIL => value == 0,
        READ => value <= call.c, // zero denotes EOF
        WRITE | RECV => (1..=call.c).contains(&value),
        SEND => value == call.c,
        _ => false, // successful EXIT never returns
    }
}

fn take16(input: &mut &[u8]) -> Option<u16> {
    let (word, rest) = input.split_first_chunk::<2>()?;
    *input = rest;
    Some(u16::from_le_bytes(*word))
}

// Independent validation of the SDK byte format on a kernel snapshot.
// Lexicographic comparison by bytes without a hosted memcmp dependency.
fn follows(previous: &[u8], name: &[u8]) -> bool {
    for (a, b) in previous.iter().zip(name) {
        if a != b { return a < b; }
    }
    previous.len() < name.len()
}

fn counts(mut data: &[u8]) -> Result<(u32, u32), u32> {
    let length = data.len();
    if take16(&mut data) != Some(1) { return Err(VERSION); }
    if take16(&mut data) != Some(length as u16) { return Err(INVALID); }
    let argc = take16(&mut data).ok_or(INVALID)?;
    let envc = take16(&mut data).ok_or(INVALID)?;
    if !(1..=64).contains(&argc) || envc > 64 { return Err(INVALID); }
    let mut previous = &[][..];
    for i in 0..argc + envc {
        let n = take16(&mut data).ok_or(INVALID)? as usize;
        let (record, rest) = data.split_at_checked(n).ok_or(INVALID)?;
        data = rest;
        if (i == 0 && n == 0) || record.iter().any(|&b| b == 0) { return Err(INVALID); }
        if i < argc { continue; }
        let end = record.iter().position(|&b| b == b'=').ok_or(INVALID)?;
        let name = record.get(..end).ok_or(INVALID)?;
        if !(1..=64).contains(&end) || !follows(previous, name) { return Err(INVALID); }
        for (j, &b) in name.iter().enumerate() {
            if b != b'_' && !b.is_ascii_alphabetic() && !(j != 0 && b.is_ascii_digit()) {
                return Err(INVALID);
            }
        }
        previous = name;
    }
    if !data.is_empty() { return Err(INVALID); }
    Ok((argc.into(), envc.into()))
}

/// # Safety
/// start and out are stable, disjoint kernel buffers, never user addresses.
/// The trusted caller issues the binding and owns both spans for this call.
#[no_mangle]
pub unsafe extern "C" fn os_native_prepare_v1(binding: Binding, start: *const u8,
                                              bytes: u32, out: *mut u8, capacity: u32) -> Prepared {
    let fail = |status| Prepared { status, ..Prepared::default() };
    if binding.pid == 0 || binding.tick_hz == 0 || binding.reserved != 0 ||
       !(START_MIN..=START_MAX).contains(&bytes) {
        return fail(INVALID);
    }
    let total = size_of::<Entry>() + bytes as usize;
    if (capacity as usize) < total { return fail(LIMIT); }
    let (Some(src_end), Some(dst_end)) = ((start as usize).checked_add(bytes as usize),
                                         (out as usize).checked_add(total)) else { return fail(RANGE); };
    if start.is_null() || out.is_null() || ((start as usize) < dst_end && (out as usize) < src_end) {
        return fail(RANGE);
    }
    let (argc, envc) = match counts(slice::from_raw_parts(start, bytes as usize)) {
        Ok(counts) => counts,
        Err(status) => return fail(status),
    };
    // All validation precedes the first store. No implicit padding in Entry.
    let h = binding.handles;
    let entry = Entry {
        tag: TAG.to_le(), bytes: (total as u32).to_le(), tick_hz: binding.tick_hz.to_le(),
        pid: binding.pid.to_le(),
        handles: Handles {
            input: h.input.to_le(), output: h.output.to_le(), error: h.error.to_le(),
            send: h.send.to_le(), recv: h.recv.to_le(),
        },
    };
    ptr::write_unaligned(out.cast::<Entry>(), entry);
    ptr::copy_nonoverlapping(start, out.add(size_of::<Entry>()), bytes as usize);
    Prepared { status: OK, bytes: total as u32, argc, envc }
}
