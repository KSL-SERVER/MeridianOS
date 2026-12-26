// D-028, one BSP / one main task per process. Private child of process.rs.
// All mutation is under the ledger guard, never from an IRQ. Only the
// immediate kernel transfer receives the selected grant; no caller can
// supply one. The endpoint owner never serves as a transport principal.
use core::mem::size_of;
use super::{Guard, Record, Principal, CAPACITY, invariant, process_native};
use super::native_values::wire::{self, Handles, Reply};

use super::native_delivery::{self as delivery, Lease, Transfer, Receipt, Message, Received,
                             BYTES, IPC_OK, IPC_FULL, IPC_EMPTY, os_ipc_send_v1, os_ipc_receive_v1};
const _: () = assert!(BYTES == wire::IPC_BYTES as usize);
const IPC_LIMIT: u32 = 5;

// include/os/ipc.h: the owner manages the endpoint, never sends or
// receives. Each enabled direction is granted to the process itself.
extern "C" {
    fn os_ipc_open_v1(owner: u64) -> Principal;
    fn os_ipc_grant_v1(owner: u64, endpoint: u64, principal: u64, direction: u32) -> Principal;
    fn os_ipc_revoke_v1(owner: u64, endpoint: u64, direction: u32) -> u32;
    fn os_user_space_native_message_v1(space: super::Space, task: u64, transfer: Transfer) -> Receipt;
}

