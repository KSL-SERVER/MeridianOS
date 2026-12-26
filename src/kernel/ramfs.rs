#![no_std]

// Stage 2 shell workspace, not the stage 3 persistent VFS. A node owns a
// single bounded body (inline or one optional page). Directories store only a parent ID and a name. No
// links: every non-root node has exactly one parent.
use core::{cell::UnsafeCell, ffi::c_void, sync::atomic::{AtomicBool, Ordering}};

mod edit_text;
#[cfg(os_ramfs_pages)]
mod ramfs_page;
#[cfg(os_ramfs_times)]
mod ramfs_times;
mod remove_args;
#[allow(dead_code)]
mod vfs_read_abi;
use vfs_read_abi as vfs;

const SLOTS: usize = 32;
const BLOCK: usize = vfs::BYTES_MAX; // fixed-size v1 writes, including the result of APPEND
const TTYS: usize = 2;
const NAME: usize = 31;
const FILE: u8 = 1;
const DIR: u8 = 2;
const ROOT: usize = 0;

#[derive(Copy, Clone)]
struct Text<const N: usize> {
    data: [u8; N],
    used: usize,
}

impl<const N: usize> Text<N> {
    const EMPTY: Self = Self { data: [0; N], used: 0 };

    fn bytes(&self) -> &[u8] {
        self.data.get(..self.used).unwrap_or_default()
    }

    fn append(&mut self, src: &[u8]) {
        // Callers check the whole operation (including any trailing LF)
        // before appending. Never expose a partially written line.
        if let Some(dst) = self.data.get_mut(self.used..self.used + src.len()) {
            for (to, from) in dst.iter_mut().zip(src) { *to = *from; }
            self.used += src.len();
        }
    }
}

#[cfg(not(os_ramfs_pages))]
type Body = Text<BLOCK>;

#[cfg(os_ramfs_pages)]
struct Body {
    page: Option<ramfs_page::Page>,
    used: usize,
}

impl Body {
    #[cfg(os_ramfs_pages)]
    const EMPTY: Self = Self { page: None, used: 0 };

    #[cfg(os_ramfs_pages)]
    fn bytes(&self) -> &[u8] {
        self.page.as_ref().and_then(|p| p.data().get(..self.used)).unwrap_or_default()
    }

    fn buffer(&mut self) -> Result<(&mut [u8], &mut usize)> {
        #[cfg(os_ramfs_pages)]
        {
            if self.page.is_none() { self.page = ramfs_page::Page::allocate(); }
            Ok((self.page.as_mut().ok_or(NoPage)?.data_mut(), &mut self.used))
        }
        #[cfg(not(os_ramfs_pages))]
        { Ok((&mut self.data, &mut self.used)) }
    }

    fn push(&mut self, src: &[u8]) -> Result<()> {
        if src.is_empty() { return Ok(()); }
        let (data, used) = self.buffer()?;
        let dst = data.get_mut(*used..*used + src.len()).ok_or(TooLarge)?;
        dst.copy_from_slice(src);
        *used += src.len();
        Ok(())
    }
}

struct Node {
    kind: u8,
    parent: usize,
    name: Text<NAME>,
    body: Body,
    // Published file metadata is never copied by copy_to into an edit
    // draft or a new file. Node::EMPTY also retires all dates on unlink.
    #[cfg(os_ramfs_times)]
    times: ramfs_times::Times,
}

impl Node {
    const EMPTY: Self = Self {
        kind: 0, parent: 0, name: Text::EMPTY, body: Body::EMPTY,
        #[cfg(os_ramfs_times)]
        times: ramfs_times::Times::EMPTY,
    };

    // Write into caller-owned staging instead of returning another
    // potentially kilobyte-sized Result<Node> on the kernel stack.
    fn copy_to(&self, dst: &mut Self) -> Result<()> {
        #[cfg(os_ramfs_pages)]
        {
            let mut body = Body::EMPTY;
            body.push(self.body.bytes())?;
            dst.body = body;
        }
        #[cfg(not(os_ramfs_pages))]
        { dst.body = self.body; }
        dst.kind = self.kind;
        dst.parent = self.parent;
        dst.name = self.name;
        Ok(())
    }

    fn rename(&mut self, parent: usize, name: &[u8]) {
        self.parent = parent;
        self.name.used = 0;
        self.name.append(name);
    }
    // Only a committed move, not a staged name or a parent directory move.
    fn move_entry(&mut self, parent: usize, name: &[u8]) {
        self.rename(parent, name);
        #[cfg(os_ramfs_times)]
        if self.kind == FILE { self.times.renamed(); }
    }

    fn matches(&self, parent: usize, name: &[u8]) -> bool {
        self.kind != 0 && self.parent == parent && same(self.name.bytes(), name)
    }
}

struct Session {
    cwd: usize,
    draft: Node, // kind == FILE only while editing; saved explicitly
    // One-based FIFO position for a new file, zero for a published
    // file or an idle editor. No node or identity until the first save.
    claim: usize,
}

const EMPTY_SESSION: Session = Session { cwd: ROOT, draft: Node::EMPTY, claim: 0 };

struct Fs {
    nodes: [Node; SLOTS + 1], // zero is the permanent root
    sessions: [Session; TTYS],
    // This sidecar belongs only to live files, never to copied Nodes or
    // edit drafts. The counter is boot-local and is not reset by a TTY or
    // module restart. No part of the slot number is exposed as identity.
    file_stamps: [vfs::FileStamp; SLOTS + 1],
    last_file_id: u64,
}

#[derive(Clone, Copy)]
enum Message {
    Syntax, Missing, Stale, Invalid, NotDir, IsDir, Exists, Busy, NotEmpty,
    Full, VersionFull, TooLong, TooLarge, Cycle, Created, Saved, Cancelled, Empty, Capacity,
    #[cfg(os_ramfs_pages)]
    NoPage,
}

use Message::*;
type Result<T> = core::result::Result<T, Message>;

