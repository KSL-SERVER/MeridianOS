//! D-028 entry for /sbin/logind. No credential bytes on these channels.
#![no_std]
#![deny(unsafe_op_in_unsafe_fn)]

#[allow(dead_code)]
#[path = "../../../sdk/rust/native_v1.rs"]
mod native;
#[allow(dead_code)]
#[path = "../../../sdk/rust/start_data_v1.rs"]
mod start;

use core::mem::{offset_of, size_of};
use core::num::NonZeroU32;
use logind::bootstrap_v1::{Handoff, BYTES};
#[cfg(not(os_installed_verifier))]
use logind::{Event, Service};
use native::{Call, Entry, Handles, Reply};

const STOPPED: u32 = 0;
const BAD_ENTRY: u32 = 1;
const ABI: u32 = 2;
const IDENTITY: u32 = 3;
const CHANNELS: u32 = 4;
const PROVIDER: u32 = 5;
const CLOCK: u32 = 6;
const FAILED: u32 = 8;
const CONTROL: u32 = 9;
const CANCELLED: u32 = 10;
const CLEANUP: u32 = 12;

const _: () = {
    assert!(BAD_ENTRY == 1 && native::TAG | native::EXIT as u64 == 0x4d52_0001_0000_0003);
    assert!(offset_of!(Entry, bytes) == 8 && offset_of!(Reply, value) == 8);
    assert!(offset_of!(Call, a) == 8 && offset_of!(Call, b) == 16 && offset_of!(Call, c) == 24);
    assert!(native::IPC_BYTES == 64);
};

extern "C" {
    fn mrd_logind_call_v1(request: *const Call) -> Reply;
}

fn call(op: u32, handle: u64, address: u64, bytes: u64, deadline: u64) -> Reply {
    let request = Call::new(op, handle, address, bytes, deadline);
    // SAFETY: synchronous SysV adapter. Any transfer borrows a live span
    // for this call only. No kernel pointer or token is returned.
    unsafe { mrd_logind_call_v1(&request) }
}

fn channels(h: Handles) -> bool {
    // init may share stdout with stderr, never with stdin or IPC.
    h.input != 0 && h.output != 0 && h.error != 0 && h.send != 0 && h.recv != 0
        && h.input != h.output && h.input != h.error && h.send != h.recv
        && ![h.input, h.output, h.error].contains(&h.send)
        && ![h.input, h.output, h.error].contains(&h.recv)
}

fn report(error: u64, mut text: &[u8]) {
    // Only fixed diagnostics. No input, environment, handles or control bytes.
    while !text.is_empty() {
        let n = text.len().min(native::IO_BYTES as usize);
        let r = call(native::WRITE, error, text.as_ptr() as u64, n as u64, 0);
        if r.status != 0 || r.value == 0 || r.value > n as u64 {
            break;
        }
        let Some(tail) = text.get(r.value as usize..) else { break };
        text = tail;
    }
}

fn control(recv: u64, end: u64) -> Result<bool, u32> {
    let mut data = [0; native::IPC_BYTES as usize];
    let r = call(native::RECV, recv, data.as_mut_ptr() as u64, data.len() as u64, end);
    match (r.status, r.value) {
        (0, 7) if &data[..7] == b"stop-v1" => Ok(true),
        (s, 0) if s == native::AGAIN as u64 && end == 0 => Ok(false),
        (s, 0) if s == native::TIMEOUT as u64 && end != 0 => Ok(false),
        (s, 0) if s == native::CANCELLED as u64 => Err(CANCELLED),
        _ => Err(CONTROL),
    }
}

fn ticks(floor: u64, span: u64) -> Result<u64, u32> {
    let r = call(native::TICKS, 0, 0, 0, 0);
    if r.status != 0 || r.value < floor || r.value >= native::FOREVER - span {
        return Err(CLOCK);
    }
    Ok(r.value)
}

// A one-shot, non-secret role-5 loan, not a credential or a terminal
// capability. The kernel authenticates the caller and can shorten our
// deadline to init's original receive deadline. Only AGAIN is retryable.
fn bootstrap(entry: &Entry, first: u64) -> Result<(Handoff, u64), u32> {
    let hz = NonZeroU32::new(entry.tick_hz).ok_or(CLOCK)?;
    let end = first.checked_add(u64::from(hz.get()) * 5)
        .filter(|&t| t != native::FOREVER).ok_or(CLOCK)?;
    let mut floor = first;
    loop {
        let mut frame = [0u8; BYTES];
        let reply = call(native::READ, entry.handles.input, frame.as_mut_ptr() as u64,
                         BYTES as u64, end);
        match (reply.status, reply.value) {
            (0, n) if n == BYTES as u64 => {
                let handoff = Handoff::decode(&frame, hz).map_err(|_| FAILED)?;
                if control(entry.handles.recv, 0)? { return Err(CANCELLED); }
                if ticks(floor, 0)? >= end { return Err(CLOCK); }
                #[cfg(os_installed_verifier)]
                command(entry, end, b"auth-v1\0")?;
                return Ok((handoff,end));
            }
            (s, 0) if s == native::AGAIN as u64 => {
                // The child may run before init parks. A finite STOP
                // receive yields one tick; never spin or renew the loan.
                let now = ticks(floor, 1)?;
                if now >= end { return Err(CLOCK); }
                if control(entry.handles.recv, now + 1)? { return Err(CANCELLED); }
                floor = ticks(now + 1, 0)?;
                if floor >= end { return Err(CLOCK); }
            }
            (s, 0) if s == native::TIMEOUT as u64 => return Err(CLOCK),
            (s, 0) if s == native::CANCELLED as u64 => return Err(CANCELLED),
            (s, 0) if s != 0 && s <= native::RETRY as u64 => return Err(PROVIDER),
            _ => return Err(FAILED),
        }
    }
}

