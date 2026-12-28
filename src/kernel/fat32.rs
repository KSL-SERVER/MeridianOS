#![no_std]

// Direct FAT32 DATA volume for the stage-2 Shell. It is intentionally not
// a VFS or a driver for arbitrary disks. The versioned device ABI exposes
// one installer- or disk-manager-created DATA partition, with verified bounds.
use core::{cell::UnsafeCell, ffi::c_void, sync::atomic::{AtomicBool, Ordering}};

mod edit_text;
// Available for a future read-only provider, not the writable DATA path.
#[allow(dead_code)]
mod fat32_lfn;
mod remove_args;
#[allow(dead_code)]
mod vfs_read_abi;
use vfs_read_abi as vfs;

const SECTOR: usize = 512;
const CAPACITY: u32 = 126976;
const RESERVED: u32 = 32;
const FAT: u32 = 1024;
const FIRST: u32 = RESERVED + FAT * 2;
const CLUSTERS: u32 = CAPACITY - FIRST;
const ROOT: u32 = 2;
const EOC: u32 = 0x0fffffff;
const EOC_MIN: u32 = 0x0ffffff8;
const FILE_MAX: usize = 1024;
const OWNED_MAX: usize = 256;
const DEPTH_MAX: usize = 16;
const TTYS: usize = 2;
const SLOTS: usize = SECTOR / 32;

type Block = [u8; SECTOR];
type Name = [u8; 11];
type Dentry = [u8; 32];
const DOT: Name = *b".          ";
const DOTDOT: Name = *b"..         ";
type Read = extern "C" fn(u32, *mut u8) -> bool;
type Write = extern "C" fn(u32, *const u8) -> bool;
type Flush = extern "C" fn() -> bool;
type Device = extern "C" fn(*mut u64) -> bool;
type DirEntry = extern "C" fn(*mut c_void, *const u8, usize, bool, bool);
type Emit = extern "C" fn(*mut c_void, *const u8, usize);

#[repr(C)]
pub struct RawIo {
    version: u32,
    size: u32,
    device: Option<Device>,
    read: Option<Read>,
    write: Option<Write>,
    flush: Option<Flush>,
}

#[derive(Clone, Copy)]
struct Disk { read: Read, write: Write, flush: Flush }
impl Disk {
    fn read(&self, lba: u32, buf: &mut Block) -> Result<()> {
        if lba >= CAPACITY || !(self.read)(lba, buf.as_mut_ptr()) { return Err(Io); }
        Ok(())
    }
    fn write(&self, lba: u32, buf: &Block) -> Result<()> {
        if !(RESERVED..CAPACITY).contains(&lba) || !(self.write)(lba, buf.as_ptr()) { return Err(Io); }
        Ok(())
    }
    fn flush(&self) -> Result<()> {
        if !(self.flush)() { return Err(Io); }
        Ok(())
    }
}

#[derive(Clone, Copy)]
enum Error { Input, NoEntry, NotDir, IsDir, Exists, NonEmpty, Busy, Full, Limit, Invalid, Io, Unavailable }
use Error::*;
type Result<T> = core::result::Result<T, Error>;

fn get(b: &[u8], i: usize) -> u8 { *b.get(i).unwrap_or(&0) }
fn le16(b: &[u8], off: usize) -> u16 { u16::from_le_bytes([get(b, off), get(b, off + 1)]) }
fn le32(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([get(b, off), get(b, off + 1), get(b, off + 2), get(b, off + 3)])
}
fn set(b: &mut [u8], off: usize, src: &[u8]) {
    if let Some(dst) = b.get_mut(off..off + src.len()) {
        for (d,s) in dst.iter_mut().zip(src) { *d = *s; }
    }
}
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x,y)| x == y)
}
fn ascii_name(c: u8) -> bool { c.is_ascii_alphanumeric() || b"_-".contains(&c) }
fn short(input: &[u8]) -> Result<Name> {
    let mut parts = input.split(|&c| c == b'.');
    let stem = parts.next().unwrap_or_default();
    let ext = parts.next();
    if stem.is_empty() || stem.len() > 8 || ext.is_some_and(|e| e.is_empty() || e.len() > 3)
        || parts.next().is_some() { return Err(Input); }
    let mut name = [b' '; 11];
    for (out, atom) in name.chunks_mut(8).zip([stem, ext.unwrap_or_default()]) {
        for (write, &c) in out.iter_mut().zip(atom) {
            if !ascii_name(c) { return Err(Input); }
            *write = c.to_ascii_uppercase();
        }
    }
    Ok(name)
}
fn clean_name(n: &Name) -> bool {
    let mut parts = n.chunks(8);
    for (i, part) in (&mut parts).enumerate() {
        let end = part.iter().position(|&c| c == b' ').unwrap_or(part.len());
        if (i == 0 && end == 0) || !part.iter().take(end).all(|&c| ascii_name(c) && !c.is_ascii_lowercase())
            || !part.iter().skip(end).all(|&c| c == b' ') { return false; }
    }
    true
}
fn word(mut b: &[u8]) -> (&[u8], &[u8]) {
    while let [b' ', tail @ ..] = b { b = tail; }
    let end = b.iter().position(|&c| c == b' ').unwrap_or(b.len());
    let token = b.get(..end).unwrap_or_default();
    let mut rest = b.get(end..).unwrap_or_default();
    while let [b' ', tail @ ..] = rest { rest = tail; }
    (token, rest)
}
fn cluster_lba(c: u32) -> Result<u32> {
    if (ROOT..ROOT + CLUSTERS).contains(&c) { Ok(FIRST + c - ROOT) } else { Err(Invalid) }
}