impl Message {
    fn text(self, lang: u32) -> &'static str {
        let (en, cn, tw) = match self {
            Syntax => ("Invalid arguments. Type help.\n", "参数错误，请输入 help。\n", "參數錯誤，請輸入 help。\n"),
            Missing => ("Path not found.\n", "找不到路径。\n", "找不到路徑。\n"),
            Stale => ("RAMFS file changed.\n", "RAMFS 文件已变化。\n", "RAMFS 檔案已變更。\n"),
            Invalid => ("Invalid path.\n", "路径无效。\n", "路徑無效。\n"),
            NotDir => ("Not a directory.\n", "不是目录。\n", "不是目錄。\n"),
            IsDir => ("Expected a file.\n", "需要文件。\n", "需要檔案。\n"),
            Exists => ("Destination exists.\n", "目标已存在。\n", "目標已存在。\n"),
            Busy => ("In use.\n", "正在使用。\n", "正在使用。\n"),
            NotEmpty => ("Directory not empty.\n", "目录非空。\n", "目錄非空。\n"),
            #[cfg(os_ramfs_pages)]
            NoPage => ("No free RAMFS page.\n", "RAMFS 无可用内存页。\n", "RAMFS 無可用記憶體頁。\n"),
            Full => ("RAMFS full.\n", "内存盘已满。\n", "記憶體磁碟已滿。\n"),
            VersionFull => ("RAMFS file version exhausted.\n", "RAMFS 文件版本已用尽。\n", "RAMFS 檔案版本已用盡。\n"),
            TooLong => ("Name exceeds 31 bytes.\n", "名称超过 31 字节。\n", "名稱超過 31 位元組。\n"),
            TooLarge => ("File exceeds 1024 bytes.\n", "文件超过 1024 字节。\n", "檔案超過 1024 位元組。\n"),
            Cycle => ("Cannot move a directory into itself.\n", "不能移到自身目录内。\n", "不能移到自身目錄內。\n"),
            Created => ("File created in RAM.\n", "已在内存中新建文件。\n", "已在記憶體中新建檔案。\n"),
            Saved => ("Saved in RAM.\n", "已保存到内存。\n", "已儲存到記憶體。\n"),
            Cancelled => ("Edit cancelled.\n", "已取消编辑。\n", "已取消編輯。\n"),
            Empty => ("(empty)\n", "（空）\n", "（空）\n"),
            #[cfg(not(os_ramfs_pages))]
            Capacity => (" slots used; 1024 bytes/file; volatile\n", " 项已用；每文件 1024 字节，重启清空\n", " 項已用；每檔案 1024 位元組，重啟清空\n"),
            #[cfg(os_ramfs_pages)]
            Capacity => (" slots used; 4096 bytes/file; volatile\n", " 项已用；每文件 4096 字节，重启清空\n", " 項已用；每檔案 4096 位元組，重啟清空\n"),
        };
        match lang { 2 => cn, 3 => tw, _ => en }
    }
}

type DirEntry = extern "C" fn(*mut c_void, *const u8, usize, bool, bool);
type Emit = extern "C" fn(*mut c_void, *const u8, usize);
struct Output { lang: u32, emit: Emit, ctx: *mut c_void }

impl Output {
    fn write(&self, bytes: &[u8]) {
        if !bytes.is_empty() { (self.emit)(self.ctx, bytes.as_ptr(), bytes.len()); }
    }

    #[inline(never)]
    fn message(&self, msg: Message) { self.write(msg.text(self.lang).as_bytes()); }

    fn number(&self, n: usize) {
        if n >= 10 { self.number(n / 10); }
        self.write(&[b'0' + (n % 10) as u8]);
    }
}

fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x,y)| x == y)
}

fn word(input: &[u8]) -> (&[u8], &[u8]) {
    let skip_spaces = |s: &mut &'_ [u8]| {
        while let [b' ', rest @ ..] = *s { *s = rest; }
    };
    let mut s = input;
    skip_spaces(&mut s);
    let len = s.iter().position(|&b| b == b' ').unwrap_or(s.len());
    let name = s.get(..len).unwrap_or_default();
    s = s.get(len..).unwrap_or_default();
    skip_spaces(&mut s);
    (name, s)
}

struct Place<'a> { parent: usize, name: &'a [u8], id: Option<usize> }

// Per invocation, not a mailbox. Capture the published name under HELD,
// including a maximum-length watchable parent and one direct child.
#[cfg(os_ramfs_shell_commit)]
struct ShellCommit {
    path: [u8; vfs::PATH_MAX + 1 + NAME],
    start: usize,
    created: bool,
}

#[cfg(os_ramfs_shell_commit)]
impl ShellCommit {
    const EMPTY: Self = Self { path: [0; vfs::PATH_MAX + 1 + NAME], start: usize::MAX, created: false };

    fn record(&mut self, fs: &Fs, mut id: usize, created: bool) {
        let mut free = self.path.as_mut_slice();
        while id != ROOT {
            let Some(node) = fs.nodes.get(id) else { return; };
            for &byte in node.name.bytes().iter().rev().chain(core::iter::once(&b'/')) {
                // Too deep for any matching watch. Never match a suffix.
                let Some((last, rest)) = free.split_last_mut() else { return; };
                *last = byte;
                free = rest;
            }
            id = node.parent;
        }
        self.start = free.len();
        self.created = created;
    }

    fn publish(self) {
        unsafe extern "C" {
            fn os_ramfs_shell_committed_v1(path: *const u8, len: u32, created: bool);
        }
        if let Some(path) = self.path.get(self.start..) {
            // SAFETY: the built-in adapter borrows this copy synchronously.
            unsafe { os_ramfs_shell_committed_v1(path.as_ptr(), path.len() as u32, self.created); }
        }
    }
}

impl Fs {
    fn get(&self, id: usize) -> Result<&Node> { self.nodes.get(id).ok_or(Invalid) }
    fn get_mut(&mut self, id: usize) -> Result<&mut Node> { self.nodes.get_mut(id).ok_or(Invalid) }

    fn claims(&self) -> usize { self.sessions.iter().filter(|s| s.claim != 0).count() }

    // Reserve capacity, not a visible placeholder. The first free slot
    // belongs to the oldest new draft, including after a full-tree retry.
    #[inline(never)]
    fn vacant(nodes: &[Node], ahead: usize) -> Result<usize> {
        nodes.iter().enumerate().filter(|(_, n)| n.kind == 0)
            .nth(ahead).map(|(i, _)| i).ok_or(Full)
    }
    fn free(&self) -> Result<usize> { Self::vacant(&self.nodes, self.claims()) }

    // Shared by save, discard, Ctrl+C and a fresh TTY session.
    #[inline(never)]
    fn end_edit(&mut self, tty: usize) {
        let Some(session) = self.sessions.get_mut(tty) else { return; };
        let rank = core::mem::replace(&mut session.claim, 0);
        if session.draft.kind != 0 { session.draft = Node::EMPTY; }
        if rank != 0 {
            for other in &mut self.sessions {
                if other.claim > rank { other.claim -= 1; }
            }
        }
    }

    fn lookup(&self, parent: usize, name: &[u8]) -> Option<usize> {
        self.nodes.iter().position(|n| n.matches(parent, name))
    }
    // All writers use the same name guard; keep one copy in the Live image.
    #[inline(never)]
    fn writable(&self, parent: usize, name: &[u8]) -> Result<()> {
        if name.is_empty() { return Err(Invalid); }
        if self.sessions.iter().any(|s| s.draft.matches(parent, name)) { return Err(Busy); }
        Ok(())
    }

