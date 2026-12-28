// D-029 deployment only. A single protected read-only partition visit;
// no pathname arguments, VFS route, file handles or executable mappings.
#[cfg(os_installed_system)]
use super::ext4_mount::begin_bounded;
#[cfg(os_home_pair_system)]
#[path = "ext4_system_pair.rs"]
pub(super) mod pair;
use super::{check_block_bitmap, child_inode, lookup, same_name, volume,
            Block, Check, Corrupt, Guid, Identity, Inode, NotFound, NotPublic, Route,
            TooSmall, Unsupported, View, Volume};
use super::installed_io::{Programs, ROLES, IMAGE_LIMIT as LIMIT};
use core::{cell::UnsafeCell, sync::atomic::{AtomicBool, Ordering}};
#[cfg(os_installed_system)]
use core::{ffi::c_char, ptr};
use meridian_installed_root::{
    system_manifest::{Manifest, FILE_COUNT, LAYOUT, MANIFEST_MODE, MANIFEST_PATH, SIZE},
    Deployment, SIZE as RECORD_SIZE,
};

#[cfg(os_installed_command)]
#[path = "../resources/installed_pins.rs"]
mod pins;

const MANIFEST: usize = LAYOUT.len();
const ANCHORS: usize = if cfg!(os_home_pair_system) { 2 } else { 0 };
const NODES: usize = MANIFEST + 1 + cfg!(os_installed_command) as usize + ANCHORS;
const DIRS: usize = LAYOUT.len() - FILE_COUNT;
// Four fixed metadata blocks, at most 15 peers, one inode table block per
// node, one block per directory, one manifest and 16 blocks per file.
// The dedicated pair instead has one peer, one journal header and
// two mount anchors. The journal inode shares the root's table block.
const EXTRA: usize = if cfg!(os_home_pair_system) { 1 + 1 + ANCHORS } else { 15 };
// Locked account: two extra inode tables, one directory and one record.
const CAP: usize = 4 + EXTRA + NODES + DIRS + 1 + FILE_COUNT * (LIMIT / 4096) +
    if cfg!(os_home_pair_account) { 4 } else { 0 } +
    if cfg!(os_installed_command) { 2 } else { 0 };
const _: () = assert!(SIZE <= 4096 && CAP <= 176);

pub(super) struct Pages {
    keys: [(u32, u32); CAP],
    blocks: [Block; CAP],
    used: usize,
}

impl Pages {
    fn index(&self, key: (u32, u32)) -> Option<usize> {
        self.keys.get(..self.used)?.iter().position(|k| *k == key)
    }

    // The device buffer is valid only until the next read. Never store its
    // address. A second use of a page always observes the first copy.
    pub(super) fn borrow<'a>(&mut self, peer: u32, block: u32,
                             read: impl FnOnce() -> Check<&'a Block>) -> Check<&Block> {
        let key = (peer, block);
        if let Some(i) = self.index(key) { return self.blocks.get(i).ok_or(Corrupt); }
        let dest = self.blocks.get_mut(self.used).ok_or(TooSmall)?;
        dest.copy_from_slice(read()?);
        *self.keys.get_mut(self.used).ok_or(TooSmall)? = key;
        self.used += 1;
        Ok(dest)
    }

    // Source has no cache. This includes the superblock, bitmaps, inode
    // generations, all directory blocks and the peer identity probes.
    fn confirm(&self, source: &mut Volume<'_>) -> Check<()> {
        for (&(peer, n), saved) in self.keys.iter().zip(&self.blocks).take(self.used) {
            let other = source.block(peer, n)?;
            if saved.iter().zip(other).any(|(a, b)| a != b) { return Err(Identity); }
        }
        Ok(())
    }

    // No data source here. Include only the exact file bytes, never the
    // remainder of a block or the previous file in the working buffer.
    fn file<'a>(&self, node: &Node, scratch: &'a mut [u8; LIMIT]) -> Option<&'a [u8]> {
        let out = scratch.get_mut(..node.inode.size as usize)?;
        for (index, chunk) in out.chunks_mut(4096).enumerate() {
            let key = (0, node.inode.block.checked_add(index as u32)?);
            let saved = self.blocks.get(self.index(key)?)?;
            chunk.copy_from_slice(saved.get(..chunk.len())?);
        }
        Some(out)
    }
}