// One private command to the assigned kernel endpoint, never stdout
// text or a control message. No bearer, handle or challenge in the ACK.
// A missing/partial/ambiguous reply consumes this attempt. No retries.
#[cfg(os_installed_verifier)]
fn command(entry: &Entry, end: u64, command: &[u8; 8]) -> Result<(), u32> {
    let reply = call(native::WRITE, entry.handles.output, command.as_ptr() as u64, 8, end);
    match (reply.status, reply.value) {
        (0, 8) => Ok(()),
        (s, 0) if s == native::TIMEOUT as u64 => Err(CLOCK),
        (s, 0) if s == native::CANCELLED as u64 => Err(CANCELLED),
        (s, 0) if s != 0 && s <= native::RETRY as u64 => Err(PROVIDER),
        _ => Err(FAILED),
    }
}

fn run(entry: &Entry, operations: u64) -> Result<(), u32> {
    let recv = entry.handles.recv;
    if control(recv, 0)? {
        return Err(CANCELLED);
    }
    let floor = ticks(0, u64::from(entry.tick_hz) * 30)?;

    // No read on an ordinary PTY/child or without the private offer.
    // Operation bits alone never prove service identity or authorization.
    if operations & bit(native::READ) == 0 ||
        operations & (bit(native::CLOSE) | bit(native::SPAWN) | bit(native::WAIT)) != 0 ||
        entry.handles.output == entry.handles.error {
        return Err(PROVIDER);
    }
    let (handoff, _end) = bootstrap(entry, floor)?;
    #[cfg(os_installed_verifier)]
    { installed(entry,handoff,_end,floor,operations) }

    // No runtime is available in the basic deployment.
    #[cfg(not(os_installed_verifier))]
    {
        let mut floor = floor;
        let mut service = match Service::open_installed(None, handoff.binding().tick_hz.get()) {
            Ok(service) => service,
            Err(_) => {
                return Err(PROVIDER);
            }
        };
        let mut pending = false;
        let result = loop {
            match service.poll() {
                Event::Stopped => return Ok(()),
                Event::Failed => return Err(FAILED),
                // Retry once after a finite park. If still unresolved, exit
                // explicitly for broker-side quarantine and supervisor takeover.
                Event::CleanupPending if pending => return Err(CLEANUP),
                Event::CleanupPending => pending = true,
                Event::Idle | Event::Checking | Event::Denied | Event::Active | Event::Ended => {
                    pending = false;
                }
            }
            // Single consumer: park on init's stop channel for at most one
            // tick between nonblocking polls. No second readiness notification.
            let now = match ticks(floor, 1) {
                Ok(t) => t,
                Err(code) => break Err(code),
            };
            floor = now + 1;
            match control(recv, floor) {
                Ok(false) => (),
                Ok(true) => break Ok(()),
                Err(code) => break Err(code),
            }
        };
        match service.stop() {
            Event::Stopped => result,
            Event::CleanupPending => Err(CLEANUP),
            _ => Err(FAILED),
        }
    }
}

// The dedicated deployment uses an opaque broker: even subject and
// challenge metadata remain in protected custody. No caller-selected
// binding, function pointer or bearer is accepted. A second INFO can
// advertise phase READ only after the one-shot startup READ was spent.
#[cfg(os_installed_verifier)]
fn installed(entry: &Entry, handoff: Handoff, end: u64, floor: u64,
             operations: u64) -> Result<(),u32> {
    let offer = call(native::INFO,0,0,0,0);
    if offer.status != 0 || offer.value != operations {
        command(entry,end,b"drop-v1\0").map_err(|_| CLEANUP)?;
        return Err(PROVIDER);
    }
    let h = entry.handles;
    if control(h.recv,0)? { return Err(CANCELLED); }
    let start = ticks(floor,0)?;
    if start >= end { return Err(CLOCK); }
    let ready = call(native::SEND,h.send,b"ready-v1".as_ptr() as u64,8,0);
    if (ready.status,ready.value) != (0,8) { return Err(PROVIDER); }

    let hz = u64::from(handoff.binding().tick_hz.get());
    let result = drive(entry,start,hz);
    // Include an outstanding prompt even if no request was captured.
    // Only explicit cleanup-pending replies may be retried, with a
    // single fixed end. Every request parks on the permanent console.
    let span = 5 * hz;
    let mut floor = ticks(start,span).map_err(|_| CLEANUP)?;
    let last = floor + span;
    // A wedged clock or perpetually busy owner must not pin teardown.
    for _ in 0..1024 {
        let r = call(native::WRITE,h.output,b"quit-v1\0".as_ptr() as u64,8,last);
        match (r.status,r.value) {
            (0,8) => return result,
            (s,0) if s == native::AGAIN as u64 => {
                floor = ticks(floor,0).map_err(|_| CLEANUP)?;
                if floor >= last { return Err(CLEANUP); }
            }
            _ => return Err(CLEANUP),
        }
    }
    Err(CLEANUP)
}