    // Do not lexically collapse "missing/.." or "file/..". All non-final
    // components must exist and be directories; a missing leaf may be created.
    fn locate<'a>(&self, cwd: usize, path: &'a [u8], mkdir: bool) -> Result<Place<'a>> {
        if path.is_empty() { return Err(Syntax); }
        let mut dir = if path.first() == Some(&b'/') { ROOT } else { cwd };
        let mut parts = path.split(|&b| b == b'/').filter(|p| !p.is_empty()).peekable();
        while let Some(part) = parts.next() {
            if part == b"." { continue; }
            if part == b".." { dir = self.get(dir)?.parent; continue; }
            if part.len() > NAME { return Err(TooLong); }
            let id = self.lookup(dir, part);
            if parts.peek().is_none() {
                if path.last() == Some(&b'/') {
                    match id {
                        Some(i) if self.get(i)?.kind != DIR => return Err(NotDir),
                        None if !mkdir => return Err(Missing),
                        _ => {}
                    }
                }
                return Ok(Place {parent: dir, name: part, id});
            }
            dir = id.ok_or(Missing)?;
            if self.get(dir)?.kind != DIR { return Err(NotDir); }
        }
        // Root, "." and ".." are meaningful for reading but not mutations.
        Ok(Place { parent: dir, name: b"", id: Some(dir) })
    }

    fn write_cwd(&self, mut id: usize, out: &Output) -> Result<()> {
        let mut path = [ROOT; SLOTS];
        for elem in &mut path {
            if id == ROOT { break; }
            *elem = id;
            id = self.get(id)?.parent;
        }
        if id != ROOT { return Err(Cycle); }
        out.write(b"/");
        let mut separator = false;
        for &node in path.iter().rev().filter(|&&id| id != ROOT) {
            if separator { out.write(b"/"); }
            separator = true;
            out.write(self.get(node)?.name.bytes());
        }
        Ok(())
    }

    fn children(&self, id: usize) -> impl Iterator<Item = &Node> {
        self.nodes.iter().skip(1).filter(move |n| n.kind != 0 && n.parent == id)
    }

    fn publish_file(&mut self, id: usize, node: &mut Node) -> Result<()> {
        Self::commit(self.nodes.get_mut(id).ok_or(Invalid)?,
                     self.file_stamps.get_mut(id).ok_or(Invalid)?, &mut self.last_file_id, node)
    }

    // Transfer a staged node (or a TTY draft) only after every fallible
    // check. A failed save keeps both the old file and the editable draft.
    #[inline(never)]
    fn commit(dst: &mut Node, stamp: &mut vfs::FileStamp, last_id: &mut u64,
              node: &mut Node) -> Result<()> {
        if node.kind != FILE || !matches!(dst.kind, 0 | FILE) ||
            (if dst.kind == FILE { !stamp.valid() } else { *stamp != vfs::FileStamp::EMPTY }) {
            return Err(Invalid);
        }
        if dst.kind == 0 {
            let next = last_id.checked_add(1).ok_or(Full)?;
            *last_id = next;
            *stamp = vfs::FileStamp { identity: next, revision: 1 };
            #[cfg(os_ramfs_times)]
            { dst.times = ramfs_times::Times::created(); }
        } else if !same(dst.body.bytes(), node.body.bytes()) {
            // Only different published bytes (including their length)
            // advance the revision. No wrap, and no failure after this.
            stamp.revision = stamp.revision.checked_add(1).ok_or(VersionFull)?;
            #[cfg(os_ramfs_times)]
            dst.times.modified();
        }
        // Preserve reads that happened while the draft was being edited.
        #[cfg(os_ramfs_times)]
        { node.times = dst.times; }
        #[cfg(os_ramfs_pages)]
        if node.body.used == 0 { node.body.page = None; }
        *dst = core::mem::replace(node, Node::EMPTY);
        Ok(())
    }

    fn write_complete(&mut self, mode: u32, path: &[u8], bytes: &[u8],
                      expected: Option<vfs::FileStamp>) -> Result<bool> {
        let place = match self.locate(ROOT, path, false) {
            Err(Missing | NotDir) if expected.is_some() => return Err(Stale),
            other => other?,
        };
        if let Some(want) = expected {
            let id = place.id.ok_or(Stale)?;
            if self.get(id)?.kind != FILE { return Err(Stale); }
            let observed = self.file_stamps.get(id).ok_or(Invalid)?;
            if *observed != want { return Err(Stale); }
        } else if let Some(id) = place.id {
            if self.get(id)?.kind != FILE { return Err(IsDir); }
        }
        self.writable(place.parent, place.name)?;
        let id = match (mode, place.id) {
            (vfs::WRITE_CREATE_ONLY, None) => self.free()?,
            (vfs::WRITE_CREATE_ONLY, Some(_)) => return Err(Exists),
            (vfs::WRITE_REPLACE_ONLY, Some(id)) => id,
            (vfs::WRITE_REPLACE_ONLY, None) => return Err(Missing),
            (vfs::WRITE_OVERWRITE | vfs::WRITE_APPEND, Some(id)) => id,
            (vfs::WRITE_OVERWRITE | vfs::WRITE_APPEND, None) => self.free()?,
            _ => return Err(Invalid),
        };
        // Even with paged storage, v1 whole-file writers cannot truncate a
        // larger file or produce a result beyond their fixed transfer limit.
        let old = match place.id {
            Some(i) => self.get(i)?.body.bytes(),
            None => &[],
        };
        if old.len() > BLOCK { return Err(TooLarge); }
        let prefix = if mode == vfs::WRITE_APPEND { old } else { &[] };
        if bytes.len() > BLOCK - prefix.len() { return Err(TooLarge); }
        // Stage the entire result before changing bytes or version.
        let mut staged = Node::EMPTY;
        staged.kind = FILE;
        staged.rename(place.parent, place.name);
        staged.body.push(prefix)?;
        staged.body.push(bytes)?;
        self.publish_file(id, &mut staged)?;
        Ok(place.id.is_none())
    }

    #[cfg(os_ramfs_rename)]
    fn rename_file(&mut self, from: &[u8], to: &[u8], replace: bool) -> Result<()> {
        let source = self.locate(ROOT, from, false)?;
        let id = source.id.ok_or(Missing)?;
        if self.get(id)?.kind != FILE { return Err(IsDir); }
        let dest = self.locate(ROOT, to, false)?;
        self.writable(source.parent, source.name)?;
        self.writable(dest.parent, dest.name)?;
        if !replace {
            if dest.id.is_some() { return Err(Exists); }
            // A directory destination is never shorthand.
            self.get_mut(id)?.move_entry(dest.parent, dest.name);
            return Ok(());
        }
        let old = dest.id.ok_or(Missing)?;
        if old == id { return Err(Invalid); }
        if self.get(old)?.kind != FILE { return Err(IsDir); }
        // Obtain both different live nodes before changing either. Both
        // edits are the same RAMFS critical section: no body copy, temporary
        // slot, late failure, or intermediate state visible to readers.
        let retired = self.file_stamps.get_mut(old).ok_or(Invalid)?;
        let (low, high) = (id.min(old), id.max(old));
        let (before, after) = self.nodes.split_at_mut_checked(high).ok_or(Invalid)?;
        let lo = before.get_mut(low).ok_or(Invalid)?;
        let hi = after.first_mut().ok_or(Invalid)?;
        let (src, overwritten) = if id == low { (lo, hi) } else { (hi, lo) };
        src.move_entry(dest.parent, dest.name);
        *overwritten = Node::EMPTY;
        *retired = vfs::FileStamp::EMPTY;
        Ok(())
    }

    fn list(&self, id: usize, out: &Output) -> Result<()> {
        let entry = self.get(id)?;
        if entry.kind == FILE {
            out.write(entry.name.bytes());
            out.write(b"\n");
            return Ok(());
        }
        let mut empty = true;
        for n in self.children(id) {
            empty = false;
            out.write(n.name.bytes());
            out.write(if n.kind == DIR { b"/\n" } else { b"\n" });
        }
        if empty { out.message(Empty); }
        Ok(())
    }

    fn contains_dir(&self, id: usize, mut dir: usize) -> Result<bool> {
        for _ in 0..SLOTS {
            if dir == ROOT { return Ok(false); }
            if dir == id { return Ok(true); }
            dir = self.get(dir)?.parent;
        }
        if dir == ROOT { Ok(false) } else { Err(Cycle) }
    }

    fn transfer(&mut self, src: Place, cwd: usize, dst: &[u8], mv: bool,
                #[cfg(os_ramfs_shell_commit)] receipt: &mut ShellCommit) -> Result<()> {
        let id = src.id.ok_or(Missing)?;
        if src.name.is_empty() { return Err(Invalid); }
        if !mv && self.get(id)?.kind == DIR { return Err(IsDir); }
        let target = self.locate(cwd, dst, false)?;
        let (parent, name) = match target.id {
            Some(dir) if self.get(dir)?.kind == DIR => (dir, src.name),
            Some(_) => return Err(Exists),
            None => (target.parent, target.name),
        };
        self.writable(parent, name)?;
        if self.lookup(parent, name).is_some() { return Err(Exists); }
        if mv {
            self.writable(src.parent, src.name)?;
            if self.contains_dir(id, parent)? { return Err(Cycle); }
            // Moving an ancestor would redirect a pending save even
            // though the draft's immediate parent and name still match.
            for s in &self.sessions {
                if s.draft.kind == FILE && self.contains_dir(id, s.draft.parent)? {
                    return Err(Busy);
                }
            }
            self.get_mut(id)?.move_entry(parent, name);
            Ok(())
        } else {
            let free = self.free()?;
            let mut copy = Node::EMPTY;
            self.get(id)?.copy_to(&mut copy)?;
            copy.rename(parent, name);
            self.publish_file(free, &mut copy)?;
            #[cfg(os_ramfs_times)]
            if let Some(source) = self.nodes.get_mut(id) { source.times.read(); }
            #[cfg(os_ramfs_shell_commit)]
            receipt.record(self, free, true);
            Ok(())
        }
    }
    #[cfg(os_ramfs_delete_notify)]
    fn remove_current(&mut self, path: &[u8], expected: vfs::FileStamp) -> Result<()> {
        let place = match self.locate(ROOT, path, false) {
            Err(Missing | NotDir) => return Err(Stale),
            other => other?,
        };
        let id = place.id.ok_or(Stale)?;
        if self.get(id)?.kind != FILE || self.file_stamps.get(id).ok_or(Invalid)? != &expected {
            return Err(Stale);
        }
        self.writable(place.parent, place.name)?;
        let node = self.nodes.get_mut(id).ok_or(Invalid)?;
        let stamp = self.file_stamps.get_mut(id).ok_or(Invalid)?;
        *node = Node::EMPTY;
        *stamp = vfs::FileStamp::EMPTY;
        Ok(())
    }

    fn remove(&mut self, cwd: usize, options: remove_args::Remove<'_>) -> Result<bool> {
        let place = match self.locate(cwd, options.path, false) {
            Err(Missing) if options.force => return Ok(false),
            result => result?,
        };
        self.writable(place.parent, place.name)?;
        let index = match place.id {
            Some(ROOT) => return Err(Invalid),
            Some(id) => id,
            None if options.force => return Ok(false),
            None => return Err(Missing),
        };

        if self.get(index)?.kind == DIR && !options.recursive && !options.directory {
            return Err(IsDir);
        }
        // Iterative transitive closure: nodes need not be in creation or
        // parent order after mv. No recursion or unbounded kernel stack use.
        let mut selected = [false; SLOTS + 1];
        *selected.get_mut(index).ok_or(Invalid)? = true;
        for _ in 0..SLOTS {
            let mut changed = false;
            for (id, n) in self.nodes.iter().enumerate().skip(1) {
                if n.kind == 0 || *selected.get(id).ok_or(Invalid)? { continue; }
                if *selected.get(n.parent).ok_or(Invalid)? {
                    if !options.recursive { return Err(NotEmpty); }
                    *selected.get_mut(id).ok_or(Invalid)? = true;
                    changed = true;
                }
            }
            if !changed { break; }
        }
        // Check both terminals before changing even one node. An unsaved
        // editor may own a name that does not yet occupy a file slot.
        for s in &self.sessions {
            if *selected.get(s.cwd).ok_or(Invalid)?
                || (s.draft.kind == FILE && *selected.get(s.draft.parent).ok_or(Invalid)?) {
                return Err(Busy);
            }
        }
        for ((n, stamp), remove) in self.nodes.iter_mut().zip(&mut self.file_stamps).zip(selected).skip(1) {
            if remove { *n = Node::EMPTY; *stamp = vfs::FileStamp::EMPTY; }
        }
        Ok(true)
    }

    fn edit(&mut self, tty: usize, line: &[u8], out: &Output,
            #[cfg(os_ramfs_shell_commit)] receipt: &mut ShellCommit) -> Result<()> {
        let session = self.sessions.get_mut(tty).ok_or(Invalid)?;
        let draft = &mut session.draft;
        let body = &mut draft.body;
        match line {
            b":q" => {
                self.end_edit(tty);
                out.message(Cancelled);
            }
            b":wq" => {
                // Validate the reservation before publishing. A failed
                // save keeps the draft, its name and any reserved slot.
                let found = self.nodes.iter().position(|n| n.matches(draft.parent, draft.name.bytes()));
                let id = match (found, session.claim) {
                    (Some(id), 0) => id,
                    (None, rank) if rank != 0 => Self::vacant(&self.nodes, rank - 1)?,
                    _ => return Err(Stale),
                };
                Self::commit(self.nodes.get_mut(id).ok_or(Invalid)?,
                             self.file_stamps.get_mut(id).ok_or(Invalid)?, &mut self.last_file_id, draft)?;
                self.end_edit(tty);
                #[cfg(os_ramfs_shell_commit)]
                receipt.record(self, id, found.is_none());
                out.message(Saved);
            }
            b":p" => out.write(body.bytes()),
            _ => {
                let (data, used) = body.buffer()?;
                edit_text::command(data, used, line, out.lang, |bytes| out.write(bytes));
            }
        }
        Ok(())
    }

    fn command(&mut self, tty: usize, line: &[u8], out: &Output,
               #[cfg(os_ramfs_shell_commit)] receipt: &mut ShellCommit) -> Result<bool> {
        let session = self.sessions.get(tty).ok_or(Invalid)?;
        if session.draft.kind == FILE {
            self.edit(tty, line, out, #[cfg(os_ramfs_shell_commit)] receipt)?;
            return Ok(true);
        }
        let cwd = session.cwd;
        let (cmd, args) = word(line);
        if cmd == b"rm" {
            self.remove(cwd, remove_args::parse(args).ok_or(Invalid)?)?;
            return Ok(true);
        }
        let (path, tail) = word(args);
        match cmd {
            b"ls" | b"cd" | b"mkdir" | b"touch" | b"cat" | b"edit" |
            b"pwd" | b"df" => if !tail.is_empty() { return Err(Syntax); },
            b"cp" | b"mv" => if tail.is_empty() || !word(tail).1.is_empty() { return Err(Syntax); },
            b"write" => if tail.is_empty() { return Err(Syntax); },
            _ => return Ok(false),
        }
        if cmd == b"pwd" || cmd == b"df" {
            if !path.is_empty() { return Err(Syntax); }
            if cmd == b"pwd" {
                self.write_cwd(cwd, out)?;
                out.write(b"\n");
            } else {
                let visible = self.nodes.iter().skip(1).filter(|n| n.kind != 0).count();
                let used = (visible + self.claims()).min(SLOTS);
                out.write(b"RAMFS /  ");
                out.number(used); out.write(b"/"); out.number(SLOTS);
                out.message(Capacity);
            }
            return Ok(true);
        }
        let path = match (cmd, path) {
            (b"cd", b"") => b"/".as_slice(),
            (b"ls", b"") => b".".as_slice(),
            _ => path,
        };
        let place = self.locate(cwd, path, cmd == b"mkdir")?;
        let Place {parent, name, id} = place;
        match cmd {
            b"ls" => self.list(id.ok_or(Missing)?, out)?,
            b"cd" => {
                let dir = id.ok_or(Missing)?;
                if self.get(dir)?.kind != DIR { return Err(NotDir); }
                self.sessions.get_mut(tty).ok_or(Invalid)?.cwd = dir;
            }
            b"cat" => {
                let file = self.get_mut(id.ok_or(Missing)?)?;
                if file.kind != FILE { return Err(IsDir); }
                #[cfg(os_ramfs_times)]
                file.times.read();
                out.write(file.body.bytes());
            }
            b"cp" | b"mv" => {
                let mv = cmd == b"mv";
                self.transfer(place, cwd, tail, mv, #[cfg(os_ramfs_shell_commit)] receipt)?;
                // A successful copy always publishes a new, non-overwriting file.
                if !mv { out.message(Created); }
            }
            _ => {
                self.writable(parent, name)?;
                if let Some(i) = id {
                    if cmd == b"mkdir" { return Err(Exists); }
                    if self.get(i)?.kind == DIR { return Err(IsDir); }
                }
                if cmd == b"edit" {
                    let claim = if id.is_none() { self.claims() + 1 } else { 0 };
                    let source = match id {
                        Some(i) => Some(self.nodes.get_mut(i).ok_or(Invalid)?),
                        None => None,
                    };
                    let session = self.sessions.get_mut(tty).ok_or(Invalid)?;
                    let draft = &mut session.draft;
                    // An idle TTY owns Node::EMPTY. Prepare the body before
                    // reserving a name or slot, even for an empty file.
                    if let Some(file) = source.as_ref().filter(|n| n.body.used != 0) {
                        file.copy_to(draft)?;
                    } else {
                        draft.body.buffer()?;
                        draft.kind = FILE;
                        draft.rename(parent, name);
                    }
                    #[cfg(os_ramfs_times)]
                    if let Some(file) = source { file.times.read(); }
                    session.claim = claim;
                    out.write(draft.body.bytes());
                    out.write(edit_text::help(out.lang));
                } else if id.is_none() || cmd == b"write" {
                    let index = match id { Some(i) => i, None => self.free()? };
                    let mut entry = Node::EMPTY;
                    entry.kind = if cmd == b"mkdir" { DIR } else { FILE };
                    entry.rename(parent, name);
                    if cmd == b"write" {
                        entry.body.push(tail)?;
                        entry.body.push(b"\n")?;
                    }
                    if entry.kind == FILE {
                        self.publish_file(index, &mut entry)?;
                        #[cfg(os_ramfs_shell_commit)]
                        receipt.record(self, index, id.is_none());
                        if cmd == b"touch" { out.message(Created); }
                    } else {
                        *self.get_mut(index)? = entry;
                    }
                }
            }
        }
        Ok(true)
    }
}

// No panic glue or spin-waits. The TTY pump is single-threaded;
// reject reentry (including from an output callback) without aliasing Fs.
struct Storage(UnsafeCell<Fs>);
// SAFETY: only access through access(), guarded by HELD.
unsafe impl Sync for Storage {}
static HELD: AtomicBool = AtomicBool::new(false);
static FS: Storage = Storage(UnsafeCell::new(Fs {
    nodes: [const { Node::EMPTY }; SLOTS + 1],
    sessions: [const { EMPTY_SESSION }; TTYS],
    file_stamps: [vfs::FileStamp::EMPTY; SLOTS + 1],
    last_file_id: 0,
}));

fn access(tty: u32, f: impl FnOnce(&mut Fs, usize) -> bool) -> bool {
    if tty as usize >= TTYS || HELD.swap(true, Ordering::Acquire) { return false; }
    // SAFETY: the lock grants unique access until f returns. f cannot
    // return a reference. No other code dereferences the stored pointer.
    let fs = unsafe { &mut *FS.0.get() };
    fs.nodes[ROOT].kind = DIR;
    let result = f(fs, tty as usize);
    HELD.store(false, Ordering::Release);
    result
}

#[unsafe(no_mangle)]
pub extern "C" fn os_ramfs_open_v1(tty: u32) {
    access(tty, |fs, i| {
        fs.end_edit(i);
        if let Some(s) = fs.sessions.get_mut(i) { s.cwd = ROOT; }
        true
    });
}

#[unsafe(no_mangle)]
pub extern "C" fn os_ramfs_cancel_v1(tty: u32) {
    access(tty, |fs, i| {
        fs.end_edit(i);
        true
    });
}

#[unsafe(no_mangle)]
pub extern "C" fn os_ramfs_editing_v1(tty: u32) -> bool {
    access(tty, |fs, i| fs.sessions.get(i).is_some_and(|s| s.draft.kind == FILE))
}

/// # Safety
/// The caller supplies a synchronous, non-reentrant sink and valid context.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_ramfs_write_cwd_v1(tty: u32, emit: Option<Emit>, ctx: *mut c_void) -> bool {
    let Some(emit) = emit else { return false; };
    access(tty, |fs, i| {
        let Some(session) = fs.sessions.get(i) else { return false; };
        fs.write_cwd(session.cwd, &Output { lang: 0, emit, ctx }).is_ok()
    })
}

