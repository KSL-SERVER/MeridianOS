// Two private, single-use directions on the real IPC v1 FIFO. No
// discovery entry, exported endpoint token, caller-selected peer or
// arbitrary message. Only the live broker can operate or own a pair.
use super::{failed, CLOSED, DENIED, IO, LIMIT};
use core::mem::size_of;

#[repr(C)]
struct Token { id: u64, status: u32, reserved: u32 }
// The deployed process object can already import the same IPC ABI for
// ordinary channels. Reuse the exact types, not a second declaration.
#[cfg(all(os_installed_init, os_native_handles))]
use crate::native_delivery::{Message, Received as Read, os_ipc_send_v1, os_ipc_receive_v1};
#[cfg(not(all(os_installed_init, os_native_handles)))]
#[repr(C)]
struct Message { bytes: u32, reserved: u32, data: [u8; 64] }
#[cfg(not(all(os_installed_init, os_native_handles)))]
#[repr(C)]
struct Read { status: u32, reserved: u32, message: Message }
const _: () = assert!(size_of::<Token>() == 16 && size_of::<Read>() == 80);
extern "C" {
    fn os_ipc_register_v1() -> Token;
    fn os_ipc_open_v1(owner: u64) -> Token;
    fn os_ipc_grant_v1(owner: u64, endpoint: u64, peer: u64, side: u32) -> Token;
    #[cfg(not(all(os_installed_init, os_native_handles)))]
    fn os_ipc_send_v1(sender: u64, endpoint: u64, grant: u64, message: Message) -> u32;
    #[cfg(not(all(os_installed_init, os_native_handles)))]
    fn os_ipc_receive_v1(receiver: u64, endpoint: u64, grant: u64) -> Read;
    fn os_ipc_retire_v1(owner: u64) -> u32;
    #[cfg(os_installed_authority)]
    fn os_ipc_installed_signal_v1(owner: u64, endpoint: u64, sender: u64,
                                  receiver: u64, send: u64, recv: u64, pending: bool) -> bool;
}

impl Token {
    fn checked(self) -> Result<u64, u32> {
        match self.status {
            0 if self.id != 0 && self.reserved == 0 => Ok(self.id),
            5 => Err(LIMIT),
            _ => Err(IO),
        }
    }
}

struct Manager(u64);
impl Drop for Manager {
    fn drop(&mut self) {
        // Invalidating one private manager revokes both endpoints, every
        // direction and queued bytes, even after a partially failed issue.
        if unsafe { os_ipc_retire_v1(self.0) } != 0 { failed(); }
    }
}

#[derive(PartialEq)]
enum Phase { Open, Queued, Consumed }

pub(super) struct Signal {
    endpoint: u64, sender: u64, receiver: u64, send: u64, recv: u64,
    text: [u8; 8], bytes: u32, phase: Phase,
}

impl Signal {
    fn open(owner: u64, sender: u64, receiver: u64, text: [u8; 8], bytes: u32) -> Result<Self, u32> {
        let endpoint = unsafe { os_ipc_open_v1(owner) }.checked()?;
        let send = unsafe { os_ipc_grant_v1(owner, endpoint, sender, 1) }.checked()?;
        let recv = unsafe { os_ipc_grant_v1(owner, endpoint, receiver, 2) }.checked()?;
        Ok(Self { endpoint, sender, receiver, send, recv, text, bytes, phase: Phase::Open })
    }
    pub(super) fn open_for_send(&self) -> bool { self.phase == Phase::Open }
    pub(super) fn delivered(&self) -> bool { self.phase == Phase::Consumed }
    pub(super) fn queued(&self) -> bool { self.phase == Phase::Queued }

    pub(super) fn send(&mut self, bytes: u32, data: [u8; 8]) -> Result<(), u32> {
        if !self.open_for_send() || bytes != self.bytes || data != self.text { return Err(DENIED); }
        let mut m = Message { bytes, reserved: 0, data: [0; 64] };
        for (dst, b) in m.data.iter_mut().zip(data) { *dst = b; }
        if unsafe { os_ipc_send_v1(self.sender, self.endpoint, self.send, m) } != 0 { return Err(IO); }
        self.phase = Phase::Queued;
        Ok(())
    }

    pub(super) fn receive(&mut self) -> Result<(u32, [u8; 8]), u32> {
        if !self.queued() { return Err(CLOSED); }
        let r = unsafe { os_ipc_receive_v1(self.receiver, self.endpoint, self.recv) };
        let m = r.message;
        if r.status != 0 || r.reserved != 0 || m.reserved != 0 || m.bytes != self.bytes ||
            m.data[..8] != self.text || m.data[8..].iter().any(|&b| b != 0) { return Err(IO); }
        self.phase = Phase::Consumed;
        Ok((m.bytes, self.text))
    }
}

pub(super) struct Pipes {
    _manager: Manager, pub(super) ready: Signal, pub(super) stop: Signal,
}
impl Pipes {
    #[cfg(os_installed_authority)]
    pub(super) fn connected(&self) -> bool {
        let active = |s: &Signal| unsafe {
            os_ipc_installed_signal_v1(self._manager.0,s.endpoint,s.sender,s.receiver,
                                       s.send,s.recv,s.queued())
        };
        active(&self.ready) && active(&self.stop)
    }
    pub(super) fn new(init: u64, service: u64) -> Result<Self, u32> {
        let manager = Manager(unsafe { os_ipc_register_v1() }.checked()?);
        if init == service || manager.0 == init || manager.0 == service { return Err(DENIED); }
        let ready = Signal::open(manager.0, service, init, *b"ready-v1", 8)?;
        let stop = Signal::open(manager.0, init, service, *b"stop-v1\0", 7)?;
        Ok(Self { _manager: manager, ready, stop })
    }
}
