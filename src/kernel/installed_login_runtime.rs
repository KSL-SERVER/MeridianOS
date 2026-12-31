// Private, attested role-5 phase driver. Status only: no request ID,
// account, challenge, task, terminal, callback or authority in either
// direction. READ and the two exact WRITE verbs reuse the original grant.
use super::*;

extern "C" {
    fn os_installed_login_capable_v1(p: &LoginOpen) -> bool;
    fn os_installed_login_worker_v1(p: &LoginOpen) -> bool;
    fn os_installed_login_drive_v1(p: &LoginOpen, action: u32, end: u64) -> u32;
    fn os_installed_login_abandon_v1(p: &LoginOpen);
}
const REDEEM: [u8;8] = *b"join-v1\0";
const QUIT: [u8;8] = *b"quit-v1\0";
const STEP: u32 = 1;
const JOIN: u32 = 2;
const CLOSE: u32 = 3;

fn action(op: u32, data: [u8;8]) -> Option<u32> {
    match op {
        wire::READ if data == [0;8] => Some(STEP),
        wire::WRITE if data == REDEEM => Some(JOIN),
        wire::WRITE if data == QUIT => Some(CLOSE),
        _ => None,
    }
}
impl Exchange {
    pub(in super::super) fn runtime(&self) -> bool {
        self.n == 2 && self.caller == 3 && self.capacity == 8 &&
            action(self.offer.op,self.offer.data).is_some()
    }
}

impl Admission {
    // A complete independently registered runtime must be reachable
    // under the same link. Check again at the actual READY send.
    pub(in super::super) fn supported(s: &Store,grant: Grant,executing: bool) -> Option<LoginOpen> {
        let a = s.first.workers.io.admission.as_ref()?;
        let Phase::Linked(serial) = a.phase else { return None; };
        if a.running.is_some() { return None; }
        let p = Self::proof(s,grant,serial,executing).ok()?;
        (unsafe { os_installed_login_capable_v1(&p) && os_ticks() < p.deadline }).then_some(p)
    }

    pub(in super::super) fn running(s: &Store) -> Option<LoginOpen> {
        s.first.workers.io.admission.as_ref()?.running
    }

    pub(in super::super) fn sent(s: &mut Store, proof: LoginOpen) {
        let Some(a) = &mut s.first.workers.io.admission else { invariant(); };
        if a.running.replace(proof).is_some() { invariant(); }
    }

    fn original(s: &mut Store,grant: Grant,executing: bool,op: u32) -> Result<LoginOpen,u32> {
        let w = &s.first.workers;
        let a = w.io.admission.as_ref().ok_or(DENIED)?;
        let p = a.running.ok_or(DENIED)?;
        let pair = unsafe { os_installed_storage_mounts_v1(grant.init.epoch) };
        if !w.io.assigned || !matches!(a.phase,Phase::Linked(n) if n == p.serial) ||
           a.assigned.grant != grant || p.init != grant.init || p.worker != grant.worker ||
           (p.root,p.home) != (pair.root,pair.home) ||
           w.jobs[0].is_none_or(|j| j.worker.generation != a.assigned.mount) ||
           w.jobs[1].is_none_or(|j| j.worker.generation != a.assigned.device) ||
           !unsafe { os_installed_storage_committed_v1(grant.init.epoch) } { return Err(DENIED); }
        match authority::runtime(&grant,&p,executing,op == CLOSE) {
            Some(false) if op == STEP && unsafe { os_ticks() } < p.deadline => Err(wire::AGAIN),
            Some(true) if op == CLOSE => Ok(p),
            Some(true) if ready_login(s).is_some() => Ok(p),
            _ => Err(DENIED),
        }
    }

