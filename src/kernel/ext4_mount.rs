// D-029, *storage-only* view. Static RO deployment media only. Preserve
// fingerprints, never the backing bytes: each subsequent path walk uses
// the real partition visitor. The protected record, not the fingerprints,
// authenticates which system content was expected by the deployer.
use super::*;
use super::installed_io::*;
use super::vfs_read_abi::{self as abi, Snapshot};
use meridian_installed_root::Deployment;

pub(super) fn verify(seal: &Seal, index: u32, bytes: &Block) -> Check<()> {
    let ids = seal.ids.get(..seal.count as usize).ok_or(Corrupt)?;
    let pos = ids.iter().position(|&id| id == index).ok_or(Identity)?;
    verify_at(seal, pos, bytes)
}

fn verify_at(seal: &Seal, pos: usize, bytes: &Block) -> Check<()> {
    let actual = ext4_system::digest(bytes).ok_or(Io)?;
    if !same_name(&actual, seal.hashes.get(pos).ok_or(Corrupt)?) { return Err(Identity); }
    Ok(())
}

// Reject only: begin checked free <= blocks, agreement with the group
// and allocated > table_end. A valid bitmap must have this exact count
// inside the volume. Keep every bitmap check and the per-ID limit in pin.
pub(super) fn begin_bounded(source: &mut Volume<'_>, uuid: Guid) -> Check<(Super, Group, Inode)> {
    const LIMIT: usize = Seal::EMPTY.ids.len();
    let (sb, gd, root) = begin(source, Some(uuid))?;
    if (sb.blocks - sb.free_blocks) as usize > LIMIT { return Err(TooSmall); }
    Ok((sb, gd, root))
}

// Fingerprint every allocated block, including metadata and directories
// not named in MRDSYS. Do not read free data blocks, or silently accept
// an incomplete view when the fixed budget is exceeded.
fn pin(source: &mut Volume<'_>, uuid: Guid, seal: &mut Seal) -> Check<()> {
    let (sb, gd, _) = begin_bounded(source, uuid)?;
    let map = source.block(0, 2)?;
    check_block_bitmap(map, &sb, &gd, core::iter::empty())?;
    let expected = ext4_system::digest(map).ok_or(Io)?;
    seal.count = 0;
    for id in 0..sb.blocks {
        if allocated(map, id) {
            *seal.ids.get_mut(seal.count as usize).ok_or(TooSmall)? = id;
            seal.count += 1;
        }
    }
    let ids = seal.ids.get(..seal.count as usize).ok_or(Corrupt)?;
    for (&id, hash) in ids.iter().zip(&mut seal.hashes) {
        *hash = ext4_system::digest(source.block(0, id)?).ok_or(Io)?;
        if id == 2 && !same_name(hash, &expected) { return Err(Identity); }
    }
    Ok(())
}

fn confirm(source: &mut Volume<'_>, seal: &Seal) -> Check<()> {
    if seal.count == 0 { return Err(Identity); }
    for &index in seal.ids.get(..seal.count as usize).ok_or(Corrupt)? {
        source.block(0, index)?; // Volume checks each loan against the published seal.
    }
    Ok(())
}

type ReadRun = unsafe extern "C" fn(*mut c_void, u32, u32, *mut u32) -> *const u8;

// Only the uncached RECHECK pass, after anchors. pin recorded every
// allocated ID in increasing order. Never span even a single free block.
unsafe fn confirm_runs(source: &mut Volume<'_>, seal: &Seal, read: ReadRun) -> Check<()> {
    let ids = seal.ids.get(..seal.count as usize).ok_or(Corrupt)?;
    let &last = ids.last().ok_or(Identity)?;
    if last >= source.0.sectors / 8 || ids.windows(2).any(|p| p[0] >= p[1]) {
        return Err(Corrupt);
    }
    let mut at = 0;
    while at < ids.len() {
        let first = ids[at];
        let mut n = 1;
        while n < 8 && ids.get(at + n) == Some(&(first + n as u32)) { n += 1; }
        let mut bytes = 0;
        let data = read(source.0.context, first, n as u32, &mut bytes);
        if data.is_null() || bytes as usize != n * size_of::<Block>() { return Err(Io); }
        // SAFETY: this callback borrows the complete run until the next
        // read. Digest every 4 KiB block separately before releasing it.
        let pages = core::slice::from_raw_parts(data.cast::<Block>(), n);
        for (offset, page) in pages.iter().enumerate() {
            verify_at(seal, at + offset, page)?;
        }
        at += n;
    }
    Ok(())
}