#[cfg(os_installed_verifier)]
fn drive(entry: &Entry, mut floor: u64, hz: u64) -> Result<(),u32> {
    let h = entry.handles;
    loop {
        if control(h.recv,0)? { return Ok(()); }
        let now = ticks(floor,30*hz)?;
        let end = now + 30*hz;
        let mut event = [0u8;8];
        let r = call(native::READ,h.input,event.as_mut_ptr() as u64,8,end);
        match (r.status,r.value,event) {
            // No service input until actual supervisor delivery.
            (s,0,_) if s == native::AGAIN as u64 => (),
            (0,8,[1,1,0,0,0,0,0,0]) => (),
            (0,8,[1,2,0,0,0,0,0,0]) => {
                // An observed check is not an authorization. Request
                // separate redemption on the original guarded endpoint.
                if control(h.recv,0)? { return Ok(()); }
                if ticks(now,0)? >= end { return Err(CLOCK); }
                command(entry,end,b"join-v1\0")?;
            }
            _ => return Err(FAILED),
        }
        floor = ticks(now,1)? + 1;
        if control(h.recv,floor)? { return Ok(()); }
    }
}

const fn bit(op: u32) -> u64 {
    1u64 << op
}

fn dispatch(entry: &Entry) -> u32 {
    let info = call(native::INFO, 0, 0, 0, 0);
    let base = bit(native::INFO) | bit(native::PID) | bit(native::TICKS) | bit(native::EXIT);
    if info.status != 0 || info.value & base != base
        || (info.value & bit(native::SPAWN) != 0 && info.value & bit(native::WAIT) == 0)
    {
        return ABI;
    }
    let pid = call(native::PID, 0, 0, 0, 0);
    if pid.status != 0 || pid.value != entry.pid {
        return IDENTITY;
    }
    let h = entry.handles;
    if !channels(h) {
        if info.value & bit(native::WRITE) != 0 && h.error != 0
            && ![h.input, h.send, h.recv].contains(&h.error)
        {
            report(h.error, b"logind: missing or conflicting service channels\n");
        }
        return CHANNELS;
    }
    let required = bit(native::WRITE) | bit(native::SEND) | bit(native::RECV);
    let code = if info.value & required != required {
        ABI
    } else {
        match run(entry, info.value) {
            Ok(()) => return STOPPED,
            Err(code) => code,
        }
    };
    if info.value & bit(native::WRITE) != 0 {
        let reason: &[u8] = match code {
            ABI => b"logind: required native operations unavailable\n",
            PROVIDER => b"logind: trusted installed login, secure terminal, credential store or session broker unavailable\n",
            CLOCK => b"logind: no finite monotonic deadline\n",
            CONTROL => b"logind: supervisor channel failure\n",
            CANCELLED => b"logind: cancelled\n",
            CLEANUP => b"logind: cleanup unconfirmed; supervisor takeover required\n",
            _ => b"logind: service failure\n",
        };
        report(h.error, reason);
    }
    code
}

/// # Safety
/// The private process entry supplies one stable, complete readable record
/// and exits immediately on return. No private pointers exist in this ABI.
#[no_mangle]
pub unsafe extern "C" fn mrd_logind_v1(record: *const Entry, bytes: u32, reserved: usize) -> u32 {
    let header = size_of::<Entry>();
    if reserved != 0 || record.is_null() || record as usize & 15 != 0 || (bytes as usize) < header
        || (record as usize).checked_add(bytes as usize).is_none()
    {
        return BAD_ENTRY;
    }
    // SAFETY: caller guarantees readable storage. Check the total before
    // borrowing the following byte block, even on a malformed record.
    let entry = unsafe { &*record };
    if !entry.valid(bytes) {
        return BAD_ENTRY;
    }
    let n = bytes as usize - header;
    let data = unsafe { record.cast::<u8>().add(header) };
    let arg = unsafe { start::meridian_start_arg_v1(data, n, 0) };
    let command = b"/sbin/logind";
    if arg.status != start::START_OK_V1 || arg.argc != 1 || arg.envc != 0
        || arg.length as usize != command.len()
    {
        return BAD_ENTRY;
    }
    let block = unsafe { core::slice::from_raw_parts(data, n) };
    if block.get(arg.offset as usize..) != Some(command.as_slice()) {
        return BAD_ENTRY;
    }
    dispatch(entry)
}
