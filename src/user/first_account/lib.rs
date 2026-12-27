//! Installed first-account service core. No process credentials or login grant.
//! See README.md for the exclusive filesystem contract and recovery ordering.
#![no_std]
#![forbid(unsafe_code)]

use core::num::NonZeroU64;

pub type Result<T> = core::result::Result<T, Error>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    InvalidName,
    InvalidDeployment,
    NotInstalled,
    WrongMount,
    StaleView,
    AlreadyConfigured,
    RecoveryRequired,
    Conflict,
    InvalidRecord,
    Io,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Volume {
    pub partuuid: [u8; 16],
    pub fs_uuid: [u8; 16],
}

/// Independent expectations from the installed deployment, never from a probe.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Deployment {
    pub root: Volume,
    pub home: Option<Volume>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Mount {
    pub volume: Volume,
    pub view_generation: NonZeroU64,
    pub mount_generation: NonZeroU64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HomeLocation {
    InRoot,
    Mounted(Mount),
    Unavailable,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct View {
    pub root: Mount,
    pub home: HomeLocation,
}

impl Deployment {
    /// Compare identities and layout, not a lease or proof of publication.
    pub fn validate(self, view: View) -> Result<()> {
        let ids = [
            self.root.partuuid,
            self.root.fs_uuid,
            self.home.map_or([0; 16], |v| v.partuuid),
            self.home.map_or([0; 16], |v| v.fs_uuid),
        ];
        let count = if self.home.is_some() { 4 } else { 2 };
        for (i, id) in ids[..count].iter().enumerate() {
            if *id == [0; 16] || *id == [0xff; 16] || ids[..i].contains(id) {
                return Err(Error::InvalidDeployment);
            }
        }
        if self.root != view.root.volume {
            return Err(Error::WrongMount);
        }
        match (self.home, view.home) {
            (None, HomeLocation::InRoot) => Ok(()),
            (Some(v), HomeLocation::Mounted(m))
                if m.volume == v && m.view_generation == view.root.view_generation =>
            {
                Ok(())
            }
            _ => Err(Error::WrongMount),
        }
    }
}

/// Also the primary group name and the single child component under /home.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Name([u8; 24]);

impl Name {
    /// A canonical ordinary name is not evidence of ownership.
    pub fn parse(input: &[u8]) -> Result<Self> {
        if input.is_empty()
            || input.len() >= 24
            || input == b"root"
            || !input[0].is_ascii_lowercase()
            || !input.iter().all(|c| matches!(c, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-'))
        {
            return Err(Error::InvalidName);
        }
        let mut bytes = [0; 24];
        for (dst, src) in bytes.iter_mut().zip(input) {
            *dst = *src;
        }
        Ok(Self(bytes))
    }

    pub fn as_bytes(&self) -> &[u8] {
        self.0.split(|c| *c == 0).next().unwrap_or_default()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Attributes {
    pub uid: u32,
    pub gid: u32,
    pub mode: u16,
}

pub const DIRECTORY: Attributes = Attributes { uid: 1000, gid: 1000, mode: 0o700 };
pub const CATALOGUE: Attributes = Attributes { uid: 0, gid: 0, mode: 0o600 };

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Home {
    pub attrs: Attributes,
    /// Durable protected creation identity, not a user-writable marker.
    pub claim: NonZeroU64,
}

/// Private catalogue capsule. The file must be a single-link regular file.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Record {
    pub attrs: Attributes,
    pub bytes: [u8; 120],
}

impl Record {
    pub fn read(attrs: Attributes, bytes: &[u8]) -> Result<Self> {
        let bytes = bytes.try_into().map_err(|_| Error::InvalidRecord)?;
        Ok(Self { attrs, bytes })
    }

    fn encode(deployment: Deployment, name: Name, claim: NonZeroU64) -> Self {
        let mut bytes = [0; 120];
        bytes[..5].copy_from_slice(b"MFAC\x01");
        bytes[5] = if deployment.home.is_some() { 2 } else { 1 };
        bytes[6] = 1; // Locked. No other state is permitted in this format.
        bytes[8..16].copy_from_slice(&claim.get().to_le_bytes());
        bytes[16..20].copy_from_slice(&DIRECTORY.uid.to_le_bytes());
        bytes[20..24].copy_from_slice(&DIRECTORY.gid.to_le_bytes());
        bytes[24..26].copy_from_slice(&DIRECTORY.mode.to_le_bytes());
        bytes[32..48].copy_from_slice(&deployment.root.partuuid);
        bytes[48..64].copy_from_slice(&deployment.root.fs_uuid);
        if let Some(v) = deployment.home {
            bytes[64..80].copy_from_slice(&v.partuuid);
            bytes[80..96].copy_from_slice(&v.fs_uuid);
        }
        bytes[96..].copy_from_slice(&name.0);
        Self {
            attrs: CATALOGUE,
            bytes,
        }
    }

    fn decode(&self, deployment: Deployment) -> Result<(Name, Home)> {
        let field = &self.bytes[96..];
        let len = field.iter().position(|c| *c == 0).ok_or(Error::InvalidRecord)?;
        let name = Name::parse(&field[..len]).map_err(|_| Error::InvalidRecord)?;
        let mut id = [0; 8];
        id.copy_from_slice(&self.bytes[8..16]);
        let claim = NonZeroU64::new(u64::from_le_bytes(id)).ok_or(Error::InvalidRecord)?;
        if *self != Self::encode(deployment, name, claim) {
            return Err(Error::InvalidRecord);
        }
        let home = Home {
            attrs: DIRECTORY,
            claim,
        };
        Ok((name, home))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Slot {
    Empty,
    Pending(Record),
    Published(Record),
}

/// Exclusive, installed-only capability. Every operation must reject a stale
/// view under the same lock as its work. Mutations are durable, no-replace
/// operations. Errors may mean that the acknowledgement, not the write, failed.
pub trait Filesystem {
    fn installed(&self) -> Result<Option<View>>;
    fn slot(&self, view: View) -> Result<Slot>;
    /// Reject retained data, any other ordinary account or allocated name/IDs.
    /// During recovery only the exact pending transaction may be excluded.
    fn check_fresh(&self, view: View, name: Name, pending: Option<NonZeroU64>) -> Result<()>;
    fn home(&self, view: View, name: Name) -> Result<Option<Home>>;
    fn new_claim(&mut self, view: View) -> Result<NonZeroU64>;
    fn prepare(&mut self, view: View, record: &Record) -> Result<()>;
    fn create_home(&mut self, view: View, name: Name, home: Home) -> Result<()>;
    /// Atomically promote only this exact prepared record within the root volume.
    fn publish(&mut self, view: View, record: &Record) -> Result<()>;
}

/// Neither a pending entry nor a locked account is a login capability.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Status {
    Unconfigured,
    Pending,
    Locked(Name),
}

pub struct Service<'a> {
    fs: &'a mut dyn Filesystem,
    deployment: Deployment,
    view: View,
}

impl<'a> Service<'a> {
    pub fn open(fs: &'a mut dyn Filesystem, deployment: Deployment) -> Result<Self> {
        let view = fs.installed()?.ok_or(Error::NotInstalled)?;
        deployment.validate(view)?;
        Ok(Self { fs, deployment, view })
    }

    fn slot(&self) -> Result<Slot> {
        if self.fs.installed()? != Some(self.view) {
            return Err(Error::StaleView);
        }
        self.fs.slot(self.view)
    }

    fn verify_home(&self, name: Name, expected: Home) -> Result<()> {
        if self.fs.home(self.view, name)? != Some(expected) {
            return Err(Error::Conflict);
        }
        Ok(())
    }

    fn status_of(&self, slot: Slot) -> Result<Status> {
        match slot {
            Slot::Empty => Ok(Status::Unconfigured),
            Slot::Pending(record) => {
                record.decode(self.deployment)?;
                Ok(Status::Pending)
            }
            Slot::Published(record) => {
                let (name, home) = record.decode(self.deployment)?;
                self.verify_home(name, home)?;
                Ok(Status::Locked(name))
            }
        }
    }

    /// Read-only setup status. Never starts setup, resumes writes or logs in.
    pub fn status(&self) -> Result<Status> {
        self.status_of(self.slot()?)
    }

    /// One attempt per handle. Reopen against reconciled durable state on error.
    pub fn create(mut self, input: &[u8]) -> Result<Status> {
        let name = Name::parse(input)?;
        match self.status()? {
            Status::Unconfigured => (),
            Status::Pending => return Err(Error::RecoveryRequired),
            Status::Locked(_) => return Err(Error::AlreadyConfigured),
        }
        self.fs.check_fresh(self.view, name, None)?;
        if self.fs.home(self.view, name)?.is_some() {
            return Err(Error::Conflict);
        }
        let claim = self.fs.new_claim(self.view)?;
        let record = Record::encode(self.deployment, name, claim);
        self.fs.prepare(self.view, &record)?;
        self.finish(record)
    }

    /// Explicit roll-forward after interrupted setup, never a new reservation.
    pub fn recover(mut self) -> Result<Status> {
        match self.slot()? {
            Slot::Pending(record) => self.finish(record),
            other => self.status_of(other),
        }
    }

    fn finish(&mut self, record: Record) -> Result<Status> {
        let (name, home) = record.decode(self.deployment)?;
        if self.slot()? != Slot::Pending(record) {
            return Err(Error::Conflict);
        }
        self.fs.check_fresh(self.view, name, Some(home.claim))?;
        if self.fs.home(self.view, name)?.is_none() {
            self.fs.create_home(self.view, name, home)?;
        }
        self.verify_home(name, home)?;
        if self.slot()? != Slot::Pending(record) {
            return Err(Error::Conflict);
        }
        self.fs.publish(self.view, &record)?;
        if self.slot()? != Slot::Published(record) {
            return Err(Error::Conflict);
        }
        self.verify_home(name, home)?;
        Ok(Status::Locked(name))
    }
}

#[cfg(os_ext4_first_claims)]
impl Record {
    /// Canonical locked bytes only. Never issues or authenticates a claim.
    pub fn reservation(deployment: Deployment, view: View, name: Name, claim: NonZeroU64)
                       -> Result<Self> {
        deployment.validate(view)?;
        Ok(Self::encode(deployment, name, claim))
    }
}
