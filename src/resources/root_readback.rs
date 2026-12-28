// Built only into the offline receiver's separate host rlib. This is a
// bounded check of an immutable byte copy, never a filesystem capability.
#![forbid(unsafe_code)]
use super::*;

#[allow(dead_code)]
#[path = "../kernel/installed_io.rs"]
mod limits;

pub const IMAGE_BYTES: usize = 64 << 20;
const BLOCKS: u32 = (IMAGE_BYTES / 4096) as u32;
const INODES: u32 = 4096;
const BUDGET: usize = limits::Seal::EMPTY.ids.len();

pub struct Member<'a> {
    pub path: &'static str,
    pub mode: u16,
    pub body: Option<&'a [u8]>,
}

fn block(data: &[u8], number: u32) -> Check<&Block> {
    if number >= BLOCKS { return Err(Corrupt); }
    let start = number as usize * 4096;
    data.get(start..start + 4096).and_then(|b| b.try_into().ok()).ok_or(Corrupt)
}

fn parent(path: &str) -> Option<(&str, &str)> {
    let (base, name) = path.rsplit_once('/')?;
    if name.is_empty() { return None; }
    Some((if base.is_empty() { "/" } else { base }, name))
}

// Count a future single-block file for each protected record and one
// block for the user's directory on the effective HOME. Its required
// attribute is inline. This is headroom only, never a reservation.
#[cfg(mrd_offline_login)]
#[derive(Clone, Copy)]
pub enum LoginVolume { RootA, RootB, Home }

#[cfg(mrd_offline_login)]
impl LoginVolume {
    pub fn attributes(self) -> bool { !matches!(self, Self::RootB) }

