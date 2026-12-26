// A single immediate attempt. No wait, reservation visible to the caller,
// user pointer dereference or general-purpose write to a sealed mapping.
use super::{arch, Buffer, COPY_BYTES, Access, Handle, guarded, os_thread_can_park_v1, os_panic};
use super::native_delivery::*;

const _: () = assert!(BYTES <= COPY_BYTES);

/// # Safety
/// The process ledger still holds its outer guard and has selected the
/// endpoint and live grant from this process's active local handle.
/// The only caller is the private native dispatcher, after leaving the
/// user root. This entry never activates a mapping or changes admission.
#[no_mangle]
pub unsafe extern "C" fn os_user_space_native_message_v1(
    handle: Handle, task: u64, transfer: Transfer,
) -> Receipt {
    let error = |status| Receipt { status, bytes: 0 };
    if !os_thread_can_park_v1() || task == 0 || !transfer.lease.valid() ||
        transfer.endpoint == 0 || transfer.grant == 0 || transfer.reserved != 0 {
        return error(BAD_LEASE);
    }
    let n = transfer.bytes as usize;
    let receive = transfer.lease.side == RECV;
    if !(1..=BYTES).contains(&n) || (receive && n != BYTES) { return error(BAD_BUFFER); }

    // find(Current) requires no active turn, the exact running main task,
    // sealed owner, generation, stack, intact tree and protected kernel root.
    // Validate the *entire* destination, including a possible second page,
    // before touching the FIFO. Retain only checked physical fragments.
    let span = match guarded(|s| {
        let slot = s.find(handle, Access::Current(task)).map_err(|_| BAD_LEASE)?;
        if slot.channel != transfer.lease { return Err(BAD_LEASE); }
        slot.map.copy_span(transfer.address, n, receive).map_err(|_| BAD_BUFFER)
    }) {
        Ok(span) => span,
        Err(status) => return error(status),
    };
    // The single outer ledger guard is still held. IPC v1 never blocks,
    // dispatches or calls back into the space manager. The sole task of
    // this generation cannot mutate the span or exit during this call.
    if receive { collect(span, transfer) } else { submit(span, transfer) }
}

unsafe fn submit(span: arch::CopySpan, transfer: Transfer) -> Receipt {
    let mut buffer = Buffer { data: [0; COPY_BYTES] };
    span.read_into(&mut buffer);
    let mut msg = Message { bytes: transfer.bytes, reserved: 0, data: [0; BYTES] };
    core::ptr::copy_nonoverlapping(buffer.data.as_ptr(), msg.data.as_mut_ptr(), BYTES);
    match os_ipc_send_v1(transfer.lease.principal, transfer.endpoint, transfer.grant, msg) {
        IPC_OK => Receipt { status: DELIVERED, bytes: transfer.bytes },
        IPC_FULL => Receipt { status: NOT_READY, bytes: 0 },
        _ => Receipt { status: TRANSPORT, bytes: 0 },
    }
}

unsafe fn collect(span: arch::CopySpan, transfer: Transfer) -> Receipt {
    let read = os_ipc_receive_v1(transfer.lease.principal, transfer.endpoint, transfer.grant);
    match read.status {
        IPC_OK => {
            let m = read.message;
            if read.reserved != 0 || m.reserved != 0 || !(1..=BYTES).contains(&(m.bytes as usize)) {
                os_panic(c"IPC delivered invalid message".as_ptr());
            }
            // Past the dequeue there is no mapping lookup, allocation,
            // dispatch or recoverable error. Do not zero the user's tail.
            span.write_message(&m.data, m.bytes as usize);
            Receipt { status: DELIVERED, bytes: m.bytes }
        }
        IPC_EMPTY => Receipt { status: NOT_READY, bytes: 0 },
        _ => Receipt { status: TRANSPORT, bytes: 0 },
    }
}