fn issued(t: Principal) -> Result<u64, u32> {
    match t.status {
        IPC_OK if t.token != 0 && t.reserved == 0 => Ok(t.token),
        IPC_OK => invariant(),
        IPC_LIMIT => Err(wire::LIMIT),
        _ => Err(wire::IO),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub(super) enum Side { Send = delivery::SEND, Recv = delivery::RECV }
impl Side {
    fn other(self) -> Self {
        match self { Self::Send => Self::Recv, Self::Recv => Self::Send }
    }
}

// A process is never found by an ID supplied in a message or startup block.
// Record.space is the immutable mapping generation. current() also checks
// its sealed owner, the running task and its current kernel stack.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Owner { pid: u64, task: u64, principal: u64, space: u64 }
const NOBODY: Owner = Owner { pid: 0, task: 0, principal: 0, space: 0 };
impl Owner {
    fn from(r: &Record) -> Self {
        Self { pid: r.pid, task: r.task, principal: r.principal, space: r.space }
    }
    fn current(g: &mut Guard) -> Result<Self, u32> {
        let (r, _) = process_native::current(g).ok_or(wire::DENIED)?;
        #[cfg(os_native_gate)]
        if r.clock { return Err(wire::DENIED); }
        Ok(Self::from(r))
    }
}

#[derive(Clone, Copy)]
struct Edge {
    handle: u64, // zero = absent; an issued number is never reused
    owner: u64, endpoint: u64,
    grant: u64, // zero with a live handle = one delegation, not data access
}
const NONE: Edge = Edge { handle: 0, owner: 0, endpoint: 0, grant: 0 };
impl Edge {
    fn grant(&self, principal: u64, side: Side) -> Result<u64, u32> {
        issued(unsafe { os_ipc_grant_v1(self.owner, self.endpoint, principal, side as u32) })
    }
    fn revoke(&self, side: Side) -> Result<(), u32> {
        if self.grant == 0 ||
            unsafe { os_ipc_revoke_v1(self.owner, self.endpoint, side as u32) } == IPC_OK {
            Ok(())
        } else { Err(wire::IO) }
    }
}
struct Table { owner: Owner, send: Edge, recv: Edge }
const EMPTY: Table = Table { owner: NOBODY, send: NONE, recv: NONE };
impl Table {
    fn lease(&self, side: Side) -> Lease {
        Lease { principal: self.owner.principal, local: self.get(side).handle,
                side: side as u32, reserved: 0 }
    }
    fn edge(&mut self, side: Side) -> &mut Edge {
        match side { Side::Send => &mut self.send, Side::Recv => &mut self.recv }
    }
    fn get(&self, side: Side) -> Edge {
        match side { Side::Send => self.send, Side::Recv => self.recv }
    }
    fn find(&self, h: u64) -> Result<Side, u32> {
        if h != 0 {
            if h == self.send.handle { return Ok(Side::Send); }
            if h == self.recv.handle { return Ok(Side::Recv); }
        }
        Err(wire::HANDLE)
    }
    fn handles(&self) -> Handles {
        Handles { input: 0, output: 0, error: 0, send: self.send.handle, recv: self.recv.handle }
    }
}

// An opening is an explicit *supervisor* decision. A parent may instead
// hand its one unused direction to one child, never clone a live right.
#[derive(Clone, Copy)]
pub(super) enum Request { Open(Side), Inherit(Handles) }
pub(super) struct Approval { source: Owner, request: Request }
pub(super) fn approve(g: &mut Guard, request: Request) -> Result<Approval, u32> {
    let source = match request {
        Request::Open(_) if g.supervisor => NOBODY,
        Request::Open(_) => return Err(wire::DENIED),
        Request::Inherit(_) => Owner::current(g)?,
    };
    Ok(Approval { source, request })
}

pub(super) struct Ledger { last: u64, tables: [Table; CAPACITY] }
pub(super) struct Staged<'a> {
    ledger: &'a mut Ledger, slot: usize, table: Table,
    parent: u64, from: Option<(usize, Side)>, armed: bool,
}
impl Ledger {
    pub(super) const fn new() -> Self {
        Self { last: 0, tables: [const { EMPTY }; CAPACITY] }
    }
    fn table(&self, index: usize) -> &Table {
        let Some(table) = self.tables.get(index) else { invariant(); };
        table
    }
    fn table_mut(&mut self, index: usize) -> &mut Table {
        let Some(table) = self.tables.get_mut(index) else { invariant(); };
        table
    }
    pub(super) fn issue(&mut self) -> Result<u64, u32> {
        let n = self.last.checked_add(1).ok_or(wire::LIMIT)?;
        let id = 0x4000_0000_0000_0000u64.checked_add(n).ok_or(wire::LIMIT)?;
        self.last = n;
        Ok(id)
    }
    fn locate(&self, owner: Owner) -> Result<usize, u32> {
        self.tables.iter().position(|t| t.owner == owner).ok_or(wire::HANDLE)
    }
    fn peer(&self, edge: Edge, side: Side) -> Option<(Owner, Edge)> {
        self.tables.iter().find_map(|table| {
            let other = table.get(side.other());
            (other.endpoint == edge.endpoint && other.owner == edge.owner)
                .then_some((table.owner, other))
        })
    }

    // Same guard as approve, scratch preparation and task publication.
    // Only the child staging context sees the new local handle values.
    pub(super) fn stage(&mut self, approval: Approval, slot: usize, pid: u64,
                        principal: u64, space: u64) -> Result<Staged<'_>, u32> {
        let Approval { source, request } = approval;
        if pid == 0 || principal == 0 || space == 0 ||
            !self.tables.get(slot).is_some_and(|t| t.owner == NOBODY) {
            return Err(wire::INVALID);
        }
        let mut table = Table { owner: Owner { pid, principal, space, task: 0 }, ..EMPTY };
        let mut from = None;
        match request {
            Request::Open(side) => {
                let first = self.issue()?;
                let second = self.issue()?;
                let owner = issued(unsafe { super::os_ipc_register_v1() })?;
                let open = || -> Result<Edge, u32> {
                    let endpoint = issued(unsafe { os_ipc_open_v1(owner) })?;
                    let mut edge = Edge { handle: first, owner, endpoint, grant: 0 };
                    edge.grant = edge.grant(principal, side)?;
                    Ok(edge)
                };
                let edge = open().map_err(|e| { super::retire(owner); e })?;
                *table.edge(side) = edge;
                *table.edge(side.other()) = Edge { handle: second, grant: 0, ..edge };
            }
            Request::Inherit(h) => {
                if (h.input | h.output | h.error) != 0 { return Err(wire::UNAVAILABLE); }
                if h.send != 0 && h.recv != 0 { return Err(wire::DENIED); }
                if (h.send | h.recv) != 0 {
                    let index = self.locate(source)?;
                    let side = if h.send != 0 { Side::Send } else { Side::Recv };
                    let handle = if side == Side::Send { h.send } else { h.recv };
                    let parent = self.table(index);
                    let edge = parent.get(side);
                    if parent.find(handle)? != side || edge.grant != 0 { return Err(wire::DENIED); }
                    if self.peer(edge, side).is_none() { return Err(wire::CLOSED); }
                    let handle = self.issue()?;
                    let grant = edge.grant(principal, side)?;
                    *table.edge(side) = Edge { handle, grant, ..edge };
                    from = Some((index, side));
                }
            }
        }
        Ok(Staged { ledger: self, slot, table, parent: source.pid, from, armed: true })
    }

    fn close(&mut self, index: usize, side: Side) -> Result<(), u32> {
        let edge = self.table(index).get(side);
        if edge.handle == 0 { return Err(wire::HANDLE); }
        let peer = self.peer(edge, side);
        if peer.is_some() {
            // Revoke SEND, not the endpoint: the receiver must drain the FIFO.
            // Revoke RECV to wipe all committed but uncollected messages.
            edge.revoke(side)?;
        } else if unsafe { super::os_ipc_retire_v1(edge.owner) } != IPC_OK {
            // The last edge owns final cleanup. Never remove a handle
            // on failed close or retire a sender as the endpoint owner.
            return Err(wire::IO);
        }
        *self.table_mut(index).edge(side) = NONE;
        if let Some((p, _)) = peer { wake(p.task, false); }
        Ok(())
    }

    // Called only after the scheduler has detached the exact stack, before
    // retiring the process principal. Mapping retries cannot reach here.
    pub(super) fn detach(&mut self, index: usize, r: &Record) {
        let Some(table) = self.tables.get(index) else { invariant(); };
        if table.owner == NOBODY { return; }
        if r.task == 0 || table.owner != Owner::from(r) { invariant(); }
        for side in [Side::Send, Side::Recv] {
            if self.table(index).get(side).handle != 0 && self.close(index, side).is_err() {
                invariant();
            }
        }
        *self.table_mut(index) = EMPTY;
    }
}

