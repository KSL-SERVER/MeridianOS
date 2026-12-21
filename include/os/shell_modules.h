#ifndef OS_SHELL_MODULES_H
#define OS_SHELL_MODULES_H

/* Static selection for early boot without a runtime module loader.
 * All optional parts depend on TTY v1. Tools additionally use the platform
 * HAL; locale optionally uses the virtio settings backend; Live install
 * requires the versioned, allowlisted virtio installer backend and payload.
 * RAMFS does not depend on the installer, language pack or physical disk. */
#ifndef OS_SHELL_TOOLS
#define OS_SHELL_TOOLS 1
#endif
#ifndef OS_SHELL_FAT32
#define OS_SHELL_FAT32 1
#endif
#ifndef OS_SHELL_RAMFS
#define OS_SHELL_RAMFS 1
#endif
#ifndef OS_SHELL_LOCALE
#define OS_SHELL_LOCALE 1
#endif
#ifndef OS_SHELL_INSTALLER
#define OS_SHELL_INSTALLER 1
#endif

#endif
