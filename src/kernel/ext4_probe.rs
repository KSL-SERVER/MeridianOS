#![no_std]

// S3-DISK: read-only inspection, not a mount. Only single-group ext4
// with metadata_csum, no journal, 4 KiB blocks and 256-byte Linux inodes.
// The partition visitor owns the sole staging buffer. No raw device I/O.
use core::ffi::c_void;

type Read = unsafe extern "C" fn(*mut c_void, u32, u32) -> *const u8;
type Block = [u8; 4096];
type Guid = [u8; 16];
type Check<T> = Result<T, Status>;

#[repr(C)]
pub struct View {
    sectors: u32,
    peers: u32,
    context: *mut c_void,
    read: Option<Read>,
}

#[repr(C)]
pub struct Report {
    uuid: Guid,
    blocks: u32,
    uid: u32,
    gid: u32,
    mode: u32,
}

const _: () = assert!(size_of::<View>() == 24 && size_of::<Report>() == 32);

#[repr(u32)]
pub enum Status { Ok, Invalid, Unsupported, Dirty, Corrupt, Duplicate, Io }
use Status::{Corrupt, Dirty, Duplicate, Invalid, Io, Unsupported};

struct Volume<'a>(&'a View, Read);
impl Volume<'_> {
    fn block(&mut self, peer: u32, block: u32) -> Check<&Block> {
        if peer > self.0.peers || (peer != 0 && block != 0) || block >= self.0.sectors / 8 {
            return Err(Corrupt);
        }
        // SAFETY: the transport also checks the selected partition's bounds.
        // The next read requires a new exclusive borrow of the volume.
        unsafe { (self.1)(self.0.context, peer, block).cast::<Block>().as_ref().ok_or(Io) }
    }
}

// Little-endian, no native struct overlays. All field offsets are fixed.
fn field<const N: usize>(b: &[u8], at: usize) -> Check<[u8; N]> {
    b.get(at..at + N).and_then(|s| s.try_into().ok()).ok_or(Corrupt)
}
fn u16le(b: &[u8], at: usize) -> Check<u16> { Ok(u16::from_le_bytes(field(b, at)?)) }
fn u32le(b: &[u8], at: usize) -> Check<u32> { Ok(u32::from_le_bytes(field(b, at)?)) }
fn split(b: &[u8], lo: usize, hi: usize) -> Check<u32> {
    Ok(u32::from(u16le(b, lo)?) | u32::from(u16le(b, hi)?) << 16)
}

// ext4 metadata_csum uses reflected CRC32C, no final inversion. This
// detects inconsistent metadata; it does not authenticate a filesystem.
fn crc(mut value: u32, b: &[u8]) -> u32 {
    for &byte in b {
        value ^= u32::from(byte);
        for _ in 0..8 {
            value = (value >> 1) ^ if value & 1 == 0 { 0 } else { 0x82f63b78 };
        }
    }
    value
}

struct Super {
    uuid: Guid,
    seed: u32,
    blocks: u32,
    inodes: u32,
    free_blocks: u32,
    free_inodes: u32,
    table_end: u32,
    checksum: u32,
}

fn superblock(b: &Block, sectors: u32) -> Check<Super> {
    let sb = &b[1024..2048];
    if u16le(sb, 0x38)? != 0xef53 { return Err(Unsupported); }
    let incompat = u32le(sb, 0x60)?;
    // Reject even compatible features outside this profile. In particular,
    // no journal, csum_seed, flex_bg, indexed directories, or recovery.
    if u16le(sb, 0x3a)? != 1 || incompat & 4 != 0 ||
        u32le(sb, 0xe8)? != 0 || u32le(sb, 0x194)? != 0 { return Err(Dirty); }
    // compat=none; incompat=filetype|extent|64bit;
    // ro_compat=extra_isize|metadata_csum.
    if u32le(sb, 0x5c)? != 0 || incompat != 0xc2 || u32le(sb, 0x64)? != 0x440 ||
        sb[0x175] != 1 || u32le(sb, 0x48)? != 0 || u32le(sb, 0x4c)? != 1 ||
        u32le(sb, 0x18)? != 2 || u32le(sb, 0x1c)? != 2 ||
        u16le(sb, 0x58)? != 256 || u16le(sb, 0xfe)? != 64 ||
        u16le(sb, 0x15c)? != 32 || u16le(sb, 0x15e)? != 32 {
        return Err(Unsupported);
    }
    let checksum = u32le(sb, 0x3fc)?;
    let uuid: Guid = field(sb, 0x68)?;
    let blocks = u32le(sb, 4)?;
    let inodes = u32le(sb, 0)?;
    let free_blocks = u32le(sb, 12)?;
    let free_inodes = u32le(sb, 16)?;
    if checksum != crc(!0, &sb[..0x3fc]) || uuid == [0; 16] || uuid == [0xff; 16] ||
        u32le(sb, 0x14)? != 0 || u32le(sb, 0x54)? != 11 || u16le(sb, 0x5a)? != 0 ||
        u16le(sb, 0xce)? != 0 || sb[0xd0..0xe8].iter().any(|&x| x != 0) ||
        sb[0x150..0x15c].iter().any(|&x| x != 0) || blocks > sectors / 8 ||
        u32le(sb, 8)? > blocks || free_blocks > blocks || free_inodes > inodes {
        return Err(Corrupt);
    }
    if u32le(sb, 0x20)? != 32768 || u32le(sb, 0x24)? != 32768 ||
        blocks > 32768 || u32le(sb, 0x28)? != inodes { return Err(Unsupported); }
    // One group, exactly 16 inodes per table block. The first four
    // blocks are reserved for the superblock, descriptor and two bitmaps.
    let table_end = 4 + inodes / 16;
    if !(16..=32768).contains(&inodes) || inodes % 16 != 0 || table_end >= blocks ||
        inodes - free_inodes < 10 || blocks - free_blocks <= table_end { return Err(Corrupt); }
    Ok(Super { uuid, seed: crc(!0, &uuid), blocks, inodes, free_blocks, free_inodes,
               table_end, checksum })
}

