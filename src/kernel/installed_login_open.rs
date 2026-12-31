// Fixed role-5, pre-READY enrollment and abandonment. Each WRITE
// supplies only an opcode. All identity, authority and timing come from the original
// assignment, resident group and still parked parent; none from bytes.
use super::*;
#[path = "installed_login_runtime.rs"]
mod runtime;

extern "C" {
    fn os_installed_login_probe_v1(proof: &LoginOpen) -> bool;
    fn os_installed_login_ack_v1(proof: &LoginOpen) -> bool;
    fn os_installed_login_drop_v1(original: &LoginOpen) -> bool;
}

const OPEN: [u8;8] = *b"auth-v1\0";
const DROP: [u8;8] = *b"drop-v1\0";

#[derive(Clone, Copy)]
enum Phase { New, Opening, Linked(u64), Closing(u64) }

pub(super) struct Admission {
    assigned: Assignment, requested: u64, phase: Phase, reply: Option<LoginOpen>, running: Option<LoginOpen>,
}
impl Admission {
    pub(super) fn new(assigned: Assignment, requested: u64) -> Self {
        Self { assigned, requested, phase: Phase::New, reply: None, running: None }
    }

    // Kernel grant, storage pair and terminal must be the ones present
    // at the actual metadata copy, not replacement objects in live slots.
    fn check(s: &Store, grant: &Grant, end: u64) -> Result<(),u32> {
        let w = &s.first.workers;
        let a = &w.io.admission.as_ref().ok_or(DENIED)?.assigned;
        if !w.io.assigned || !Assignment::open(s) || a.grant != *grant ||
           a.end != end || w.io.login_end != end || end == 0 || end == u64::MAX ||
           w.jobs[0].is_none_or(|j| j.worker.generation != a.mount) ||
           w.jobs[1].is_none_or(|j| j.worker.generation != a.device) {
            return Err(DENIED);
        }
        if unsafe { os_ticks() } >= end { return Err(wire::TIMEOUT); }
        Ok(())
    }

    pub(super) fn request(g: &mut Guard, grant: Grant, space: Space, plan: Plan) -> wire::Reply {
        if g.supervisor || g.task != grant.worker.owner.task || plan.bytes != 8 ||
            plan.deadline == 0 || plan.deadline == u64::MAX ||
            plan.subject != grant.local.output || authority::starting_login(&grant,true).is_none() {
            return err(DENIED);
        }
        let end = g.store().first.workers.io.login_end;
        if let Err(e) = Self::check(g.store(),&grant,end) { return err(e); }
        let Some(a) = &mut g.store().first.workers.io.admission else { return err(DENIED); };
        if a.requested != plan.deadline { return err(DENIED); }
        let Some(input) = read(space,plan.address,8) else { return err(wire::RANGE); };
        // Spend before parking, including on cancellation or lost replies.
        // The release names no ticket; only the ledger remembers the ACK.
        let command = match a.phase {
            Phase::New if input[..8] == OPEN => { a.phase = Phase::Opening; OPEN }
            Phase::Linked(id) if input[..8] == DROP => { a.phase = Phase::Closing(id); DROP }
            _ => return err(DENIED),
        };
        // Never park a user pointer. No console-side output span for WRITE.
        let safe = Plan { deadline:end,address:0,..plan };
        exchange(g,2,3,&safe,command)
    }

    fn proof(s: &Store, grant: Grant, serial: u64, executing: bool) -> Result<LoginOpen,u32> {
        let io = &s.first.workers.io;
        let a = io.admission.as_ref().ok_or(DENIED)?;
        let end = a.assigned.end;
        Self::check(s,&grant,end)?;
        let wait = Assignment::parent_wait(s,&grant)?;
        if serial == 0 || !wait.sleeping ||
           wait.reply.is_none_or(|r| r.status != u64::from(wire::AGAIN) || r.value != 0) ||
           io.login_wait != Some((wait.offer.serial,wait.deadline)) || end > wait.deadline {
            return Err(DENIED);
        }
        let (alias,terminal,key) = authority::opening(&grant,executing).ok_or(DENIED)?;
        let Mounts { root, home } = unsafe { os_installed_storage_mounts_v1(grant.init.epoch) };
        if alias != a.assigned.alias || root != a.assigned.root || home != a.assigned.home ||
            !unsafe { os_installed_storage_committed_v1(grant.init.epoch) } { return Err(DENIED); }
        if unsafe { os_ticks() } >= end { return Err(wire::TIMEOUT); }
        let streams = grant.objects;
        Ok(LoginOpen { init:grant.init,worker:grant.worker,
            input:streams.input,output:streams.output,error:streams.error,
            root,home,terminal,key,alias,deadline:end,serial })
    }

