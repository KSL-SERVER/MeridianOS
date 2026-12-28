// Reuse HOME path checks and the HOME multi-page commit protocol.
// The original two-page replacement profile does not admit EXT_ATTR.
use super::super::super::{log, Update};
use super::super::{allocate, journal, path, Access, Batch, Entry, Plan, Request, Step, MAX, SUPER};
use super::{inspect_with, plan, reject, Binding, Change, Completion, Error, Home, Mode, Phase,
            Previous, Receipt, Service, Target, Workspace, Writer};
use crate::{checked_inode, field, inode, inode_block, same_name, u32le, Block, Check,
            Identity, Invalid, NotPublic, Unsupported, Volume};
use core::num::NonZeroU32;

#[derive(Clone, Copy, Eq, PartialEq)]
struct File {
    number: u32,
    block: u32,
    generation: NonZeroU32,
    version: u64,
    size: u32,
    change: u32,
    modified: u32,
    extra: [u8; 8],
}

#[derive(Eq, PartialEq)]
pub(super) struct Original {
    journal: u32,
    sequence: u32,
    super_crc: u32,
    file: Option<File>,
}

impl Original {
    pub(super) fn length(&self) -> usize {
        self.file.map_or(0, |f| f.size as usize)
    }
}

fn observe(v: &mut Volume<'_>, id: &Binding, target: &Target, home: Home,
           scratch: &mut [Block; 2]) -> Check<(path::Clean, Original)> {
    let volume = path::clean(v, id, scratch)?;
    let p = path::locate(v, &volume, id, target.account(), Some(target.name()))?;
    if p.home != Some(home) { return Err(Identity); }
    let sb = &volume.sb;
    let file = if let Some(number) = p.found {
        let table = v.block(0, inode_block(sb, number)?)?;
        let file = inode(table, sb, number, false, 4096, false)?;
        if (file.uid, file.gid, file.mode) != (1000, 1000, 0o600) { return Err(NotPublic); }
        let (raw, _) = checked_inode(table, sb, number, false)?;
        let version = u64::from(u32le(&raw, 36)?) | (u64::from(u32le(&raw, 152)?) << 32);
        let generation = NonZeroU32::new(u32le(&raw, 100)?).ok_or(Identity)?;
        Some(File { number, block: file.block, generation, version, size: file.size,
            change: u32le(&raw, 12)?, modified: u32le(&raw, 16)?, extra: field(&raw, 132)? })
    } else { None };
    let seen = Original { journal: volume.journal, sequence: volume.sequence,
                          super_crc: sb.checksum, file };
    Ok((volume, seen))
}

pub(super) fn capture(v: &mut Volume<'_>, id: &Binding, target: &Target, home: Home,
                      old: &mut Block, scratch: &mut [Block; 2]) -> Check<Original> {
    let (_, seen) = observe(v, id, target, home, scratch)?;
    if seen.sequence == u32::MAX { return Err(Unsupported); }
    if let Some(f) = seen.file {
        if f.version == 0 || f.version == u64::MAX { return Err(Unsupported); }
        old.copy_from_slice(v.block(0, f.block)?);
    }
    Ok(seen)
}