#[derive(Clone, Copy)]
struct Entry { name: Name, is_dir: bool, size: usize, cluster: u32 }
impl Entry {
    fn matches(self, other: Entry) -> bool {
        self.cluster == other.cluster && self.size == other.size
            && self.is_dir == other.is_dir && self.name == other.name
    }
    fn decode(e: &[u8]) -> Result<Self> {
        let mut name = [0;11];
        set(&mut name, 0, e.get(..11).ok_or(Invalid)?);
        let attr = get(e, 11);
        let is_dir = attr & 0x10 != 0;
        // Only our simple uppercase short entries, ordinary files and
        // directories. Reject an unknown layout instead of mutating it.
        if attr & !0x30 != 0
            || !(clean_name(&name) || (is_dir && (same(&name, &DOT) || same(&name, &DOTDOT)))) {
            return Err(Invalid);
        }
        let cluster = u32::from(le16(e, 20)) << 16 | u32::from(le16(e, 26));
        let size = le32(e, 28) as usize;
        if (is_dir && size != 0) || size > FILE_MAX { return Err(Limit); }
        Ok(Self { name, is_dir, size, cluster })
    }
    fn encode(&self) -> Dentry {
        let mut e = [0;32];
        set(&mut e, 0, &self.name);
        set(&mut e, 11, &[if self.is_dir {0x10} else {0x20}]);
        // FAT's first representable date (1980-01-01); RTC integration later.
        for offset in [16, 18, 24] { set(&mut e, offset, &[0x21, 0]); }
        set(&mut e, 20, &((self.cluster >> 16) as u16).to_le_bytes());
        set(&mut e, 26, &(self.cluster as u16).to_le_bytes());
        set(&mut e, 28, &(self.size as u32).to_le_bytes());
        e
    }
}

#[derive(Clone, Copy)]
struct Slot { parent: u32, index: usize, entry: Entry }
struct Scan { found: Option<Slot>, vacant: Option<usize> }
enum SlotCheck<'a> { None, Entry(&'a Entry), Directory(&'a Block) }
fn slots_in(dir: u32, b: &Block) -> impl Iterator<Item=Result<Slot>> + '_ {
    b.chunks_exact(32).take_while(|e| get(e, 0) != 0).enumerate()
        .filter(|(_,e)| get(e,0) != 0xe5 && get(e,11) != 0x08)
        .map(move |(i,e)| Ok(Slot {parent: dir, index: i, entry: Entry::decode(e)?}))
}

