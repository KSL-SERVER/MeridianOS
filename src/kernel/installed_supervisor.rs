// Actual supervisor <-> init IPC and isolated service diagnostics.
// No routing to a maintenance terminal, credential channel or ordinary
// session. All request data are private, bounded kernel copies.
use super::*;

struct Principal(u64);
impl Drop for Principal {
    fn drop(&mut self) { retire(self.0); }
}
pub(super) struct Control { pipes: ipc::Pipes, manager: Principal }
impl Control {
    pub(super) fn open(init: u64) -> Option<Self> {
        let p = unsafe { crate::os_ipc_register_v1() };
        if p.status != OK { return None; }
        if p.token == 0 || p.reserved != 0 { invariant(); }
        let manager = Principal(p.token);
        Some(Self { pipes: ipc::Pipes::new(manager.0,init).ok()?, manager })
    }
    #[cfg(all(os_installed_login_files, os_native_streams))]
    pub(super) fn starting(&self) -> bool {
        self.pipes.ready.open_for_send() && self.pipes.stop.open_for_send()
    }
    #[cfg(os_installed_verifier)]
    pub(super) fn running(&self) -> bool {
        self.pipes.ready.delivered() && self.pipes.stop.open_for_send()
    }
    pub(super) fn connected(&self) -> bool {
        self.pipes.connected() && unsafe { os_ipc_installed_live_v1(self.manager.0) }
    }
}

#[repr(C)]
#[derive(Clone,Copy)]
pub struct RecordOut { role: u32, slot: u32, bytes: u32, reserved: u32, data: [u8;256] }
const EMPTY_OUT: RecordOut = RecordOut { role: 0, slot: 0, bytes: 0, reserved: 0, data: [0;256] };
const DEPTH: usize = 16;
const _: () = assert!(size_of::<RecordOut>() == 272);
pub(super) struct Output { records: [RecordOut;DEPTH], head: usize, count: usize }
impl Output {
    pub(super) const EMPTY: Self = Self { records: [EMPTY_OUT;DEPTH], head: 0, count: 0 };
    pub(super) fn clear(&mut self) {
        for r in &mut self.records { unsafe { ptr::write_volatile(r,EMPTY_OUT); } }
        self.head = 0;
        self.count = 0;
    }
    fn put(&mut self, role: u32, r: &Request) -> Answer {
        if self.count == DEPTH { return error(wire::AGAIN); }
        let index = (self.head+self.count)%DEPTH;
        self.records[index] = RecordOut { role, slot: r.slot, bytes: r.bytes, reserved: 0, data: r.data };
        self.count += 1;
        answer(r.bytes)
    }
    fn take(&mut self) -> RecordOut {
        if self.count == 0 { return EMPTY_OUT; }
        let Some(cell) = self.records.get_mut(self.head) else { invariant(); };
        let record = *cell;
        unsafe { ptr::write_volatile(cell,EMPTY_OUT); }
        self.head = (self.head+1)%DEPTH;
        self.count -= 1;
        record
    }
}

#[no_mangle]
pub extern "C" fn os_process_boot_output_v1() -> RecordOut {
    console(EMPTY_OUT, |b| {
        if b.current().is_none() { EMPTY_OUT } else { b.output.take() }
    })
}

fn error(status: u32) -> Answer { Answer { status: status.into(), value: 0, data: [0;64] } }
fn answer(bytes: u32) -> Answer { Answer { value: bytes.into(), ..error(OK) } }

fn check(r: &Request) -> Result<(),u32> {
    if r.reserved != 0 || !(1..=256).contains(&r.bytes) ||
       r.data.iter().skip(r.bytes as usize).any(|&b| b != 0) { return Err(DENIED); }
    if r.deadline != 0 && r.deadline != wire::FOREVER && unsafe { os_ticks() } >= r.deadline {
        return Err(wire::TIMEOUT);
    }
    Ok(())
}

pub(super) unsafe extern "C" fn write_child(request: *const Request) -> Answer {
    if request.is_null() || !request.is_aligned() { return error(DENIED); }
    let r = &*request;
    if r.op != wire::WRITE || r.slot != 2 { return error(DENIED); }
    access(error(DENIED), |b| {
        let Some(n) = b.jobs.iter().position(|j| j.is_some_and(|x| x.task.id == r.identity))
            else { return error(DENIED); };
        let Some(j) = b.job(n) else { return error(DENIED); };
        if !j.committed || j.grant.local.error != r.subject || !j.task.executing() {
            return error(DENIED);
        }
        if let Err(code) = check(r) { return error(code); }
        b.output.put(j.task.role,r)
    })
}

