// Private, opt-in consumer. The internal slave has no owner token a caller
// can present: Store::view rejects null before any endpoint operation.
// Input is never borrowed from a console, a public slave, or another pair.
use super::*;
use byte_ring::CAPACITY;

#[repr(C)]
pub struct Open { status: u32, reserved: u32, master: Handle }
const _: () = assert!(size_of::<Open>() == 24);

extern "C" {
    // One complete record in a private 128-byte in/out buffer. The sink cannot
    // reenter the provider. No command dispatch or user-supplied callbacks.
    fn os_pty_query_answer_v1(record: *mut u8, bytes: u32) -> u32;
}

impl End {
    pub(super) fn query_receiver(&self) -> bool {
        self.open && self.owner.is_null()
    }
}

impl Session {
    fn step_query(&mut self) -> Result<(), u32> {
        let mut trial = self.slave.rx;
        let mut record = [0; CAPACITY];
        let result = (|| {
            for i in 0..record.len() {
                let byte = record.get_mut(i).ok_or(INVALID)?;
                if trial.pop(core::slice::from_mut(byte)) == 0 { break; }
                if !matches!(*byte, b'\r' | b'\n') { continue; }

                let n = unsafe {
                    os_pty_query_answer_v1(record.as_mut_ptr(), (i + 1) as u32)
                } as usize;
                if n == 0 { return Err(INVALID); }
                // A maximum-length version string may take two master reads.
                // The internal reply is still committed whole or not at all.
                send(&mut self.master.rx, record.get(..n).ok_or(INVALID)?)?;
                self.slave.rx = trial;
                #[cfg(os_pty_events)]
                self.publish_readiness();
                return Ok(());
            }
            Err(EMPTY)
        })();
        trial.discard();
        unsafe { ptr::write_volatile(&mut record, [0; CAPACITY]); }
        result
    }
}

// At the ring limit a terminating byte must fit, even if no earlier
// record can be pumped. The same threshold drives input readiness.
pub(super) fn required(bytes: &[u8]) -> Result<usize, u32> {
    if !bytes.iter().all(|&b| matches!(b, 0x20..=0x7e | 8 | 127 | b'\r' | b'\n')) {
        return Err(INVALID);
    }
    Ok(bytes.len() + usize::from(!matches!(bytes.last(), Some(b'\r' | b'\n'))))
}

#[no_mangle]
pub unsafe extern "C" fn os_pty_open_query_v1(owner: *const c_void) -> Open {
    match guarded(|store| {
        if owner.is_null() { return Err(INVALID); }
        store.allocate(owner, ptr::null())
    }) {
        Ok(generation) => Open { status: OK, reserved: 0, master: Handle { generation, side: 1, reserved: 0 } },
        Err(status) => Open { status, reserved: 0, master: NONE },
    }
}

#[no_mangle]
pub unsafe extern "C" fn os_pty_step_query_v1(owner: *const c_void, h: Handle) -> u32 {
    guarded(|store| {
        if h.side != 1 { return Err(INVALID); }
        let s = store.view(owner, &h)?;
        s.ends(owner, h.side)?;
        if !s.slave.query_receiver() { return Err(INVALID); }
        s.step_query()
    }).err().unwrap_or(OK)
}
