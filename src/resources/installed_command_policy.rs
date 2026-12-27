#![no_std]

// Data only: the independent site supplies exactly one immutable scope,
// not code, an issuer callback, a login record or a disk request.
// SAFETY: exactly one private deployment object defines this 320-byte export.
#[unsafe(no_mangle)]
pub static os_installed_command_scope_v1: [u8; 320] =
    *include_bytes!(env!("MERIDIAN_COMMAND_POLICY_V1"));
