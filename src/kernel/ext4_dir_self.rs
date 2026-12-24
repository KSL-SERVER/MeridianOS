// A Live-only observation of one public directory, not a listing or
// permission decision. Only the parent directory's records are read.
use super::*;

#[repr(C)]
pub struct Metadata {
    uuid: Guid,
    inode: u32,
    generation: u32,
    uid: u32,
    gid: u32,
    mode: u32,
}
const _: () = assert!(size_of::<Metadata>() == 36);

struct Observation {
    super_crc: u32,
    root: Inode,
    raw: [u8; 256],
    result: Metadata,
}

fn observe(volume: &mut Volume<'_>, expected: Guid, name: &[u8]) -> Check<Observation> {
    let (sb, gd, root) = begin(volume, Some(expected))?;
    if root.mode & 0o7001 != 1 { return Err(NotPublic); }
    let mut route = Route::root(root.block);
    let mut ids = [0; ENTRIES];
    let (number, kind) = lookup_dir(volume, &sb, &gd, &route, &root, &mut ids,
                                    Some(name), None, true)?.ok_or(NotFound)?;
    if !matches!(kind, 1 | 2) { return Err(Unsupported); }
    let table = volume.block(0, inode_block(&sb, number)?)?;
    if kind == 1 {
        checked_inode(table, &sb, number, false)?;
        return Err(NotDir);
    }
    let child = inode(table, &sb, number, true, 0, false)?;
    if child.mode & 0o7005 != 5 { return Err(NotPublic); }
    route.descend(number, child.block)?;
    // Copy before the next read invalidates the transport's loan.
    let raw: [u8; 256] = field(table, ((number - 1) % 16) as usize * 256)?;
    let result = Metadata {
        uuid: sb.uuid, inode: number, generation: u32le(&raw, 100)?,
        uid: child.uid, gid: child.gid, mode: child.mode,
    };
    // The checked extent is one block, strictly within this single group.
    check_block_bitmap(volume.block(0, 2)?, &sb, &gd, child.block..child.block + 1)?;
    recheck(volume, &sb)?;
    Ok(Observation { super_crc: sb.checksum, root, raw, result })
}

fn inspect(volume: &mut Volume<'_>, expected: Guid, name: &[u8]) -> Check<Metadata> {
    // The caller lends a single partition view. Resolve the same name
    // twice, including the complete target inode and its allocation.
    // Agreement at both observations is not an atomic filesystem view.
    let a = observe(volume, expected, name)?;
    let b = observe(volume, expected, name)?;
    if a.super_crc != b.super_crc || a.root.block != b.root.block || a.root.seed != b.root.seed ||
        a.root.uid != b.root.uid || a.root.gid != b.root.gid || a.root.mode != b.root.mode ||
        a.root.links != b.root.links || a.result.inode != b.result.inode ||
        a.raw.iter().zip(&b.raw).any(|(x, y)| x != y) {
        return Err(Identity);
    }
    Ok(b.result)
}

/// # Safety
/// Synchronous trusted BSP only. All input spans remain valid and immutable
/// throughout the call. The exclusive output is disjoint from all loans.
#[no_mangle]
pub unsafe extern "C" fn os_ext4_observe_dir_v1(view: *const View, path: *const u8, length: u32,
                                               expected: *const Guid, out: *mut Metadata) -> Status {
    if out.is_null() || !out.is_aligned() { return Invalid; }
    out.write_bytes(0, 1);
    if expected.is_null() || *expected == [0; 16] || *expected == [0xff; 16] ||
        !(2..=32).contains(&length) { return Invalid; }
    let result = file_path(path, length, 1)
        .and_then(|mut parts| parts.next().ok_or(Invalid))
        .and_then(|name| volume(view).and_then(|mut v| inspect(&mut v, *expected, name)));
    match result {
        Ok(metadata) => { out.write(metadata); Status::Ok }
        Err(status) => status,
    }
}
