// Private, read-only deployment profile. These are fixed-format inputs
// to a protected verifier, never public VFS files or an authorization.
// Account activation, current revisions and independent content pins
// belong to the login authority, not the filesystem.
use super::*;
use super::installed_io::{Records, HOME, ROOT_A, ROOT_B};

fn word(b: &[u8], at: usize) -> Check<u64> {
    Ok(u64::from_le_bytes(field(b,at)?))
}

fn zero(b: &[u8]) -> bool { b.iter().fold(0, |a,x| a | x) == 0 }

// Only the effective HOME directory gets this exception to the normal
// no-attributes rule. Identical to the offline first-account format:
// trusted.meridian.home, in-inode, sole entry, offset relative to byte 164.
pub(super) fn matches(raw: &[u8;256], claim: u64) -> bool {
    claim != 0 && u32le(raw,100).is_ok_and(|n| n != 0) &&
        u32le(raw,160).ok() == Some(0xea020000) && raw[164] == 13 && raw[165] == 4 &&
        u16le(raw,166).ok() == Some(84) && zero(&raw[168..172]) && u32le(raw,172).ok() == Some(8) &&
        zero(&raw[176..180]) && same_name(&raw[180..193], b"meridian.home") &&
        zero(&raw[193..248]) && word(raw,248).ok() == Some(claim)
}

fn identity<'a>(r: &'a Records, deployment: &[u8;256]) -> Check<(&'a [u8],u64)> {
    let a = &r.mfac;
    let claim = word(a,8)?;
    let len = a[96..].iter().position(|&c| c == 0).ok_or(Identity)?;
    let name = a.get(96..96+len).ok_or(Identity)?;
    if !name.first().is_some_and(u8::is_ascii_lowercase) || same_name(name,b"root") ||
        !name.iter().all(|&b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b,b'_'|b'-')) ||
        !zero(&a[96+len..]) || !same_name(&a[..5],b"MFAC\x01") || a[5] != deployment[15] ||
        a[6] != 1 || a[7] != 0 || claim == 0 || u32le(a,16)? != 1000 || u32le(a,20)? != 1000 ||
        word(a,24)? != 0o700 || !same_name(&a[32..96],&deployment[192..]) {
        return Err(Identity);
    }
    let p = &r.mlpv;
    if !same_name(&p[..7],b"MLPV\x01\x01\x01") || p[7] != a[5] || u32le(p,8)? != 600_000 ||
        !same_name(&p[12..16],&[16,32,0,0]) || word(p,16)? != claim ||
        word(p,24)? == 0 || word(p,32)? == 0 || !same_name(&p[40..48],&a[16..24]) ||
        !same_name(&p[48..72],&a[96..]) || !same_name(&p[72..136],&a[32..96]) ||
        zero(&p[136..152]) || p[136..152].iter().all(|&b| b == 255) || zero(&p[152..]) {
        return Err(Identity);
    }
    Ok((name,claim))
}

struct Entry { number: u32, block: u32 }
struct Root { sb: Super, gd: Group, dir: Inode }

fn anchor(v: &mut Volume<'_>, root: &Root, name: &[u8], mode: u32) -> Check<(Route,Inode)> {
    let (sb,gd) = (&root.sb,&root.gd);
    let mut route = Route::root(root.dir.block);
    let Some((n,2)) = lookup(v,sb,gd,&route,&root.dir,Some(name))? else { return Err(NotDir); };
    let dir = child_inode(v,sb,n,true,0,false)?;
    if n < 12 || (dir.uid,dir.gid,dir.mode) != (0,0,mode) { return Err(NotPublic); }
    route.descend(n,dir.block)?;
    Ok((route,dir))
}