#[derive(Clone, Copy)]
struct Text { data: [u8;FILE_MAX], len: usize }
impl Text {
    const EMPTY: Self = Self { data: [0;FILE_MAX], len: 0 };
    fn bytes(&self) -> &[u8] { self.data.get(..self.len).unwrap_or_default() }
    fn line(&mut self, src: &[u8]) -> Result<()> {
        if self.len + src.len() + 1 > FILE_MAX { return Err(Limit); }
        set(&mut self.data, self.len, src);
        self.len += src.len();
        set(&mut self.data, self.len, b"\n");
        self.len += 1;
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct Draft { parent: u32, name: Name, old: Option<Slot>, text: Text }
// Keep resolved short names, not user-supplied path text. Rendering a
// prompt (including Tab completion) must never need a disk transaction.
// Parts are leaf-first; ROOT terminates any path shorter than DEPTH_MAX.
#[derive(Clone, Copy)]
struct Cwd { parts: [(u32, Name); DEPTH_MAX] }
impl Cwd {
    const ROOT_DIR: Self = Self { parts: [(ROOT, [0; 11]); DEPTH_MAX] };
    fn cluster(&self) -> u32 { self.parts[0].0 }
    fn write(&self, out: &Output) {
        out.write(b"/");
        for (i, (_, name)) in self.parts.iter().rev().filter(|(id, _)| *id != ROOT).enumerate() {
            if i != 0 { out.write(b"/"); }
            out.name(name);
        }
    }
}

#[derive(Clone, Copy)]
struct Session { cwd: Cwd, draft: Option<Draft> }
const SESSION: Session = Session { cwd: Cwd::ROOT_DIR, draft: None };

struct State {
    disk: Option<Disk>,
    offlined: bool,
    cached: u32,
    cache: Block,
    sessions: [Session;TTYS],
    used: usize,
    // Bounded BFS scratch. During deletion a flag follows each directory
    // and owned cluster in the selected subtree; no recursive stack growth.
    check_dirs: [(u32,u32,usize,bool);OWNED_MAX],
    check_seen: [(u32,bool);OWNED_MAX],
}
const STATE: State = State {
    disk: None, offlined: false, cached: u32::MAX, cache: [0;SECTOR], sessions: [SESSION;TTYS], used: 0,
    check_dirs: [(0,0,0,false);OWNED_MAX], check_seen: [(0,false);OWNED_MAX],
};
impl State {
    fn on_error(&mut self, error: Error) {
        if matches!(error, Invalid | Io) {
            self.offlined = true;
            for session in &mut self.sessions { session.draft = None; }
        }
    }
    fn disk(&self) -> Result<Disk> { if self.offlined { Err(Unavailable) } else { self.disk.ok_or(Unavailable) } }
    fn contents(&self, c: u32, b: &mut Block) -> Result<()> { self.disk()?.read(cluster_lba(c)?, b) }
    fn fat_sector(&mut self, f: u32) -> Result<&mut Block> {
        if f >= FAT { return Err(Invalid); }
        if self.cached != f {
            let d = self.disk()?;
            let mut mirror = [0;SECTOR];
            d.read(RESERVED+f, &mut self.cache)?;
            d.read(RESERVED+FAT+f, &mut mirror)?;
            if !same(&self.cache, &mirror) { return Err(Invalid); }
            self.cached = f;
        }
        Ok(&mut self.cache)
    }
    fn fat(&mut self, c: u32) -> Result<u32> {
        cluster_lba(c)?;
        Ok(le32(self.fat_sector(c / 128)?, (c % 128) as usize * 4) & EOC)
    }
    fn set_fat(&mut self, c: u32, value: u32) -> Result<()> {
        cluster_lba(c)?;
        let d = self.disk()?;
        let f = c / 128;
        let off = (c % 128) as usize * 4;
        let b = self.fat_sector(f)?;
        let prev = le32(b, off);
        set(b, off, &((prev & !EOC) | value).to_le_bytes());
        d.write(RESERVED+f, b)?;
        d.write(RESERVED+FAT+f, b)?;
        Ok(())
    }
    fn clusters(&mut self, e: Entry) -> Result<[u32;2]> {
        if !e.is_dir && e.size == 0 {
            return if e.cluster == 0 { Ok([0,0]) } else { Err(Invalid) };
        }
        let next = self.fat(e.cluster)?;
        if e.size <= SECTOR {
            if next < EOC_MIN { return Err(Invalid); }
            Ok([e.cluster, 0])
        } else {
            if e.cluster == next || self.fat(next)? < EOC_MIN { return Err(Invalid); }
            Ok([e.cluster, next])
        }
    }
    #[inline(never)]
    fn scan(&self, dir: u32, name: &Name) -> Result<Scan> {
        self.scan_into(dir, name, &mut [0; SECTOR], false)
    }
    // Track the first free slot while scanning names. A file save also
    // needs this exact sector for the final check and a unique match.
    #[inline(never)]
    fn scan_into(&self, dir: u32, name: &Name, b: &mut Block, saving: bool) -> Result<Scan> {
        self.contents(dir, b)?;
        let mut found = None;
        let mut vacant = None;
        for (index, raw) in b.chunks_exact(32).enumerate() {
            let first = get(raw, 0);
            if matches!(first, 0 | 0xe5) {
                if vacant.is_none() { vacant = Some(index); }
                if first == 0 { break; }
                continue;
            }
            if get(raw, 11) == 0x08 { continue; }
            let entry = Entry::decode(raw).map_err(|e| if saving { Invalid } else { e })?;
            if entry.name == *name {
                if saving && found.is_some() { return Err(Invalid); }
                found = Some(Slot { parent: dir, index, entry });
            }
        }
        Ok(Scan {found, vacant})
    }
    fn parent(&self, dir: u32) -> Result<u32> {
        if dir == ROOT { return Ok(ROOT); }
        let mut b = [0;SECTOR];
        self.contents(dir, &mut b)?;
        let slot = Entry::decode(b.get(32..64).ok_or(Invalid)?)?;
        if !slot.is_dir || !same(&slot.name,&DOTDOT) { return Err(Invalid); }
        let p = if slot.cluster == 0 { ROOT } else { slot.cluster };
        cluster_lba(p)?;
        Ok(p)
    }
    #[inline(never)]
    fn validate(&mut self, cut: Option<Slot>, recursive: bool) -> Result<()> {
        // Full reachable tree validation, bounded independently of disk data.
        // Reject duplicate names, cycles and cross-linked clusters before any
        // Shell write. Orphan clusters are left alone for offline fsck.
        self.cached = u32::MAX;
        self.check_dirs[0] = (ROOT,ROOT,0,false);
        self.check_seen[0] = (ROOT,false);
        let mut found = false;
        let (mut used,mut head,mut tail) = (1,0,1);
        if self.fat(ROOT)? < EOC_MIN { return Err(Invalid); }
        while head < tail {
            let &(dir,parent,depth,inside) = self.check_dirs.get(head).ok_or(Limit)?;
            head += 1;
            if inside && self.sessions.iter().any(|q| q.cwd.cluster() == dir ||
                q.draft.as_ref().is_some_and(|d| d.parent == dir)) {
                return Err(Busy);
            }
            let mut b = [0;SECTOR];
            self.contents(dir, &mut b)?;
            if dir != ROOT {
                let dot = Entry::decode(b.get(..32).ok_or(Invalid)?)?;
                if !dot.is_dir || !same(&dot.name, &DOT) || dot.cluster != dir || self.parent(dir)? != parent {
                    return Err(Invalid);
                }
            }
            let mut names = [[0;11]; SLOTS];
            let mut name_count = 0;
            for item in slots_in(dir,&b) {
                let item = item?;
                let e = item.entry;
                if same(&e.name,&DOT) || same(&e.name,&DOTDOT) {
                    if dir == ROOT || item.index > 1 { return Err(Invalid); }
                    continue;
                }
                if dir != ROOT && item.index < 2 || names.iter().take(name_count).any(|n| same(n,&e.name)) {
                    return Err(Invalid);
                }
                *names.get_mut(name_count).ok_or(Limit)? = e.name;
                name_count += 1;
                if inside && !recursive { return Err(NonEmpty); }
                let mut selected = inside;
                if let Some(target) = cut {
                    if target.parent == dir && target.index == item.index {
                        if !e.matches(target.entry) { return Err(Invalid); }
                        selected = true;
                        found = true;
                    }
                }
                for c in self.clusters(e)?.into_iter().filter(|&c| c != 0) {
                    if self.check_seen.iter().take(used).any(|&(id, _)| id == c) { return Err(Invalid); }
                    *self.check_seen.get_mut(used).ok_or(Limit)? = (c, selected);
                    used += 1;
                }
                if e.is_dir {
                    if depth >= DEPTH_MAX { return Err(Limit); }
                    *self.check_dirs.get_mut(tail).ok_or(Limit)? = (e.cluster, dir, depth+1, selected);
                    tail += 1;
                }
            }
        }
        if cut.is_some() && !found { return Err(Invalid); }
        self.used = used;
        Ok(())
    }
    fn find_free(&mut self, take: usize) -> Result<[u32;2]> {
        let mut chain = [0u32;2];
        let mut used = 0;
        for c in ROOT+1..ROOT+CLUSTERS {
            if used == take { break; }
            if self.fat(c)? == 0 {
                *chain.get_mut(used).ok_or(Limit)? = c;
                used += 1;
            }
        }
        if used == take { Ok(chain) } else { Err(Full) }
    }
    fn set_slot(&self, dir: u32, index: usize, bytes: &Dentry) -> Result<()> {
        self.set_slot_if(dir, index, bytes, SlotCheck::None)
    }
    #[inline(never)]
    fn set_slot_if(&self, dir: u32, index: usize, bytes: &Dentry, expected: SlotCheck<'_>) -> Result<()> {
        if index >= SLOTS { return Err(Invalid); }
        let mut b = [0;SECTOR];
        self.contents(dir,&mut b)?;
        let off = index * 32;
        match expected {
            SlotCheck::Entry(entry) => {
                let actual = Entry::decode(b.get(off..off+32).ok_or(Invalid)?)?;
                if !actual.matches(*entry) { return Err(Invalid); }
            }
            SlotCheck::Directory(before) if !same(&b, before) => return Err(Invalid),
            _ => {}
        }
        if get(&b, off) == 0 && index+1 < SLOTS { set(&mut b, off+32, &[0]); }
        set(&mut b, off, bytes);
        let disk = self.disk()?;
        let lba = cluster_lba(dir)?;
        disk.write(lba, &b)?;
        disk.flush()?;
        // The block driver verifies its write before the flush. Confirm
        // the whole directory sector again at the publication boundary,
        // before freeing either chain or attempting a second directory edit.
        let mut committed = [0; SECTOR];
        disk.read(lba, &mut committed)?;
        if !same(&b, &committed) { return Err(Io); }
        Ok(())
    }
    fn free_chain(&mut self, chain: [u32;2]) -> Result<()> {
        // Both callers have just flushed and confirmed the directory entry.
        if chain == [0; 2] { return Ok(()); }
        for c in chain.into_iter().filter(|&c| c != 0) {
            self.set_fat(c, 0)?;
            self.used -= 1;
        }
        self.disk()?.flush()
    }
    #[inline(never)]
    fn read_file(&mut self, entry: Entry, t: &mut Text) -> Result<()> {
        if entry.is_dir { return Err(IsDir); }
        for (i,c) in self.clusters(entry)?.into_iter().enumerate().filter(|(_,c)|*c != 0) {
            let mut b = [0;SECTOR];
            self.contents(c, &mut b)?;
            set(&mut t.data, i*SECTOR, &b);
        }
        t.len = entry.size;
        Ok(())
    }
    #[inline(never)]
    fn replace(&mut self, parent: u32, name: Name, text: &Text, old: Option<Slot>, dir: bool) -> Result<()> {
        if old.is_some_and(|s| dir || s.entry.is_dir) { return Err(IsDir); }
        // Snapshot at save, not at edit: another VT may have changed a sibling.
        let mut before = [0; SECTOR];
        let scan = self.scan_into(parent, &name, &mut before, !dir)?;
        let index = if let Some(prior) = old {
            let current = scan.found.ok_or(Invalid)?;
            if prior.parent != parent || prior.index != current.index || !prior.entry.matches(current.entry) {
                return Err(Invalid);
            }
            prior.index
        } else {
            if !dir && scan.found.is_some() { return Err(Invalid); }
            scan.vacant.ok_or(Full)?
        };
        let old_chain = if let Some(s) = old { self.clusters(s.entry)? } else { [0;2] };
        let take = if dir {1} else {text.len.div_ceil(SECTOR)};
        if self.used + take - old_chain.into_iter().filter(|&c| c != 0).count() > OWNED_MAX { return Err(Limit); }
        let [first, second] = self.find_free(take)?;
        let d = self.disk()?;
        if first != 0 {
            let mut b = [0;SECTOR];
            if dir {
                if self.depth(parent)? >= DEPTH_MAX { return Err(Limit); }
                let dot = Entry {name:DOT, cluster:first,size:0,is_dir:true}.encode();
                let up = Entry {name:DOTDOT, cluster:if parent == ROOT {0} else {parent},size:0,is_dir:true}.encode();
                set(&mut b,0,&dot); set(&mut b,32,&up);
            } else {
                set(&mut b,0,text.bytes().get(..SECTOR).unwrap_or(text.bytes()));
            }
            d.write(cluster_lba(first)?,&b)?;
            if second != 0 {
                b.fill(0);
                set(&mut b,0,text.bytes().get(SECTOR..).ok_or(Invalid)?);
                d.write(cluster_lba(second)?,&b)?;
                self.set_fat(second,EOC)?;
                self.used += 1;
            }
            self.set_fat(first, if second == 0 {EOC} else {second})?;
            self.used += 1;
            d.flush()?;
        }
        let e = Entry {name,is_dir:dir,cluster:first,size:text.len};
        // Recheck the complete directory sector after staging. On conflict
        // or uncertain publication, never free either chain or retry writes:
        // up to two staged clusters may remain for offline inspection.
        let check = if dir { SlotCheck::None } else { SlotCheck::Directory(&before) };
        self.set_slot_if(parent, index, &e.encode(), check)?;
        self.free_chain(old_chain)
    }
    fn detach(&self, slot: Slot) -> Result<()> {
        let mut deleted = [0;32];
        set(&mut deleted, 0, &[0xe5]);
        self.set_slot_if(slot.parent, slot.index, &deleted, SlotCheck::Entry(&slot.entry))
    }
    fn unlink(&mut self, slot: Slot) -> Result<()> {
        let chain = self.clusters(slot.entry)?;
        self.detach(slot)?;
        self.free_chain(chain)
    }
    fn remove(&mut self, cwd: u32, options: remove_args::Remove<'_>) -> Result<bool> {
        let place = match self.place(cwd, options.path, false) {
            Err(NoEntry) if options.force => return Ok(false),
            result => result?,
        };
        let name = place.name.ok_or(Input)?;
        if self.busy(place.parent, &name) { return Err(Busy); }
        let slot = match place.slot {
            Some(slot) => slot,
            None if options.force => return Ok(false),
            None => return Err(NoEntry),
        };
        if slot.entry.is_dir && !options.recursive && !options.directory { return Err(IsDir); }
        // Resolve and validate the *entire* reachable ownership graph, so
        // an outside link into this tree cannot be silently invalidated.
        self.validate(Some(slot), options.recursive)?;
        // The one directory entry is the commit point. Flush its removal
        // and confirm BEFORE releasing clusters. I/O failure can leave
        // orphans for offline repair, not grounds for recycling a chain.
        self.detach(slot)?;
        // A validated zero-cluster file has no chain; detach already flushed.
        if slot.entry.cluster == 0 { return Ok(true); }
        for i in 1..self.used {
            let &(cluster, selected) = self.check_seen.get(i).ok_or(Invalid)?;
            if selected {
                self.set_fat(cluster, 0)?;
                self.used -= 1;
            }
        }
        self.disk()?.flush()?;
        Ok(true)
    }
    fn place(&self, cwd: u32, path: &[u8], dir_ok: bool) -> Result<Place> {
        if path.is_empty() { return Err(Input); }
        let mut dir = if path.first() == Some(&b'/') { ROOT } else { cwd };
        let mut parts = path.split(|&b| b == b'/').filter(|p| !p.is_empty()).peekable();
        while let Some(part) = parts.next() {
            if part == b"." { continue; }
            if part == b".." { dir = self.parent(dir)?; continue; }
            let n = short(part)?;
            let found = self.scan(dir,&n)?.found;
            if parts.peek().is_none() {
                if path.last() == Some(&b'/') {
                    match found {
                        Some(s) if !s.entry.is_dir => return Err(NotDir),
                        None if !dir_ok => return Err(NoEntry),
                        _ => {}
                    }
                }
                return Ok(Place { parent: dir, name: Some(n), slot: found });
            }
            dir = found.ok_or(NoEntry)?.entry.directory()?;
        }
        Ok(Place {parent:dir, name:None, slot:None})
    }
    fn depth(&self, mut dir: u32) -> Result<usize> {
        for depth in 0..=DEPTH_MAX {
            if dir == ROOT { return Ok(depth); }
            dir = self.parent(dir)?;
        }
        Err(Invalid)
    }
    fn resolve_cwd(&self, mut dir: u32) -> Result<Cwd> {
        let mut path = Cwd::ROOT_DIR;
        for part in &mut path.parts {
            if dir == ROOT { break; }
            let p = self.parent(dir)?;
            let mut b = [0;SECTOR];
            self.contents(p, &mut b)?;
            let mut found = false;
            for item in slots_in(p, &b) {
                let e = item?.entry;
                if e.is_dir && e.cluster == dir && !same(&e.name,&DOT) && !same(&e.name,&DOTDOT) {
                    *part = (dir, e.name);
                    found = true;
                    break;
                }
            }
            if !found { return Err(Invalid); }
            dir = p;
        }
        if dir != ROOT { return Err(Invalid); }
        Ok(path)
    }
    fn list(&self, p: Place, out: &Output) -> Result<()> {
        let dir = match p.slot {
            Some(s) if !s.entry.is_dir => { out.name(&s.entry.name); out.write(b"\n"); return Ok(()); }
            _ => p.directory()?,
        };
        let count = self.entries(dir, |name, folder| {
            out.write(name);
            out.write(if folder {b"/\n"} else {b"\n"});
        })?;
        if count == 0 { out.tr("(empty)\n","（空）\n","（空）\n"); }
        Ok(())
    }
    fn entries(&self, dir: u32, mut emit: impl FnMut(&[u8], bool)) -> Result<usize> {
        let mut b = [0;SECTOR];
        self.contents(dir, &mut b)?;
        let mut count = 0;
        for item in slots_in(dir, &b) {
            let e = item?.entry;
            if same(&e.name,&DOT) || same(&e.name,&DOTDOT) { continue; }
            emit(display_name(&e.name, &mut [0; 12]), e.is_dir);
            count += 1;
        }
        Ok(count)
    }
    fn busy(&self, dir:u32, name:&Name) -> bool {
        self.sessions.iter().filter_map(|s| s.draft)
            .any(|d| d.parent == dir && same(&d.name,name))
    }
    #[inline(never)]
    fn edit(&mut self, i:usize, mut draft: Draft, line:&[u8], out:&Output) -> Result<()> {
        match line {
            b":q" => {
                self.sessions.get_mut(i).ok_or(Input)?.draft = None;
                out.tr("Edit cancelled.\n","已取消编辑。\n","已取消編輯。\n");
                return Ok(());
            }
            b":wq" => {
                self.replace(draft.parent,draft.name,&draft.text,draft.old,false)?;
                self.sessions.get_mut(i).ok_or(Input)?.draft = None;
                out.tr("Saved to FAT32 DATA.\n","已保存到 FAT32 DATA。\n","已儲存到 FAT32 DATA。\n");
                return Ok(());
            }
            b":p" => out.text(draft.text.bytes()),
            _ => edit_text::command(&mut draft.text.data, &mut draft.text.len, line, out.lang, |bytes| out.write(bytes)),
        }
        self.sessions.get_mut(i).ok_or(Input)?.draft=Some(draft);
        Ok(())
    }
    #[inline(never)]
    fn begin_edit(&mut self, i:usize, p:Place, name:Name, out:&Output) -> Result<()> {
        let mut text=Text::EMPTY;
        if let Some(old)=p.slot { self.read_file(old.entry,&mut text)?; }
        if !text.bytes().iter().all(|&c| c==b'\n' || (b' '..=b'~').contains(&c)) { return Err(Input); }
        out.text(text.bytes());
        self.sessions.get_mut(i).ok_or(Input)?.draft=Some(Draft{parent:p.parent,name,old:p.slot,text});
        out.write(edit_text::help(out.lang));
        Ok(())
    }
    #[inline(never)]
    fn dispatch(&mut self, i:usize, line:&[u8], out:&Output) -> Result<bool> {
        if let Some(draft)=self.sessions.get(i).ok_or(Input)?.draft {
            self.disk()?;
            self.edit(i,draft,line,out)?;
            return Ok(true);
        }
        self.command(i,line,out)
    }
    #[inline(never)]
    fn command(&mut self, i:usize, line:&[u8], out:&Output) -> Result<bool> {
        let session = self.sessions.get(i).ok_or(Input)?;
        let cwd = session.cwd.cluster();
        let (cmd,args)=word(line);
        if cmd == b"rm" {
            self.disk()?;
            self.remove(cwd, remove_args::parse(args).ok_or(Input)?)?;
            return Ok(true);
        }
        let (path,tail)=word(args);
        match cmd {
            b"ls" | b"cd" | b"mkdir" | b"touch" | b"cat" | b"edit" |
            b"pwd" | b"df" => if !tail.is_empty() { return Err(Input); },
            b"cp" | b"mv" => if tail.is_empty() || !word(tail).1.is_empty() { return Err(Input); },
            b"write" => if tail.is_empty() { return Err(Input); },
            _ => return Ok(false),
        }
        self.disk()?;
        if cmd == b"pwd" || cmd == b"df" {
            if !path.is_empty() { return Err(Input); }
            if cmd == b"pwd" { session.cwd.write(out); out.write(b"\n"); }
            else {
                // Only a subset is writable in stage 2. Show actual reachable
                // usage and our explicit limits, not pretend all FAT space
                // or external/orphaned allocations are usable here.
                out.write(b"FAT32 DATA /  ");
                out.number(self.used);
                out.tr(" reachable clusters (256 max), 1024 bytes/file\n",
                    " 个已用簇（最多 256），每文件 1024 字节\n",
                    " 個已用叢集（最多 256），每檔案 1024 位元組\n");
            }
            return Ok(true);
        }
        let path = match (cmd,path) {
            (b"cd",b"")=>b"/".as_slice(),
            (b"ls",b"")=>b".".as_slice(),
            _=>path,
        };
        let p=self.place(cwd,path,cmd==b"mkdir")?;
        match cmd {
            b"ls"=>self.list(p,out)?,
            b"cd"=>{
                let next = self.resolve_cwd(p.directory()?)?;
                self.sessions.get_mut(i).ok_or(Input)?.cwd = next;
            },
            b"cat"=>{
                let mut text=Text::EMPTY;
                self.read_file(p.slot.ok_or(if p.name.is_some(){NoEntry}else{IsDir})?.entry,&mut text)?;
                out.text(text.bytes());
            }
            _=>{
                let name=p.name.ok_or(Input)?;
                if self.busy(p.parent,&name) { return Err(Busy); }
                match cmd {
                    b"cp" | b"mv"=>{
                        let from=p.slot.ok_or(NoEntry)?;
                        let to=self.place(cwd,tail,false)?;
                        let (parent,name)=match to.slot {
                            Some(slot) if !slot.entry.is_dir => return Err(Exists),
                            _ if to.name.is_none() || to.slot.is_some() => (to.directory()?,name),
                            None => (to.parent,to.name.ok_or(Input)?),
                            _ => return Err(Input),
                        };
                        if self.busy(parent,&name) { return Err(Busy); }
                        if self.scan(parent,&name)?.found.is_some() { return Err(Exists); }
                        if cmd == b"mv" && parent==from.parent {
                            let e=Entry {name,..from.entry};
                            self.set_slot(parent,from.index,&e.encode())?;
                            // Stage 2 permits only in-place directory renames.
                            // Either TTY may be inside the renamed subtree.
                            if e.is_dir {
                                for session in &mut self.sessions {
                                    for (id, part) in &mut session.cwd.parts {
                                        if *id == e.cluster { *part = name; }
                                    }
                                }
                            }
                        } else {
                            if from.entry.is_dir { return Err(IsDir); }
                            let mut text=Text::EMPTY;
                            self.read_file(from.entry,&mut text)?;
                            self.replace(parent,name,&text,None,false)?;
                            if cmd==b"mv" { self.unlink(from)?; }
                        }
                    }
                    b"mkdir"=>{
                        if p.slot.is_some() { return Err(Exists); }
                        self.replace(p.parent,name,&Text::EMPTY,None,true)?;
                    }
                    b"touch"=>{
                        if p.slot.is_some_and(|s|s.entry.is_dir) { return Err(IsDir); }
                        if p.slot.is_none() { self.replace(p.parent,name,&Text::EMPTY,None,false)?; }
                    }
                    b"write"=>{
                        let mut text=Text::EMPTY;
                        text.line(tail)?;
                        self.replace(p.parent,name,&text,p.slot,false)?;
                    }
                    b"edit"=>self.begin_edit(i,p,name,out)?,
                    _=>return Err(Input),
                }
            }
        }
        Ok(true)
    }
}

impl Entry {
    fn directory(self) -> Result<u32> {
        if !self.is_dir { return Err(NotDir); }
        cluster_lba(self.cluster)?;
        Ok(self.cluster)
    }
}
#[derive(Clone, Copy)]
struct Place {parent:u32,name:Option<Name>,slot:Option<Slot>}
impl Place {
    fn directory(self)->Result<u32> {
        if self.name.is_none() { return Ok(self.parent); }
        self.slot.ok_or(NoEntry)?.entry.directory()
    }
}

// Render a validated 8.3 name exactly as ls/pwd do, without padding.
fn display_name<'a>(name: &Name, buf: &'a mut [u8; 12]) -> &'a [u8] {
    let mut len = 0;
    for part in name.chunks(8) {
        let n = part.iter().position(|&c| c == b' ').unwrap_or(part.len());
        if n == 0 { continue; }
        if len != 0 { set(buf, len, b"."); len += 1; }
        set(buf, len, part.get(..n).unwrap_or_default());
        len += n;
    }
    buf.get(..len).unwrap_or_default()
}