/// # Safety
/// Kernel callers supply a readable span for this call, a synchronous C
/// callback and its valid context; the callback must not mutate the span.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_ramfs_command_v1(
    tty: u32, line: *const u8, len: usize, lang: u32, emit: Option<Emit>, ctx: *mut c_void,
) -> bool {
    let Some(emit) = emit else { return false; };
    if line.is_null() || len >= 128 { return false; }
    let bytes = unsafe { core::slice::from_raw_parts(line, len) };
    if !bytes.iter().all(|b| (b' '..=b'~').contains(b)) { return false; }
    let out = Output {lang, emit, ctx};
    #[cfg(os_ramfs_shell_commit)]
    let mut receipt = ShellCommit::EMPTY;
    let handled = access(tty, |fs, i| match fs.command(i, bytes, &out,
            #[cfg(os_ramfs_shell_commit)] &mut receipt) {
        Ok(handled) => handled,
        Err(msg) => { out.message(msg); true }
    });
    // The serialized TTY pump has not dispatched another command. HELD
    // and every borrow of Fs are gone before entering the watch adapter.
    #[cfg(os_ramfs_shell_commit)]
    receipt.publish();
    handled
}

/// # Safety
/// path is a valid ASCII pathname of len bytes; emit is synchronous and
/// must not reenter the filesystem. Returns 0 on error, 1 on deletion,
/// 2 when a missing target was ignored by -f.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_ramfs_remove_path_v1(
    tty: u32, path: *const u8, len: usize, recursive: bool, force: bool,
    directory: bool, lang: u32, emit: Option<Emit>, ctx: *mut c_void,
) -> u32 {
    let Some(emit) = emit else { return 0; };
    if path.is_null() || len == 0 || len >= 128 { return 0; }
    let path = unsafe { core::slice::from_raw_parts(path, len) };
    if !path.iter().all(|&b| (b'!'..=b'~').contains(&b)) { return 0; }
    let out = Output { lang, emit, ctx };
    let mut result = 0;
    if !access(tty, |fs, i| {
        let Some(session) = fs.sessions.get(i) else { return false; };
        let cwd = session.cwd;
        match fs.remove(cwd, remove_args::Remove { path, recursive, force, directory }) {
            Ok(true) => result = 1,
            Ok(false) => result = 2,
            Err(e) => out.message(e),
        }
        true
    }) { return 0; }
    result
}

