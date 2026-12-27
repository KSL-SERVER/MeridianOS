#ifndef OS_INSTALLED_COMMAND_IPC_H
#define OS_INSTALLED_COMMAND_IPC_H
#include <stdbool.h>
#include <stdint.h>

/* Installed ordinary sessions only. Optional, private and independently
 * selected before process publication, from the permanent supervisor.
 * The permanent policy is called synchronously under the BSP guard on
 * the already authorized command session. No I/O, blocking, reentry or
 * access to credentials. Approval for this session and view lasts only
 * until revocation, terminal disconnect or leader exit. Absence denies.
 * This does not authorize a login, image, stream, service or HOME writer. */
bool os_process_command_ipc_policy_v1(bool (*allow)(uint64_t session, uint64_t view));
#if OS_INSTALLED_COMMAND_POLICY
/* Deployment entry only, before issuer registration or root publication.
 * No callers supply a request, a grant or a callback here. Failure stops
 * this boot; there is no fallback to a weaker policy. */
bool os_installed_command_register_v1(void);
#endif
/* Only cancel an active mailbox wait in this exact authorized session.
 * side 1 = foreground sender, 2 = receiving shell. Not process WAIT. */
bool os_process_command_ipc_cancel_v1(uint64_t session, uint32_t side);
#endif
