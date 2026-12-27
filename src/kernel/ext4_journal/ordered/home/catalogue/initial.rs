//! A stricter, read-only lookup for the one-time locked-account setup.
//! Unlike an ordinary HOME lookup, this never accepts retained user files.
use super::{inspect_with, path, plan, reject, valid_binding, Binding, Error, Home, Workspace};
use crate::ordered::audit::Source;
use crate::{checked_inode, inode, inode_block, u16le, u32le, Identity, Invalid};

/// Preinstalled effective HOME parent. B must name the dedicated volume root.
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Parent {
    pub inode: u32,
    pub generation: u32,
}

/// The caller independently authorizes this precise name, parent and
/// binding under the same lock as every read. No new write capability.
pub fn lookup(source: &mut dyn Source, id: &Binding, name: &[u8], parent: Parent,
              work: &mut Workspace) -> Result<Option<(Home, u32)>, Error> {
    let result = if valid_binding(id) && plan::account(name) {
        inspect_with(id, &mut work.read, |i, p| source.read(id, i, p), |v| {
            let volume = path::clean(v, id, &mut work.scratch)?;
            let located = path::locate(v, &volume, id, name, None)?;
            if located.number != parent.inode { return Err(Identity); }
            let sb = &volume.sb;
            let at = if parent.inode == 2 { 4 } else { inode_block(sb, parent.inode)? };
            let (raw, _) = checked_inode(v.block(0, at)?, sb, parent.inode, true)?;
            if u32le(&raw, 100)? != parent.generation { return Err(Identity); }
            let Some(home) = located.home else { return Ok(None); };

            // locate checked ownership, links, inline claim, dot entries,
            // block checksum and the complete directory. Also require the
            // exact empty layout and original creation time/version.
            let table = v.block(0, inode_block(sb, home.inode)?)?;
            let dir = inode(table, sb, home.inode, true, 0, false)?;
            let (raw, _) = checked_inode(table, sb, home.inode, true)?;
            let created = u32le(&raw, 144)?;
            if !(1..=0x7fff_ffff).contains(&created) || u32le(&raw, 36)? != 1 ||
                u32le(&raw, 152)? != 0 || u32le(&raw, 100)? != home.generation.get() ||
                [8, 12, 16].iter().any(|&off| u32le(&raw, off).ok() != Some(created)) ||
                [132, 136, 140, 148].iter().any(|&off| u32le(&raw, off).ok() != Some(0)) {
                return Err(Identity);
            }
            let data = v.block(0, dir.block)?;
            if u16le(data, 16)? != 4084 - 12 || data[9..12] != [0; 3] ||
                data[22..4084].iter().any(|&b| b != 0) { return Err(Identity); }
            Ok(Some((home, created)))
        })
    } else { Err(Invalid) };
    work.clear();
    result.map_err(reject)
}
