//! Pure comparison for the isolated credential owner. No authority, I/O,
//! caller-selected provider, verifier bytes or state transitions here.
use crate::{header, valid, Binding, Challenge, Deployment, Serial, HEADER};
use first_account::{HomeLocation, DIRECTORY};

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Pending { Submitted, Drawn }

/// Independently retained metadata, not derived from the candidate read.
/// Only the owner can establish the real service, custody and lifetime.
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Snapshot {
    pub binding: Binding,
    pub inventory: Serial,
    pub lease: Serial,
    pub challenge: Challenge,
    pub phase: Pending,
}

/// Projection of one already-authorized, structurally checked read.
/// Never pass the random suffix, verifier or a login input here.
pub struct Read<'a> {
    pub view: u64,
    pub inventory: u64,
    pub root: u64,
    pub home: u64,
    pub ids: &'a [u8; 64],
    pub seed: &'a [u8; 120],
    pub header: &'a [u8; HEADER],
}

/// None for a failed read, absent, retired or no-longer-pending owner.
/// Equality cannot prove independent provenance, freshness or login.
pub fn consistent(
    expected: Deployment, before: Option<&Snapshot>, after: Option<&Snapshot>,
    start: u64, end: u64, read: Option<&Read<'_>>,
) -> bool {
    let (Some(a), Some(b), Some(r)) = (before, after, read) else { return false; };
    let (binding, c) = (&a.binding, &a.challenge);
    if core::ptr::eq(a, b) || a != b || binding.service != c.request.service
        || c.deadline == u64::MAX || start > end || end >= c.deadline
        || c.deadline - start > 30 * u64::from(binding.tick_hz.get())
        || expected.validate(binding.view).is_err() || !valid(&c.account, c.password)
        || c.account.home.attrs != DIRECTORY
    {
        return false;
    }
    let root = binding.view.root;
    let home = match binding.view.home {
        HomeLocation::InRoot => 0,
        HomeLocation::Mounted(m) => m.mount_generation.get(),
        HomeLocation::Unavailable => return false,
    };
    let epochs = [r.view, r.inventory, r.root, r.home];
    if r.view != root.view_generation.get() || r.inventory != a.inventory.get()
        || r.root != root.mount_generation.get() || r.home != home
        || epochs.iter().enumerate().any(|(i, x)| epochs[..i].contains(x))
    {
        return false;
    }

    // Reuse the credential library's canonical nonsecret metadata. MFAC
    // v1 is always locked, including when every compared field matches.
    let h = header(expected, &c.account, c.password);
    let s = r.seed;
    r.header == &h && r.ids[..] == h[72..] && &s[..5] == b"MFAC\x01"
        && s[5] == h[7] && s[6..8] == [1, 0] && s[8..16] == h[16..24]
        && s[16..24] == h[40..48] && s[24..32] == u64::from(DIRECTORY.mode).to_le_bytes()
        && s[32..96] == h[72..] && s[96..] == h[48..72]
}
