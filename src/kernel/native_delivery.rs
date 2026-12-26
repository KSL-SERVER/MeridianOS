// Internal process / address-space-manager v1, never a user record.
// A lease names one process-local active direction for the full sealed
// generation. Transport credentials travel only in a single kernel call,
// never in the mapped image, scheduler record, or application-visible ABI.
use core::mem::size_of;

pub const SEND: u32 = 1;
pub const RECV: u32 = 2;
pub const BYTES: usize = 64;
pub const IPC_OK: u32 = 0;
pub const IPC_FULL: u32 = 7;
pub const IPC_EMPTY: u32 = 8;

#[repr(C)]
pub struct Message { pub bytes: u32, pub reserved: u32, pub data: [u8; BYTES] }
#[repr(C)]
pub struct Received { pub status: u32, pub reserved: u32, pub message: Message }
extern "C" {
    pub fn os_ipc_send_v1(principal: u64, endpoint: u64, grant: u64, message: Message) -> u32;
    pub fn os_ipc_receive_v1(principal: u64, endpoint: u64, grant: u64) -> Received;
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Lease {
    pub principal: u64, pub local: u64, pub side: u32, pub reserved: u32,
}
impl Lease {
    pub const NONE: Self = Self { principal: 0, local: 0, side: 0, reserved: 0 };
    pub fn valid(self) -> bool {
        self.principal != 0 && self.local != 0 && self.reserved == 0 && matches!(self.side, SEND | RECV)
    }
}

#[repr(C)]
pub struct Transfer {
    pub lease: Lease,
    pub endpoint: u64, pub grant: u64, pub address: u64, pub bytes: u32, pub reserved: u32,
}
#[repr(C)]
pub struct Receipt { pub status: u32, pub bytes: u32 }
pub const DELIVERED: u32 = 0;
pub const NOT_READY: u32 = 1;
pub const BAD_BUFFER: u32 = 2;
pub const BAD_LEASE: u32 = 3;
pub const TRANSPORT: u32 = 4;
const _: () = assert!(size_of::<Message>() == 72 && size_of::<Received>() == 80 &&
    size_of::<Lease>() == 24 && size_of::<Transfer>() == 56 && size_of::<Receipt>() == 8);