/// # Safety
/// Kernel callers provide a readable path and a synchronous, non-reentrant
/// callback. The name passed to it is borrowed for that invocation only.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_ramfs_read_dir_v1(
    tty: u32, path: *const u8, len: usize, emit: Option<DirEntry>, ctx: *mut c_void,
) -> bool {
    let Some(emit) = emit else { return false; };
    if path.is_null() || len == 0 || len >= 128 || tty as usize >= TTYS { return false; }
    let path = unsafe { core::slice::from_raw_parts(path, len) };
    if !path.iter().all(|b| (b'!'..=b'~').contains(b)) { return false; }
    access(tty, |fs, i| {
        let Some(session) = fs.sessions.get(i) else { return false; };
        if session.draft.kind != 0 { return false; }
        let Ok(Place { id: Some(id), .. }) = fs.locate(session.cwd, path, false) else {
            return false;
        };
        if !fs.get(id).is_ok_and(|n| n.kind == DIR) { return false; }
        for n in fs.children(id) {
            let bytes = n.name.bytes();
            emit(ctx, bytes.as_ptr(), bytes.len(), n.kind == DIR, false);
        }
        true
    })
}

/// # Safety
/// The caller owns the readable path and writable snapshot spans.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_ramfs_snapshot_v1(
    path: *const u8, len: u32, out: *mut vfs::Snapshot,
) -> i32 {
    if !vfs::valid_out(out) { return vfs::INVALID; }
    let Some(path) = (unsafe { vfs::absolute_path(path, len) }) else { return vfs::INVALID; };
    let mut rc = vfs::BUSY;
    access(0, |fs, _| {
        let result = fs.locate(ROOT, path, false)
            .and_then(|place| fs.get_mut(place.id.ok_or(Missing)?));
        rc = match result {
            Ok(node) if node.kind == FILE && node.body.used > BLOCK => vfs::RANGE,
            Ok(node) if node.kind == FILE => {
                let status = unsafe { &mut *out }.set(node.body.bytes());
                #[cfg(os_ramfs_times)]
                if status == vfs::OK { node.times.read(); }
                status
            }
            Ok(_) => vfs::IS_DIR,
            Err(Missing) => vfs::NOT_FOUND,
            Err(NotDir) => vfs::NOT_DIR,
            Err(_) => vfs::INVALID,
        };
        true
    });
    rc
}

