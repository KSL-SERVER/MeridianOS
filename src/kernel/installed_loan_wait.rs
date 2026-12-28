// A bounded scheduling hint, never a service grant or a request queue.
// Only the existing FIFO may actually run a read or receive a stop.
pub(super) struct Read {
    pub(super) serial: u64, pub(super) generation: u64, pub(super) end: u64,
}

enum Phase { Queued, StopPoll, Clock }
struct Pending { read: Read, phase: Phase }
pub(super) struct Wait {
    ticket: u64, target: usize, left: u8, slots: [Option<Pending>;2],
}

pub(super) enum Completion { Read(u64), EmptyStop, Failed }

impl Wait {
    pub(super) const EMPTY: Self = Self { ticket: 0, target: 0, left: 0, slots: [None,None] };
    // Each storage service has a single outstanding exchange. Only
    // dependencies ready *before* this spawn can have a periodic read.
    pub(super) fn begin(ticket: u64, target: usize, ready: u32,
                        mut queued: impl FnMut(usize, u32) -> Option<Read>) -> Self {
        if ticket == 0 || !matches!((target,ready), (1,1) | (2,3)) { return Self::EMPTY; }
        let mut w = Self { ticket, target, left: 4, ..Self::EMPTY };
        for (i,slot) in w.slots.iter_mut().enumerate().take(target) {
            let Some(read) = queued(i, bytes(i)) else { continue; };
            if read.serial != 0 && read.generation != 0 && !matches!(read.end,0 | u64::MAX) {
                *slot = Some(Pending { read, phase: Phase::Queued });
            }
        }
        w
    }

    // Called only after the live creation demand was rechecked. Spend
    // one shared turn even if another operation wins the FIFO or the
    // worker has not yet resumed. No extension on a later request.
    pub(super) fn defer(&mut self, ticket: u64, target: usize,
                        clock: impl FnOnce() -> (u64,u32),
                        current: impl Fn(usize, Option<u64>) -> Option<u64>) -> bool {
        if self.left == 0 || self.ticket != ticket || self.target != target ||
           self.slots.iter().all(Option::is_none) {
            *self = Self::EMPTY;
            return false;
        }
        let (now,hz) = clock();
        for (i,slot) in self.slots.iter_mut().enumerate() {
            let Some(p) = slot else { continue; };
            let serial = matches!(p.phase,Phase::Queued).then_some(p.read.serial);
            if now >= p.read.end || p.read.end-now > u64::from(hz) ||
               current(i,serial) != Some(p.read.generation) { *slot = None; }
        }
        if self.slots.iter().all(Option::is_none) { return false; }
        self.left -= 1;
        true
    }

    pub(super) fn retire(&mut self, i: usize) {
        if let Some(slot) = self.slots.get_mut(i) { *slot = None; }
    }

    // Only a full reply followed by the worker's single empty STOP
    // poll can retain its hint until the worker samples TICKS.
    pub(super) fn finish(&mut self, i: usize, serial: u64, generation: u64, result: Completion) {
        let Some(slot) = self.slots.get_mut(i) else { return; };
        let Some(p) = slot else { return; };
        if p.read.generation != generation { *slot = None; return; }
        match (&p.phase,result) {
            (Phase::Queued,Completion::Read(n)) if serial == p.read.serial &&
                n == u64::from(bytes(i)) => p.phase = Phase::StopPoll,
            (Phase::StopPoll,Completion::EmptyStop) if serial > p.read.serial => p.phase = Phase::Clock,
            _ => *slot = None,
        }
    }
}

fn bytes(i: usize) -> u32 { if i == 0 { 184 } else { 120 } }