#[derive(Clone, Copy)]
struct Node {
    number: u32,
    inode: Inode,
    route: Route,
}

type Tree = [Option<Node>; NODES];

// Resolve the canonical layout parent first, enforcing each directory's
// ownership and search/read permissions before looking up its children.
#[inline(never)]
fn capture(volume: &mut Volume<'_>, uuid: Guid, tree: &mut Tree,
           #[cfg(os_home_pair_system)] other: Guid,
           #[cfg(os_home_pair_system)] pair: &[super::PairSample; 2],
           #[cfg(os_home_pair_account)] account: (&Deployment, &pair::account::AccountPin)) -> Check<()> {
    #[cfg(os_home_pair_system)]
    let (sb, gd, root, log) = super::ext4_journal::project(volume, &pair[0], &pair[1], uuid, other)?;
    #[cfg(os_installed_system)]
    let (sb, gd, root) = begin_bounded(volume, uuid)?;
    let entries = LAYOUT.iter().map(|e| (e.path, e.mode, e.role.is_none()))
        .chain(core::iter::once((MANIFEST_PATH, MANIFEST_MODE, false)));
    #[cfg(os_installed_command)]
    let entries = entries.chain(core::iter::once(("/bin/mrdargs", 0o555, false)));
    #[cfg(os_home_pair_system)]
    let entries = entries.chain([("/home", 0o755, true), ("/root", 0o700, true)]);
    for (i, (path, mode, dir)) in entries.enumerate() {
        let prior = tree.get(..i).ok_or(Corrupt)?;
        let current = if i == 0 {
            if !dir || path != "/" { return Err(Unsupported); }
            Node { number: 2, inode: root, route: Route::root(root.block) }
        } else {
            let bytes = path.as_bytes();
            let at = bytes.iter().rposition(|&b| b == b'/').ok_or(Unsupported)?;
            // A direct child such as /bin has "/" as its parent.
            let parent = bytes.get(..at.max(1)).ok_or(Unsupported)?;
            let leaf = bytes.get(at + 1..).ok_or(Unsupported)?;
            let position = LAYOUT.iter().take(i).position(|e| e.role.is_none() &&
                same_name(e.path.as_bytes(), parent)).ok_or(Unsupported)?;
            let base = prior.get(position).and_then(Option::as_ref).ok_or(Unsupported)?;
            let mut route = base.route;
            let (number, kind) = lookup(volume, &sb, &gd, &route, &base.inode,
                                        Some(leaf))?.ok_or(NotFound)?;
            if kind != if dir { 2 } else { 1 } { return Err(Unsupported); }
            // No directories with multiple blocks, symlinks, file hard
            // links, holes, unwritten extents or external extent trees.
            let inode = child_inode(volume, &sb, number, dir, LIMIT as u32, false)?;
            if dir { route.descend(number, inode.block)?; }
            Node { number, inode, route }
        };
        let inode = current.inode;
        if inode.uid != 0 || inode.gid != 0 || inode.mode != u32::from(mode) {
            return Err(NotPublic);
        }
        if i == MANIFEST && inode.size != SIZE as u32 { return Err(Unsupported); }
        #[cfg(os_installed_command)]
        if i > MANIFEST && !(1..=8192).contains(&inode.size) { return Err(Unsupported); }
        let end = inode.block.checked_add(inode.blocks).ok_or(Corrupt)?;
        #[cfg(os_home_pair_system)]
        if inode.block < log.end && log.start < end { return Err(Corrupt); }
        for seen in prior.iter().flatten() {
            let other = seen.inode;
            if seen.number == current.number || (other.block < end &&
                inode.block < other.block.checked_add(other.blocks).ok_or(Corrupt)?) {
                return Err(Corrupt);
            }
        }
        if dir {
            #[cfg(os_home_pair_system)]
            if i > MANIFEST {
                let mut ids = [0; super::ENTRIES];
                super::lookup_dir(volume, &sb, &gd, &current.route, &inode, &mut ids,
                                  None, None, true)?;
                // Never cover existing content by selecting a separate HOME.
                if i == MANIFEST + 1 && ids[2] != 0 { return Err(Unsupported); }
                *tree.get_mut(i).ok_or(Corrupt)? = Some(current);
                continue;
            }
            lookup(volume, &sb, &gd, &current.route, &inode, None)?;
        } else {
            check_block_bitmap(volume.block(0, 2)?, &sb, &gd, inode.block..end)?;
        }
        *tree.get_mut(i).ok_or(Corrupt)? = Some(current);
    }
    #[cfg(os_home_pair_account)]
    pair::account::published(volume, (sb, gd, root, log), tree, account.0, account.1)?;
    // No MRDSYS payload is requested until the full metadata plan is accepted.
    for (i, node) in tree.iter().enumerate() {
        #[cfg(os_home_pair_system)]
        if i > MANIFEST { break; }
        if LAYOUT.get(i).is_some_and(|e| e.role.is_none()) { continue; }
        let inode = node.as_ref().ok_or(Corrupt)?.inode;
        for offset in 0..inode.blocks {
            volume.block(0, inode.block.checked_add(offset).ok_or(Corrupt)?)?;
        }
    }
    // A real, uncached recheck of every borrowed block follows this pass.
    Ok(())
}