struct Output {lang:u32,emit:Emit,ctx:*mut c_void}
impl Output {
    fn write(&self, b:&[u8]) { if !b.is_empty() {(self.emit)(self.ctx,b.as_ptr(),b.len());} }
    fn tr(&self, en:&str,cn:&str,tw:&str) {
        self.write(match self.lang {2=>cn,3=>tw,_=>en}.as_bytes());
    }
    fn text(&self, b:&[u8]) {
        let mut count=0;
        for &c in b {
            self.write(&[if (b' '..=b'~').contains(&c) || c==b'\n' {c} else {b'?'}]);
            count+=1;
        }
        if count>0 && b.last()!=Some(&b'\n') { self.write(b"\n"); }
    }
    fn number(&self, n:usize) {
        if n>=10 {self.number(n/10);}
        self.write(&[b'0'+(n%10) as u8]);
    }
    fn name(&self, name:&Name) {
        self.write(display_name(name, &mut [0; 12]));
    }
    fn error(&self, e:Error) {
        match e {
            Input=>self.tr("Invalid arguments or 8.3 path.\n","参数或 8.3 路径无效。\n","參數或 8.3 路徑無效。\n"),
            NoEntry=>self.tr("Path not found.\n","找不到路径。\n","找不到路徑。\n"),
            NotDir=>self.tr("Not a directory.\n","不是目录。\n","不是目錄。\n"),
            IsDir=>self.tr("Expected a file (directories can only be renamed in place).\n","需要文件（目录只能原位重命名）。\n","需要檔案（目錄只能原地重新命名）。\n"),
            Exists=>self.tr("Destination exists.\n","目标已存在。\n","目標已存在。\n"),
            NonEmpty=>self.tr("Directory not empty.\n","目录非空。\n","目錄非空。\n"),
            Busy=>self.tr("In use.\n","正在使用。\n","正在使用。\n"),
            Full=>self.tr("FAT32 DATA directory or disk full.\n","FAT32 DATA 目录或磁盘已满。\n","FAT32 DATA 目錄或磁碟已滿。\n"),
            Limit=>self.tr("FAT32 DATA size or depth limit reached.\n","达到 FAT32 DATA 大小或深度限制。\n","達到 FAT32 DATA 大小或深度限制。\n"),
            Invalid|Io=>self.tr("FAT32 DATA damaged or I/O failed; offline.\n","FAT32 DATA 损坏或读写失败，已停用。\n","FAT32 DATA 損壞或讀寫失敗，已停用。\n"),
            Unavailable=>self.tr("FAT32 DATA unavailable.\n","FAT32 DATA 不可用。\n","FAT32 DATA 無法使用。\n"),
        }
    }
}