// The underlying /home mountpoint must actually exist. Layout B cannot
// hide a populated directory. /root belongs to ROOT in either layout;
// validate its own metadata but never grant a public lookup inside it.
fn anchors(source: &mut Volume<'_>, uuid: Guid, role: u32) -> Check<(Super, Inode)> {
    let (sb, gd, root) = begin_bounded(source, uuid)?;
    if (root.uid, root.gid, root.mode) != (0, 0, 0o755) { return Err(NotPublic); }
    let base = Route::root(root.block);
    let mut ids = [0; ENTRIES];
    if role == HOME {
        lookup_dir(source, &sb, &gd, &base, &root, &mut ids, None, None, true)?;
        return Ok((sb, root));
    }
    let mut home_block = None;
    for (name, mode) in [(b"home", 0o755), (b"root", 0o700)] {
        let (num, kind) = lookup(source, &sb, &gd, &base, &root, Some(name))?.ok_or(NotFound)?;
        if kind != 2 { return Err(NotDir); }
        let child = child_inode(source, &sb, num, true, 0, false)?;
        if (child.uid, child.gid, child.mode) != (0, 0, mode) { return Err(NotPublic); }
        let mut route = base;
        route.descend(num, child.block)?;
        if home_block == Some(child.block) { return Err(Corrupt); }
        home_block = Some(child.block);
        ids.fill(0);
        lookup_dir(source, &sb, &gd, &route, &child, &mut ids, None, None, true)?;
        if name == b"home" && role == ROOT_B && ids[2] != 0 { return Err(Unsupported); }
    }
    Ok((sb, root))
}

/// # Safety
/// The deployment adapter lends a read-only view, a disjoint expected
/// HOME UUID and writable report for this call. This is only a probe,
/// never a seal or a replacement for PREPARE and CONFIRM.
#[no_mangle]
pub unsafe extern "C" fn os_ext4_probe_installed_home_v1(
    view: *const View, expected: *const Guid, out: *mut Report,
) -> Status {
    if out.is_null() || !out.is_aligned() { return Invalid; }
    out.write_bytes(0, 1);
    let Some(uuid) = expected.as_ref() else { return Invalid; };
    match volume(view).and_then(|mut source| {
        // Share the exact HOME-root policy, including a canonical empty
        // directory, with the later sealed mount. No ordinary lookup retry.
        let (sb, root) = anchors(&mut source, *uuid, HOME)?;
        recheck(&mut source, &sb)?;
        Ok(Report { uuid: sb.uuid, blocks: sb.blocks, uid: root.uid, gid: root.gid, mode: root.mode })
    }) {
        Ok(report) => { out.write(report); Status::Ok }
        Err(status) => status,
    }
}

#[repr(C)]
struct Meta { supported: u32, uid: u32, gid: u32, mode: u32 }

// The file and directory slots belong to the locked VFS pool. They are
// not published until the final partition and inventory checks succeed.
unsafe fn read(source: &mut Volume<'_>, uuid: Guid, req: &Request) -> Check<i32> {
    // These roots stay private even if an image loses its access bits.
    // No public snapshot or directory API can be used as a fallback.
    #[cfg(os_installed_login_files)]
    if req.role != HOME &&
        matches!(dir_path(req.path,req.length)?.next(), Some(b"accounts" | b"credentials")) {
        return Err(NotPublic);
    }
    if req.action == DIRECTORY {
        let out = req.dir.cast::<DirCapture>().as_mut().ok_or(Invalid)?;
        list_public(source, dir_path(req.path, req.length)?, uuid, out)?;
        return Ok(abi::OK);
    }
    if req.action != FILE { return Err(Invalid); }
    let file = req.file.cast::<Snapshot>().as_mut().ok_or(Invalid)?;
    let meta = req.meta.cast::<Meta>().as_mut().ok_or(Invalid)?;
    let mut path = dir_path(req.path, req.length)?;
    let (sb, gd, mut dir) = begin(source, Some(uuid))?;
    let mut route = Route::root(dir.block);
    while let Some(name) = path.next() {
        if dir.mode & 0xe00 != 0 || dir.mode & 1 == 0 { return Err(NotPublic); }
        let mut ids = [0; ENTRIES];
        let (number, kind) = lookup_dir(source, &sb, &gd, &route, &dir, &mut ids,
                                        Some(name), None, true)?.ok_or(NotFound)?;
        if kind == 2 {
            dir = child_inode(source, &sb, number, true, 0, false)?;
            route.descend(number, dir.block)?;
        } else {
            if kind != 1 { return Err(Unsupported); }
            if path.0.is_some() { return Err(NotDir); }
            let mut info = FileInfo { uuid, inode: 0, uid: 0, gid: 0, mode: 0, size: 0 };
            let target = Target { info: &mut info, bytes: &mut file.bytes, limit: FILE_MAX as u32,
                                  expected_uuid: Some(uuid), data_extents: false };
            read_child(source, &sb, &gd, &route, number, target)?;
            recheck(source, &sb)?;
            file.len = info.size;
            *meta = Meta { supported: 7, uid: info.uid, gid: info.gid, mode: info.mode };
            return Ok(abi::OK);
        }
    }
    Ok(abi::IS_DIR)
}