    pub(in super::super) fn call(g: &mut Guard, grant: Grant, space: Space,
                                  plan: Plan) -> wire::Reply {
        if g.supervisor || g.task != grant.worker.owner.task || plan.bytes != 8 ||
            plan.deadline == 0 || plan.deadline == u64::MAX { return err(DENIED); }
        let now = unsafe { os_ticks() };
        if plan.deadline <= now || plan.deadline - now > 30 * u64::from(unsafe { os_process_tick_hz_v1 }) {
            return err(wire::TIMEOUT);
        }
        let mut data = [0;8];
        if plan.operation == wire::WRITE && plan.subject == grant.local.output {
            let Some(b) = read(space,plan.address,8) else { return err(wire::RANGE); };
            for (dst,byte) in data.iter_mut().zip(b) { *dst = byte; }
        } else if plan.operation != wire::READ || plan.subject != grant.local.input { return err(DENIED); }
        let Some(op) = action(plan.operation,data) else { return err(DENIED); };
        let p = match Self::original(g.store(),grant,true,op) {
            Ok(p) => p, Err(code) => return err(code),
        };
        // All terminal operations requiring the real worker run here,
        // before parking. Neither a supervisor nor a callback impersonates it.
        if op == STEP && !unsafe { os_installed_login_worker_v1(&p) } {
            unsafe { os_installed_login_abandon_v1(&p); }
            return err(DENIED);
        }
        let address = if op == STEP { plan.address } else { 0 };
        let reply = exchange(g,2,3,&Plan { address,..plan },data);
        if reply.status == 0 && reply.value == 8 && live(g.store(),2) == Some(grant) &&
            Self::original(g.store(),grant,true,op) == Ok(p) && unsafe { os_ticks() } < plan.deadline {
            return reply;
        }
        if op == CLOSE && reply.status == u64::from(wire::AGAIN) { return reply; }
        unsafe { os_installed_login_abandon_v1(&p); }
        if reply.status == 0 { err(DENIED) } else { reply }
    }

    fn pending(s: &mut Store, x: Exchange) -> Result<(LoginOpen,u32,Space),u32> {
        let space = x.check(s)?;
        let w = &s.first.workers;
        let grant = w.jobs[2].ok_or(DENIED)?;
        let r = x.offer;
        let op = action(r.op,r.data).ok_or(DENIED)?;
        let handle = if op == STEP { grant.local.input } else { grant.local.output };
        if !x.runtime() || (op != STEP && x.address != 0) || x.deadline != r.deadline ||
            r.handle != handle || r.current != grant.worker.into() || r.role != 3 ||
            r.bytes != 8 || r.reserved != 0 ||
            w.io.selected().is_none_or(|q| q.offer.serial != r.serial || q.reply.is_some()) {
            return Err(DENIED);
        }
        Ok((Self::original(s,grant,false,op)?,op,space))
    }

    #[inline(never)]
    pub(in super::super) fn drive(x: Exchange) -> Result<(LoginOpen,u32,u32),u32> {
        let (p,op,_) = {
            let mut g = Guard::enter().ok_or(DENIED)?;
            if !g.supervisor { return Err(DENIED); }
            Self::pending(g.store(),x)?
        };
        let result = unsafe { os_installed_login_drive_v1(&p,op,x.deadline) };
        Ok((p,op,result))
    }

    #[inline(never)]
    pub(in super::super) fn complete(s: &mut Store, x: Exchange,
                                     response: Result<(LoginOpen,u32,u32),u32>) -> Result<u64,u32> {
        let (p,op,result) = response?;
        let finish = (|| {
            let (actual,kind,space) = Self::pending(s,x)?;
            if p != actual || kind != op { return Err(DENIED); }
            match (op,result) {
                (STEP,1|2) => {
                    let event = [1,result as u8,0,0,0,0,0,0];
                    x.output(space,8,event.as_ptr()).then_some(8).ok_or(wire::RANGE)
                }
                (JOIN|CLOSE,1) => Ok(8),
                (CLOSE,3) => Err(wire::AGAIN),
                _ => Err(DENIED),
            }
        })();
        if finish.is_err() && finish != Err(wire::AGAIN) {
            unsafe { os_installed_login_abandon_v1(&p); }
        }
        finish
    }
}
