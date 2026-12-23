// Internal C layout shared by the standalone parser and the address-space manager.
pub const MAX_LOADS: usize = 8;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Load {
    pub address: u64,
    pub offset: u32,
    pub file_bytes: u32,
    pub memory_bytes: u32,
    pub flags: u32,
}

#[repr(C)]
pub struct Plan {
    pub entry: u64,
    pub count: u32,
    pub pages: u32,
    pub loads: [Load; MAX_LOADS],
}
