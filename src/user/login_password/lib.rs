//! Credential-side worker, not a logind plugin or a grant. The protected
//! provider must independently authorize each operation. See README.md.
#![no_std]
#![deny(unsafe_code)]

#[allow(unsafe_code)]
mod crypto;

#[cfg(os_ext4_login_slot)]
pub mod offline_v1;

#[cfg(all(os_installed_login_vault, os_ext4_login_slot))]
compile_error!("installed record loans and offline writes are separate credential builds");

#[cfg(os_installed_login_vault)]
#[allow(unsafe_code)]
mod installed_read;
#[cfg(os_installed_login_vault)]
pub mod installed_v1;

use core::num::NonZeroU64 as Serial;
use crypto::Scratch;
use first_account::{Deployment, View, CATALOGUE};
use logind::{
    Account, Binding, Challenge, Lookup, PasswordRef, Request, Result, Unavailable, Verification,
};

pub const MAX_BYTES: usize = 256;
pub const RANDOM_BYTES: usize = 16;
const HEADER: usize = 136;
const PREFIX: usize = HEADER + RANDOM_BYTES;
const TAG: usize = 32;
const ROUNDS: u32 = 600_000;
pub const RECORD_BYTES: usize = PREFIX + TAG;

/// No status snapshot or clock substitute. Every call must actually obtain
/// the whole array from a currently healthy, deployment-trusted CSPRNG.
pub trait RandomV1 {
    fn fill(&mut self, out: &mut [u8; RANDOM_BYTES]) -> Result<()>;
}

/// Protected unpublished target, not the locked MFAC seed. The provider
/// owns its allocation and the later transaction, never this worker.
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Reservation {
    pub view: View,
    pub account: Account,
    pub password: PasswordRef,
}

pub trait EnrollmentV1: RandomV1 {
    /// Exclusive setup or authorized change. Revalidate the protected
    /// account, HOME, deployment, reservation and new nonreused revision.
    fn reservation(&self) -> Result<Reservation>;
    /// Consume one confirmed, policy-approved secret from secure custody.
    fn take_confirmed(&mut self, target: &Reservation, out: &mut [u8; MAX_BYTES]) -> Result<usize>;
    /// Recheck the reservation under lock. Never activate or grant access.
    fn stage(&mut self, target: &Reservation, record: &[u8; RECORD_BYTES]) -> Result<()>;
}

/// The current store's protected metadata, not decoded from verifier bytes.
pub struct Metadata {
    pub subject: Lookup,
    pub reference: PasswordRef,
    pub file_length: usize,
}

pub trait VaultV1: RandomV1 {
    fn binding(&self) -> Result<Binding>;
    fn ticks(&self) -> Result<u64>;
    /// Only the current enabled ordinary subject of the captured attempt
    /// and its own active login record. None for absent or revoked data.
    /// Read atomically, even after take_once, never a truncated prefix.
    fn load(&self, request: Request, out: &mut [u8; RECORD_BYTES]) -> Result<Option<Metadata>>;
    /// Check exact transaction, terminal, rate limit, policy and deadline
    /// under lock; consume at most once even if the worker is restarted.
    /// None is denial. The provider owns cancellation and cleanup on loss.
    fn take_once(
        &mut self, challenge: &Challenge, out: &mut [u8; MAX_BYTES],
    ) -> Result<Option<usize>>;
}

fn valid(account: &Account, password: PasswordRef) -> bool {
    account.matches(account.name)
        && password.attrs == CATALOGUE
        && password.owner_claim == account.claim
}

// Re-encode trusted metadata. The entire header and random suffix make
// up the PBKDF2 salt; no on-disk value selects an algorithm or work factor.
fn header(deployment: Deployment, account: &Account, password: PasswordRef) -> [u8; HEADER] {
    let mut h = [0; HEADER];
    h[..7].copy_from_slice(b"MLPV\x01\x01\x01"); // version, login purpose, profile
    h[7] = if deployment.home.is_some() { 2 } else { 1 };
    h[8..12].copy_from_slice(&ROUNDS.to_le_bytes());
    h[12] = RANDOM_BYTES as u8;
    h[13] = TAG as u8;
    h[16..24].copy_from_slice(&account.claim.get().to_le_bytes());
    h[24..32].copy_from_slice(&account.revision.get().to_le_bytes());
    h[32..40].copy_from_slice(&password.revision.get().to_le_bytes());
    h[40..44].copy_from_slice(&account.identity.uid.to_le_bytes());
    h[44..48].copy_from_slice(&account.identity.gid.to_le_bytes());
    for (dst, src) in h[48..72].iter_mut().zip(account.name.as_bytes()) {
        *dst = *src;
    }
    h[72..88].copy_from_slice(&deployment.root.partuuid);
    h[88..104].copy_from_slice(&deployment.root.fs_uuid);
    if let Some(home) = deployment.home {
        h[104..120].copy_from_slice(&home.partuuid);
        h[120..136].copy_from_slice(&home.fs_uuid);
    }
    h
}

fn supplied(bytes: &[u8]) -> bool {
    // Reject sentinel values, not a test of entropy.
    bytes != [0; RANDOM_BYTES] && bytes != [0xff; RANDOM_BYTES]
}

fn input(bytes: &[u8; MAX_BYTES], length: usize) -> Option<&[u8]> {
    let secret = bytes.get(..length)?;
    if length < 15 || secret.iter().any(|&v| v == 0) || bytes[length..].iter().any(|&v| v != 0) {
        return None;
    }
    Some(secret)
}

