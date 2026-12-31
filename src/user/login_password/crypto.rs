//! Fixed cryptographic FFI boundary. No caller-selected KDF, rounds or output size.
use super::{PREFIX, ROUNDS, TAG};

#[link(name = "login_crypto_v1", kind = "static")]
extern "C" {
    fn mrd_login_pbkdf2_sha256_v1(
        password: *const u8, length: usize, salt: *const u8, salt_length: usize,
        rounds: u64, out: *mut u8, size: usize,
    );
    fn mrd_login_compare_v1(a: *const u8, b: *const u8, length: usize) -> u8;
}

pub(super) fn derive(secret: &[u8], salt: &[u8; PREFIX], out: &mut [u8; TAG]) {
    // SAFETY: distinct exclusive output, nonempty bounded secret, fixed
    // complete inputs; the vendor routines neither retain pointers nor fail.
    unsafe {
        mrd_login_pbkdf2_sha256_v1(
            secret.as_ptr(), secret.len(), salt.as_ptr(), PREFIX,
            u64::from(ROUNDS), out.as_mut_ptr(), TAG,
        );
    }
}

pub(super) fn equal<const N: usize>(a: &[u8; N], b: &[u8; N]) -> bool {
    // SAFETY: the same fixed length is readable in both arrays.
    unsafe { mrd_login_compare_v1(a.as_ptr(), b.as_ptr(), N) == 0 }
}

/// Intentionally not Copy, Clone or Debug. Always fill the final buffer
/// in place; wiping it cannot erase registers or all compiler temporaries.
pub(super) struct Scratch<const N: usize>(pub(super) [u8; N]);

impl<const N: usize> Drop for Scratch<N> {
    fn drop(&mut self) {
        for byte in &mut self.0 {
            // SAFETY: each byte is exclusively borrowed and live.
            unsafe { core::ptr::write_volatile(byte, 0) };
        }
    }
}