struct Group { bb_crc: u32, ib_crc: u32, dirs: u32, unused: u32 }

fn group(b: &Block, sb: &Super) -> Check<Group> {
    let mut gd: [u8; 64] = field(b, 0)?;
    let checksum = u16le(&gd, 30)?;
    gd[30..32].fill(0);
    let dirs = u32::from(u16le(&gd, 16)?);
    let unused = u32::from(u16le(&gd, 28)?);
    if checksum != crc(crc(sb.seed, &0u32.to_le_bytes()), &gd) as u16 ||
        u32le(&gd, 0)? != 2 || u32le(&gd, 4)? != 3 || u32le(&gd, 8)? != 4 ||
        u32::from(u16le(&gd, 12)?) != sb.free_blocks ||
        u32::from(u16le(&gd, 14)?) != sb.free_inodes ||
        dirs == 0 || dirs > sb.inodes - sb.free_inodes - 9 || unused > sb.free_inodes ||
        u16le(&gd, 18)? != 4 || u32le(&gd, 20)? != 0 || u32le(&gd, 60)? != 0 ||
        gd[32..56].iter().any(|&x| x != 0) { return Err(Corrupt); }
    Ok(Group { bb_crc: split(&gd, 24, 56)?, ib_crc: split(&gd, 26, 58)?, dirs, unused })
}

fn allocated(bitmap: &Block, bit: u32) -> bool {
    bitmap.get((bit / 8) as usize).is_some_and(|b| b & (1 << (bit % 8)) != 0)
}

fn bitmap(b: &Block, seed: u32, checksum: u32, bits: u32, free: u32, prefix: u32) -> Check<()> {
    if crc(seed, b.get(..(bits / 8) as usize).ok_or(Corrupt)?) != checksum ||
        b.iter().map(|byte| byte.count_zeros()).sum::<u32>() != free ||
        (0..prefix).any(|i| !allocated(b, i)) || (bits..32768).any(|i| !allocated(b, i)) {
        return Err(Corrupt);
    }
    Ok(())
}

struct Root { block: u32, seed: u32, links: u32, uid: u32, gid: u32, mode: u32 }

fn root_inode(b: &Block, sb: &Super) -> Check<Root> {
    let mut inode: [u8; 256] = field(b, 256)?; // inode 2, never user-selected
    let seed = crc(crc(sb.seed, &2u32.to_le_bytes()), &inode[100..104]);
    let sum = split(&inode, 124, 130)?;
    inode[124..126].fill(0);
    inode[130..132].fill(0);
    let mode = u32::from(u16le(&inode, 0)?);
    let links = u32::from(u16le(&inode, 26)?);
    if sum != crc(seed, &inode) || mode & 0xf000 != 0x4000 || links < 2 ||
        u32le(&inode, 20)? != 0 { return Err(Corrupt); }
    // Only a one-block, non-indexed directory and a single initialized
    // extent directly in i_block. No external extent or xattr traversal.
    if u32le(&inode, 4)? != 4096 || u32le(&inode, 28)? != 8 ||
        u32le(&inode, 32)? != 0x80000 || u16le(&inode, 128)? != 32 ||
        inode[104..120].iter().any(|&x| x != 0) || inode[160..].iter().any(|&x| x != 0) {
        return Err(Unsupported);
    }
    let block = u32le(&inode, 60)?;
    if u16le(&inode, 40)? != 0xf30a || u16le(&inode, 42)? != 1 ||
        u16le(&inode, 44)? != 4 || u16le(&inode, 46)? != 0 ||
        u32le(&inode, 52)? != 0 || u16le(&inode, 56)? != 1 || u16le(&inode, 58)? != 0 ||
        block < sb.table_end || block >= sb.blocks { return Err(Corrupt); }
    Ok(Root { block, seed, links, uid: split(&inode, 2, 120)?, gid: split(&inode, 24, 122)?,
              mode: mode & 0xfff })
}

const ENTRIES: usize = 64;