pub(super) unsafe extern "C" fn perform(request: *const Request) -> Answer {
    if request.is_null() || !request.is_aligned() { return error(DENIED); }
    let r = &*request;
    access(error(DENIED), |b| {
        let Some(g) = b.current() else { return error(DENIED); };
        if g.init.id != r.identity || !g.init.executing() ||
           g.slots.local.get(r.slot as usize) != Some(&r.subject) { return error(DENIED); }
        if let Err(code) = check(r) { return error(code); }
        match (r.op,r.slot) {
            (wire::WRITE,1|2) => b.output.put(4,r),
            (wire::SEND,3) if r.bytes == 8 && r.data[..8] == *b"ready-v1" => {
                // Dispatch also checked all three one-use ready receipts.
                if !b.job(2).is_some_and(|j| j.committed) { return error(DENIED); }
                let Some(g) = b.current() else { return error(DENIED); };
                match g.control.pipes.ready.send(8,*b"ready-v1") {
                    Ok(()) => answer(8), Err(code) => error(code),
                }
            }
            (wire::RECV,4) if r.bytes == 64 && r.data.iter().all(|&x| x == 0) => {
                let stop = &mut g.control.pipes.stop;
                if stop.delivered() { return error(CLOSED); }
                if !stop.queued() { return error(wire::AGAIN); }
                match stop.receive() {
                    Ok((n,data)) => {
                        let mut a = answer(n);
                        for (x,y) in a.data.iter_mut().zip(data) { *x = y; }
                        a
                    }
                    Err(code) => error(code),
                }
            }
            _ => error(DENIED),
        }
    })
}

pub(super) unsafe extern "C" fn poll(init: Identity, subject: u64, op: u32) -> u32 {
    if !os_scheduler_installed_console_v1() { return 2; }
    access(2, |b| {
        let Some(g) = b.current() else { return 2; };
        if g.init.id != init { return 2; }
        let h = &g.slots.local;
        match op {
            wire::RECV if subject == h[4] => u32::from(!g.control.pipes.stop.open_for_send()),
            wire::WRITE if subject == h[1] || subject == h[2] => u32::from(b.output.count < DEPTH),
            _ => 2,
        }
    })
}

fn supervise(stop: bool) -> u32 {
    let Some(mut guard) = Guard::enter() else { return ABSENT; };
    if !guard.supervisor { return ABSENT; }
    // Ask the real ledger *before* borrowing the issuer: it checks all
    // installed grants, which in turn need the live issuer callbacks.
    let proof = ready_login(guard.store());
    let (status, closing) = access((ABSENT,None), |b| {
        let Some(init) = b.group.as_ref().map(|g| g.init.id) else {
            return (b.status,None);
        };
        let status = b.status;
        let Some(g) = b.current() else {
            b.retire();
            return (REVOKED,Some(init));
        };
        if status == STOPPING { return (STOPPING,Some(init)); }
        let pipes = &mut g.control.pipes;
        if pipes.ready.open_for_send() { return (STARTING,None); }
        if !proof.is_some_and(|l| l.init == init &&
            l.input == g.slots.objects[0] && l.output == g.slots.objects[1] &&
            l.error == g.slots.objects[2]) ||
           (pipes.ready.queued() && pipes.ready.receive().is_err()) {
            b.retire();
            return (REVOKED,Some(init));
        }
        if stop {
            if pipes.stop.send(7,*b"stop-v1\0").is_err() {
                b.retire();
                return (REVOKED,Some(init));
            }
            b.status = STOPPING;
            (STOPPING,Some(init))
        } else {
            b.status = READY;
            (READY,None)
        }
    });
    // The issuer no longer owns the Book borrow. Close ordinary
    // admission in the same process guard, before init forwards STOP.
    if let Some(init) = closing {
        crate::process_init::children::close_login(guard.store(),init);
    }
    status
}

#[no_mangle]
pub extern "C" fn os_process_boot_supervise_v1() -> u32 { supervise(false) }

#[no_mangle]
pub extern "C" fn os_process_boot_stop_v1() -> bool {
    // Do not convert a repeat into a second successful request.
    console(false, |b| b.status == READY) && supervise(true) == STOPPING
}

// The first failed hold can mask an independent missing provider.
// Only static table-presence labels may leave the guard, never service
// output, an identity, a lease or any provider data. No readiness claim.
fn failed_tables(b: &Book) -> Option<&'static core::ffi::CStr> {
    if !b.frozen || !b.installed || !b.attempted || b.group.is_some() ||
        b.jobs.iter().any(Option::is_some) || !matches!(b.status, NO_CONSOLE | NO_CREDENTIALS) {
        return None;
    }
    match (b.terminal.is_some(), b.credentials.is_some()) {
        // A credential failure cannot precede the terminal hold.
        (false, _) if b.status == NO_CREDENTIALS => None,
        (false, false) => Some(c"INSTALLED: registered provider tables: none\n"),
        (true, false) => Some(c"INSTALLED: registered provider tables: terminal\n"),
        (false, true) => Some(c"INSTALLED: registered provider tables: credentials\n"),
        (true, true) => Some(c"INSTALLED: registered provider tables: terminal credentials\n"),
    }
}

#[no_mangle]
pub extern "C" fn os_process_boot_revoke_v1() {
    let report = console(None, |b| {
        let report = failed_tables(b);
        b.frozen = true;
        b.attempted = true;
        b.retire();
        report
    });
    if let Some(line) = report {
        extern "C" { fn os_log(text: *const core::ffi::c_char); }
        unsafe { os_log(line.as_ptr()); }
    }
}
