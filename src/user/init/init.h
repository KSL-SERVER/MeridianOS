#ifndef MRD_USER_INIT_H
#define MRD_USER_INIT_H

#include <meridian/native.h>

/* Private to this process. These are already granted local handles, not
 * image names, wire data, or authority inferred from argv or a message. */
enum { MRD_INIT_MOUNT, MRD_INIT_DEVICE, MRD_INIT_LOGIN, MRD_INIT_COUNT };
struct mrd_init_binding_v1 {
    uint64_t image;
    uint64_t ready_send, ready_recv;
    uint64_t stop_send, stop_recv;
};

enum {
    MRD_INIT_STOPPED = 0,
    MRD_INIT_ENTRY = 1,
    MRD_INIT_ABI,
    MRD_INIT_IDENTITY,
    MRD_INIT_STDIO,
    MRD_INIT_IMAGES,
    MRD_INIT_CHANNELS,
    MRD_INIT_CLOCK,
    MRD_INIT_SPAWN,
    MRD_INIT_READY,
    MRD_INIT_CHILD,
    MRD_INIT_CONTROL,
    MRD_INIT_CANCELLED,
    MRD_INIT_UNREAPED,
};

/* SysV AMD64 transport. Consume the request synchronously; keep no pointer. */
struct meridian_native_reply_v1 mrd_init_call_v1(const struct meridian_native_call_v1 *request);

/* One run only. Pass the complete, stable, aligned entry and either NULL
 * for the installed argv format or MRD_INIT_COUNT predecoded local groups.
 * The caller must exit immediately on return. UNREAPED requires external
 * supervision; it never means that all children have stopped. */
uint32_t mrd_init_v1(const struct meridian_native_entry_v1 *entry, uint32_t bytes,
                     const struct mrd_init_binding_v1 *bindings);

#endif
