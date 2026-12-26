// Kernel-only bounded service values. No user or kernel addresses in
// the records. These are not part of the startup header or public ABI.
use core::mem::size_of;

// Keep both ledgers in lockstep. The installed set already needs init,
// mountd, deviced and logind before any session tasks can be scheduled.
pub const PROCESS_SLOTS: usize = 8;

#[repr(C)]
#[derive(Clone, Copy, PartialEq)]
pub struct Owner { pub pid: u64, pub task: u64, pub space: u64, pub principal: u64 }
#[repr(C)]
#[derive(Clone, Copy, PartialEq)]
pub struct Epoch { pub view: u64, pub inventory: u64 }
#[repr(transparent)]
#[derive(Clone, Copy)]
pub struct Digest(pub [u8; 32]);
impl PartialEq for Digest {
    fn eq(&self, b: &Self) -> bool { self.0.iter().zip(&b.0).all(|(a, b)| a == b) }
}
#[repr(C)]
#[derive(Clone, Copy, PartialEq)]
pub struct Identity {
    pub epoch: Epoch, pub owner: Owner, pub uid: u32, pub gid: u32,
    pub digest: Digest, pub generation: u64,
}
#[repr(C)]
pub struct Request {
    pub identity: Identity, pub subject: u64, pub deadline: u64,
    pub op: u32, pub slot: u32, pub bytes: u32, pub reserved: u32, pub data: [u8; 256],
}
#[repr(C)]
pub struct Answer { pub status: u64, pub value: u64, pub data: [u8; 64] }
pub type Perform = unsafe extern "C" fn(*const Request) -> Answer;

const _: () = assert!(size_of::<Owner>() == 32 && size_of::<Epoch>() == 16 &&
    size_of::<Identity>() == 96 && size_of::<Request>() == 384 && size_of::<Answer>() == 80);