    fn spare(self, members: &[Member<'_>]) -> Check<u32> {
        if matches!(self, Self::Home) {
            if !matches!(members, [Member { path: "/", mode: 0o755, body: None }]) {
                return Err(Invalid);
            }
            return Ok(1);
        }
        if !matches!(members.len(), 21 | 22) ||
            !matches!(members[0], Member { path: "/", mode: 0o755, body: None }) {
            return Err(Invalid);
        }
        for (name, mode) in [("/root",0o700), ("/home",0o755), ("/accounts",0o700), ("/credentials",0o700)] {
            if !members.iter().any(|m| m.path == name && m.body.is_none() && m.mode == mode) ||
                members.iter().any(|m| parent(m.path).is_some_and(|(base,_)| base == name)) {
                return Err(Invalid);
            }
        }
        Ok(if matches!(self, Self::RootA) { 3 } else { 2 })
    }

    pub fn empty_slots(self, data: &[u8], uuid: Guid, members: &[Member<'_>]) -> bool {
        check(data, uuid, members, Some(self)).is_ok()
    }
}

// All paths and modes come from the receiver's fixed layout. Resolve each
// expected name through its previously checked ancestors. Exact child counts
// then exclude extras, including hidden entries under an empty mount point.
fn check(data: &[u8], uuid: Guid, members: &[Member<'_>],
         #[cfg(mrd_offline_login)] login: Option<LoginVolume>) -> Check<()> {
    if data.len() != IMAGE_BYTES || members.is_empty() { return Err(Invalid); }
    let first = block(data, 0)?;
    #[cfg(mrd_offline_login)]
    let (state, spare) = if let Some(volume) = login {
        let state = if volume.attributes() { LogState::FreshHome } else { LogState::Idle };
        (state, volume.spare(members)?)
    } else { (LogState::Idle, 0) };
    #[cfg(not(mrd_offline_login))]
    let (state, spare) = (LogState::Idle, 0u32);
    let limit = if spare == 0 { ROOT_MAX } else { 22 };
    if members.len() > limit { return Err(Invalid); }
    let sb = super_for(first, BLOCKS * 8, false, state)?;
    if (sb.blocks, sb.inodes, sb.uuid) != (BLOCKS, INODES, uuid) { return Err(Identity); }
    let used = sb.blocks - sb.free_blocks;
    if (used + spare) as usize > BUDGET || sb.free_blocks < spare { return Err(TooSmall); }
    let gd = group(block(data, 1)?, &sb)?;
    let bb = block(data, 2)?;
    let ib = block(data, 3)?;
    check_block_bitmap(bb, &sb, &gd, core::iter::empty())?;
    bitmap(ib, sb.seed, gd.ib_crc, sb.inodes, sb.free_inodes, 10)?;
    if (sb.inodes - gd.unused..sb.inodes).any(|id| allocated(ib, id)) ||
        gd.dirs as usize != members.iter().filter(|m| m.body.is_none()).count() ||
        (sb.inodes - sb.free_inodes) as usize != 9 + members.len() {
        return Err(Corrupt);
    }

    // Inode 11 may be free after lost+found removal. The login reader
    // rejects that number for the protected anchors and future objects.
    #[cfg(mrd_offline_login)]
    if spare != 0 && (11..sb.inodes).filter(|&bit| !allocated(ib, bit))
        .take(spare as usize).count() != spare as usize { return Err(TooSmall); }
    const MAX: usize = if cfg!(mrd_offline_login) && ROOT_MAX < 22 { 22 } else { ROOT_MAX };
    let mut seen = [0u32; MAX];
    let mut extents = [0u8; (BLOCKS / 8) as usize];
    let mut accounted = sb.table_end;
    let root = inode(block(data, 4)?, &sb, 2, true, 0, false)?;
    for (i, member) in members.iter().enumerate() {
        if !member.path.starts_with('/') || members[..i].iter().any(|m| m.path == member.path) {
            return Err(Invalid);
        }
        let mut route = Route::root(root.block);
        let mut node = root;
        let mut number = 2;
        let dir = member.body.is_none();
        if i == 0 {
            if !dir || member.path != "/" { return Err(Invalid); }
        } else {
            let (base, _) = parent(member.path).ok_or(Invalid)?;
            if !members[..i].iter().any(|m| m.path == base && m.body.is_none()) {
                return Err(Invalid);
            }
            let mut parts = member.path[1..].split('/').peekable();
            while let Some(part) = parts.next() {
                let want_dir = parts.peek().is_some() || dir;
                let mut ids = [0; ENTRIES];
                let (next, kind) = directory(block(data, node.block)?, &node, &route, &sb, &gd,
                    &mut ids, Some(part.as_bytes()), None, false)?.ok_or(NotFound)?;
                if kind != if want_dir { 2 } else { 1 } { return Err(Corrupt); }
                number = next;
                let table = block(data, inode_block(&sb, number)?)?;
                node = inode(table, &sb, number, want_dir, limits::IMAGE_LIMIT as u32, false)?;
                if want_dir { route.descend(number, node.block)?; }
            }
        }
        if seen[..i].contains(&number) || !allocated(ib, number - 1) ||
            (node.uid, node.gid, node.mode) != (0, 0, u32::from(member.mode)) {
            return Err(Identity);
        }
        #[cfg(mrd_offline_login)]
        if spare != 0 && matches!(member.path, "/home" | "/accounts" | "/credentials") && number < 12 {
            return Err(Identity);
        }
        seen[i] = number;
        for id in node.block..node.block + node.blocks {
            let slot = &mut extents[(id / 8) as usize];
            let bit = 1 << (id % 8);
            if *slot & bit != 0 || !allocated(bb, id) { return Err(Corrupt); }
            *slot |= bit;
            accounted += 1;
        }
        match member.body {
            Some(body) => {
                let at = node.block as usize * 4096;
                if body.len() != node.size as usize || data.get(at..at + body.len()) != Some(body) {
                    return Err(Identity);
                }
            }
            None => {
                let children = members.iter().filter(|m| parent(m.path)
                    .is_some_and(|(path, _)| path == member.path)).count();
                let mut ids = [0; ENTRIES];
                directory(block(data, node.block)?, &node, &route, &sb, &gd, &mut ids,
                    None, None, children == 0)?;
                if ids[2..].iter().filter(|&&id| id != 0).count() != children { return Err(Corrupt); }
            }
        }
    }
    // The prefix, disjoint extents and inode numbers above are allocated.
    // Together with the exact bitmap counts this proves that none are hidden.
    if accounted != used { return Err(Corrupt); }
    Ok(())
}

pub fn matches(data: &[u8], uuid: [u8; 16], members: &[Member<'_>]) -> bool {
    #[cfg(mrd_offline_dirs)]
    if !target_shape(members) { return false; }
    check(data, uuid, members, #[cfg(mrd_offline_login)] None).is_ok()
}

// A separate read-only HOME is its own volume. No receiver member or
// automatic directory belongs there, not even another /home.
pub fn empty_home(data: &[u8], uuid: [u8; 16]) -> bool {
    #[cfg(not(mrd_offline_dirs))]
    return matches(data, uuid, &[Member { path: "/", mode: 0o755, body: None }]);
    #[cfg(mrd_offline_dirs)]
    check(data, uuid, &[Member { path: "/", mode: 0o755, body: None }],
        #[cfg(mrd_offline_login)] None).is_ok()
}

#[cfg(mrd_offline_dirs)]
pub const SYSTEM_DIRS: [&str; 6] = ["/usr/bin", "/usr/lib", "/var", "/mnt", "/media", "/opt"];
#[cfg(mrd_offline_dirs)]
const ROOT_MAX: usize = 20 + SYSTEM_DIRS.len();
#[cfg(not(mrd_offline_dirs))]
const ROOT_MAX: usize = 20;

// This build has exactly one target shape, never an optional subset.
// The parent-first walk and exact child counts in check() also prove
// that none of these final six directories can contain hidden entries.
#[cfg(mrd_offline_dirs)]
fn target_shape(members: &[Member<'_>]) -> bool {
    let Some(base) = members.len().checked_sub(SYSTEM_DIRS.len()) else { return false };
    matches!(base, 19 | 20) && members[base..].iter().zip(SYSTEM_DIRS)
        .all(|(m, path)| m.path == path && m.mode == 0o755 && m.body.is_none())
}