impl Staged<'_> {
    pub(super) fn handles(&self) -> Handles { self.table.handles() }

    // Only a real active grant is eligible. An untransferred direction
    // and an empty inheritance list cannot confer mapping access.
    pub(super) fn lease(&self) -> Option<Lease> {
        [Side::Send, Side::Recv].into_iter().find(|&s| self.table.get(s).grant != 0)
            .map(|s| self.table.lease(s))
    }

    // No fallible operation after the scheduler has published the new
    // task. A failed preparation drops this receipt without moving rights.
    pub(super) fn commit(mut self, r: &Record) {
        self.table.owner.task = r.task;
        if r.task == 0 || r.parent != self.parent || r.native_bytes == 0 ||
            !r.owned_by(core::ptr::null()) || self.table.owner != Owner::from(r) {
            invariant();
        }
        #[cfg(os_native_gate)]
        if r.clock { invariant(); }
        if let Some((source, side)) = self.from {
            *self.ledger.table_mut(source).edge(side) = NONE;
        }
        // An empty whitelist is an ordinary start, not a new channel
        // role. Once assigned, the role persists for INFO even after
        // CLOSE. Only live edges grant access to actual messages.
        if self.lease().is_some() {
            *self.ledger.table_mut(self.slot) = core::mem::replace(&mut self.table, EMPTY);
        }
        self.armed = false;
    }
}
impl Drop for Staged<'_> {
    fn drop(&mut self) {
        if !self.armed { return; }
        if let Some((_, side)) = self.from {
            if self.table.get(side).revoke(side).is_err() { invariant(); }
        } else if self.table.send.owner != 0 {
            super::retire(self.table.send.owner);
        }
    }
}

