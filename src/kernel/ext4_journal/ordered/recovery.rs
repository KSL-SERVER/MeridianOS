//! Finish only an explicitly authorized transaction on a disposable
//! offline copy. Never accept a public audit result as permission.
use super::{
    audit::{self, Position}, inspect_with, log, plan, valid_binding,
    Access, Binding, Error, Exclusive, Step, Update, Workspace,
};
use crate::{u32le, Identity, Invalid, NotPublic};

/// The provider must independently authorize the exact prior operation
/// and log sequence, on this copy and lease. A normal write grant does
/// not suffice. Review is performed before examination and again before
/// any change. The exclusive binding remains in effect across both.
pub trait Authorized: Exclusive {
    fn allows(&mut self, id: &Binding, op: &Update<'_>, sequence: u32) -> bool;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Completion {
    /// Restored the two committed home blocks and closed the log.
    Applied,
    /// Home blocks were already current; flushed, verified and closed.
    Finalized,
    /// No I/O other than reads. The clean result matches now; this is
    /// NOT proof of the transaction that produced it.
    CleanMatch,
}

fn resume<T: Authorized>(io: &mut T, id: &Binding, op: &Update<'_>, sequence: u32,
                         work: &mut Workspace) -> Result<Completion, Error> {
    if !valid_binding(id) || !plan::valid(op) || !(1..u32::MAX).contains(&sequence) {
        return Err(Error::Rejected(Invalid as u32));
    }
    if !io.allows(id, op, sequence) { return Err(Error::Rejected(NotPublic as u32)); }
    let pages = &mut work.images;
    // Dispatch only. Neither branch trusts this first read. Each checks
    // the exact required superblock state, checksums and log on its own.
    let decision = inspect_with(id, &mut work.read, |i, b| io.read(id, i, b), |v| {
        if u32le(v.block(0, 0)?, 1024 + 0x60)? & 4 != 0 {
            audit::verify(v, id, op, sequence, pages).map(Some)
        } else {
            let first = plan::completed(v, id, op, sequence, pages)?;
            let second = plan::completed(v, id, op, sequence, pages)?;
            if first != second { return Err(Identity); }
            Ok(None)
        }
    }).map_err(|e| Error::Rejected(e as u32))?;
    let Some((target, position)) = decision else { return Ok(Completion::CleanMatch); };
    if !io.allows(id, op, sequence) { return Err(Error::Rejected(NotPublic as u32)); }

    // The private postimages were reconstructed from the authorized
    // request and proven equal to the logged records (including escape).
    // Only validated home addresses reach the writer. Do not rewrite a
    // checkpointed file, create a new transaction, or advance twice.
    let mut a = Access { io, id, read: &mut work.read };
    log::finish(&mut a, &target, pages, position == Position::Original)?;
    a.inspect(|v| plan::confirm(v, id, op, &target, pages))
        .map_err(|_| Error::Unconfirmed(Step::Verify))?;
    Ok(match position {
        Position::Original => Completion::Applied,
        Position::Replaced => Completion::Finalized,
    })
}

/// Only a fully matched active commit may be finalized. Detached dirty
/// journals, uncommitted, mixed or unknown states are not recoverable by
/// this entry point. On Unconfirmed quarantine the copy and its lease.
pub fn finish<T: Authorized>(io: &mut T, id: &Binding, op: &Update<'_>, sequence: u32,
                             work: &mut Workspace) -> Result<Completion, Error> {
    let result = resume(io, id, op, sequence, work);
    work.clear();
    result
}
