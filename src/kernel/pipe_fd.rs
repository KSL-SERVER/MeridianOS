// A descriptor owns exactly one end created by its private pair factory.
// The pipe's raw API remains independent; no raw handle escapes this table.
use core::{cell::UnsafeCell, mem::size_of};
use super::{
    close_in, open_in, read_in, write_in,
    os_preempt_disable_v1, os_preempt_enable_v1,
    Data, Handle, Read, CONTEXT, DENIED, DIRECTION, INVALID, LIMIT, NO_HANDLE,
    OK, READER, STALE, TRANSFER, WRITER,
};

const SLOTS: usize = 12;

#[repr(C)]
pub struct Fd { generation: u64, slot: u32, reserved: u32 }
const NO_FD: Fd = Fd { generation: 0, slot: 0, reserved: 0 };
#[repr(C)]
pub struct FdPair { status: u32, reserved: u32, reader: Fd, writer: Fd }
const _: () = assert!(size_of::<Fd>() == 16 && size_of::<FdPair>() == 40);

#[derive(Clone, Copy)]
struct Entry { generation: u64, owner: u64, raw: Handle }
const VACANT: Entry = Entry { generation: 0, owner: 0, raw: NO_HANDLE };
struct State { issued: u64, slots: [Entry; SLOTS] }

struct Bsp(UnsafeCell<State>);
// SAFETY: the BSP guard covers both lookups and backing operations. A
// nested backing pipe call cannot block or dispatch while the outer guard
// holds the descriptor state. A typed event publication never calls back
// into either pipe store. The guarded stores never alias.
unsafe impl Sync for Bsp {}
static FD: Bsp = Bsp(UnsafeCell::new(State { issued: 0, slots: [VACANT; SLOTS] }));

fn guarded<T>(owner: u64, f: impl FnOnce(&mut State) -> Result<T, u32>) -> Result<T, u32> {
    if owner == 0 { return Err(INVALID); }
    unsafe {
        if !os_preempt_disable_v1() { return Err(CONTEXT); }
        let result = f(&mut *FD.0.get());
        os_preempt_enable_v1();
        result
    }
}

impl State {
    fn get(&mut self, owner: u64, fd: Fd, dir: Option<u32>) -> Result<&mut Entry, u32> {
        if fd.reserved != 0 { return Err(INVALID); }
        let entry = self.slots.get_mut(fd.slot as usize).ok_or(INVALID)?;
        if fd.generation == 0 || entry.generation != fd.generation { return Err(STALE); }
        if entry.owner != owner { return Err(DENIED); }
        if dir.is_some_and(|dir| entry.raw.side != dir) { return Err(DIRECTION); }
        Ok(entry)
    }
}

#[no_mangle]
pub extern "C" fn os_pipe_fd_create_v1(reader: u64, writer: u64) -> FdPair {
    guarded(reader, |state| {
        if writer == 0 || reader == writer { return Err(INVALID); }
        let generation = state.issued.checked_add(2).ok_or(LIMIT)?;
        let mut free = state.slots.iter_mut().enumerate().filter(|(_, e)| e.generation == 0);
        let (r_index, r_slot) = free.next().ok_or(LIMIT)?;
        let (w_index, w_slot) = free.next().ok_or(LIMIT)?;
        // No fallible validation remains after opening the raw pair.
        // Both slots are held under the same dispatch guard throughout.
        let pair = open_in(reader, writer, true);
        if pair.status != OK { return Err(pair.status); }
        *r_slot = Entry { generation: generation - 1, owner: reader, raw: pair.reader };
        *w_slot = Entry { generation, owner: writer, raw: pair.writer };
        state.issued = generation;
        Ok(FdPair { status: OK, reserved: 0,
            reader: Fd { generation: generation - 1, slot: r_index as u32, reserved: 0 },
            writer: Fd { generation, slot: w_index as u32, reserved: 0 } })
    }).unwrap_or_else(|status| FdPair { status, reserved: 0, reader: NO_FD, writer: NO_FD })
}

#[no_mangle]
pub extern "C" fn os_pipe_fd_write_v1(owner: u64, fd: Fd, bytes: u32, data: Data) -> u32 {
    guarded(owner, |state| {
        let e = state.get(owner, fd, Some(WRITER))?;
        Ok(write_in(owner, e.raw, bytes, data, true))
    }).unwrap_or_else(|status| status)
}

#[no_mangle]
pub extern "C" fn os_pipe_fd_read_v1(owner: u64, fd: Fd, limit: u32) -> Read {
    guarded(owner, |state| {
        let e = state.get(owner, fd, Some(READER))?;
        Ok(read_in(owner, e.raw, limit, true))
    }).unwrap_or_else(|status| Read { status, bytes: 0, payload: Data { data: [0; TRANSFER] } })
}

#[no_mangle]
pub extern "C" fn os_pipe_fd_close_v1(owner: u64, fd: Fd) -> u32 {
    guarded(owner, |state| {
        let e = state.get(owner, fd, None)?;
        let answer = close_in(owner, e.raw, true);
        if answer == OK { *e = VACANT; }
        Ok(answer)
    }).unwrap_or_else(|status| status)
}

#[cfg(os_pipe_fd_events)]
pub use watch::Watch;
#[cfg(os_pipe_fd_writable)]
pub use watch::WriteWatch;
#[cfg(os_pipe_fd_events)]
mod watch {
    use super::{guarded, Fd, CONTEXT, DENIED, INVALID, LIMIT, OK, READER, STALE};
    use crate::{guarded as pipe_guarded, Pipe};
    #[cfg(os_pipe_fd_writable)]
    use super::{TRANSFER, WRITER};
    #[cfg(os_pipe_fd_writable)]
    use crate::{byte_ring, BROKEN};