struct Locked(UnsafeCell<State>);
// SAFETY: all access goes through the non-reentrant lock in access().
unsafe impl Sync for Locked {}
static S: Locked=Locked(UnsafeCell::new(STATE));
static HELD: AtomicBool = AtomicBool::new(false);
fn access(f:impl FnOnce(&mut State)->bool)->bool {
    if HELD.swap(true,Ordering::Acquire) {return false;}
    let ok=f(unsafe{&mut *S.0.get()});
    HELD.store(false,Ordering::Release);
    ok
}
fn mount(s:&mut State,disk:Disk)->Result<()> {
    let mut b=[0;SECTOR];
    disk.read(0,&mut b)?;
    if le16(&b,11)!=512 || get(&b,13)!=1 || le16(&b,14)!=32 || get(&b,16)!=2 ||
        le16(&b,17)!=0 || le16(&b,19)!=0 || get(&b,21)!=0xf8 || le16(&b,22)!=0 ||
        le32(&b,32)!=CAPACITY || le32(&b,36)!=FAT || le16(&b,40)!=0 ||
        le16(&b,42)!=0 || le32(&b,44)!=ROOT || le16(&b,48)!=1 || le16(&b,50)!=6 ||
        !same(b.get(67..71).unwrap_or_default(),b"MRDD") || le16(&b,510)!=0xaa55 {
        return Err(Invalid);
    }
    // FSInfo cache starts unknown and is deliberately never written here.
    // Refuse stale cached counts from an unsupported external writer.
    for lba in [1,7] {
        disk.read(lba,&mut b)?;
        if le32(&b,0)!=0x41615252 || le32(&b,484)!=0x61417272 ||
            le32(&b,488)!=u32::MAX || le32(&b,492)!=u32::MAX || le32(&b,508)!=0xaa550000 {
            return Err(Invalid);
        }
    }
    s.disk=Some(disk);
    s.validate(None, false)
}
/// # Safety
/// io is null or points to a readable, aligned ABI header and storage of
/// the advertised size. Callback pointers remain valid for
/// the volume's lifetime. Driver and callbacks must be serialized, must not
/// reenter the Shell, and must synchronously transfer exactly 512 bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_fat32_mount_v1(io:*const RawIo)->bool {
    if io.is_null() || !io.is_aligned() {return false;}
    let version=unsafe{core::ptr::addr_of!((*io).version).read()};
    let size=unsafe{core::ptr::addr_of!((*io).size).read()};
    if version!=1 || (size as usize)<core::mem::size_of::<RawIo>() {return false;}
    let io=unsafe{&*io};
    let (Some(device),Some(read),Some(write),Some(flush))=(io.device,io.read,io.write,io.flush) else {return false;};
    access(|s|{
        s.disk=None; s.cached=u32::MAX; s.offlined=false; s.used=0; s.sessions=[SESSION;TTYS];
        let mut count=0;
        if !device(&mut count) || count!=u64::from(CAPACITY) {return false;}
        if mount(s,Disk{read,write,flush}).is_err() {
            s.disk=None;
            return false;
        }
        true
    })
}
#[unsafe(no_mangle)]
pub extern "C" fn os_fat32_unmount_v1() {
    access(|s| {
        s.disk = None;
        s.cached = u32::MAX;
        s.offlined = false;
        s.used = 0;
        s.sessions = [SESSION; TTYS];
        true
    });
}
#[unsafe(no_mangle)]
pub extern "C" fn os_fat32_open_v1(tty:u32) {
    access(|s|{ if let Some(q)=s.sessions.get_mut(tty as usize) {*q=SESSION;} true });
}
#[unsafe(no_mangle)]
pub extern "C" fn os_fat32_cancel_v1(tty:u32) {
    access(|s|{ if let Some(q)=s.sessions.get_mut(tty as usize) {q.draft=None;} true });
}
#[unsafe(no_mangle)]
pub extern "C" fn os_fat32_editing_v1(tty:u32)->bool {
    access(|s|s.sessions.get(tty as usize).is_some_and(|q|q.draft.is_some()))
}
/// # Safety
/// The caller supplies a synchronous, non-reentrant sink and valid context.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_fat32_write_cwd_v1(tty: u32, emit: Option<Emit>, ctx: *mut c_void) -> bool {
    let Some(emit) = emit else { return false; };
    access(|s| {
        let Some(session) = s.sessions.get(tty as usize) else { return false; };
        if s.disk().is_err() { return false; }
        session.cwd.write(&Output { lang: 0, emit, ctx });
        true
    })
}