/// Private, pinned RAMFS provider tail for a complete large snapshot.
/// # Safety
/// The path, exclusive page and length output are valid and disjoint.
#[cfg(os_ramfs_pages)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_ramfs_snapshot_page_v1(
    path: *const u8, len: u32, dst: *mut u8, capacity: u32, size: *mut u32,
) -> i32 {
    if !vfs::valid_out(size) || dst.is_null() || capacity as usize != ramfs_page::PAGE {
        return vfs::INVALID;
    }
    let mut key = ramfs_page::Key::EMPTY;
    let status = unsafe {
        os_ramfs_cache_page_v1(path, len, dst, capacity, core::ptr::null(), 0, &mut key)
    };
    unsafe { size.write(key.size); }
    status
}

/// Compare keys without transferring data, or fill a fresh private page.
/// These are separate operations: a miss conveys no file identity that a
/// subsequent fill can trust. Both re-resolve the path under the RAMFS lock.
/// # Safety
/// The private provider receives disjoint, valid spans, with either a
/// bounded immutable key list or one exclusive complete destination page.
#[cfg(os_ramfs_pages)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_ramfs_cache_page_v1(
    path: *const u8, len: u32, dst: *mut u8, capacity: u32,
    known: *const ramfs_page::Key, count: u32, out: *mut ramfs_page::Key,
) -> i32 {
    use ramfs_page::{Key, MAX_KEYS, MISS, PAGE};
    if !vfs::valid_out(out) { return vfs::INVALID; }
    unsafe { out.write(Key::EMPTY); }
    let keys = if dst.is_null() {
        if capacity != 0 || known.is_null() || !known.is_aligned() ||
            !(1..=MAX_KEYS).contains(&(count as usize)) { return vfs::INVALID; }
        unsafe { core::slice::from_raw_parts(known, count as usize) }
    } else {
        if capacity as usize != PAGE || !known.is_null() || count != 0 { return vfs::INVALID; }
        &[]
    };
    let Some(path) = (unsafe { vfs::absolute_path(path, len) }) else { return vfs::INVALID; };
    let mut rc = vfs::BUSY;
    access(0, |fs, _| {
        rc = match current_object(fs, path) {
            Ok(file) => {
                let key = Key { stamp: file.stamp, size: file.bytes.len() as u32, reserved: 0 };
                if !key.large() { vfs::RANGE }
                else if !keys.is_empty() && !keys.contains(&key) { MISS }
                else {
                    // A hit counts as a normal snapshot open. A failed
                    // comparison does not read the body or touch atime.
                    if keys.is_empty() {
                        unsafe { core::ptr::copy_nonoverlapping(
                            file.bytes.as_ptr(), dst, file.bytes.len()); }
                    }
                    unsafe { out.write(key); }
                    #[cfg(os_ramfs_times)]
                    file.times.read();
                    vfs::OK
                }
            }
            Err(e) => object_error(e),
        };
        true
    });
    rc
}