// The original by-value kernel interface. Mapped operations take a
// separately decoded address and never deliver via this packet's tail.
#[repr(C)]
pub(super) struct Transaction {
    pub(super) handle: u64, pub(super) deadline: u64,
    pub(super) operation: u32, pub(super) bytes: u32, pub(super) data: [u8; BYTES],
}
#[repr(C)]
pub(super) struct Packet { pub(super) result: Reply, pub(super) data: [u8; BYTES] }
const _: () = assert!(BYTES == wire::IPC_BYTES as usize && size_of::<Received>() == 80 &&
    size_of::<Transaction>() == 88 && size_of::<Packet>() == 80);

impl Packet {
    pub(super) fn status(status: u32) -> Self {
        Self { result: Reply { status: status.into(), value: 0 }, data: [0; BYTES] }
    }
}

impl Ledger {
    fn attempt(&mut self, current: Owner, request: &Transaction,
               address: Option<u64>) -> Result<Packet, u32> {
        let i = self.locate(current)?;
        let table = self.table(i);
        let side = table.find(request.handle)?;
        let edge = table.get(side);
        let mut out = Packet::status(wire::OK);
        if request.operation == wire::CLOSE {
            self.close(i, side)?;
            return Ok(out);
        }
        if edge.grant == 0 || (request.operation == wire::SEND) != (side == Side::Send) {
            return Err(wire::DENIED);
        }
        let peer = self.peer(edge, side);
        // The only task that can hand off this pending direction is
        // the caller. Never park it waiting for its own future SPAWN.
        if peer.is_some_and(|(_, e)| e.grant == 0) { return Err(wire::UNAVAILABLE); }
        if side == Side::Send && peer.is_none() { return Err(wire::CLOSED); }
        if let Some(address) = address {
            // The same verified task owns the process slot and the sealed
            // map. The manager checks the captured local role again and
            // preflights the whole destination before consuming anything.
            let transfer = Transfer {
                lease: table.lease(side), endpoint: edge.endpoint, grant: edge.grant,
                address, bytes: request.bytes, reserved: 0,
            };
            let space = process_native::sealed(i, current.space);
            let r = unsafe { os_user_space_native_message_v1(space, current.task, transfer) };
            match r.status {
                delivery::DELIVERED => out.result.value = r.bytes.into(),
                delivery::BAD_LEASE => return Err(wire::DENIED),
                delivery::BAD_BUFFER => return Err(wire::RANGE),
                delivery::NOT_READY if peer.is_none() => return Err(wire::CLOSED),
                delivery::NOT_READY => return Err(wire::AGAIN),
                _ => return Err(wire::IO),
            }
        } else {
            out = kernel_value(current, request, side, edge, peer.is_some())?;
        }
        if let Some((p, _)) = peer { wake(p.task, false); }
        Ok(out)
    }
}