fn file(v: &mut Volume<'_>, root: &Root, first: bool, data: &mut [u8]) -> Check<Entry> {
    let (sb,gd) = (&root.sb,&root.gd);
    let (name,leaf): (&[u8],&[u8]) = if first { (b"accounts",b"account") }
                                         else { (b"credentials",b"password") };
    let (route,dir) = anchor(v,root,name,0o700)?;
    let mut ids = [0;ENTRIES];
    let Some((n,1)) = lookup_dir(v,sb,gd,&route,&dir,&mut ids,Some(leaf),None,true)?
        else { return Err(NotFound); };
    if dir.links != 2 || n < 12 || ids[2] != n || ids[3] != 0 { return Err(NotPublic); }
    let table = v.block(0,inode_block(sb,n)?)?;
    let bytes = data.len() as u32;
    let node = inode(table,sb,n,false,bytes,false)?;
    if (node.uid,node.gid,node.mode,node.links,node.size) != (0,0,0o600,1,bytes) ||
        route.blocks.contains(&node.block) { return Err(NotPublic); }
    let (raw,_) = checked_inode(table,sb,n,false)?;
    let created = u32le(&raw,144)?;
    let changed = u32le(&raw,12)?;
    if !(1..=0x7fff_ffff).contains(&created) || changed > 0x7fff_ffff ||
        u32le(&raw,100)? == 0 || u32le(&raw,36)? != 1 + u32::from(first) ||
        u32le(&raw,16)? != created || !zero(&raw[132..140]) || !zero(&raw[148..156]) ||
        (if first { changed <= created }
         else { changed != created || u32le(&raw,8)? != created || u32le(&raw,140)? != 0 }) {
        return Err(Identity);
    }
    check_block_bitmap(v.block(0,2)?,sb,gd,core::iter::once(node.block))?;
    let page = v.block(0,node.block)?;
    if !zero(page.get(data.len()..).ok_or(Corrupt)?) { return Err(Identity); }
    for (dst,byte) in data.iter_mut().zip(page) { *dst = *byte; }
    Ok(Entry { number:n, block:node.block })
}

// Checking link counts alone does not establish block ownership. This
// small ROOT profile admits only resident single initialized extents.
// Reject any other allocated inode spanning either protected data block.
fn unique(v: &mut Volume<'_>, sb: &Super, entries: [Entry;2]) -> Check<()> {
    if entries[0].number == entries[1].number || entries[0].block == entries[1].block ||
       sb.inodes > 4096 { return Err(Duplicate); }
    for i in 0..sb.inodes/16 {
        let map = u16le(v.block(0,3)?, i as usize * 2)?;
        if map == 0 { continue; }
        let table = v.block(0,4+i)?;
        for j in 0..16 {
            let n = i*16+j+1;
            if n < 11 || map & (1<<j) == 0 { continue; }
            let kind = u16le(table,j as usize*256)? & 0xf000;
            let (raw,_) = checked_inode(table,sb,n,kind==0x4000)?;
            let len = u32le(&raw,4)?.div_ceil(4096);
            if !matches!(kind,0x4000|0x8000) || len == 0 || u32le(&raw,32)? != 0x80000 ||
                u16le(&raw,40)? != 0xf30a || u16le(&raw,42)? != 1 || u16le(&raw,46)? != 0 ||
                !zero(&raw[104..120]) { return Err(Unsupported); }
            let lo = extent(&raw,sb,52,0,len)?;
            if entries.iter().any(|e| n != e.number && (lo..lo+len).contains(&e.block)) {
                return Err(Duplicate);
            }
        }
    }
    Ok(())
}

fn home(v: &mut Volume<'_>, root: &Root, separate: bool, name: &[u8], claim: u64) -> Check<()> {
    let (sb,gd) = (&root.sb,&root.gd);
    if u32le(v.block(0,0)?,1024+0x5c)? != 8 { return Err(Unsupported); }
    let (mut route,base) = if separate { (Route::root(root.dir.block),root.dir) }
                           else { anchor(v,root,b"home",0o755)? };
    let Some((n,2)) = lookup(v,sb,gd,&route,&base,Some(name))? else { return Err(NotFound); };
    let dir = parse_inode(v.block(0,inode_block(sb,n)?)?,sb,n,true,0,false,Some(claim))?;
    if (dir.uid,dir.gid,dir.mode,dir.links) != (1000,1000,0o700,2) { return Err(NotPublic); }
    route.descend(n,dir.block)?;
    lookup_dir(v,sb,gd,&route,&dir,&mut [0;ENTRIES],None,None,true)?;
    Ok(())
}

pub(super) fn collect(v: &mut Volume<'_>, uuid: Guid, role: u32, record: &[u8;256],
                      out: &mut Records) -> Check<()> {
    let (sb,gd,dir) = begin(v,Some(uuid))?;
    if (dir.uid,dir.gid,dir.mode) != (0,0,0o755) { return Err(NotPublic); }
    let root = Root { sb,gd,dir };
    if role != HOME {
        let seed = file(v,&root,true,&mut out.mfac)?;
        let verifier = file(v,&root,false,&mut out.mlpv)?;
        unique(v,&root.sb,[seed,verifier])?;
    }
    let (name,claim) = identity(out,record)?;
    match role {
        ROOT_A | HOME => home(v,&root,role==HOME,name,claim)?,
        ROOT_B => (), // Empty mountpoint was checked by the sealed anchors.
        _ => return Err(Invalid),
    }
    recheck(v,&root.sb)
}