fn object_path(path: &[u8]) -> i32 {
    if path == b"/" { vfs::OK } else { vfs::ramfs_file_path(path) }
}

struct Current<'f> {
    stamp: vfs::FileStamp,
    bytes: &'f [u8],
    #[cfg(os_ramfs_times)]
    times: &'f mut ramfs_times::Times,
}

fn current_object<'f>(fs: &'f mut Fs, path: &[u8]) -> Result<Current<'f>> {
    let id = fs.locate(ROOT, path, false)?.id.ok_or(Missing)?;
    let node = fs.nodes.get_mut(id).ok_or(Invalid)?;
    if node.kind != FILE { return Err(IsDir); }
    let stamp = fs.file_stamps.get(id).copied().filter(|&id| id.valid()).ok_or(Invalid)?;
    let bytes = node.body.bytes();
    if bytes.len() != node.body.used { return Err(Invalid); }
    Ok(Current {
        stamp, bytes,
        #[cfg(os_ramfs_times)]
        times: &mut node.times,
    })
}

fn object_error(error: Message) -> i32 {
    match error {
        Missing => vfs::NOT_FOUND, NotDir => vfs::NOT_DIR,
        IsDir => vfs::IS_DIR, _ => vfs::IO,
    }
}

/// # Safety
/// Trusted caller owns a valid path span and non-overlapping output.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_ramfs_file_identity_v1(path: *const u8, len: u32, out: *mut u64) -> i32 {
    if !vfs::valid_out(out) { return vfs::INVALID; }
    unsafe { out.write(0); }
    let Some(path) = (unsafe { vfs::absolute_path(path, len) }) else { return vfs::INVALID; };
    let status = object_path(path);
    if status != vfs::OK { return status; }
    let mut rc = vfs::BUSY;
    access(0, |fs, _| {
        rc = match current_object(fs, path) {
            Ok(file) => { unsafe { out.write(file.stamp.identity); } vfs::OK }
            Err(e) => object_error(e),
        };
        true
    });
    rc
}

/// # Safety
/// Trusted caller owns a valid path span and disjoint writable output.
#[cfg(os_ramfs_times)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_ramfs_query_times_v1(
    path: *const u8, len: u32, out: *mut ramfs_times::FileTimes,
) -> i32 {
    if !vfs::valid_out(out) { return vfs::INVALID; }
    unsafe { out.write_bytes(0, 1); }
    let Some(path) = (unsafe { vfs::absolute_path(path, len) }) else { return vfs::INVALID; };
    let status = object_path(path);
    if status != vfs::OK { return status; }
    let mut rc = vfs::BUSY;
    access(0, |fs, _| {
        rc = match current_object(fs, path) {
            Ok(file) => {
                unsafe { out.write(file.times.report(file.stamp, file.bytes.len() as u32)); }
                vfs::OK
            }
            Err(e) => object_error(e),
        };
        true
    });
    rc
}

/// # Safety
/// Valid, disjoint pathname, optional expectation and exclusive output spans.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_ramfs_capture_versioned_v1(
    path: *const u8, len: u32, expected: *const vfs::FileStamp, out: *mut vfs::VersionedFile,
) -> i32 {
    if !vfs::valid_out(out) { return vfs::INVALID; }
    unsafe { core::ptr::write_bytes(out, 0, 1); }
    let Some(path) = (unsafe { vfs::absolute_path(path, len) }) else { return vfs::INVALID; };
    let status = object_path(path);
    if status != vfs::OK { return status; }
    let want = if expected.is_null() { None } else {
        let Some(stamp) = (unsafe { vfs::FileStamp::read(expected) }) else { return vfs::INVALID; };
        Some(stamp)
    };
    let mut rc = vfs::BUSY;
    access(0, |fs, _| {
        rc = match current_object(fs, path) {
            Ok(file) if want.is_some_and(|w| w != file.stamp) => vfs::STALE,
            Ok(file) if file.bytes.len() > BLOCK => vfs::RANGE,
            Ok(file) => {
                let out = unsafe { &mut *out };
                for (dst, &byte) in out.bytes.iter_mut().zip(file.bytes) { *dst = byte; }
                out.len = file.bytes.len() as u32;
                out.stamp = file.stamp;
                #[cfg(os_ramfs_times)]
                file.times.read();
                vfs::OK
            }
            Err(Missing | NotDir | IsDir) if want.is_some() => vfs::STALE,
            Err(e) => object_error(e),
        };
        true
    });
    rc
}

/// # Safety
/// Trusted caller owns valid disjoint path and initialized exclusive
/// snapshot storage. On a hit no payload bytes are read or written.
#[cfg(os_ramfs_refresh)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_ramfs_refresh_versioned_v1(
    path: *const u8, len: u32, inout: *mut vfs::VersionedFile,
) -> i32 {
    const UNCHANGED: i32 = 2; // OS_VFS_RAMFS_UNCHANGED_V1
    if !vfs::valid_out(inout) { return vfs::INVALID; }
    let rc = (|| {
        let Some(path) = (unsafe { vfs::absolute_path(path, len) }) else { return vfs::INVALID; };
        let status = object_path(path);
        if status != vfs::OK { return status; }
        let out = unsafe { &mut *inout };
        let (previous, size) = (out.stamp, out.len);
        if out.reserved != 0 || size as usize > vfs::BYTES_MAX ||
            (!previous.valid() && (previous != vfs::FileStamp::EMPTY || size != 0)) {
            return vfs::INVALID;
        }
        let mut rc = vfs::BUSY;
        access(0, |fs, _| {
            rc = match current_object(fs, path) {
                Ok(file) if file.bytes.len() > BLOCK => vfs::RANGE,
                Ok(file) if file.stamp == previous && file.bytes.len() == size as usize => UNCHANGED,
                Ok(file) => {
                    if let Some((payload, tail)) = out.bytes.split_at_mut_checked(file.bytes.len()) {
                        payload.copy_from_slice(file.bytes);
                        tail.fill(0);
                        out.len = file.bytes.len() as u32;
                        out.stamp = file.stamp;
                        #[cfg(os_ramfs_times)]
                        file.times.read();
                        vfs::OK
                    } else { vfs::IO }
                }
                Err(e) => object_error(e),
            };
            true
        });
        rc
    })();
    if !matches!(rc, vfs::OK | UNCHANGED) { unsafe { inout.write_bytes(0, 1); } }
    rc
}

/// # Safety
/// Trusted caller owns the absolute path and capture storage.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_ramfs_dir_snapshot_v1(
    path: *const u8, len: u32, out: *mut vfs::DirCapture,
) -> i32 {
    if !vfs::valid_out(out) { return vfs::INVALID; }
    let Some(path) = (unsafe { vfs::absolute_path(path, len) }) else { return vfs::INVALID; };
    let mut rc = vfs::BUSY;
    access(0, |fs, _| {
        let work = (|| -> Result<usize> {
            let place = fs.locate(ROOT, path, false)?;
            let id = place.id.ok_or(Missing)?;
            if fs.get(id)?.kind != DIR { return Err(NotDir); }
            Ok(id)
        })();
        rc = match work {
            Ok(id) => {
                let out = unsafe { &mut *out };
                for node in fs.children(id) {
                    let status = out.push(node.name.bytes(), node.kind == DIR);
                    if status != vfs::OK { rc = status; return true; }
                }
                vfs::OK
            }
            Err(Missing) => vfs::NOT_FOUND,
            Err(NotDir) => vfs::NOT_DIR,
            Err(_) => vfs::INVALID,
        };
        true
    });
    rc
}

