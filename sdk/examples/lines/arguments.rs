#![no_std]
#![deny(unsafe_op_in_unsafe_fn)]

// Only explicit inputs. The tool name, any path lookup and the decision
// to use the resulting bytes belong to the caller, not this parser.
#[allow(dead_code)]
mod rust {
    pub mod bytes_v1;
    pub mod command_v1;
    pub mod start_data_v1;
    pub mod start_pack_v1;
}
use rust::command_v1::{self, Plan, Workspace};
use rust::start_pack_v1::StartFieldV1 as Field;

/// # Safety
/// See arguments.h. Input spans are stable and readable, the aligned field
/// table follows start_pack.h, and workspace is exclusive and disjoint.
#[no_mangle]
pub unsafe extern "C" fn example_args_v1(
    tail: *const u8,
    length: usize,
    vars: *const Field<'_>,
    envc: usize,
    workspace: *mut Workspace,
) -> Plan {
    // SAFETY: this forwards arguments.h's spans without changing ownership.
    unsafe { command_v1::parse_v1(tail, length, vars, envc, workspace, false) }
}
