// D-028 mapped stream transfer. Like IPC, one guarded, nonblocking attempt.
// Never retain a map, table, pointer borrow or reservation while parked.
use super::{Access, Buffer, COPY_BYTES, Handle, guarded, os_panic, os_thread_can_park_v1};
use super::native_stream as pty;
use super::native_delivery::{self as delivery, Receipt, BAD_LEASE, BAD_BUFFER, DELIVERED, NOT_READY, TRANSPORT};

const _: () = assert!(pty::BYTES == delivery::BYTES && pty::BYTES <= COPY_BYTES);

/// # Safety
/// Only the process ledger after current session and local direction checks.
/// The supervisor owns the live v1 module reference, owner and PTY pair.
/// The caller holds exactly one guard through this attempt. Neither PTY
/// operation can block, enter the manager or dispatch a worker.
#[no_mangle]
pub unsafe extern "C" fn os_user_space_native_stream_v1(
    handle: Handle, task: u64, x: pty::Transfer,
) -> Receipt {
    let err = |status| Receipt { status, bytes: 0 };
    let ok = |bytes| Receipt { status: DELIVERED, bytes };
    if task == 0 || !os_thread_can_park_v1() || x.api.is_null() || x.owner.is_null() ||
        x.slave.side != 2 || x.slave.reserved != 0 || x.writing > 1 {
        return err(BAD_LEASE);
    }
    let n = x.bytes as usize;
    if !(1..=COPY_BYTES).contains(&n) { return err(BAD_BUFFER); }
    // Validate the entire requested range even though the provider may
    // commit a short prefix. The lease is sealed before task publication.
    let span = match guarded(|s| {
        let slot = s.find(handle, Access::Current(task)).map_err(|_| BAD_LEASE)?;
        #[cfg(os_installed_output)]
        if slot.home_output { return Err(BAD_LEASE); }
        let lease = slot.streams;
        if !lease.valid() || lease.session != x.session || lease.generation != x.slave.generation ||
            lease.writing(x.local) != Some(x.writing != 0) { return Err(BAD_LEASE); }
        slot.map.copy_span(x.address, n, x.writing == 0).map_err(|_| BAD_BUFFER)
    }) {
        Ok(span) => span,
        Err(status) => return err(status),
    };
    let api = &*x.api;
    let limit = x.bytes.min(pty::BYTES as u32);
    if x.writing != 0 {
        let Some(write) = api.write else { return err(TRANSPORT); };
        let mut buffer = Buffer { data: [0; COPY_BYTES] };
        span.read_into(&mut buffer);
        let mut data = pty::Data { data: [0; pty::BYTES] };
        core::ptr::copy_nonoverlapping(buffer.data.as_ptr(), data.data.as_mut_ptr(), limit as usize);
        // PTY writes are all-or-nothing. If part of the ring is free,
        // return one byte rather than blocking for a full transfer.
        let mut status = write(x.owner, x.slave, limit, data);
        let mut sent = limit;
        if status == pty::FULL && limit > 1 {
            let mut one = pty::Data { data: [0; pty::BYTES] };
            one.data[0] = buffer.data[0];
            sent = 1;
            status = write(x.owner, x.slave, sent, one);
        }
        return match status {
            pty::OK => ok(sent),
            pty::FULL => err(NOT_READY),
            pty::CLOSED => err(pty::HANGUP),
            _ => err(TRANSPORT),
        };
    }
    let Some(read) = api.read else { return err(TRANSPORT); };
    let r = read(x.owner, x.slave, limit);
    match r.status {
        pty::OK => {
            if r.bytes == 0 || r.bytes > limit { os_panic(c"PTY stream result".as_ptr()); }
            // Once dequeued there is no recoverable failure, allocation,
            // second translation or reentry. Keep the destination tail.
            span.write_message(&r.payload.data, r.bytes as usize);
            ok(r.bytes)
        }
        pty::EMPTY => err(NOT_READY),
        pty::EOF => ok(0),
        _ => err(TRANSPORT),
    }
}

