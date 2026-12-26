// Trusted, by-value IPC adapter. No user addresses, raw IPC tokens,
// image execution or change to the gate's advertised operation mask.
use core::ptr;
use super::{create, Entry, Guard, Start, INVALID};
use super::native_handles::{self, Packet, Request, Side, Transaction};
use super::native_values::wire::{self, Handles};
use super::process_native::Input;

unsafe fn prepare(image: *const u8, bytes: usize, start: *const u8, start_bytes: u32,
                  continuation: Option<Entry>, request: Request) -> Start {
    let input = Input::channel(start, start_bytes, request);
    create(image, bytes, continuation, ptr::null(), Some(input))
}

#[no_mangle]
pub unsafe extern "C" fn os_process_native_channel_open_v1(
    image: *const u8, bytes: usize, start: *const u8, start_bytes: u32,
    continuation: Option<Entry>, active: u32,
) -> Start {
    let side = match active {
        1 => Side::Send,
        2 => Side::Recv,
        _ => return Start { pid: 0, status: INVALID, reserved: 0 },
    };
    prepare(image, bytes, start, start_bytes, continuation, Request::Open(side))
}

#[no_mangle]
pub unsafe extern "C" fn os_process_native_channel_inherit_v1(
    image: *const u8, bytes: usize, start: *const u8, start_bytes: u32,
    continuation: Option<Entry>, handles: Handles,
) -> Start {
    prepare(image, bytes, start, start_bytes, continuation, Request::Inherit(handles))
}

#[no_mangle]
pub extern "C" fn os_process_native_channel_handles_v1() -> Handles {
    Guard::enter().and_then(|mut g| native_handles::bindings(&mut g))
        .unwrap_or(Handles { input: 0, output: 0, error: 0, send: 0, recv: 0 })
}

#[no_mangle]
pub extern "C" fn os_process_native_channel_exchange_v1(request: Transaction) -> Packet {
    let Some(mut g) = Guard::enter() else { return Packet::status(wire::DENIED); };
    native_handles::exchange(&mut g, request)
}

#[no_mangle]
pub extern "C" fn os_process_native_channel_cancel_v1(pid: u64) -> bool {
    Guard::enter().is_some_and(|mut g| native_handles::cancel(&mut g, pid))
}
