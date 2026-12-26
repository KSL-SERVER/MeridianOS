#ifndef MERIDIAN_KERNEL_NATIVE_CHANNEL_H
#define MERIDIAN_KERNEL_NATIVE_CHANNEL_H

#include "process_native.h"

/* NATIVE_HANDLES=1; trusted kernel callbacks only, not syscall entry points.
 * Image, start and continuation have the process_native.h preparation
 * contract. The supervisor opens a channel for a new task. Only 'active'
 * may transfer data; the opposite local handle delegates that direction
 * to one child or can be closed. Neither active direction can be copied. */
enum { OS_CHANNEL_ACTIVE_SEND_V1 = 1, OS_CHANNEL_ACTIVE_RECV_V1 = 2 };
struct os_process_start_v1 os_process_native_channel_open_v1(
    const uint8_t *image, size_t bytes, const uint8_t *start, uint32_t start_bytes,
    os_process_entry_v1 continuation, uint32_t active);
/* Called by the current prepared parent. All zero = no inheritance;
 * otherwise name only its pending side. A successful handoff invalidates
 * the parent's delegation, never the complementary active handle.
 * Both preparation functions return private OS_PROCESS_* statuses. */
struct os_process_start_v1 os_process_native_channel_inherit_v1(
    const uint8_t *image, size_t bytes, const uint8_t *start, uint32_t start_bytes,
    os_process_entry_v1 continuation, struct meridian_native_handles_v1 inherit);
/* Live local handles, not the possibly stale startup snapshot.
 * All zeros when none are present or no prepared task is current. */
struct meridian_native_handles_v1 os_process_native_channel_handles_v1(void);

/* MERIDIAN_NATIVE_{SEND,RECV,CLOSE}_V1, native status/value and deadline.
 * SEND takes bytes=1..64, RECV takes 64, CLOSE takes bytes=deadline=0.
 * Not a user-buffer API: RECV returns the committed bytes by value and
 * zeros the unused tail; all other results return an all-zero payload. */
struct os_process_native_transaction_v1 {
    uint64_t handle, deadline;
    uint32_t operation, bytes;
    uint8_t data[MERIDIAN_NATIVE_IPC_BYTES_V1];
};
struct os_process_native_packet_v1 {
    struct meridian_native_reply_v1 result;
    uint8_t data[MERIDIAN_NATIVE_IPC_BYTES_V1];
};
struct os_process_native_packet_v1 os_process_native_channel_exchange_v1(
    struct os_process_native_transaction_v1 request);
/* Supervisor only. Cancels a present channel wait, never a process WAIT. */
bool os_process_native_channel_cancel_v1(uint64_t pid);

#endif