// Only the fixed role-1 scheduler reservation from a post-login handoff.
// A generic stream, service or diagnostic preparation cannot activate it.
#[cfg(os_installed_init)]
#[no_mangle]
pub unsafe extern "C" fn os_user_space_shell_seal_v1(
    handle: Handle, owner: *const core::ffi::c_void, reaper: *const core::ffi::c_void,
    task: u64, streams: pty::Lease,
) -> bool {
    extern "C" {
        fn os_scheduler_installed_reserved_v1(task: u64, handle: Handle, role: u32) -> bool;
    }
    let sealed = Handle { owner, token: handle.token };
    if !streams.valid() || streams.local.contains(&0) ||
        owner.is_null() || owner == handle.owner || reaper.is_null() || reaper == owner ||
        reaper == handle.owner || !os_thread_can_park_v1() ||
        !os_scheduler_installed_reserved_v1(task, sealed, 1) { return false; }
    let Ok(slot) = (&mut *super::BSP.0.get()).find(handle, Access::Staging) else { return false; };
    #[cfg(os_installed_command_ipc)]
    if slot.channel != delivery::Lease::NONE && (!slot.channel.valid() ||
        slot.channel.side != delivery::RECV || streams.local.contains(&slot.channel.local)) {
        return false;
    }
    slot.handle = sealed;
    slot.task = task;
    slot.reaper = reaper;
    slot.admitted = true;
    slot.installed = 1;
    slot.streams = streams;
    true
}

#[cfg(os_installed_init)]
#[no_mangle]
pub unsafe extern "C" fn os_user_space_shell_live_v1(
    handle: Handle, task: u64, session: u64, pty: u64,
) -> bool {
    if !os_thread_can_park_v1() || task == 0 || session == 0 || pty == 0 { return false; }
    let s = &*super::BSP.0.get();
    s.active == super::NONE && s.slots.iter().any(|slot| slot.handle == handle &&
        slot.task == task && slot.installed == 1 && slot.admitted &&
        slot.streams.session == session && slot.streams.generation == pty && slot.map.intact())
}

// At the single synchronous publication point, compare all three
// original directions against the sealed copy. Later CLOSEs intentionally
// modify only the member's usable subset, never this immutable record.
#[cfg(os_installed_verifier)]
#[no_mangle]
unsafe extern "C" fn os_user_space_shell_streams_v1(
    handle: Handle, task: u64, streams: pty::Lease,
) -> bool {
    if !os_thread_can_park_v1() || task == 0 || !streams.valid() ||
        streams.local.contains(&0) { return false; }
    let s = &*super::BSP.0.get();
    s.active == super::NONE && s.slots.iter().any(|slot| slot.handle == handle &&
        slot.task == task && slot.installed == 1 && slot.admitted &&
        slot.streams.session == streams.session && slot.streams.generation == streams.generation &&
        slot.streams.local == streams.local)
}

// Only the foreground program's independently reserved native task. No
// MRDSYS role, generic prepared context, stdin or service data.
// A staged command mailbox, if present, is send-only and never HOME.
#[cfg(os_installed_command)]
#[no_mangle]
pub unsafe extern "C" fn os_user_space_command_seal_v1(
    parent: Handle, leader: u64, output: u64, handle: Handle, owner: *const core::ffi::c_void,
    reaper: *const core::ffi::c_void, task: u64, streams: pty::Lease,
) -> bool {
    seal_command(parent, leader, output, handle, owner, reaper, task, streams, false)
}

#[cfg(os_installed_output)]
#[no_mangle]
pub unsafe extern "C" fn os_user_space_home_command_seal_v1(
    parent: Handle, leader: u64, output: u64, handle: Handle, owner: *const core::ffi::c_void,
    reaper: *const core::ffi::c_void, task: u64, streams: pty::Lease,
) -> bool {
    seal_command(parent, leader, output, handle, owner, reaper, task, streams, true)
}