unsafe fn dispatch(view: *const View, req: &Request, run: Option<ReadRun>) -> Check<i32> {
    let item = req.record.as_ref().and_then(|r| Deployment::decode(r)).ok_or(Identity)?;
    let uuid = match (req.role, item.home) {
        (ROOT_A, None) | (ROOT_B, Some(_)) => item.root.fs_uuid,
        (HOME, Some(home)) => home.fs_uuid,
        _ => return Err(Identity),
    };
    let mut plain = volume(view)?;
    let seal = req.seal.as_mut().ok_or(Invalid)?;
    if req.action == PREPARE { pin(&mut plain, uuid, seal)?; }
    let mut source = Volume(plain.0, plain.1, None, Some(seal));
    match req.action {
        PREPARE => {
            anchors(&mut source, uuid, req.role)?;
            if req.role != HOME && !ext4_system::verify(&mut source, &item, None).is_null() {
                return Err(Identity);
            }
            Ok(abi::OK)
        }
        RECHECK => {
            // Revisit the exact anchors against the published seal; never
            // repin a replacement or list protected directories to a client.
            anchors(&mut source, uuid, req.role)?;
            match run {
                Some(read) => confirm_runs(&mut source, seal, read)?,
                None => confirm(&mut source, seal)?,
            }
            Ok(abi::OK)
        }
        CONFIRM => confirm(&mut source, seal).map(|_| abi::OK),
        #[cfg(os_installed_login_files)]
        LOGIN_FILES => {
            if !req.path.is_null() || req.length != 0 || !req.meta.is_null() ||
               !req.dir.is_null() || !req.programs.is_null() { return Err(Invalid); }
            let out = req.file.cast::<Records>().as_mut().ok_or(Invalid)?;
            let record = req.record.as_ref().ok_or(Invalid)?;
            ext4_login::collect(&mut source,uuid,req.role,record,out)?;
            Ok(abi::OK)
        }
        PROGRAMS => {
            if req.role == HOME || !req.path.is_null() || req.length != 0 ||
                !req.file.is_null() || !req.meta.is_null() || !req.dir.is_null() ||
                !req.programs.is_aligned() { return Err(Invalid); }
            let out = req.programs.as_mut().ok_or(Invalid)?;
            if !ext4_system::verify(&mut source, &item, Some(out)).is_null() {
                return Err(Identity);
            }
            Ok(abi::OK)
        }
        _ => read(&mut source, uuid, req),
    }
}

/// # Safety
/// Synchronous deployment module callback only. The caller loans the
/// partition, one private seal and disjoint, typed VFS output slots for
/// this request. No bytes, handles or device pointers escape the visitor.
#[no_mangle]
pub unsafe extern "C" fn os_ext4_mount_visit_v1(view: *const View, req: *const Request) -> i32 {
    visit(view, req, None)
}

/// # Safety
/// Same as os_ext4_mount_visit_v1. The additional synchronous reader
/// belongs to this exact view. A successful loan covers the returned
/// byte count in full and expires on the next read or visitor return.
#[no_mangle]
pub unsafe extern "C" fn os_ext4_mount_visit_runs_v1(
    view: *const View, req: *const Request, run: Option<ReadRun>,
) -> i32 {
    if run.is_none() { return abi::IO; }
    visit(view, req, run)
}

unsafe fn visit(view: *const View, req: *const Request, run: Option<ReadRun>) -> i32 {
    let Some(req) = req.as_ref() else { return abi::IO; };
    match dispatch(view, req, run) {
        Ok(rc) => rc,
        Err(Invalid) => abi::INVALID,
        Err(Unsupported | TooSmall) => -14,
        Err(NotFound) => abi::NOT_FOUND,
        Err(NotDir) => abi::NOT_DIR,
        Err(NotPublic) => -15,
        Err(DirFull) => abi::FULL,
        Err(_) => abi::IO,
    }
}