    fn parked(s: &mut Store, x: Exchange) -> Result<(LoginOpen,Option<u64>),u32> {
        x.check(s)?;
        let w = &s.first.workers;
        let grant = w.jobs[2].ok_or(DENIED)?;
        let r = x.offer;
        if x.caller != 3 || x.n != 2 || x.capacity != 8 || x.address != 0 ||
            x.deadline != r.deadline || x.deadline != w.io.login_end || r.op != wire::WRITE ||
            r.handle != grant.local.output || r.current != grant.worker.into() ||
            r.bytes != 8 || r.role != 3 || r.reserved != 0 ||
            w.io.selected().is_none_or(|q| q.offer.serial != r.serial || q.reply.is_some()) {
            return Err(DENIED);
        }
        let closing = match w.io.admission.as_ref().ok_or(DENIED)?.phase {
            Phase::Opening if r.data == OPEN => None,
            Phase::Closing(id) if r.data == DROP && id != 0 && id < r.serial => Some(id),
            _ => return Err(DENIED),
        };
        Assignment::waiting(s,&grant)?;
        Ok((Self::proof(s,grant,r.serial,false)?,closing))
    }

    #[inline(never)]
    pub(super) fn probe(x: Exchange) -> Result<(LoginOpen,Option<u64>),u32> {
        let (proof,closing) = {
            let mut g = Guard::enter().ok_or(DENIED)?;
            if !g.supervisor { return Err(DENIED); }
            Self::parked(g.store(),x)?
        };
        // No guard or borrow across either call. Opening is tentative
        // until receipt. Dropping is irreversible BEFORE any reply, even
        // if the second parked check fails or the worker never wakes up.
        let accepted = match closing {
            None => unsafe { os_installed_login_probe_v1(&proof) },
            Some(serial) => unsafe { os_installed_login_drop_v1(&LoginOpen { serial, ..proof }) },
        };
        if unsafe { os_ticks() } >= proof.deadline { return Err(wire::TIMEOUT); }
        accepted.then_some((proof,closing)).ok_or(DENIED)
    }

    #[inline(never)]
    pub(super) fn finish(s: &mut Store, x: Exchange, result: Result<(LoginOpen,Option<u64>),u32>)
            -> Result<u64,u32> {
        let (proof,closing) = result?;
        if (proof,closing) != Self::parked(s,x)? { return Err(DENIED); }
        let a = s.first.workers.io.admission.as_mut().ok_or(DENIED)?;
        a.reply = Some(proof);
        Ok(8)
    }

    // Only the actual returning task may consume an exact successful
    // console reply. No held owner state to unwind on a failed park.
    pub(super) fn receive(g: &mut Guard, serial: u64, reply: wire::Reply) -> wire::Reply {
        let Some(proof) = g.store().first.workers.io.admission.as_mut().and_then(|a| a.reply.take())
            else { return if reply.status == 0 { err(DENIED) } else { reply }; };
        if reply.status != 0 { return reply; }
        if g.supervisor || g.task != proof.worker.owner.task || reply.value != 8 { return err(DENIED); }
        let Some(grant) = live(g.store(),2) else { return err(DENIED); };
        match Self::proof(g.store(),grant,serial,true) {
            Ok(actual) if actual == proof => {
                // Bounded worker-side confirmation under the original
                // single hold. No recursive issuer or console dispatch.
                let io = &mut g.store().first.workers.io;
                let Some(a) = &mut io.admission else { return err(DENIED); };
                match a.phase {
                    Phase::Opening if unsafe { os_installed_login_ack_v1(&proof) } => {
                        a.phase = Phase::Linked(serial);
                    }
                    Phase::Closing(_) => { io.admission = None; }
                    _ => return err(DENIED),
                }
                reply
            }
            Err(e) => err(e),
            _ => err(DENIED),
        }
    }
}
