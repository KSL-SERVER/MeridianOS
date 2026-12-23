#![no_std]

mod byte_ring;
#[cfg(os_pipe_fds)]
mod pipe_fd;
use byte_ring::ByteRing;
use core::{cell::UnsafeCell, mem::size_of};

const PAIRS: usize = 8;
const TRANSFER: usize = 64;
const READER: u32 = 1;
const WRITER: u32 = 2;
const OK: u32 = 0;
const CONTEXT: u32 = 1;
const INVALID: u32 = 2;
const STALE: u32 = 3;
const DENIED: u32 = 4;
const LIMIT: u32 = 5;
const EMPTY: u32 = 6;
const FULL: u32 = 7;
const EOF: u32 = 8;
const CLOSED: u32 = 9;
const BROKEN: u32 = 10;
const DIRECTION: u32 = 11;

extern "C" {
    fn os_preempt_disable_v1() -> bool;
    fn os_preempt_enable_v1() -> bool;
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Handle { generation: u64, side: u32, reserved: u32 }
const NO_HANDLE: Handle = Handle { generation: 0, side: 0, reserved: 0 };
#[repr(C)]
pub struct Pair { status: u32, reserved: u32, reader: Handle, writer: Handle }
#[repr(C)]
pub struct Data { data: [u8; TRANSFER] }
#[repr(C)]
pub struct Read { status: u32, bytes: u32, payload: Data }
const _: () = assert!(size_of::<Handle>() == 16 && size_of::<Pair>() == 40 &&
    size_of::<Data>() == 64 && size_of::<Read>() == 72 && byte_ring::CAPACITY == 128);

#[derive(Clone, Copy)]
struct End { generation: u64, owner: u64, live: bool }
const NO_END: End = End { generation: 0, owner: 0, live: false };

#[derive(Clone, Copy)]
struct Pipe {
    reader: End, writer: End, bytes: ByteRing, private: bool,
    #[cfg(os_pipe_fd_events)]
    watch: pipe_fd::Watch,
    #[cfg(os_pipe_fd_writable)]
    write_watch: pipe_fd::WriteWatch,
}
const NO_PIPE: Pipe = Pipe {
    reader: NO_END, writer: NO_END, bytes: ByteRing::new(), private: false,
    #[cfg(os_pipe_fd_events)]
    watch: pipe_fd::Watch::NONE,
    #[cfg(os_pipe_fd_writable)]
    write_watch: pipe_fd::WriteWatch::NONE,
};

impl Pipe {
    fn end(&self, side: u32) -> &End { if side == READER { &self.reader } else { &self.writer } }

    fn close(&mut self, side: u32) {
        if side == READER {
            self.reader.live = false;
            self.bytes.discard();
        } else {
            self.writer.live = false;
        }
        #[cfg(os_pipe_fd_events)]
        self.publish_readiness();
        if !self.reader.live && !self.writer.live {
            // The reader always discards or has already discarded the
            // ring by this point; both generations now become stale.
            *self = NO_PIPE;
        }
    }
}

struct State { issued: u64, pipes: [Pipe; PAIRS] }
struct Bsp(UnsafeCell<State>);
// SAFETY: only BSP scheduler threads can acquire the dispatch guard;
// no references or callbacks survive release and no IRQ touches the state.
unsafe impl Sync for Bsp {}
static STATE: Bsp = Bsp(UnsafeCell::new(State { issued: 0, pipes: [NO_PIPE; PAIRS] }));

fn guarded<T>(owner: u64, f: impl FnOnce(&mut State) -> Result<T, u32>) -> Result<T, u32> {
    if owner == 0 { return Err(INVALID); }
    unsafe {
        if !os_preempt_disable_v1() { return Err(CONTEXT); }
        let result = f(&mut *STATE.0.get());
        os_preempt_enable_v1();
        result
    }
}

impl State {
    fn access(&mut self, owner: u64, h: Handle, expected: Option<u32>, private: bool) -> Result<&mut Pipe, u32> {
        if h.reserved != 0 || !matches!(h.side, READER | WRITER) { return Err(INVALID); }
        if h.generation == 0 { return Err(STALE); }
        let p = self.pipes.iter_mut().find(|p| p.private == private && p.end(h.side).generation == h.generation).ok_or(STALE)?;
        let e = p.end(h.side);
        if e.owner != owner { return Err(DENIED); }
        if expected.is_some_and(|side| side != h.side) { return Err(DIRECTION); }
        if !e.live { return Err(CLOSED); }
        Ok(p)
    }
}

#[no_mangle]
pub extern "C" fn os_pipe_open_v1(reader: u64, writer: u64) -> Pair {
    open_in(reader, writer, false)
}

fn open_in(reader: u64, writer: u64, private: bool) -> Pair {
    let result = guarded(reader, |state| {
        if writer == 0 || reader == writer { return Err(INVALID); }
        let generation = state.issued.checked_add(2).ok_or(LIMIT)?;
        let slot = state.pipes.iter_mut().find(|slot| slot.reader.generation == 0).ok_or(LIMIT)?;
        slot.reader = End { generation: generation - 1, owner: reader, live: true };
        slot.writer = End { generation, owner: writer, live: true };
        slot.private = private;
        state.issued = generation;
        Ok(generation)
    });
    match result {
        Ok(generation) => Pair { status: OK, reserved: 0,
            reader: Handle { generation: generation - 1, side: READER, reserved: 0 },
            writer: Handle { generation, side: WRITER, reserved: 0 } },
        Err(status) => Pair { status, reserved: 0, reader: NO_HANDLE, writer: NO_HANDLE },
    }
}

#[no_mangle]
pub extern "C" fn os_pipe_write_v1(owner: u64, end: Handle, bytes: u32, data: Data) -> u32 {
    write_in(owner, end, bytes, data, false)
}

fn write_in(owner: u64, end: Handle, bytes: u32, data: Data, private: bool) -> u32 {
    guarded(owner, |state| {
        let src = data.data.get(..bytes as usize).filter(|s| !s.is_empty()).ok_or(INVALID)?;
        let p = state.access(owner, end, Some(WRITER), private)?;
        if !p.reader.live { return Err(BROKEN); }
        if !p.bytes.push(src) { return Err(FULL); }
        #[cfg(os_pipe_fd_events)]
        p.publish_readiness();
        Ok(())
    }).err().unwrap_or(OK)
}

#[no_mangle]
pub extern "C" fn os_pipe_read_v1(owner: u64, end: Handle, limit: u32) -> Read {
    read_in(owner, end, limit, false)
}

fn read_in(owner: u64, end: Handle, limit: u32, private: bool) -> Read {
    let mut payload = Data { data: [0; TRANSFER] };
    let result = guarded(owner, |state| {
        let dst = payload.data.get_mut(..limit as usize).filter(|d| !d.is_empty()).ok_or(INVALID)?;
        let p = state.access(owner, end, Some(READER), private)?;
        if p.bytes.len() == 0 { return Err(if p.writer.live { EMPTY } else { EOF }); }
        let bytes = p.bytes.pop(dst) as u32;
        #[cfg(os_pipe_fd_events)]
        p.publish_readiness();
        Ok(bytes)
    });
    match result {
        Ok(bytes) => Read { status: OK, bytes, payload },
        Err(status) => Read { status, bytes: 0, payload },
    }
}

#[no_mangle]
pub extern "C" fn os_pipe_close_v1(owner: u64, end: Handle) -> u32 {
    close_in(owner, end, false)
}

fn close_in(owner: u64, end: Handle, private: bool) -> u32 {
    guarded(owner, |state| {
        state.access(owner, end, None, private)?.close(end.side);
        Ok(())
    }).err().unwrap_or(OK)
}
