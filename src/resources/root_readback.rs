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

// All paths and modes come from the receiver's fixed layout. Resolve each
// expected name through its previously checked ancestors. Exact child counts
// then exclude extras, including hidden entries under an empty mount point.
fn check(data: &[u8], uuid: Guid, members: &[Member<'_>]) -> Check<()> {
    if data.len() != IMAGE_BYTES || members.is_empty() || members.len() > 20 {
        return Err(Invalid);
    }
    let sb = superblock(block(data, 0)?, BLOCKS * 8)?;
    if (sb.blocks, sb.inodes, sb.uuid) != (BLOCKS, INODES, uuid) { return Err(Identity); }
    let used = sb.blocks - sb.free_blocks;
    if used as usize > BUDGET { return Err(TooSmall); }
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

    let mut seen = [0u32; 20];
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
    check(data, uuid, members).is_ok()
}

// A separate read-only HOME is its own volume. No receiver member or
// automatic directory belongs there, not even another /home.
pub fn empty_home(data: &[u8], uuid: [u8; 16]) -> bool {
    check(data, uuid, &[Member { path: "/", mode: 0o755, body: None }]).is_ok()
}
