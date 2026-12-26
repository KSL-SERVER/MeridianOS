#![no_std]

#[path = "../../resources/install_pe.rs"]
mod install_pe;
#[cfg(os_installed_selection)]
mod selection;

// Only the canonical byte codec knows the record layout. Do not expose a
// compiler-dependent Deployment or Option<Volume> across the boot C ABI.
use core::{ffi::c_char, mem, ptr};
use meridian_installed_root::{Deployment, Volume, SIZE, VERSION_BYTES};

#[repr(C)]
#[derive(Default)]
struct Identity {
    partuuid: [u8; 16],
    fs_uuid: [u8; 16],
}

impl From<Volume> for Identity {
    fn from(id: Volume) -> Self {
        Self { partuuid: id.partuuid, fs_uuid: id.fs_uuid }
    }
}

#[repr(C)]
#[derive(Default)]
pub struct Expected {
    manifest_bytes: u64,
    manifest_sha256: [u8; 32],
    root: Identity,
    home: Identity,
    layout: u64,
}

const _: () = assert!(SIZE == 256 && VERSION_BYTES == 48 && mem::size_of::<Identity>() == 32
    && mem::size_of::<Expected>() == 112 && mem::offset_of!(Expected, root) == 40
    && mem::offset_of!(Expected, home) == 72 && mem::offset_of!(Expected, layout) == 104);

/// # Safety
/// The boot adapter supplies our validated, immutable resident PE header,
/// the linked slot address, complete build and digest arrays, and disjoint
/// aligned writable output. The slot is not dereferenced until its RVA and
/// exact protected span have been checked against the running kernel.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_installed_decode_v1(
    header: *const [u8; 4096], record: *const [u8; SIZE], version: *const [u8; VERSION_BYTES],
    early_bytes: u64, sha256: *const [u8; 32], out: *mut Expected,
) -> *const c_char {
    if out.is_null() || !out.is_aligned() { return c"invalid output".as_ptr(); }
    unsafe { out.write(Expected::default()); }
    let (Some(page), Some(build), Some(digest)) =
        (unsafe { (header.as_ref(), version.as_ref(), sha256.as_ref()) })
    else { return c"missing deployment inputs".as_ptr(); };

    let Some((_, rva, extent)) = install_pe::locate(page) else {
        return c"deployment section".as_ptr();
    };
    if (header as usize).checked_add(rva) != Some(record as usize) {
        return c"deployment section address".as_ptr();
    }
    let Some(item) = Deployment::decode(unsafe { &*record }) else {
        return c"deployment record".as_ptr();
    };
    if item.kernel.bytes < extent as u64 { return c"deployment file extent".as_ptr(); }
    if !item.version.iter().zip(build).all(|(a, b)| a == b) {
        return c"deployment build version".as_ptr();
    }
    if item.early.bytes != early_bytes || !item.early.sha256.iter().zip(digest).all(|(a, b)| a == b) {
        return c"early image does not match deployment".as_ptr();
    }

    // The original file digest stays an offline check: an in-memory PE
    // may already be relocated and does not contain all file padding.
    let expected = Expected {
        manifest_bytes: item.manifest.bytes,
        manifest_sha256: item.manifest.sha256,
        root: item.root.into(),
        home: item.home.map(Identity::from).unwrap_or_default(),
        layout: if item.home.is_some() { 2 } else { 1 },
    };
    unsafe { out.write(expected); }
    ptr::null()
}
