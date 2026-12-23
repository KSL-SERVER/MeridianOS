// Internal C ABI: inline data only, never a caller-provided kernel pointer
// or a user virtual address treated as a kernel pointer.
pub const COPY_BYTES: usize = 256;

#[repr(C)]
pub struct Buffer { pub data: [u8; COPY_BYTES] }

#[repr(C)]
pub struct Read {
    pub status: u32,
    pub bytes: u32,
    pub buffer: Buffer,
}
