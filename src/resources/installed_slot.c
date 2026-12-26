// D-029: linked only into the deployment template. Keep the placeholder
// separate from the reader: the offline seal supplies the immutable bytes.
#include <os/installed_root.h>
#pragma section(".mrdroot", read)
__declspec(allocate(".mrdroot")) const uint8_t os_installed_root_slot_v1[OS_INSTALLED_RECORD_BYTES_V1] = {0};