impl Writer<'_> {
    fn permitted(&self, io: &mut impl Service, unix_seconds: u32) -> Check<()> {
        let previous = self.original.file.map(|f| Previous {
            inode: f.number, generation: f.generation, version: f.version,
            bytes: &self.storage.old[..f.size as usize],
        });
        let phase = Phase::Publish { previous, bytes: &self.storage.next[..self.used], unix_seconds };
        if io.authorize(&self.id, &self.target, phase) != Some(self.owner) { return Err(NotPublic); }
        Ok(())
    }

    fn prepare(&self, v: &mut Volume<'_>, op: &Request<'_>, batch: &mut Batch,
               scratch: &mut [Block; 2]) -> Check<Plan> {
        let id = &self.id;
        let (volume, seen) = observe(v, id, &self.target, self.owner.home, scratch)?;
        if seen != self.original { return Err(Identity); }
        let Some(f) = seen.file else {
            let p = allocate::stage(v, id, op, Some(self.owner.home), batch, scratch)?;
            if (p.sequence, p.journal) != (seen.sequence, seen.journal) { return Err(Identity); }
            return Ok(p);
        };
        // Compare the old block, not only the new append position or a
        // checksum. No prefix is ever copied from a newer version.
        if !same_name(v.block(0, f.block)?, &self.storage.old) { return Err(Identity); }
        let update = Update {
            account: op.account, filename: self.target.name(), uid: self.owner.uid, gid: self.owner.gid,
            inode: f.number, generation: f.generation.get(), version: f.version,
            previous: &self.storage.old[..f.size as usize], replacement: &self.storage.next[..self.used],
            unix_seconds: op.unix_seconds,
        };
        if !plan::valid(&update) { return Err(Invalid); }
        let table = inode_block(&volume.sb, f.number)?;
        let mut addresses = [0; MAX];
        addresses[..3].copy_from_slice(&[0, table, f.block]);
        let plan = Plan { journal: seen.journal, sequence: seen.sequence, number: f.number,
                          addresses, count: 3 };
        allocate::targets(&volume, &plan)?;

        // No allocation. Commit the volume write time, existing inode
        // table and one zero-padded data block in a single transaction.
        batch.before.copy_from_slice(v.block(0, 0)?);
        allocate::file_super(&batch.before, &volume)?;
        if u32le(&batch.before, 1024 + 0x30)? >= op.unix_seconds ||
            batch.before[1024 + 0x274] != 0 { return Err(Unsupported); }
        batch.journal.copy_from_slice(v.block(0, volume.journal)?);
        let pages = &mut batch.after;
        pages[SUPER].copy_from_slice(&batch.before);
        pages[SUPER][1024 + 0x30..1024 + 0x34].copy_from_slice(&op.unix_seconds.to_le_bytes());
        log::mark_recovery(&mut pages[SUPER], false);
        pages[1].copy_from_slice(v.block(0, table)?);
        let file = inode(&pages[1], &volume.sb, f.number, false, 4096, false)?;
        plan::stage(&mut pages[1], &volume.sb, &file, &update)?;
        pages[2].copy_from_slice(&self.storage.next);
        Ok(plan)
    }

    fn check(&self, v: &mut Volume<'_>, op: &Request<'_>, plan: &Plan, sequence: u32,
             scratch: &mut [Block; 2]) -> Check<u64> {
        let Some(f) = self.original.file else {
            return path::confirm(v, &self.id, op, plan, sequence, scratch);
        };
        let (_, now) = observe(v, &self.id, &self.target, self.owner.home, scratch)?;
        let current = now.file.ok_or(Identity)?;
        let wanted = File { version: f.version + 1, size: op.bytes(), change: op.unix_seconds,
                            modified: op.unix_seconds, extra: [0; 8], ..f };
        if now.journal != plan.journal || now.sequence != sequence || current != wanted ||
            u32le(v.block(0, 0)?, 1024 + 0x30)? != op.unix_seconds ||
            !same_name(v.block(0, f.block)?, &self.storage.next) { return Err(Identity); }
        Ok(current.version)
    }

    pub(super) fn commit(&self, io: &mut impl Service, time: u32, work: &mut Workspace)
                         -> Result<Completion, Error> {
        let id = &self.id;
        let op = Request {
            account: self.target.account(), claim: self.owner.home.claim,
            generation: self.original.file.map_or(self.owner.creation_generation, |f| f.generation),
            unix_seconds: time,
            entry: Entry::File { name: self.target.name(), bytes: &self.storage.next[..self.used] },
        };
        if !op.valid() { return Err(reject(Invalid)); }
        if io.authorize(id, &self.target, Phase::Resume) != Some(self.owner) {
            return Err(reject(NotPublic));
        }
        let Workspace { read, scratch, batch } = work;
        let plan = inspect_with(id, read, |i, p| io.read(id, i, p),
            |v| self.prepare(v, &op, batch, scratch)).map_err(reject)?;
        inspect_with(id, read, |i, page| {
            if let Some(k) = plan.targets().iter().position(|&n| n == i) {
                page.copy_from_slice(&batch.after[k]);
                true
            } else { io.read(id, i, page) }
        }, |v| self.check(v, &op, &plan, plan.sequence, scratch)).map_err(reject)?;
        self.permitted(io, time).map_err(reject)?;
        let mut access = Access { io, id, read };
        journal::commit(&mut access, &plan, time, batch, &mut scratch[0])?;
        let version = access.inspect(|v| self.check(v, &op, &plan, plan.sequence + 1, scratch))
            .map_err(|_| Error::Unconfirmed(Step::Verify))?;
        // prepare matched the entire original under the same fence.
        // Only a confirmed existing file can retain an append prefix.
        let change = match (self.original.file, self.target.mode) {
            (None, _) => Change::Created,
            (Some(f), Mode::Replace) => Change::Replaced { previous_bytes: f.size },
            (Some(f), Mode::Append) => Change::Appended { previous_bytes: f.size },
        };
        let receipt = Receipt { sequence: plan.sequence, inode: plan.number,
                                generation: op.generation, bytes: op.bytes() };
        Ok(Completion { receipt, change, version })
    }
}
