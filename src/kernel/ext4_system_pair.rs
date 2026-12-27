// Private v1 reader for a continually held pair. No mount, general
// pathname API or execution grant. Never reuse the single-disk seal
// for these journaled filesystems: only the pages actually visited by
// this fixed projection are compared across operations.
use super::*;
use crate::PairSample;
use core::marker::PhantomData;

#[cfg(os_home_pair_account)]
#[path = "ext4_pair_account.rs"]
pub(crate) mod account;

pub const FILE_LIMIT: usize = LIMIT;

/// A fixed MRDSYS file, not an arbitrary disk pathname.
#[derive(Clone, Copy)]
pub struct File(usize);

impl File {
    pub fn named(path: &[u8]) -> Option<Self> {
        LAYOUT.iter().position(|e| e.role.is_some() && same_name(path, e.path.as_bytes())).map(Self)
    }
}

struct Trace<const N: usize> {
    keys: [(u32, u32); N],
    hashes: [[u8; 32]; N],
    used: usize,
}

impl<const N: usize> Trace<N> {
    const EMPTY: Self = Self { keys: [(0, 0); N], hashes: [[0; 32]; N], used: 0 };

    fn compare(&mut self, pages: &Pages) -> Option<()> {
        if pages.used == 0 || pages.used > N || (self.used != 0 && self.used != pages.used) {
            return None;
        }
        for (i, (&key, block)) in pages.keys.iter().zip(&pages.blocks).take(pages.used).enumerate() {
            let hash = digest(block)?;
            let saved_key = self.keys.get_mut(i)?;
            let saved_hash = self.hashes.get_mut(i)?;
            if self.used == 0 {
                *saved_key = key;
                *saved_hash = hash;
            } else if *saved_key != key || !same_name(saved_hash, &hash) {
                return None;
            }
        }
        self.used = pages.used;
        Some(())
    }
}

// One HOME superblock, peer page, descriptor, two bitmaps, one inode
// table page, one root directory block, one internal journal header.
// Locked account: one further inode table and the home directory.
const HOME_CAP: usize = if cfg!(os_home_pair_account) { 10 } else { 8 };
pub(super) struct Reads { home: Trace<HOME_CAP>, system: Trace<CAP> }
impl Reads {
    pub(super) const EMPTY: Self = Self { home: Trace::EMPTY, system: Trace::EMPTY };
}

enum Phase { Home, System, Complete(usize), Lost }

/// Single outstanding read set in this separate library. A failed or
/// out-of-order visit poisons it. No controller, media or write rights.
pub struct Inspection {
    phase: Phase,
    bsp: PhantomData<*mut ()>,
    #[cfg(os_home_pair_account)]
    pin: account::AccountPin,
}

impl Inspection {
    /// # Safety
    /// Only the trusted pair owner, under continuous exclusion on BOTH
    /// devices, after independent approval. One instance per boot view.
    /// The private workspace lock is NOT a device or deployment lease.
    pub unsafe fn reserve(#[cfg(os_home_pair_account)] pin: account::AccountPin) -> Option<Self> {
        #[cfg(os_home_pair_account)]
        if !pin.valid() { return None; }
        if BUSY.swap(true, Ordering::Acquire) { return None; }
        Some(Self { phase: Phase::Home, bsp: PhantomData,
                    #[cfg(os_home_pair_account)] pin })
    }

    /// # Safety
    /// The paired BSP visitor lends a fresh view and the original
    /// protected record and samples. Do not proceed after any driver or
    /// owner failure, including a failed post-visit inventory check.
    pub unsafe fn visit(&mut self, view: *const View, record: &[u8; RECORD_SIZE],
                        pair: &[PairSample; 2], home: bool, file: Option<File>) -> bool {
        let phase = core::mem::replace(&mut self.phase, Phase::Lost);
        if !matches!((phase, home, file), (Phase::Home, true, None) |
                                          (Phase::System, false, _)) { return false; }
        let Ok(mut source) = (unsafe { volume(view) }) else { return false; };
        let Some(item) = Deployment::decode(record) else { return false; };
        let Some(other) = item.home else { return false; };
        // SAFETY: the unique Inspection owns BUSY for its whole lifetime.
        // The raw pages are temporary; only their ordered identities and
        // digests can survive an operation. No caller buffer is in scope.
        let scratch = unsafe { &mut *PRIVATE.0.get() };
        let result = review(&mut source, scratch, &item, other.fs_uuid, pair, home, file,
                            #[cfg(os_home_pair_account)] &self.pin);
        unsafe { core::ptr::from_mut(&mut scratch.pages).write_bytes(0, 1); }
        let Some(next) = result else { scratch.data.fill(0); return false; };
        self.phase = next;
        true
    }

    /// # Safety
    /// Only after both visitors, the original preflight and the trusted
    /// owner have confirmed this very operation. Private kernel output.
    pub unsafe fn finish(&mut self, out: Option<&mut [u8; LIMIT]>) -> Option<usize> {
        let Phase::Complete(n) = core::mem::replace(&mut self.phase, Phase::Lost) else { return None; };
        let data = unsafe { &mut (*PRIVATE.0.get()).data };
        let ok = match out {
            Some(dest) if n > 0 => {
                dest.copy_from_slice(data);
                true
            }
            None if n == 0 => true,
            _ => false,
        };
        data.fill(0);
        if !ok { return None; }
        self.phase = Phase::Home;
        Some(n)
    }
}

impl Drop for Inspection {
    fn drop(&mut self) {
        // SAFETY: all fields accept zero. No outstanding loan at release.
        unsafe { PRIVATE.0.get().write_bytes(0, 1); }
        BUSY.store(false, Ordering::Release);
    }
}

#[inline(never)]
fn review(source: &mut Volume<'_>, scratch: &mut Scratch, item: &Deployment,
          other: Guid, pair: &[PairSample; 2], home: bool, file: Option<File>,
          #[cfg(os_home_pair_account)] pin: &account::AccountPin) -> Option<Phase> {
    let mut loan = Volume(source.0, source.1, Some(&mut scratch.pages));
    if home {
        let _projection = crate::ext4_journal::project(&mut loan, &pair[1], &pair[0], other,
                                                       item.root.fs_uuid).ok()?;
        #[cfg(os_home_pair_account)]
        account::home(&mut loan, _projection, pin).ok()?;
        scratch.pages.confirm(source).ok()?;
        scratch.reads.home.compare(&scratch.pages)?;
        return Some(Phase::System);
    }

    let mut tree = [None; NODES];
    capture(&mut loan, item.root.fs_uuid, &mut tree, other, pair,
            #[cfg(os_home_pair_account)] (item, pin)).ok()?;
    scratch.pages.confirm(source).ok()?;
    check(&scratch.pages, &tree, &mut scratch.data, item, None)?;
    scratch.reads.system.compare(&scratch.pages)?;
    // The selected body must be from the same immutable capture checked
    // above. Keep no bytes of other files or of the final block's tail.
    scratch.data.fill(0);
    let n = match file {
        None => 0,
        Some(File(i)) => scratch.pages.file(tree.get(i)?.as_ref()?, &mut scratch.data)?.len(),
    };
    Some(Phase::Complete(n))
}
