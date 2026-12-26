// Only after actual D-028 entry, decoded shape and fresh approval. A
// service provider sees bounded values, never a user virtual address.
use super::*;
use crate::user_copy::Read;
extern "C" {
    fn os_native_reply_valid_v1(call: wire::Call, reply: wire::Reply) -> bool;
    fn os_user_copy_from_v1(space: Space, address: u64, bytes: usize) -> Read;
    fn os_user_space_init_receive_v1(space: Space, address: u64,
                                      request: *const Request, take: Perform) -> Answer;
}

pub(super) fn err(status: u32) -> wire::Reply { wire::Reply { status: status.into(), value: 0 } }
pub(super) fn ok(value: u64) -> wire::Reply { wire::Reply { status: 0, value } }

pub(super) fn read(space: Space, addr: u64, bytes: usize) -> Option<[u8; 256]> {
    let r = unsafe { os_user_copy_from_v1(space, addr, bytes) };
    (r.status == OK && r.bytes as usize == bytes).then_some(r.buffer.data)
}

fn child_args(m: &Member, space: Space, plan: &Plan, i: usize) -> Result<(), u32> {
    // Compare the whole canonical one-argument block. The program
    // choice is already fixed by the kernel's slot, never by argv.
    let args = children::arguments(i / 5 - 1);
    if plan.bytes as usize != args.len() { return Err(wire::DENIED); }
    let data = read(space, plan.address, args.len()).ok_or(wire::RANGE)?;
    let inherit = read(space, plan.inherit, 40).ok_or(wire::RANGE)?;
    let h = m.handles();
    let stdio = if i == 15 { (h.input, h.output) } else { (0, 0) };
    let expected = [stdio.0, stdio.1, h.error,
        *m.local.get(i+1).ok_or(wire::HANDLE)?, *m.local.get(i+4).ok_or(wire::HANDLE)?];
    if data.iter().zip(args).any(|(a,b)| a != b) ||
       expected.iter().enumerate().any(|(j,n)| {
           !inherit.get(j*8..j*8+8).is_some_and(|v| v.iter().zip(n.to_le_bytes()).all(|(&a,b)| a == b))
       }) {
        return Err(wire::DENIED);
    }
    Ok(())
}

fn park(g: &mut Guard, index: usize, plan: &Plan) -> Result<(), u32> {
    if plan.deadline == 0 { return Err(wire::AGAIN); }
    let w = Waiting { key: index, subject: plan.subject, op: plan.operation };
    if g.store().first.waiting.replace(w).is_some() { invariant(); }
    let result = unsafe { crate::os_thread_park_v1(key(index), plan.deadline) };
    if g.store().first.waiting.take().is_none() { invariant(); }
    match result {
        crate::PARK_WAKE => Ok(()),
        crate::PARK_TIMEOUT => Err(wire::TIMEOUT),
        crate::PARK_CANCEL => Err(wire::CANCELLED),
        _ => Err(wire::DENIED),
    }
}

// Only the actual ledger can return a waiting child's result. A service
// callback, the startup data or a notification cannot manufacture one.
fn wait(g: &mut Guard, plan: &Plan) -> wire::Reply {
    loop {
        if !active(g) { return err(wire::DENIED); }
        let Some(m) = g.store().first.member else { return err(wire::DENIED); };
        if !m.children.contains(&plan.subject) { return err(wire::CHILD); }
        let Some((i,r)) = g.store().slots.iter_mut().enumerate().find(|(_,r)|
            r.pid == plan.subject && r.parent == m.identity.owner.pid) else { return err(wire::CHILD); };
        if r.task == 0 {
            let why = match r.reason {
                0x101 => wire::EXITED,
                0x103 if r.value == 0 => wire::FAULT,
                0x102 | NO_RETURN if r.value == 0 => wire::TERMINATED,
                _ => return err(wire::UNAVAILABLE),
            };
            if !crate::release(i,r) { return err(wire::RETRY); }
            let result = (u64::from(why) << 32) | u64::from(r.value);
            *r = EMPTY;
            return ok(result);
        }
        if let Err(e) = park(g, i, plan) { return err(e); }
    }
}

pub(in super::super) fn dispatch(g: &mut Guard, call: wire::Call, plan: Plan) -> wire::Reply {
    if plan.operation == wire::INFO {
        return ok(0x0f | (1 << wire::SPAWN) | (1 << wire::WAIT) | (1 << wire::WRITE) |
                 (1 << wire::SEND) | (1 << wire::RECV));
    }
    if plan.operation == wire::WAIT { return wait(g, &plan); }
    if !matches!(plan.operation, wire::SPAWN | wire::WRITE | wire::SEND | wire::RECV) {
        return err(wire::UNAVAILABLE);
    }
    loop {
        let result = attempt(g, call, &plan);
        if result.status != u64::from(wire::AGAIN) || plan.operation == wire::SPAWN {
            return result;
        }
        if let Err(e) = park(g, 0, &plan) { return err(e); }
        if !active(g) { return err(wire::DENIED); }
    }
}

#[inline(never)]
fn attempt(g: &mut Guard, call: wire::Call, plan: &Plan) -> wire::Reply {
    let first = &g.store().first;
    let (Some(m), Some(perform)) = (first.member, first.source.and_then(|s| s.perform))
        else { return err(wire::DENIED); };
    let Some(i) = m.local.iter().position(|n| *n == plan.subject) else { return err(wire::HANDLE); };
    let owner = m.identity.owner;
    let space = sealed(0, owner.space);
    let mut req = Request {
        identity: m.identity, subject: plan.subject, deadline: plan.deadline,
        op: plan.operation, slot: i as u32, bytes: plan.bytes, reserved: 0, data: [0; 256],
    };
    let available = |g: &mut Guard, n: usize| (0..n).all(
        |j| m.ready & (1 << j) != 0 && children::live(g.store(), j).is_some());
    match (plan.operation, i) {
        (wire::SPAWN, 5 | 10 | 15) => {
            let n = i / 5 - 1;
            if m.children[n] != 0 || !available(g,n) { return err(wire::DENIED); }
            if let Err(e) = child_args(&m, space, plan, i) { return err(e); }
            return children::spawn(g, &m, n);
        }
        (wire::WRITE, 1 | 2) | (wire::SEND, 3 | 8 | 13 | 18) => {
            let Some(data) = read(space, plan.address, plan.bytes as usize) else { return err(wire::RANGE); };
            if plan.operation == wire::SEND {
                let expected: &[u8] = if i == 3 {
                    if !available(g,3) { return err(wire::DENIED); }
                    b"ready-v1"
                } else {
                    if children::live(g.store(), i / 5 - 1).is_none() { return err(wire::DENIED); }
                    b"stop-v1"
                };
                if plan.bytes as usize != expected.len() || data.iter().zip(expected).any(|(a,b)| a != b) {
                    return err(wire::DENIED);
                }
            }
            req.data = data;
        }
        (wire::RECV, 4) => (),
        (wire::RECV, 7 | 12 | 17) if children::live(g.store(), i/5-1).is_some() => (),
        _ => return err(wire::DENIED),
    }
    if i >= 5 { return children::parent_io(g, i/5-1, plan, &req.data); }
    let answer = if plan.operation == wire::RECV {
        unsafe { os_user_space_init_receive_v1(space, plan.address, &req, perform) }
    } else { unsafe { perform(&req) } };
    let result = wire::Reply { status: answer.status, value: answer.value };
    if !unsafe { os_native_reply_valid_v1(call, result) } { invariant(); }
    if result.status == 0 && (i == 3 || i == 4) {
        children::supervisor(g.store(), i == 3);
    }
    result
}