// Verify the recorded directory block without returning any names or
// following their references. Keep only the inode numbers for bitmap checks.
fn directory(b: &Block, root: &Root, sb: &Super, gd: &Group,
             ids: &mut [u32; ENTRIES]) -> Check<()> {
    if b[4084..4092] != [0,0,0,0,12,0,0,0xde] || crc(root.seed, &b[..4084]) != u32le(b, 4092)? {
        return Err(Corrupt);
    }
    let mut names: [&[u8]; ENTRIES] = [&[]; ENTRIES];
    let mut left = &b[..4084];
    let mut count = 0;
    let mut dirs = 0;
    while !left.is_empty() {
        if count == ENTRIES { return Err(Unsupported); }
        let ino = u32le(left, 0)?;
        let len = u16le(left, 4)? as usize;
        if len < 12 || len % 4 != 0 || len > left.len() || ino > sb.inodes {
            return Err(Corrupt);
        }
        if ino == 0 { return Err(Unsupported); } // unused record
        let bytes = *left.get(6).ok_or(Corrupt)? as usize;
        let kind = *left.get(7).ok_or(Corrupt)?;
        if bytes == 0 || bytes + 8 > len || kind > 7 { return Err(Corrupt); }
        if !matches!(kind, 1 | 2 | 7) { return Err(Unsupported); }
        let name = left.get(8..8 + bytes).ok_or(Corrupt)?;
        if name.iter().any(|&c| c == 0 || c == b'/') ||
            names.iter().any(|seen| seen.len() == bytes &&
                seen.iter().zip(name).all(|(a, b)| a == b)) { return Err(Corrupt); }
        // Hard links need per-child inode type/link validation outside this profile.
        if count < 2 {
            if ino != 2 || kind != 2 || len != 12 ||
                bytes != count + 1 || name.iter().any(|&c| c != b'.') { return Err(Corrupt); }
        } else if ino < 11 { return Err(Corrupt); }
        else if ids.contains(&ino) { return Err(Unsupported); }
        *names.get_mut(count).ok_or(Corrupt)? = name;
        *ids.get_mut(count).ok_or(Corrupt)? = ino;
        dirs += u32::from(kind == 2);
        count += 1;
        left = left.get(len..).ok_or(Corrupt)?;
    }
    if dirs < 2 || dirs != root.links || dirs - 1 > gd.dirs { return Err(Corrupt); }
    Ok(())
}

fn inspect(volume: &mut Volume<'_>) -> Check<Report> {
    let sectors = volume.0.sectors;
    let sb = superblock(volume.block(0, 0)?, sectors)?;
    for peer in 1..=volume.0.peers {
        let other = volume.block(peer, 0)?;
        // A matching UUID on another ext-like volume is ambiguous even
        // if that peer has unsupported features or damaged checksums.
        if u16le(other, 1024 + 0x38)? == 0xef53 && field(other, 1024 + 0x68)? == sb.uuid {
            return Err(Duplicate);
        }
    }
    let gd = group(volume.block(0, 1)?, &sb)?;
    let root = root_inode(volume.block(0, 4)?, &sb)?;
    let bb = volume.block(0, 2)?;
    bitmap(bb, sb.seed, gd.bb_crc, 32768, sb.free_blocks, sb.table_end)?;
    if !allocated(bb, root.block) || (sb.blocks..32768).any(|n| !allocated(bb, n)) {
        return Err(Corrupt);
    }
    let mut ids = [0; ENTRIES];
    directory(volume.block(0, root.block)?, &root, &sb, &gd, &mut ids)?;
    let ib = volume.block(0, 3)?;
    bitmap(ib, sb.seed, gd.ib_crc, sb.inodes, sb.free_inodes, 10)?;
    if ids.iter().any(|&n| n != 0 && !allocated(ib, n - 1)) ||
        (sb.inodes - gd.unused..sb.inodes).any(|n| allocated(ib, n)) { return Err(Corrupt); }
    let again = superblock(volume.block(0, 0)?, sectors)?;
    if again.uuid != sb.uuid || again.checksum != sb.checksum { return Err(Corrupt); }
    Ok(Report { uuid: sb.uuid, blocks: sb.blocks, uid: root.uid, gid: root.gid, mode: root.mode })
}

/// # Safety
/// The view and report are distinct live kernel objects. The provider lends
/// one initialized immutable 4096-byte block at a time, or NULL on I/O error.
#[no_mangle]
pub unsafe extern "C" fn os_ext4_probe_v1(view: *const View, out: *mut Report) -> Status {
    if out.is_null() || !out.is_aligned() { return Invalid; }
    out.write_bytes(0, 1);
    if view.is_null() || !view.is_aligned() { return Invalid; }
    let v = &*view;
    if v.context.is_null() || v.peers >= 16 { return Invalid; }
    let Some(read) = v.read else { return Invalid };
    match inspect(&mut Volume(v, read)) {
        Ok(report) => { out.write(report); Status::Ok }
        Err(status) => status,
    }
}
