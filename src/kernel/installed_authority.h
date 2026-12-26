#ifndef OS_INSTALLED_AUTHORITY_H
#define OS_INSTALLED_AUTHORITY_H
#include "process_init.h"

/* INSTALLED_AUTHORITY=1 only. No user entry, argv, service handles,
 * candidate records or caller-selected images. Register permanent
 * kernel providers once, from the deployment console before installing
 * the issuer and publishing /. Missing providers deny the whole group.
 *
 * Provider calls run synchronously under one BSP guard, never reenter
 * the ledger or issuer, block, do I/O, or retain a borrowed pointer.
 * reserve/hold return a fresh nonzero lease or leave nothing reserved.
 * bind receives the real still-private logind owner. Failure acquires
 * nothing. current is a fresh level check on any guarded worker; NULL
 * logind means no binding (before bind or after permanent detach).
 * A failed current is terminal. detach cancels even a provisional bind,
 * retires login work and holds the terminal isolated for shutdown.
 * release always revokes the original reservation. */
struct os_boot_terminal_v1 {
    uint32_t version, size;
    uint64_t (*hold)(const struct os_init_identity_v1 *init, uint64_t root, uint64_t home,
                     uint64_t input, uint64_t output, uint64_t error);
    bool (*bind)(const struct os_init_identity_v1 *, uint64_t, const struct os_init_identity_v1 *);
    bool (*current)(const struct os_init_identity_v1 *, uint64_t, const struct os_init_identity_v1 *);
    void (*detach)(const struct os_init_identity_v1 *, uint64_t, const struct os_init_identity_v1 *);
    void (*release)(const struct os_init_identity_v1 *, uint64_t);
};

/* The protected credential owner must independently reserve the live
 * authentication, account, protected input and session/revocation paths,
 * including a matching logind runtime. A terminal, account directory,
 * check result, service UID or unredeemed receipt is not that authority.
 * No secret or ordinary identity crosses this interface. The shell pin
 * is a restriction, never an approval to run it. */
struct os_boot_scope_v1 {
    struct os_init_identity_v1 init;
    uint64_t root, home, terminal, input, output, error;
    uint8_t logind[32], shell[32];
};
struct os_boot_credentials_v1 {
    uint32_t version, size;
    uint64_t (*reserve)(const struct os_boot_scope_v1 *);
    bool (*bind)(const struct os_boot_scope_v1 *, uint64_t, const struct os_init_identity_v1 *);
    bool (*current)(const struct os_boot_scope_v1 *, uint64_t, const struct os_init_identity_v1 *);
    void (*detach)(const struct os_boot_scope_v1 *, uint64_t, const struct os_init_identity_v1 *);
    void (*release)(const struct os_boot_scope_v1 *, uint64_t);
};
bool os_process_boot_terminal_v1(struct os_boot_terminal_v1);
bool os_process_boot_credentials_v1(struct os_boot_credentials_v1);
bool os_process_boot_authority_v1(void);

/* Unguarded permanent console only. Observe the actual READY message
 * once, request orderly STOP once or revoke (also before READY).
 * This says nothing about authentication or ordinary sessions. */
enum {
    OS_BOOT_ABSENT = 0, OS_BOOT_NO_CONSOLE, OS_BOOT_NO_CREDENTIALS,
    OS_BOOT_STARTING, OS_BOOT_READY, OS_BOOT_STOPPING, OS_BOOT_REVOKED
};
uint32_t os_process_boot_supervise_v1(void);
bool os_process_boot_stop_v1(void);
void os_process_boot_revoke_v1(void);

/* Private bounded service output, not the login terminal. Never route
 * this to maintenance, serial, a user or another boot. No input API. */
struct os_boot_output_v1 {
    uint32_t role, slot, bytes, reserved;
    uint8_t data[256];
};
struct os_boot_output_v1 os_process_boot_output_v1(void);
#endif