fn kernel_value(current: Owner, request: &Transaction, side: Side, edge: Edge,
                connected: bool) -> Result<Packet, u32> {
    let mut out = Packet::status(wire::OK);
    match side {
        Side::Send => {
            let msg = Message { bytes: request.bytes, reserved: 0, data: request.data };
            match unsafe { os_ipc_send_v1(current.principal, edge.endpoint, edge.grant, msg) } {
                IPC_OK => out.result.value = request.bytes.into(),
                IPC_FULL => return Err(wire::AGAIN),
                _ => return Err(wire::IO),
            }
        }
        Side::Recv => {
            let read = unsafe { os_ipc_receive_v1(current.principal, edge.endpoint, edge.grant) };
            match read.status {
                IPC_OK => {
                    let msg = read.message;
                    if read.reserved != 0 || msg.reserved != 0 ||
                        !(1..=wire::IPC_BYTES).contains(&msg.bytes) { invariant(); }
                    out.result.value = msg.bytes.into();
                    // No fallible step after receive. Keep the remainder
                    // zero even if the kernel transport ever grows tails.
                    unsafe {
                        core::ptr::copy_nonoverlapping(msg.data.as_ptr(), out.data.as_mut_ptr(),
                                                       msg.bytes as usize);
                    }
                }
                IPC_EMPTY if !connected => return Err(wire::CLOSED),
                IPC_EMPTY => return Err(wire::AGAIN),
                _ => return Err(wire::IO),
            }
        }
    }
    Ok(out)
}

static CHANNEL_WAIT: u8 = 3;
fn wake(task: u64, cancel: bool) -> bool {
    unsafe { super::os_thread_wake_v1(task, core::ptr::addr_of!(CHANNEL_WAIT).cast(), cancel) }
}

pub(super) fn bindings(g: &mut Guard) -> Option<Handles> {
    let actor = Owner::current(g).ok()?;
    let ledger = &g.store().handles;
    Some(ledger.table(ledger.locate(actor).ok()?).handles())
}

// One main task per process. This wait key is not a process WAIT key,
// event-set key or endpoint token. Cancellation cannot arm a future call.
pub(super) fn cancel(g: &mut Guard, pid: u64) -> bool {
    g.supervisor && pid != 0 && g.store().handles.tables.iter()
        .find(|table| table.owner.pid == pid).is_some_and(|t| wake(t.owner.task, true))
}

pub(super) fn exchange(g: &mut Guard, request: Transaction) -> Packet {
    transfer(g, request, None)
}

// Entry after the common version/shape decoder. The real gate and any
// future admitted program must retain their own origin checks. Neither a
// register word nor an image name selects the channel-enabled class.
pub(super) fn mapped(g: &mut Guard, plan: super::native_values::Plan) -> Reply {
    if bindings(g).is_none() { return Packet::status(wire::UNAVAILABLE).result; }
    let request = Transaction {
        handle: plan.subject, deadline: plan.deadline, operation: plan.operation,
        bytes: plan.bytes, data: [0; BYTES],
    };
    transfer(g, request, Some(plan.address)).result
}

fn transfer(g: &mut Guard, request: Transaction, address: Option<u64>) -> Packet {
    match request.operation {
        wire::SEND if (1..=wire::IPC_BYTES).contains(&request.bytes) => (),
        wire::RECV if request.bytes == wire::IPC_BYTES => (),
        wire::CLOSE if request.bytes == 0 && request.deadline == 0 => (),
        _ => return Packet::status(wire::INVALID),
    }
    loop {
        let actor = match Owner::current(g) {
            Ok(actor) => actor,
            Err(status) => return Packet::status(status),
        };
        match g.store().handles.attempt(actor, &request, address) {
            Ok(result) => return result,
            Err(wire::AGAIN) if request.deadline != 0 => (),
            Err(status) => return Packet::status(status),
        }
        // No ledger or borrowed packet data crosses this switch. The
        // scheduler atomically registers our queue under the same guard
        // and checks the absolute deadline before descheduling.
        match unsafe { super::os_thread_park_v1(core::ptr::addr_of!(CHANNEL_WAIT).cast(),
                                              request.deadline) } {
            super::PARK_WAKE => {
                #[cfg(os_native_wait_ipc)]
                super::process_native::family::ipc::woke(g);
            }
            super::PARK_TIMEOUT => return Packet::status(wire::TIMEOUT),
            super::PARK_CANCEL => return Packet::status(wire::CANCELLED),
            _ => return Packet::status(wire::IO),
        }
    }
}