    const BUSY: u32 = 12;
    const READABLE: u32 = 1;
    #[cfg(os_pipe_fd_writable)]
    const WRITABLE: u32 = 2;
    const EOF: u32 = READABLE | 4;
    const CLOSED: u32 = 8;

    #[repr(C)]
    pub struct Token { source: u64, status: u32, reserved: u32 }
    const _: () = assert!(core::mem::size_of::<Token>() == 16);

    extern "C" {
        fn os_event_pipe_fd_bind_v1(owner: u64, set: u64, flags: u32) -> Token;
        fn os_event_pipe_fd_level_v1(owner: u64, set: u64, source: u64, flags: u32) -> u32;
    }

    #[cfg(os_pipe_fd_writable)]
    extern "C" {
        fn os_event_pipe_fd_write_bind_v1(owner: u64, set: u64, flags: u32) -> Token;
        fn os_event_pipe_fd_write_level_v1(owner: u64, set: u64, source: u64, flags: u32) -> u32;
    }

    #[derive(Clone, Copy)]
    pub struct Watch { set: u64, source: u64 }
    impl Watch {
        pub const NONE: Self = Self { set: 0, source: 0 };
    }

    #[cfg(os_pipe_fd_writable)]
    #[derive(Clone, Copy)]
    pub struct WriteWatch { link: Watch, min: usize }
    #[cfg(os_pipe_fd_writable)]
    impl WriteWatch {
        pub const NONE: Self = Self { link: Watch::NONE, min: 0 };
    }

    fn error_token(status: u32) -> Token { Token { source: 0, status, reserved: 0 } }

    // Statuses 1..5 agree across these two private v1 ABIs.
    fn bound_token(bound: Token) -> Result<Token, u32> {
        match bound.status {
            OK => Ok(bound),
            INVALID | STALE | DENIED | LIMIT => Err(bound.status),
            _ => Err(CONTEXT),
        }
    }

    impl Pipe {
        pub(crate) fn publish_readiness(&mut self) {
            self.publish_read();
            #[cfg(os_pipe_fd_writable)]
            self.publish_write();
        }

        fn readiness(&self) -> u32 {
            if !self.reader.live { CLOSED }
            else if self.bytes.len() != 0 { READABLE }
            else if !self.writer.live { EOF }
            else { 0 }
        }

        fn publish_read(&mut self) {
            let Watch { set, source } = self.watch;
            if source == 0 { return; }
            let flags = self.readiness();
            let r = unsafe { os_event_pipe_fd_level_v1(self.reader.owner, set, source, flags) };
            // Event-side detach is independent. No reference pins a set;
            // its stale token is forgotten before reuse or rebinding.
            if r != OK || flags == CLOSED { self.watch = Watch::NONE; }
        }

        #[cfg(os_pipe_fd_writable)]
        fn writable(&self, min: usize) -> u32 {
            if !self.reader.live || !self.writer.live { CLOSED }
            else if byte_ring::CAPACITY - self.bytes.len() >= min { WRITABLE }
            else { 0 }
        }

        #[cfg(os_pipe_fd_writable)]
        fn publish_write(&mut self) {
            let Watch { set, source } = self.write_watch.link;
            if source == 0 { return; }
            let flags = self.writable(self.write_watch.min);
            let r = unsafe { os_event_pipe_fd_write_level_v1(self.writer.owner, set, source, flags) };
            if r != OK || flags == CLOSED { self.write_watch = WriteWatch::NONE; }
        }
    }

    #[no_mangle]
    pub extern "C" fn os_pipe_fd_watch_readable_v1(owner: u64, fd: Fd, set: u64) -> Token {
        let result = guarded(owner, |fds| {
            let e = fds.get(owner, fd, Some(READER))?;
            pipe_guarded(owner, |pipes| {
                let pipe = pipes.access(owner, e.raw, Some(READER), true)?;
                // The same thread holds both provider guards. Neither a
                // byte-state change nor dispatch can split check and bind.
                pipe.publish_read();
                if pipe.watch.source != 0 { return Err(BUSY); }
                let bound = bound_token(unsafe { os_event_pipe_fd_bind_v1(owner, set, pipe.readiness()) })?;
                pipe.watch = Watch { set, source: bound.source };
                Ok(bound)
            })
        });
        result.unwrap_or_else(error_token)
    }

    #[cfg(os_pipe_fd_writable)]
    #[no_mangle]
    pub extern "C" fn os_pipe_fd_watch_writable_v1(owner: u64, fd: Fd, set: u64, min: u32) -> Token {
        let result = guarded(owner, |fds| {
            let e = fds.get(owner, fd, Some(WRITER))?;
            if min == 0 || min as usize > TRANSFER { return Err(INVALID); }
            pipe_guarded(owner, |pipes| {
                let pipe = pipes.access(owner, e.raw, Some(WRITER), true)?;
                if !pipe.reader.live { return Err(BROKEN); }
                pipe.publish_write();
                if pipe.write_watch.link.source != 0 { return Err(BUSY); }
                let bound = bound_token(unsafe { os_event_pipe_fd_write_bind_v1(owner, set, pipe.writable(min as usize)) })?;
                pipe.write_watch = WriteWatch { link: Watch { set, source: bound.source }, min: min as usize };
                Ok(bound)
            })
        });
        result.unwrap_or_else(error_token)
    }
}