extern "C" {
    fn os_installed_sha256_v1(data: *const u8, length: u32, out: *mut [u8; 32]) -> bool;
}

pub(super) fn digest(bytes: &[u8]) -> Option<[u8; 32]> {
    if !(1..=LIMIT).contains(&bytes.len()) { return None; }
    let mut out = [0; 32];
    // SAFETY: the existing BearSSL adapter borrows exactly this valid span
    // and a separate fixed output for the duration of the synchronous call.
    unsafe { os_installed_sha256_v1(bytes.as_ptr(), bytes.len() as u32, &mut out) }.then_some(out)
}

#[inline(never)]
fn check(pages: &Pages, tree: &Tree, data: &mut [u8; LIMIT], item: &Deployment,
         mut programs: Option<&mut Programs>) -> Option<()> {
    let manifest = tree.get(MANIFEST)?.as_ref()?;
    let approved = Manifest::decode(pages.file(manifest, data)?, item, digest)?;
    let mut files = approved.files.iter().enumerate();
    for (entry, node) in LAYOUT.iter().zip(tree) {
        if entry.role.is_none() { continue; }
        let (index, expected) = files.next()?;
        #[cfg(os_installed_command)]
        if entry.mode == 0o555 {
            let (_, pinned) = pins::PINS.iter().find(|&&(role,_)| role == index as u32 + 1)?;
            if expected.sha256.iter().zip(pinned).any(|(a,b)| a != b) { return None; }
        }
        // A mounted request receives the exact spans hashed below, not
        // names to open later or copies of a reused scratch buffer.
        let mut slot = None;
        if let Some(set) = programs.as_deref_mut() {
            let which = ROLES.iter().position(|&(id, _, _)| id == index as u32 + 1);
            if let Some(i) = which {
                let (_, name, path) = ROLES.get(i)?;
                let out = set.get_mut(i)?;
                if entry.mode != 0o555 || out.len != 0 ||
                    !same_name(entry.role?.as_bytes(), name.as_bytes()) ||
                    !same_name(entry.path.as_bytes(), path.as_bytes()) { return None; }
                slot = Some(out);
            } else if entry.mode & 0o111 != 0 { return None; }
        }
        let target = match &mut slot { Some(out) => &mut out.data, None => &mut *data };
        let bytes = pages.file(node.as_ref()?, target)?;
        if expected.bytes != bytes.len() as u64 ||
            digest(bytes)?.iter().zip(&expected.sha256).any(|(a, b)| a != b) { return None; }
        if let Some(out) = slot {
            out.len = expected.bytes as u32;
            out.sha256 = expected.sha256;
        }
    }
    #[cfg(os_installed_command)]
    {
        // Same protected capture, single-link and disjoint extent checks.
        // Not an executable selected from arbitrary public VFS snapshots.
        let node = tree.get(MANIFEST + 1)?.as_ref()?;
        let bytes = pages.file(node, data)?;
        if digest(bytes)?.iter().zip(&pins::COMMAND).any(|(a,b)| a != b) { return None; }
        if let Some(set) = programs.as_deref_mut() {
            let out = set.get_mut(ROLES.len())?;
            if out.len != 0 { return None; }
            out.data.get_mut(..bytes.len())?.copy_from_slice(bytes);
            out.len = node.inode.size;
            out.sha256 = pins::COMMAND;
        }
    }
    if programs.is_some_and(|s| s.iter().any(|p| p.len == 0)) { return None; }
    files.next().is_none().then_some(())
}

