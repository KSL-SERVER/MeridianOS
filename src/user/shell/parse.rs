#![no_std]
#![deny(unsafe_op_in_unsafe_fn)]

#[allow(dead_code)]
#[path = "../../../sdk/rust/bytes_v1.rs"]
mod bytes_v1;
#[allow(dead_code)]
#[path = "../../../sdk/rust/start_data_v1.rs"]
mod start_data_v1;
#[allow(dead_code)]
#[path = "../../../sdk/rust/start_pack_v1.rs"]
mod start_pack_v1;
#[path = "../../../sdk/rust/command_v1.rs"]
mod command_v1;

/// # Safety
/// The private C caller supplies stable, counted input and sorted fields
/// disjoint from its exclusive parser workspace. Nothing escapes the call.
#[no_mangle]
pub unsafe extern "C" fn msh_parse_v1(
    line: *const u8, length: usize, vars: *const start_pack_v1::StartFieldV1<'_>, envc: usize,
    workspace: *mut command_v1::Workspace,
) -> command_v1::Plan {
    unsafe { command_v1::parse_v1(line, length, vars, envc, workspace, true) }
}