/// # Safety
/// The trusted provider caller holds valid readable spans for both paths.
#[cfg(os_ramfs_rename)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_ramfs_rename_noreplace_v1(
    from: *const u8, from_len: u32, to: *const u8, to_len: u32,
) -> i32 {
    unsafe { rename_endpoints(false, from, from_len, to, to_len) }
}

/// # Safety
/// The trusted provider caller holds valid readable spans for both paths.
#[cfg(os_ramfs_rename)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_ramfs_rename_replace_v1(
    from: *const u8, from_len: u32, to: *const u8, to_len: u32,
) -> i32 {
    unsafe { rename_endpoints(true, from, from_len, to, to_len) }
}

#[cfg(os_ramfs_rename)]
unsafe fn rename_endpoints(replace: bool, from: *const u8, from_len: u32, to: *const u8, to_len: u32) -> i32 {
    let Some(from) = (unsafe { vfs::absolute_path(from, from_len) }) else { return vfs::INVALID; };
    let Some(to) = (unsafe { vfs::absolute_path(to, to_len) }) else { return vfs::INVALID; };
    for path in [from, to] {
        let status = vfs::ramfs_file_path(path);
        if status != vfs::OK { return status; }
    }
    let mut status = vfs::BUSY;
    access(0, |fs, _| {
        status = match fs.rename_file(from, to, replace) {
            Ok(()) => vfs::OK,
            Err(Missing) => vfs::NOT_FOUND,
            Err(NotDir) => vfs::NOT_DIR,
            Err(IsDir) => vfs::IS_DIR,
            Err(Busy) => vfs::BUSY,
            Err(Exists) => vfs::EXISTS,
            Err(_) => vfs::INVALID,
        };
        true
    });
    status
}

/// # Safety
/// The provider's trusted caller owns the readable path and data spans.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_ramfs_atomic_write_v1(
    mode: u32, path: *const u8, len: u32, bytes: *const u8, bytes_len: u32,
) -> i32 {
    unsafe { atomic_write(mode, path, len, bytes, bytes_len, None) }.status
}

#[cfg(os_ramfs_notify)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_ramfs_atomic_write_result_v1(
    mode: u32, path: *const u8, len: u32, bytes: *const u8, bytes_len: u32,
) -> WriteResult {
    unsafe { atomic_write(mode, path, len, bytes, bytes_len, None) }
}

/// # Safety
/// Trusted synchronous provider call with valid readable input spans.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_ramfs_replace_current_v1(
    path: *const u8, len: u32, expected: *const vfs::FileStamp, bytes: *const u8, bytes_len: u32,
) -> i32 {
    let Some(stamp) = (unsafe { vfs::FileStamp::read(expected) }) else { return vfs::INVALID; };
    unsafe { atomic_write(vfs::WRITE_REPLACE_ONLY, path, len, bytes, bytes_len, Some(stamp)) }.status
}

/// # Safety
/// Trusted synchronous provider call with valid readable input spans.
#[cfg(os_ramfs_delete_notify)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_ramfs_remove_current_v1(
    path: *const u8, len: u32, expected: *const vfs::FileStamp,
) -> i32 {
    let Some(want) = (unsafe { vfs::FileStamp::read(expected) }) else { return vfs::INVALID; };
    let Some(path) = (unsafe { vfs::absolute_path(path, len) }) else { return vfs::INVALID; };
    let check = vfs::ramfs_file_path(path);
    if check != vfs::OK { return check; }
    let mut status = vfs::BUSY;
    access(0, |fs, _| {
        status = match fs.remove_current(path, want) {
            Ok(()) => vfs::OK,
            Err(Stale) => vfs::STALE,
            Err(Busy) => vfs::BUSY,
            Err(_) => vfs::INVALID,
        };
        true
    });
    status
}

#[cfg(os_ramfs_notify)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_ramfs_probe_directory_v1(path: *const u8, len: u32) -> i32 {
    let Some(path) = (unsafe { vfs::absolute_path(path, len) }) else { return vfs::INVALID; };
    if !vfs::canonical(path) { return vfs::INVALID; }
    let mut status = vfs::BUSY;
    access(0, |fs, _| {
        status = match fs.locate(ROOT, path, false).and_then(|p| fs.get(p.id.ok_or(Missing)?)) {
            Ok(node) if node.kind == DIR => vfs::OK,
            Ok(_) | Err(NotDir) => vfs::NOT_DIR,
            Err(Missing) => vfs::NOT_FOUND,
            Err(_) => vfs::INVALID,
        };
        true
    });
    status
}

#[repr(C)]
pub struct WriteResult { status: i32, created: u32 }

impl WriteResult {
    fn error(status: i32) -> Self { Self { status, created: 0 } }
}

unsafe fn atomic_write(mode: u32, path: *const u8, len: u32,
                       bytes: *const u8, bytes_len: u32, expected: Option<vfs::FileStamp>) -> WriteResult {
    if !vfs::valid_write_mode(mode) { return WriteResult::error(vfs::INVALID); }
    if bytes_len as usize > BLOCK { return WriteResult::error(vfs::RANGE); }
    if bytes_len != 0 && bytes.is_null() { return WriteResult::error(vfs::INVALID); }
    let Some(path) = (unsafe { vfs::absolute_path(path, len) }) else { return WriteResult::error(vfs::INVALID); };
    let checked = if expected.is_some() { object_path(path) }
                  else if vfs::canonical(path) { vfs::OK } else { vfs::INVALID };
    if checked != vfs::OK { return WriteResult::error(checked); }
    let bytes = if bytes_len == 0 { &[] } else {
        unsafe { core::slice::from_raw_parts(bytes, bytes_len as usize) }
    };
    let mut result = WriteResult::error(vfs::BUSY);
    access(0, |fs, _| {
        let status = match fs.write_complete(mode, path, bytes, expected) {
            Ok(created) => {
                result = WriteResult { status: vfs::OK, created: u32::from(created) };
                return true;
            },
            Err(Missing) => vfs::NOT_FOUND,
            Err(NotDir) => vfs::NOT_DIR,
            Err(IsDir) => vfs::IS_DIR,
            Err(Busy) => vfs::BUSY,
            Err(Full | VersionFull) => vfs::FULL,
            #[cfg(os_ramfs_pages)]
            Err(NoPage) => vfs::FULL,
            Err(Stale) => vfs::STALE,
            Err(Exists) => vfs::EXISTS,
            Err(TooLarge) => vfs::RANGE,
            Err(_) => vfs::INVALID,
        };
        result = WriteResult::error(status);
        true
    });
    result
}
