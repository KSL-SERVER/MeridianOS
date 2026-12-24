#ifndef OS_TTY_IDENTITY_H
#define OS_TTY_IDENTITY_H

#include <os_build_version.h>

/* Static text only: the PTY consumer never enters the Shell dispatcher. */
#define OS_TTY_VERSION_REPLY "Meridian OS " OS_BUILD_VERSION " (TTY ABI v1)\n"
#define OS_TTY_UNAME_REPLY "Meridian OS x86_64\n"

#endif