struct Scratch {
    pages: Pages, data: [u8; LIMIT],
    #[cfg(os_home_pair_system)]
    reads: pair::Reads,
}
struct Private(UnsafeCell<Scratch>);
// SAFETY: all access is exclusive under BUSY. Nothing in this static
// allocation is borrowed by a consumer after the guard is released.
unsafe impl Sync for Private {}
static BUSY: AtomicBool = AtomicBool::new(false);
static PRIVATE: Private = Private(UnsafeCell::new(Scratch {
    pages: Pages { keys: [(0, 0); CAP], blocks: [[0; 4096]; CAP], used: 0 },
    data: [0; LIMIT],
    #[cfg(os_home_pair_system)]
    reads: pair::Reads::EMPTY,
}));

#[cfg(os_installed_system)]
fn observe(source: &mut Volume<'_>, item: &Deployment, scratch: &mut Scratch,
           programs: Option<&mut Programs>) -> *const c_char {
    let mut loan = Volume(source.0, source.1, Some(&mut scratch.pages), source.3);
    let mut tree = [None; NODES];
    if capture(&mut loan, item.root.fs_uuid, &mut tree).is_err() {
        return c"system file capture failed".as_ptr();
    }
    // From here the saved pages are immutable. Re-reading every page
    // detects observed changes, not an atomic snapshot of a live disk.
    if scratch.pages.confirm(source).is_err() { return c"system pages not confirmed".as_ptr(); }
    if check(&scratch.pages, &tree, &mut scratch.data, item, programs).is_none() {
        return c"system manifest or files not confirmed".as_ptr();
    }
    ptr::null()
}

/// # Safety
/// Trusted BSP callback with the protected resident record and a disjoint
/// synchronous read-only partition loan as for os_ext4_probe_v1. Neither
/// the caller nor the provider may retain or publish any borrowed pointer.
#[cfg(os_installed_system)]
#[no_mangle]
pub unsafe extern "C" fn os_ext4_check_system_v1(
    view: *const View, record: *const [u8; RECORD_SIZE],
) -> *const c_char {
    let Some(item) = record.as_ref().and_then(|r| Deployment::decode(r)) else {
        return c"system record invalid".as_ptr();
    };
    let Ok(mut source) = volume(view) else { return c"system volume unavailable".as_ptr(); };
    verify(&mut source, &item, None)
}

#[cfg(os_installed_system)]
pub(super) fn verify(source: &mut Volume<'_>, item: &Deployment,
                     programs: Option<&mut Programs>) -> *const c_char {
    if item.manifest.bytes != SIZE as u64 || BUSY.swap(true, Ordering::Acquire) {
        return c"system capture unavailable".as_ptr();
    }
    let storage = PRIVATE.0.get();
    // SAFETY: BUSY grants exclusive access until the scrub finishes.
    let result = unsafe { observe(source, item, &mut *storage, programs) };
    unsafe { storage.write_bytes(0, 1); }
    BUSY.store(false, Ordering::Release);
    result
}
