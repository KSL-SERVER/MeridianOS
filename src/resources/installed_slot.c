// D-029: linked only into the offline deployment template. Keep an external
// symbol so a future reader can compare the section against its linked span.
#pragma section(".mrdroot", read)
__declspec(allocate(".mrdroot")) const unsigned char os_installed_root_slot_v1[256] = {0};