#[cfg(os_installed_command)]
unsafe fn seal_command(
    parent: Handle, leader: u64, output: u64, handle: Handle, owner: *const core::ffi::c_void,
    reaper: *const core::ffi::c_void, task: u64, streams: pty::Lease, _home: bool,
) -> bool {
    extern "C" {
        fn os_scheduler_command_reserved_v1(leader: u64, task: u64, handle: Handle) -> bool;
    }
    let sealed = Handle { owner, token: handle.token };
    if !streams.valid() || streams.local[0] | streams.local[2] != 0 ||
        owner.is_null() || owner == handle.owner || reaper.is_null() || reaper == owner ||
        reaper == handle.owner || !os_thread_can_park_v1() ||
        !os_scheduler_command_reserved_v1(leader, task, sealed) { return false; }
    let store = &mut *super::BSP.0.get();
    let Ok(shell) = store.find(parent, Access::Current(leader)) else { return false; };
    if !shell.admitted || shell.installed != 1 || !shell.streams.valid() ||
        shell.streams.session != streams.session || shell.streams.generation != streams.generation ||
        output == 0 || shell.streams.local[1] != output ||
        shell.streams.local.contains(&streams.local[1]) { return false; }
    let Ok(slot) = store.find(handle, Access::Staging) else { return false; };
    #[cfg(os_installed_command_ipc)]
    if slot.channel != delivery::Lease::NONE && (_home || !slot.channel.valid() ||
        slot.channel.side != delivery::SEND || streams.local.contains(&slot.channel.local)) {
        return false;
    }
    slot.handle = sealed;
    slot.task = task;
    slot.reaper = reaper;
    slot.admitted = true;
    slot.streams = streams;
    #[cfg(os_installed_output)]
    { slot.home_output = _home; }
    true
}

// An active program is an admitted non-role mapping with exactly the
// original write-only lease. A closed local direction stays closed in the
// process ledger; this check does not restore it.
#[cfg(os_installed_command)]
#[no_mangle]
pub unsafe extern "C" fn os_user_space_command_live_v1(
    handle: Handle, task: u64, streams: pty::Lease,
) -> bool {
    if !os_thread_can_park_v1() || task == 0 { return false; }
    let Ok(slot) = (&mut *super::BSP.0.get()).find(handle, Access::Current(task))
        else { return false; };
    let [i, o, e] = slot.streams.local;
    slot.admitted && slot.installed == 0 && slot.streams.valid() &&
        slot.streams.session == streams.session && slot.streams.generation == streams.generation &&
        i | e | streams.local[0] | streams.local[2] == 0 &&
        (streams.local[1] == 0 || streams.local[1] == o)
}

// Deliver one private MHO1 receipt, never a general current-space copy.
// Only the sealed shell at this exact session and PTY generation. Check
// the entire declared destination, copy 24 bytes, preserve its tail.
#[cfg(os_installed_output)]
#[no_mangle]
pub unsafe extern "C" fn os_user_space_shell_reply_v1(
    handle: Handle, task: u64, session: u64, pty: u64, address: u64, reply: *const [u8; 24],
) -> bool {
    let Some(reply) = reply.as_ref() else { return false; };
    if task == 0 || !os_thread_can_park_v1() { return false; }
    let Ok(span) = guarded(|s| {
        let slot = s.find(handle, Access::Current(task))?;
        if !slot.admitted || slot.installed != 1 || !slot.streams.valid() ||
            slot.streams.session != session || slot.streams.generation != pty {
            return Err(BAD_LEASE);
        }
        slot.map.copy_span(address, 64, true)
    }) else { return false; };
    let mut data = [0; 64];
    for (dst, src) in data.iter_mut().zip(reply) { *dst = *src; }
    span.write_message(&data, 24);
    true
}

// A staging lease is neither execution admission nor a transport
// credential. The existing shell/command seal remains mandatory. Only
// the corresponding unpublished reservation may stage its own direction.
// Destruction on any later failure also clears this lease.
#[cfg(os_installed_command_ipc)]
#[no_mangle]
pub unsafe extern "C" fn os_user_space_command_stage_ipc_v1(
    stage: Handle, owner: *const core::ffi::c_void, task: u64, leader: u64, lease: delivery::Lease,
) -> bool {
    extern "C" {
        fn os_scheduler_installed_reserved_v1(task: u64, handle: Handle, role: u32) -> bool;
        fn os_scheduler_command_reserved_v1(leader: u64, task: u64, handle: Handle) -> bool;
    }
    if !lease.valid() || task == 0 || owner.is_null() || owner == stage.owner ||
        !os_thread_can_park_v1() { return false; }
    let sealed = Handle { owner, token: stage.token };
    let reserved = if leader == 0 {
        lease.side == delivery::RECV && os_scheduler_installed_reserved_v1(task, sealed, 1)
    } else {
        lease.side == delivery::SEND && os_scheduler_command_reserved_v1(leader, task, sealed)
    };
    if !reserved { return false; }
    let Ok(slot) = (&mut *super::BSP.0.get()).find(stage, Access::Staging) else { return false; };
    if slot.admitted || slot.installed != 0 || slot.channel != delivery::Lease::NONE ||
        !slot.streams.empty() { return false; }
    slot.channel = lease;
    true
}