/// # Safety
/// Kernel client supplies validated readable length and synchronous callback.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_fat32_command_v1(tty:u32,line:*const u8,len:usize,lang:u32,emit:Option<Emit>,ctx:*mut c_void)->bool {
    let Some(emit)=emit else {return false;};
    if line.is_null() || len>=128 || tty as usize>=TTYS {return false;}
    let line=unsafe{core::slice::from_raw_parts(line,len)};
    if !line.iter().all(|c|(b' '..=b'~').contains(c)) {return false;}
    let out=Output{lang,emit,ctx};
    access(|s|match s.dispatch(tty as usize,line,&out) {
        Ok(handled)=>handled,
        Err(e)=>{
            s.on_error(e);
            out.error(e);true
        }
    })
}

/// # Safety
/// path is a valid ASCII pathname of len bytes. The callback must not
/// reenter the provider. Returns 0 error, 1 deleted, 2 ignored missing.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_fat32_remove_path_v1(
    tty: u32, path: *const u8, len: usize, recursive: bool, force: bool,
    directory: bool, lang: u32, emit: Option<Emit>, ctx: *mut c_void,
) -> u32 {
    let Some(emit) = emit else { return 0; };
    if path.is_null() || len == 0 || len >= 128 || tty as usize >= TTYS { return 0; }
    let path = unsafe { core::slice::from_raw_parts(path, len) };
    if !path.iter().all(|&b| (b'!'..=b'~').contains(&b)) { return 0; }
    let out = Output {lang,emit,ctx};
    let mut result = 0;
    if !access(|s| {
        let work = (|| -> Result<bool> {
            s.disk()?;
            let cwd = s.sessions.get(tty as usize).ok_or(Input)?.cwd.cluster();
            s.remove(cwd, remove_args::Remove { path, recursive, force, directory })
        })();
        match work {
            Ok(true) => result = 1,
            Ok(false) => result = 2,
            Err(e) => { s.on_error(e); out.error(e); }
        }
        true
    }) { return 0; }
    result
}

