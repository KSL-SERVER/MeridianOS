//! Layout B only: fixed locked ROOT catalogue on a sealed no-journal
//! volume, plus the existing clean ordered HOME. No storage write path.
#![forbid(unsafe_code)]
use super::{catalogue_at, decode, inspect_with, path, reject, Binding, Error, Home, Slot, View, Workspace};
use crate::{group, inode, inode_block, lookup, lookup_dir, super_for, Block, Check, Identity,
            Invalid, LogState, NotFound, Route, Volume, ENTRIES};
use core::num::NonZeroU32;

pub struct Pin<'a> {
    pub view: View,
    pub record: u32,
    pub generation: NonZeroU32,
    pub account: &'a [u8],
    pub home: Home,
}

/// An independently authorized pair held exclusively across this check.
/// ROOT input MUST be verified against the live installed seal for the
/// same ROOT, not a fresh seal from this read. HOME is the ordered view.
/// Both before and after each read enforce the live complete binding.
pub trait Source {
    fn sealed_root(&mut self, id: &Binding, block: u32, page: &mut Block) -> bool;
    fn ordered_home(&mut self, id: &Binding, block: u32, page: &mut Block) -> bool;
}

fn root(v: &mut Volume<'_>, pin: &Pin<'_>, scratch: &mut [Block; 2]) -> Check<()> {
    let id = &pin.view.root;
    let sb = super_for(v.block(0, 0)?, id.blocks * 8, false, LogState::Idle)?;
    if sb.uuid != id.fs_uuid || sb.blocks != id.blocks { return Err(Identity); }
    let gd = group(v.block(0, 1)?, &sb)?;
    let [map, ids] = scratch;
    crate::ext4_allocation::allocation_sealed_root(v, &sb, &gd, map, ids)?;
    let Slot::Published(record) = catalogue_at(v, &sb, &gd, &pin.view)?.slot else {
        return Err(NotFound);
    };
    let (account, claim) = decode(&pin.view, &record.bytes)?;
    if record.inode != pin.record || record.generation != pin.generation ||
        account != pin.account || claim != pin.home.claim { return Err(Identity); }

    let root = inode(v.block(0, 4)?, &sb, 2, true, 0, false)?;
    let mut route = Route::root(root.block);
    let (n, 2) = lookup(v, &sb, &gd, &route, &root, Some(b"home"))?.ok_or(NotFound)?
        else { return Err(Identity); };
    let h = inode(v.block(0, inode_block(&sb, n)?)?, &sb, n, true, 0, false)?;
    if n < 12 || n == pin.view.directory || (h.uid, h.gid, h.mode, h.links) != (0, 0, 0o755, 2) {
        return Err(Identity);
    }
    route.descend(n, h.block)?;
    let mut children = [0; ENTRIES];
    lookup_dir(v, &sb, &gd, &route, &h, &mut children, None, None, true)?;
    if children[2] != 0 { return Err(Identity); }
    Ok(())
}

/// Exposes no records or handles, never reads HOME file bodies and
/// cannot write or flush either volume. No fallback or seal creation.
pub fn verify(source: &mut impl Source, pin: &Pin<'_>, work: &mut Workspace) -> Result<(), Error> {
    let result = (|| {
        let id = pin.view.home.ok_or(Invalid)?;
        if !pin.view.valid() || !super::plan::account(pin.account) ||
            !(12..=4096).contains(&pin.record) || pin.record == pin.view.directory ||
            !(12..=4096).contains(&pin.home.inode) ||
            id.epoch != pin.view.root.epoch || id.mount == pin.view.root.mount ||
            id.mount == id.view || pin.view.root.mount == id.view {
            return Err(Invalid);
        }
        let Workspace { read, scratch, .. } = work;
        inspect_with(&pin.view.root, read, |i, p| source.sealed_root(&pin.view.root, i, p),
            |v| root(v, pin, scratch))?;
        inspect_with(&id, read, |i, p| source.ordered_home(&id, i, p), |v| {
            let volume = path::clean(v, &id, scratch)?;
            if path::locate(v, &volume, &id, pin.account, None)?.home == Some(pin.home) {
                Ok(())
            } else { Err(Identity) }
        })
    })();
    work.clear();
    result.map_err(reject)
}
