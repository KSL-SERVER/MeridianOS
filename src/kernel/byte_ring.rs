// Bounded byte-ring storage shared by PTY and pipes, not a device or ABI.
// Callers serialize access and decide their own EOF/backpressure policy.
use core::ptr;

pub const CAPACITY: usize = 128;
const _: () = assert!(CAPACITY.is_power_of_two());

#[derive(Clone, Copy)]
pub struct ByteRing { data: [u8; CAPACITY], head: usize, count: usize }

impl ByteRing {
    pub const fn new() -> Self { Self { data: [0; CAPACITY], head: 0, count: 0 } }

    pub fn len(&self) -> usize { self.count }

    pub fn discard(&mut self) {
        unsafe { ptr::write_volatile(&mut self.data, [0; CAPACITY]); }
        self.head = 0;
        self.count = 0;
    }

    pub fn push(&mut self, src: &[u8]) -> bool {
        if src.len() > CAPACITY - self.count { return false; }
        let mut tail = (self.head + self.count) & (CAPACITY - 1);
        for &value in src {
            // Mask keeps the circular destination within the fixed array.
            unsafe { *self.data.get_unchecked_mut(tail) = value; }
            tail = (tail + 1) & (CAPACITY - 1);
        }
        self.count += src.len();
        true
    }

    pub fn pop(&mut self, dst: &mut [u8]) -> usize {
        let got = self.count.min(dst.len());
        for value in dst.iter_mut().take(got) {
            unsafe {
                let slot = self.data.get_unchecked_mut(self.head);
                *value = *slot;
                ptr::write_volatile(slot, 0);
            }
            self.head = (self.head + 1) & (CAPACITY - 1);
        }
        self.count -= got;
        got
    }
}