/// # Safety
/// Kernel callers provide a readable path and a synchronous, non-reentrant
/// callback. The name passed to it is borrowed for that invocation only.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_fat32_read_dir_v1(
    tty: u32, path: *const u8, len: usize, emit: Option<DirEntry>, ctx: *mut c_void,
) -> bool {
    let Some(emit) = emit else { return false; };
    if path.is_null() || len == 0 || len >= 128 || tty as usize >= TTYS { return false; }
    let path = unsafe { core::slice::from_raw_parts(path, len) };
    if !path.iter().all(|b| (b'!'..=b'~').contains(b)) { return false; }
    access(|s| {
        let Some(session) = s.sessions.get(tty as usize) else { return false; };
        if session.draft.is_some() { return false; }
        let dir = s.place(session.cwd.cluster(), path, false).and_then(Place::directory);
        match dir.and_then(|d| s.entries(d, |name, folder| {
            emit(ctx, name.as_ptr(), name.len(), folder, true);
        })) {
            Ok(_) => true,
            Err(e) => { s.on_error(e); false }
        }
    })
}

/// # Safety
/// The caller owns the readable path and writable snapshot spans.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_fat32_snapshot_v1(
    path: *const u8, len: u32, out: *mut vfs::Snapshot,
) -> i32 {
    if !vfs::valid_out(out) { return vfs::INVALID; }
    let Some(path) = (unsafe { vfs::absolute_path(path, len) }) else { return vfs::INVALID; };
    let mut rc = vfs::BUSY;
    access(|s| {
        let work = (|| -> Result<Text> {
            s.disk()?;
            let place = s.place(ROOT, path, false)?;
            let entry = place.slot.ok_or(if place.name.is_some() { NoEntry } else { IsDir })?.entry;
            let mut text = Text::EMPTY;
            s.read_file(entry, &mut text)?;
            Ok(text)
        })();
        rc = match work {
            Ok(text) => unsafe { &mut *out }.set(text.bytes()),
            Err(e) => {
                s.on_error(e);
                match e {
                    Unavailable => vfs::UNAVAILABLE,
                    NoEntry => vfs::NOT_FOUND,
                    IsDir => vfs::IS_DIR,
                    NotDir => vfs::NOT_DIR,
                    Input => vfs::INVALID,
                    Busy => vfs::BUSY,
                    _ => vfs::IO,
                }
            }
        };
        true
    });
    rc
}

/// # Safety
/// Trusted caller owns the absolute path and capture storage.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_fat32_dir_snapshot_v1(
    path: *const u8, len: u32, out: *mut vfs::DirCapture,
) -> i32 {
    if !vfs::valid_out(out) { return vfs::INVALID; }
    let Some(path) = (unsafe { vfs::absolute_path(path, len) }) else { return vfs::INVALID; };
    let mut rc = vfs::BUSY;
    access(|s| {
        let mut captured = vfs::OK;
        let result = s.place(ROOT, path, false).and_then(Place::directory)
            .and_then(|dir| s.entries(dir, |name, directory| {
                if captured == vfs::OK { captured = unsafe { &mut *out }.push(name, directory); }
            }));
        rc = match result {
            Ok(_) => captured,
            Err(e) => {
                s.on_error(e);
                match e {
                    Unavailable => vfs::UNAVAILABLE,
                    NoEntry => vfs::NOT_FOUND,
                    NotDir => vfs::NOT_DIR,
                    Input => vfs::INVALID,
                    _ => vfs::IO,
                }
            }
        };
        true
    });
    rc
}