/// Stage only. Never creates, unlocks or publishes an account.
pub fn prepare(
    expected: Deployment, pinned: View, store: Option<&mut dyn EnrollmentV1>,
) -> Result<()> {
    let store = store.ok_or(Unavailable)?;
    expected.validate(pinned).map_err(|_| Unavailable)?;
    let target = store.reservation()?;
    if target.view != pinned || !valid(&target.account, target.password) {
        return Err(Unavailable);
    }
    let mut record = Scratch([0; RECORD_BYTES]);
    let (prefix, tag) = record.0.split_at_mut(PREFIX);
    prefix[..HEADER].copy_from_slice(&header(expected, &target.account, target.password));
    let tag: &mut [u8; TAG] = tag.try_into().map_err(|_| Unavailable)?;
    store.fill((&mut prefix[HEADER..]).try_into().map_err(|_| Unavailable)?)?;
    if !supplied(&prefix[HEADER..]) {
        return Err(Unavailable);
    }
    {
        let mut secret = Scratch([0; MAX_BYTES]);
        let n = store.take_confirmed(&target, &mut secret.0)?;
        crypto::derive(
            input(&secret.0, n).ok_or(Unavailable)?,
            (&*prefix).try_into().map_err(|_| Unavailable)?,
            tag,
        );
    }
    if crypto::equal(tag, &[0; TAG]) || store.reservation()? != target {
        return Err(Unavailable);
    }
    store.stage(&target, &record.0)
}

fn load(
    expected: Deployment, pinned: Binding, vault: &dyn VaultV1, request: Request,
    out: &mut [u8; RECORD_BYTES],
) -> Result<Option<(Account, PasswordRef)>> {
    if vault.binding()? != pinned || request.service != pinned.service {
        return Err(Unavailable);
    }
    let Some(Metadata { subject: Lookup::Enabled(account), reference, file_length }) =
        vault.load(request, out)?
    else {
        return Ok(None);
    };
    if file_length != RECORD_BYTES
        || !valid(&account, reference)
        || out[..HEADER] != header(expected, &account, reference)
        || !supplied(&out[HEADER..PREFIX])
        || crypto::equal(out[PREFIX..].try_into().map_err(|_| Unavailable)?, &[0; TAG])
        || vault.binding()? != pinned
    {
        return Ok(None);
    }
    Ok(Some((account, reference)))
}

/// Read-only BrokerV1::login_password support. No secret, salt or derived
/// key crosses back to logind. A reference does not imply verification.
pub fn reference(
    expected: Deployment, pinned: Binding, vault: Option<&dyn VaultV1>, request: Request,
    owner: Serial,
) -> Result<Option<PasswordRef>> {
    let vault = vault.ok_or(Unavailable)?;
    expected.validate(pinned.view).map_err(|_| Unavailable)?;
    let mut record = Scratch([0; RECORD_BYTES]);
    match load(expected, pinned, vault, request, &mut record.0)? {
        Some((_, r)) if r.owner_claim == owner => Ok(Some(r)),
        _ => Ok(None),
    }
}

/// Run once in a protected worker behind BrokerV1::submit, never on
/// logind's polling thread. BrokerV1::check observes the result for this
/// exact challenge. Only the broker may redeem it, after revalidation.
pub fn verify(
    expected: Deployment, pinned: Binding, vault: Option<&mut dyn VaultV1>, challenge: &Challenge,
) -> Result<Verification> {
    let vault = vault.ok_or(Unavailable)?;
    expected.validate(pinned.view).map_err(|_| Unavailable)?;
    if vault.binding()? != pinned {
        return Err(Unavailable);
    }
    let start = vault.ticks()?;
    let deadline = challenge.deadline;
    if start >= deadline || deadline == u64::MAX
        || deadline - start > u64::from(pinned.tick_hz.get()) * 30
    {
        return Ok(Verification::Denied);
    }
    let subject = Some((challenge.account, challenge.password));
    let mut before = Scratch([0; RECORD_BYTES]);
    if load(expected, pinned, vault, challenge.request, &mut before.0)? != subject {
        return Ok(Verification::Denied);
    }
    // Require a live entropy service, including mandatory reseeding.
    // Existing records must still use their original salt, not this draw.
    {
        let mut fresh = Scratch([0; RANDOM_BYTES]);
        vault.fill(&mut fresh.0)?;
        if !supplied(&fresh.0) {
            return Err(Unavailable);
        }
    }
    let mut derived = Scratch([0; TAG]);
    let now;
    {
        let mut secret = Scratch([0; MAX_BYTES]);
        let Some(n) = vault.take_once(challenge, &mut secret.0)? else {
            return Ok(Verification::Denied);
        };
        let Some(password) = input(&secret.0, n) else {
            return Ok(Verification::Denied);
        };
        now = vault.ticks()?;
        if now < start || now >= deadline || vault.binding()? != pinned {
            return Ok(Verification::Denied);
        }
        crypto::derive(
            password, before.0[..PREFIX].try_into().map_err(|_| Unavailable)?, &mut derived.0,
        );
    }
    let matched = crypto::equal(&derived.0, before.0[PREFIX..].try_into().map_err(|_| Unavailable)?);
    let mut after = Scratch([0; RECORD_BYTES]);
    if load(expected, pinned, vault, challenge.request, &mut after.0)? != subject {
        return Ok(Verification::Denied);
    }
    let unchanged = crypto::equal(&before.0, &after.0);
    let end = vault.ticks()?;
    if !matched || !unchanged || end < now || end >= deadline || vault.binding()? != pinned {
        return Ok(Verification::Denied);
    }
    Ok(Verification::Checked)
}
