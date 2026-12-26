#ifndef OS_INSTALLED_LOGIN_FILES_H
#define OS_INSTALLED_LOGIN_FILES_H
#include "installed_storage.h"

/* Private protected-login provider only. No filename, disk, arbitrary
 * callback, user pointer or process-visible output. This is a structural
 * observation, never an enabled account or a grant. The permanent console
 * must hold no guard and supply an exclusive, aligned, resident kernel slot
 * of this exact size. Its owner must check independent policy, account and
 * verifier pins before use and securely erase the slot on EVERY exit.
 * A valid output slot is cleared on failure. No forwarding or logging. */
struct os_login_files_v1 {
    struct os_storage_epoch_v1 epoch;
    uint64_t root, home;
    uint8_t ids[64], mfac[120], mlpv[184];
};
bool os_installed_login_records_v1(struct os_storage_epoch_v1 epoch, struct os_login_files_v1 *out);
#endif
