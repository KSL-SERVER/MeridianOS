// Optional fixed parent/child policy. An image, PID, user-supplied value
// or kernel continuation alone can never install a channel or a role.
use super::{current, error, wire, Guard, Plan, Role};
use crate::{invariant, native_delivery, native_handles::{self, Request, Side}};

impl Role {
    pub(crate) fn channel(self, request: Option<Request>) -> bool {
        match (self, request) {
            (Self::None, _) => true, // normal private callbacks keep their own policy
            (Self::Parent, Some(Request::Open(Side::Recv))) => true,
            (Self::Child, Some(Request::Inherit(h))) =>
                h.send != 0 && h.recv | h.input | h.output | h.error == 0,
            _ => false,
        }
    }
    pub(crate) fn side(self) -> u32 {
        match self {
            Self::Parent => native_delivery::RECV,
            Self::Child => native_delivery::SEND,
            Self::None => 0,
        }
    }
    pub(super) fn operations(self) -> u64 {
        match self {
            Self::Parent => (1 << wire::CLOSE) | (1 << wire::RECV),
            Self::Child => (1 << wire::CLOSE) | (1 << wire::SEND),
            Self::None => 0,
        }
    }
}

pub(super) fn open() -> Request { Request::Open(Side::Recv) }

// The request was copied under the same guard as role, image slot and
// parent validation. Compare all 40 bytes to the one allowed shape. The
// staging ledger separately checks that SEND is still pending and gives
// the child a new grant; the copied bytes never confer authority.
pub(super) fn inherit(g: &mut Guard, supplied: &[u8; 40]) -> Result<Request, u32> {
    let h = native_handles::bindings(g).ok_or(wire::DENIED)?;
    if h.send == 0 || h.recv == 0 { return Err(wire::HANDLE); }
    let Some((prefix, rest)) = supplied.split_first_chunk::<24>() else { return Err(wire::INVALID); };
    let Some((id, tail)) = rest.split_first_chunk::<8>() else { return Err(wire::INVALID); };
    if prefix.iter().chain(tail).any(|&byte| byte != 0) || u64::from_le_bytes(*id) != h.send {
        return Err(wire::DENIED);
    }
    Ok(Request::Inherit(wire::Handles { recv: 0, ..h }))
}

// Counts are for the supervisor only. They record successful operations
// and actual scheduler wakeups; payload and token values are never logged.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct Counts { sent: u64, received: u64, closes: u64, wakes: u64 }
const _: () = assert!(core::mem::size_of::<Counts>() == 32);
impl Counts {
    pub(super) const EMPTY: Self = Self { sent: 0, received: 0, closes: 0, wakes: 0 };
    pub(super) fn child(&mut self, child: Self) {
        self.sent = child.sent;
        self.closes = self.closes.saturating_add(child.closes);
    }
}

#[no_mangle]
pub extern "C" fn os_process_native_wait_ipc_v1(pid: u64) -> Counts {
    let Some(mut g) = Guard::enter() else { return Counts::EMPTY; };
    if !g.supervisor || pid == 0 { return Counts::EMPTY; }
    g.store().slots.iter().find(|r| r.pid == pid && r.parent == crate::SUPERVISOR &&
        r.family.role == Role::Parent).map_or(Counts::EMPTY, |r| r.family.ipc)
}

pub(crate) fn woke(g: &mut Guard) {
    let Some(r) = g.bound() else { invariant(); };
    if r.family.role == Role::Parent {
        let c = &mut r.family.ipc;
        c.wakes = c.wakes.saturating_add(1);
    }
}

pub(crate) fn call(g: &mut Guard, plan: Plan) -> wire::Reply {
    let Some((r, _)) = current(g) else { return error(wire::DENIED); };
    let op = plan.operation;
    if r.family.role.operations() & (1 << op) == 0 { return error(wire::UNAVAILABLE); }
    // No reference to the calling record survives a possible park.
    let reply = native_handles::mapped(g, plan);
    if reply.status == 0 {
        let Some(r) = g.bound() else { invariant(); };
        let c = &mut r.family.ipc;
        match op {
            wire::SEND => c.sent = c.sent.saturating_add(reply.value),
            wire::RECV => c.received = c.received.saturating_add(reply.value),
            wire::CLOSE => c.closes = c.closes.saturating_add(1),
            _ => invariant(),
        }
    }
    reply
}
