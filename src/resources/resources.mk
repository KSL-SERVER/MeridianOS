PROTECTED_CONSOLE ?= 0
ifeq ($(PROTECTED_CONSOLE),1)
ifneq ($(EARLY_ELF)$(EARLY_RUN)$(EXT4_PROBE)$(NATIVE_GATE)$(SERVICE_TASKS)$(NATIVE_STREAMS),101111)
$(error PROTECTED_CONSOLE=1 requires installed first-process support and NATIVE_STREAMS=1)
endif
else ifneq ($(PROTECTED_CONSOLE),0)
$(error PROTECTED_CONSOLE must be 0 or 1)
endif

# Optional Live data only; the ordinary PE, installer and 112-byte boot
# record do not participate. Firmware readers never scan for another disk.
LIVE_RESOURCES ?= 0
LIVE_RESOURCE_READ ?= 0
ifeq ($(LIVE_RESOURCE_READ),1)
ifneq ($(LIVE_RESOURCES)$(SHELL_RAMFS),11)
$(error LIVE_RESOURCE_READ=1 requires LIVE_RESOURCES=1 and SHELL_RAMFS=1)
endif
else ifneq ($(LIVE_RESOURCE_READ),0)
$(error LIVE_RESOURCE_READ must be 0 or 1)
endif
RES := $(BUILD)/live-resources
RES_TOOL := $(RES)/mrd-resource
RES_FILE := $(RES)/MERIDIAN.RSC
RES_RULES := Makefile src/resources/resources.mk

# D-029: separate deployment build. Neither Live nor root-stage selects
# these objects or implicitly puts them on an ESP.
INSTALLED_DEFAULTS ?= 0
ifeq ($(INSTALLED_DEFAULTS),1)
ifneq ($(EARLY_ELF)$(EARLY_RUN)$(EXT4_PROBE),101)
$(error INSTALLED_DEFAULTS=1 requires EARLY_ELF=1 EARLY_RUN=0 EXT4_PROBE=1)
endif
else ifneq ($(INSTALLED_DEFAULTS),0)
$(error INSTALLED_DEFAULTS must be 0 or 1)
endif

INSTALLED_COMMAND ?= 0
override MRD_COMMAND_RUST :=
override MRD_DEPLOYED_SHELL := $(BUILD)/native-mrdsh/mrdsh
ifeq ($(INSTALLED_COMMAND),1)
ifneq ($(NATIVE_CLOCK_DIAG)$(NATIVE_WAIT_DIAG),00)
$(error INSTALLED_COMMAND=1 cannot use built-in diagnostic process profiles)
endif
ifneq ($(EARLY_ELF)$(EARLY_RUN)$(EXT4_PROBE)$(SHELL_LOCALE)$(NATIVE_GATE)$(SERVICE_TASKS)$(NATIVE_STREAMS),1011111)
$(error INSTALLED_COMMAND=1 requires the complete installed session and pinned deployment profile)
endif
override MRD_COMMAND_RUST := --cfg os_installed_command
override MRD_DEPLOYED_SHELL := $(BUILD)/native-mrdsh-command/mrdsh
else ifneq ($(INSTALLED_COMMAND),0)
$(error INSTALLED_COMMAND must be 0 or 1)
endif
# Same-task finite sleep for an already approved fixed foreground child.
INSTALLED_SLEEP ?= 0
ifeq ($(INSTALLED_SLEEP),1)
ifneq ($(INSTALLED_COMMAND),1)
$(error INSTALLED_SLEEP=1 requires INSTALLED_COMMAND=1)
endif
else ifneq ($(INSTALLED_SLEEP),0)
$(error INSTALLED_SLEEP must be 0 or 1)
endif
INSTALLED_OUTPUT ?= 0
ifeq ($(INSTALLED_OUTPUT),1)
ifneq ($(INSTALLED_COMMAND)$(INSTALLED_AUTHORITY),11)
$(error INSTALLED_OUTPUT=1 requires INSTALLED_COMMAND=1 INSTALLED_AUTHORITY=1)
endif
override MRD_COMMAND_RUST += --cfg os_installed_output
override MRD_DEPLOYED_SHELL := $(BUILD)/native-mrdsh-output/mrdsh
else ifneq ($(INSTALLED_OUTPUT),0)
$(error INSTALLED_OUTPUT must be 0 or 1)
endif
INSTALLED_COMMAND_IPC ?= 0
override MRD_DEPLOYED_ARGS := $(BUILD)/native-mrdargs/mrdargs
ifeq ($(INSTALLED_COMMAND_IPC),1)
ifneq ($(INSTALLED_COMMAND),1)
$(error INSTALLED_COMMAND_IPC=1 requires INSTALLED_COMMAND=1)
endif
override MRD_COMMAND_RUST += --cfg os_installed_command_ipc
override MRD_DEPLOYED_SHELL := $(BUILD)/native-mrdsh-ipc/mrdsh
override MRD_DEPLOYED_ARGS := $(BUILD)/native-mrdargs-ipc/mrdargs
else ifneq ($(INSTALLED_COMMAND_IPC),0)
$(error INSTALLED_COMMAND_IPC must be 0 or 1)
endif
# Read-only D-028 time for installed applications, not the built-in
# diagnostic clock, ordinary/Live objects, init or storage workers.
INSTALLED_MONOTONIC ?= 0
ifeq ($(INSTALLED_MONOTONIC),1)
ifneq ($(EARLY_ELF)$(EARLY_RUN)$(EXT4_PROBE)$(NATIVE_GATE)$(SERVICE_TASKS)$(NATIVE_STREAMS)$(NATIVE_CLOCK_DIAG)$(NATIVE_WAIT_DIAG),10111100)
$(error INSTALLED_MONOTONIC=1 requires installed sessions without diagnostics)
endif
else ifneq ($(INSTALLED_MONOTONIC),0)
$(error INSTALLED_MONOTONIC must be 0 or 1)
endif
# Only the selected deployment may pin the querying client. Never
# change the four independent shell targets or reuse their front ends.
INSTALLED_HOSTNAME ?= 0
ifeq ($(INSTALLED_HOSTNAME),1)
ifneq ($(INSTALLED_DEFAULTS)$(NATIVE_GATE)$(SERVICE_TASKS)$(NATIVE_STREAMS)$(NATIVE_CLOCK_DIAG)$(NATIVE_WAIT_DIAG),111100)
$(error INSTALLED_HOSTNAME=1 requires INSTALLED_DEFAULTS=1 and installed sessions without diagnostics)
endif
else ifneq ($(INSTALLED_HOSTNAME),0)
$(error INSTALLED_HOSTNAME must be 0 or 1)
endif
ifneq ($(filter 1,$(INSTALLED_HOSTNAME) $(INSTALLED_MONOTONIC)),)
override MRD_QUERY_SUFFIX := $(if $(filter 1,$(INSTALLED_HOSTNAME)),-hostname)$(if $(filter 1,$(INSTALLED_MONOTONIC)),-uptime)
override MRD_QUERY_DIR := $(patsubst %/mrdsh,%$(MRD_QUERY_SUFFIX),$(MRD_DEPLOYED_SHELL))
override MRD_DEPLOYED_SHELL := $(MRD_QUERY_DIR)/mrdsh
override MRD_QUERY_CFLAGS := $(if $(filter 1,$(INSTALLED_HOSTNAME)),-DMRD_INSTALLED_HOSTNAME=1) \
    $(if $(filter 1,$(INSTALLED_MONOTONIC)),-DMRD_INSTALLED_MONOTONIC=1) \
    $(if $(filter 1,$(INSTALLED_COMMAND)),-DMRD_INSTALLED_COMMAND=1) \
    $(if $(filter 1,$(INSTALLED_OUTPUT) $(INSTALLED_COMMAND_IPC)),-DMRD_INSTALLED_OUTPUT=1) \
    $(if $(filter 1,$(INSTALLED_COMMAND_IPC)),-DMRD_INSTALLED_COMMAND_IPC=1)
override MRD_QUERY_FRONT := $(addprefix $(MRD_QUERY_DIR)/,program.o loop.o \
    $(if $(filter 1,$(INSTALLED_OUTPUT) $(INSTALLED_COMMAND_IPC)),output.o))
override MRD_QUERY_OBJS := $(MRDSH)/entry.o $(MRD_QUERY_FRONT) \
    $(filter-out $(MRDSH)/program.o $(MRDSH)/loop.o,$(MRDSH_C)) $(MRDSH)/parse.o
$(MRD_QUERY_DIR)/program.o: src/user/shell/program.c src/user/shell/program.h
$(MRD_QUERY_DIR)/loop.o: src/user/shell/loop.c src/user/args/receipt.h
$(MRD_QUERY_DIR)/output.o: src/user/shell/output.c
$(MRD_QUERY_FRONT): src/user/shell/shell.h $(SDK_BYTES_HEADERS) $(MSH_TARGET)/clang.rsp $(MRDSH_RULES) $(RES_RULES)
	@mkdir -p "$(@D)"
	$(CLANG) @"$(MSH_TARGET)/clang.rsp" -std=c17 -Oz -mno-red-zone -fpie -I"$(SDK)/include" \
	    $(MRD_QUERY_CFLAGS) -c "$(filter %.c,$^)" -o "$@"
$(MRD_DEPLOYED_SHELL): $(MRD_QUERY_OBJS) $(MRDSH_LINK) $(MRDSH_RULES) $(RES_RULES)
	$(LD_LLD) -m elf_x86_64 -static --orphan-handling=error --fatal-warnings \
	    -T "$(MRDSH_LINK)" $(MRD_QUERY_OBJS) -o "$@.tmp"
	chmod 0444 "$@.tmp"
	mv -f "$@.tmp" "$@"
endif
MRD_INSTALL := $(BUILD)/installed-root
INSTALLED_AUTHORITY ?= 0
ifeq ($(INSTALLED_AUTHORITY),1)
ifneq ($(NATIVE_CLOCK_DIAG)$(NATIVE_WAIT_DIAG),00)
$(error INSTALLED_AUTHORITY=1 cannot use built-in diagnostic process profiles)
endif
ifneq ($(EARLY_ELF)$(EARLY_RUN)$(EXT4_PROBE)$(NATIVE_GATE)$(SERVICE_TASKS),10111)
$(error INSTALLED_AUTHORITY=1 requires EARLY_ELF=1 EARLY_RUN=0 EXT4_PROBE=1 NATIVE_GATE=1 SERVICE_TASKS=1)
endif
else ifneq ($(INSTALLED_AUTHORITY),0)
$(error INSTALLED_AUTHORITY must be 0 or 1)
endif
# Initial mount only. No issuer, credential input or device selected here.
INSTALLED_MOUNT_TRACE ?= 0
ifeq ($(INSTALLED_MOUNT_TRACE),1)
ifneq ($(INSTALLED_AUTHORITY),1)
$(error INSTALLED_MOUNT_TRACE=1 requires INSTALLED_AUTHORITY=1)
endif
else ifneq ($(INSTALLED_MOUNT_TRACE),0)
$(error INSTALLED_MOUNT_TRACE must be 0 or 1)
endif
# Separate opt-in: periodic READ timeout stage only, no device window.
INSTALLED_MOUNT_PERIODIC_TRACE ?= 0
ifeq ($(INSTALLED_MOUNT_PERIODIC_TRACE),1)
ifneq ($(INSTALLED_MOUNT_TRACE),1)
$(error INSTALLED_MOUNT_PERIODIC_TRACE=1 requires INSTALLED_MOUNT_TRACE=1)
endif
else ifneq ($(INSTALLED_MOUNT_PERIODIC_TRACE),0)
$(error INSTALLED_MOUNT_PERIODIC_TRACE must be 0 or 1)
endif

INSTALLED_LOGIN_WORKER ?= 0
ifeq ($(INSTALLED_LOGIN_WORKER),1)
ifneq ($(INSTALLED_TRUST_RDSEED),1)
$(error INSTALLED_LOGIN_WORKER=1 requires INSTALLED_TRUST_RDSEED=1)
endif
else ifneq ($(INSTALLED_LOGIN_WORKER),0)
$(error INSTALLED_LOGIN_WORKER must be 0 or 1)
endif

INSTALLED_LOGIN_FILES ?= 0
ifeq ($(INSTALLED_LOGIN_FILES),1)
ifneq ($(INSTALLED_AUTHORITY),1)
$(error INSTALLED_LOGIN_FILES=1 requires INSTALLED_AUTHORITY=1)
endif
else ifneq ($(INSTALLED_LOGIN_FILES),0)
$(error INSTALLED_LOGIN_FILES must be 0 or 1)
endif

# Credential owner only, never part of the user ELF, ordinary kernel or Live.
# Build the Rust dependencies and vendor objects for the kernel calling ABI.
.PHONY: installed-login-password
ifeq ($(INSTALLED_LOGIN_FILES),1)
MRD_LOGIN_LIB := $(BUILD)/installed-login-password$(if $(filter 1,$(INSTALLED_LOGIN_WORKER)),-worker)
MRD_LOGIN_RUST := $(if $(filter 1,$(INSTALLED_LOGIN_WORKER)),--cfg os_installed_verifier) --edition=2021 --target x86_64-unknown-uefi --crate-type=rlib \
    -D warnings -C panic=abort -C opt-level=2 -C no-redzone=yes \
    -C no-vectorize-loops -C no-vectorize-slp -C codegen-units=1
installed-login-password: $(MRD_LOGIN_LIB)/liblogin_password.rlib $(MRD_LOGIN_LIB)/COPYRIGHT
$(MRD_LOGIN_LIB)/COPYRIGHT: $(PASS_VENDOR)/COPYRIGHT
	@mkdir -p "$(@D)"
	cp "$<" "$@"

$(MRD_LOGIN_LIB)/libfirst_account.rlib: src/user/first_account/lib.rs $(RES_RULES) rust-toolchain.toml
	@mkdir -p "$(@D)"
	$(RUSTC) $(MRD_LOGIN_RUST) --crate-name first_account --cfg os_ext4_first_claims "$<" -o "$@"

$(MRD_LOGIN_LIB)/liblogind.rlib: $(LOGIN_SRC)/lib.rs $(LOGIN_SRC)/bootstrap_v1.rs $(MRD_LOGIN_LIB)/libfirst_account.rlib
	$(RUSTC) $(MRD_LOGIN_RUST) --crate-name logind \
	    --extern first_account=$(MRD_LOGIN_LIB)/libfirst_account.rlib "$<" -o "$@"

$(MRD_LOGIN_LIB)/sha256.obj: $(PASS_VENDOR)/sha256.h $(PASS_VENDOR)/portable.h
$(MRD_LOGIN_LIB)/crypto_verify_bytes.obj: $(PASS_VENDOR)/crypto_verify_bytes.h
$(MRD_LOGIN_LIB)/%.obj: $(PASS_VENDOR)/%.c $(RES_RULES) Makefile
	@mkdir -p "$(@D)"
	$(CLANG) --target=$(TARGET) $(CFLAGS) -fno-lto -ffunction-sections \
	    -DPBKDF2_SHA256=mrd_login_pbkdf2_sha256_v1 \
	    -Dcrypto_verify_bytes=mrd_login_compare_v1 -c "$<" -o "$@"

# Compiler-generated equality of public names/IDs needs memcmp on COFF.
# Use SDK bytes, never for digest, derived key or whole verifier equality.
$(MRD_LOGIN_LIB)/bytes.obj: sdk/src/bytes.c sdk/include/meridian/bytes.h \
    sdk/include/meridian/abi.h $(RES_RULES) Makefile
	@mkdir -p "$(@D)"
	$(CLANG) --target=$(TARGET) $(CFLAGS) -fno-lto -ffunction-sections \
	    -I"sdk/include" -Dmeridian_memcmp_v1=memcmp -c "$<" -o "$@"

$(MRD_LOGIN_LIB)/liblogin_crypto_v1.a: $(addprefix $(MRD_LOGIN_LIB)/,sha256.obj crypto_verify_bytes.obj bytes.obj)
	$(SDK_AR) rcsD "$@.tmp" $^
	mv -f "$@.tmp" "$@"

$(MRD_LOGIN_LIB)/liblogin_password.rlib: $(PASS_SRC)/lib.rs $(PASS_SRC)/crypto.rs \
    $(PASS_SRC)/installed_v1.rs $(PASS_SRC)/installed_read.rs src/kernel/installed_login_files.h \
    $(MRD_LOGIN_LIB)/liblogin_crypto_v1.a $(MRD_LOGIN_LIB)/liblogind.rlib $(MRD_LOGIN_LIB)/COPYRIGHT
	$(RUSTC) $(MRD_LOGIN_RUST) --crate-name login_password --cfg os_installed_login_vault \
	    --extern first_account=$(MRD_LOGIN_LIB)/libfirst_account.rlib \
	    --extern logind=$(MRD_LOGIN_LIB)/liblogind.rlib -L dependency=$(MRD_LOGIN_LIB) \
	    -L native=$(MRD_LOGIN_LIB) "$<" -o "$@"
else
installed-login-password:
	@echo "installed-login-password requires INSTALLED_LOGIN_FILES=1" >&2; exit 1
endif

# Trust for this isolated deployment is independent of the maintenance
# catalog. Neither the medium nor the CPU can select it on its own.
INSTALLED_TRUST_RDSEED ?= 0
ifeq ($(INSTALLED_TRUST_RDSEED),1)
ifneq ($(INSTALLED_LOGIN_FILES)$(PROTECTED_CONSOLE),11)
$(error INSTALLED_TRUST_RDSEED=1 requires INSTALLED_LOGIN_FILES=1 and PROTECTED_CONSOLE=1)
endif
else ifneq ($(INSTALLED_TRUST_RDSEED),0)
$(error INSTALLED_TRUST_RDSEED must be 0 or 1)
endif
.PHONY: installed-root-tool installed-root-base installed-root-programs
installed-root-tool: $(MRD_INSTALL)/mrd-installed-root
installed-root-base: $(MRD_INSTALL)/kernel.base

# Private library set only. Build in a different directory from the
# read-only D-029 transport: never add a writer to MRD_BOOT_SYSTEM.
.PHONY: installed-home-pair-libs
ifeq ($(INSTALLED_OUTPUT),1)
override MRD_HOME_LIBS := $(MRD_INSTALL)/home-pair
override MRD_HOME_RUST := $(filter-out --emit=obj,$(RUST_KERNEL_FLAGS)) \
    --target x86_64-unknown-uefi -C no-redzone=yes -C codegen-units=1
installed-home-pair-libs:
	@mkdir -p '$(MRD_HOME_LIBS)'
	$(RUSTC) $(MRD_HOME_RUST) --crate-name meridian_installed_root --cfg mrd_system_manifest_v1 \
	    src/resources/installed_root.rs -o $(MRD_HOME_LIBS)/libmeridian_installed_root.rlib
	$(RUSTC) $(MRD_HOME_RUST) --crate-name meridian_home --cfg os_home_callbacks \
	    --cfg os_ext4_ordered --cfg os_ext4_home_create --cfg os_ext4_first_slot --cfg os_ext4_home_output \
	    src/kernel/ext4_probe.rs -o $(MRD_HOME_LIBS)/libmeridian_home.rlib
	$(RUSTC) $(MRD_HOME_RUST) --crate-name meridian_provider \
	    --cfg os_home_provider --cfg os_home_pair --cfg os_home_callbacks \
	    --extern meridian_installed_root=$(MRD_HOME_LIBS)/libmeridian_installed_root.rlib \
	    --extern meridian_home=$(MRD_HOME_LIBS)/libmeridian_home.rlib \
	    src/kernel/partuuid.rs -o $(MRD_HOME_LIBS)/libmeridian_provider.rlib
else
installed-home-pair-libs:
	@echo 'installed-home-pair-libs requires the INSTALLED_OUTPUT=1 profile' >&2; exit 1
endif

# Dedicated deployment only. A pre-approved target binds the root
# identifiers and board before the PE is built, not from candidate media.
INSTALLED_PS2 ?= 0
ifeq ($(INSTALLED_PS2),1)
ifneq ($(INSTALLED_AUTHORITY)$(PROTECTED_CONSOLE),11)
$(error INSTALLED_PS2=1 requires INSTALLED_AUTHORITY=1 and PROTECTED_CONSOLE=1)
endif
ifneq ($(origin MRD_PS2_TARGET),environment)
$(error pass the pre-approved MRD_PS2_TARGET in the environment before make)
endif
override export MRD_PS2_TARGET := $(value MRD_PS2_TARGET)
else ifneq ($(INSTALLED_PS2),0)
$(error INSTALLED_PS2 must be 0 or 1)
endif

# One fixed boot-log observation, only in a protected deployment build.
# Neither the C ABI, the Live kernel nor any user program can select it.
INSTALLED_COMMAND_TRACE ?= 0
ifeq ($(INSTALLED_COMMAND_TRACE),1)
ifneq ($(INSTALLED_COMMAND_IPC)$(INSTALLED_PS2),11)
$(error INSTALLED_COMMAND_TRACE=1 requires INSTALLED_COMMAND_IPC=1 and INSTALLED_PS2=1)
endif
else ifneq ($(INSTALLED_COMMAND_TRACE),0)
$(error INSTALLED_COMMAND_TRACE must be 0 or 1)
endif

# A distinct, independently approved mailbox scope. Merely selecting
# the command, console, trace or output profile never reads this input.
INSTALLED_COMMAND_POLICY ?= 0
ifeq ($(INSTALLED_COMMAND_POLICY),1)
ifneq ($(INSTALLED_COMMAND_IPC)$(INSTALLED_AUTHORITY)$(PROTECTED_CONSOLE),111)
$(error INSTALLED_COMMAND_POLICY=1 requires INSTALLED_COMMAND_IPC=1 INSTALLED_AUTHORITY=1 PROTECTED_CONSOLE=1)
endif
ifneq ($(origin MRD_COMMAND_GENERATION_V1),environment)
$(error pass the independently current MRD_COMMAND_GENERATION_V1 in the environment)
endif
override export MRD_COMMAND_GENERATION_V1 := $(value MRD_COMMAND_GENERATION_V1)
else ifneq ($(INSTALLED_COMMAND_POLICY),0)
$(error INSTALLED_COMMAND_POLICY must be 0 or 1)
endif

ifeq ($(EARLY_ELF)$(EARLY_RUN),10)
MRD_BOOT := $(MRD_INSTALL)/boot
MRD_BOOT_CODEC := $(MRD_BOOT)/libmeridian_installed_root.rlib
MRD_BOOT_C := $(addprefix $(MRD_BOOT)/,main.obj reader.obj slot.obj)
MRD_BOOT_REPLACED := $(BUILD)/obj/src/kernel/main.c.obj
MRD_BOOT_SYSTEM :=
ifeq ($(EXT4_PROBE),1)
# Keep the read-only D-029 transport and its restricted module catalog
# out of ordinary / Live builds, even when built in the same invocation.
# Recheck the C and Rust sides when switching the deployment profile.
$(MRD_BOOT)/main.obj: private CFLAGS += -DOS_INSTALLED_DEFAULTS=$(INSTALLED_DEFAULTS)
MRD_BOOT_C += $(MRD_BOOT)/storage.obj $(MRD_BOOT)/modules.obj
MRD_BOOT_REPLACED += $(BUILD)/obj/src/arch/x86_64/virtio_blk.c.obj $(BUILD)/obj/src/kernel/module_services.c.obj \
                     $(BUILD)/obj/src/kernel/ext4_probe.rs.obj $(BUILD)/obj/src/kernel/vfs_read.rs.obj
MRD_BOOT_SYSTEM := $(MRD_BOOT)/ext4-system.obj
$(MRD_BOOT)/ext4-system.obj: src/kernel/ext4_probe.rs src/kernel/ext4_system.rs src/kernel/ext4_mount.rs \
                    src/kernel/installed_io.rs src/kernel/vfs_read_abi.rs src/kernel/ext4_login.rs \
                    $(MRD_BOOT_CODEC) $(SHELL_CONFIG) $(RES_RULES)
	$(if $(filter 1,$(INSTALLED_COMMAND)),$(mrd_program_pins)) \
	$(RUSTC) $(RUST_KERNEL_FLAGS) --target x86_64-unknown-uefi -C no-redzone=yes \
	    $(if $(filter 1,$(VFS_EXT4_DATA)),--cfg os_vfs_ext4_data) --cfg os_installed_system $(MRD_COMMAND_RUST) $(if $(filter 1,$(INSTALLED_LOGIN_FILES)),--cfg os_installed_login_files) \
	    --extern meridian_installed_root=$(MRD_BOOT_CODEC) $< -o $@
MRD_BOOT_SYSTEM += $(MRD_BOOT)/vfs.obj
$(MRD_BOOT)/vfs.obj: src/kernel/vfs_read.rs $(RES_RULES)
	@mkdir -p '$(@D)'
	$(RUSTC) $(RUST_KERNEL_FLAGS) --target x86_64-unknown-uefi -C no-redzone=yes \
	    $(RUST_MODULE_FLAGS) --cfg os_installed_selection src/kernel/vfs_read.rs -o $@
$(MRD_BOOT)/storage.obj: src/arch/x86_64/virtio_blk.c
$(MRD_BOOT)/modules.obj: src/kernel/module_services.c
$(MRD_BOOT)/modules.obj: private CFLAGS += -Oz
$(MRD_BOOT)/modules.obj $(MRD_BOOT)/storage.obj: private CFLAGS += -DOS_INSTALLED_SELECTION=1
# No ordinary, Live or storage-free build uses these tools or user targets.
# Pin every role from its own build output. Recheck on each deployment
# build, even if a cached file's mtime is older than the previous reader.
override MRD_PROGRAM_FILES := $(MRD_DEPLOYED_SHELL) $(foreach name,deviced init logind mountd,$(BUILD)/native-$(name)/$(name))
ifeq ($(INSTALLED_COMMAND),1)
override MRD_PROGRAM_FILES += $(MRD_DEPLOYED_ARGS)
$(MRD_BOOT)/ext4-system.obj: $(MRD_PROGRAM_FILES) src/resources/installed_pins.rs
$(MRD_BOOT)/reader.obj $(MRD_BOOT)/scheduler.obj: private CFLAGS += -DOS_INSTALLED_COMMAND=1
endif
override mrd_pin = test ! -L '$(2)' && test -f '$(2)' && test -s '$(2)' && \
    test "$$(stat -c %h '$(2)')" = 1 || { echo 'missing or linked build input: $(2)' >&2; exit 1; }; \
    digest=$$(sha256sum < '$(2)'); export MERIDIAN_DEPLOYED_$(1)_SHA256=$${digest%% *};
override mrd_program_pins = set -eu; \
    $(call mrd_pin,MRDSH,$(MRD_DEPLOYED_SHELL)) \
    $(if $(filter 1,$(INSTALLED_COMMAND)),$(call mrd_pin,MRDARGS,$(MRD_DEPLOYED_ARGS))) \
    $(call mrd_pin,DEVICED,$(BUILD)/native-deviced/deviced) \
    $(call mrd_pin,INIT,$(BUILD)/native-init/init) \
    $(call mrd_pin,LOGIND,$(BUILD)/native-logind/logind) \
    $(call mrd_pin,MOUNTD,$(BUILD)/native-mountd/mountd)
.PHONY: mrd-program-force
$(MRD_BOOT)/reader.rs.obj: src/kernel/installed_programs.rs src/kernel/early_plan.rs \
                           src/resources/installed_pins.rs $(MRD_PROGRAM_FILES) mrd-program-force

# D-029 first process: separate objects, never built into Live or the
# maintenance PE. Preserve the optional native profiles of this build.
ifeq ($(NATIVE_GATE)$(SERVICE_TASKS),11)
MRD_BOOT_REPLACED += $(addprefix $(BUILD)/obj/src/kernel/,scheduler.c.obj process.rs.obj user_space.rs.obj ipc.rs.obj)
MRD_BOOT_C += $(MRD_BOOT)/scheduler.obj
MRD_BOOT_SYSTEM += $(MRD_BOOT)/process.obj $(MRD_BOOT)/space.obj $(MRD_BOOT)/ipc.obj
$(MRD_BOOT)/scheduler.obj: src/kernel/scheduler.c
# Compile the existing GPT scanner separately for repeated storage samples.
MRD_BOOT_REPLACED += $(BUILD)/obj/src/kernel/partuuid.rs.obj
MRD_BOOT_SYSTEM += $(MRD_BOOT)/partuuid.obj
$(MRD_BOOT)/partuuid.obj: src/kernel/partuuid.rs rust-toolchain.toml $(SHELL_CONFIG) $(RES_RULES)
	@mkdir -p '$(@D)'
	$(RUSTC) $(RUST_KERNEL_FLAGS) --target x86_64-unknown-uefi -C no-redzone=yes --cfg os_installed_broker $< -o $@
# Rebuild on both edges of the trace option; the other four objects
# already depend on mrd-program-force in this profile.
$(MRD_BOOT)/storage.obj: mrd-program-force
ifeq ($(INSTALLED_MOUNT_TRACE),1)
$(MRD_BOOT)/main.obj $(MRD_BOOT)/scheduler.obj $(MRD_BOOT)/storage.obj: private CFLAGS += -DOS_INSTALLED_MOUNT_TRACE=1
$(MRD_BOOT)/main.obj: private CFLAGS += -Isdk/include
endif
# Recheck when returning to the ordinary deployment catalog.
$(MRD_BOOT)/modules.obj: mrd-program-force
ifeq ($(INSTALLED_PS2),1)
MRD_BOOT_REPLACED += $(BUILD)/obj/src/arch/x86_64/interrupts.c.obj \
    $(addprefix $(BUILD)/obj/src/kernel/,console.c.obj log.c.obj irq.rs.obj)
MRD_PS2_C := $(addprefix $(MRD_BOOT)/,ps2.obj ps2-interrupts.obj ps2-log.obj)
MRD_BOOT_C += $(MRD_PS2_C)
MRD_BOOT_SYSTEM += $(MRD_BOOT)/ps2-irq.obj
$(MRD_PS2_C) $(MRD_BOOT)/main.obj $(MRD_BOOT)/modules.obj: private CFLAGS += -DOS_INSTALLED_PS2=1
$(MRD_BOOT)/ps2-interrupts.obj: src/arch/x86_64/interrupts.c
$(MRD_BOOT)/ps2-log.obj: src/kernel/log.c
$(MRD_BOOT)/ps2-irq.obj: src/kernel/irq.rs $(SHELL_CONFIG) $(RES_RULES)
	@mkdir -p '$(@D)'
	$(RUSTC) $(RUST_KERNEL_FLAGS) --target x86_64-unknown-uefi -C no-redzone=yes --cfg os_installed_ps2 $< -o $@
$(MRD_BOOT)/ps2.obj: src/arch/x86_64/installed/console.c $(MRD_BOOT)/ps2-target.h
$(MRD_BOOT)/ps2.obj: private CFLAGS += -Oz -include $(MRD_BOOT)/ps2-target.h
$(MRD_BOOT)/ps2-target.h: mrd-program-force
	@mkdir -p '$(@D)'
	@set -eu; export LC_ALL=C; \
	  printf '%s' "$$MRD_PS2_TARGET" | grep -zEq '^(pc|q35):[0-9a-f]{32}:[0-9a-f]{32}$$' || \
	    { echo 'invalid MRD_PS2_TARGET' >&2; exit 1; }; \
	  case "$$MRD_PS2_TARGET" in *:00000000000000000000000000000000:*|*:00000000000000000000000000000000) \
	    echo 'empty deployment identity' >&2; exit 1;; esac; \
	  tmp=$$(mktemp '$@.XXXXXXXX'); printf '#define OS_PS2_TARGET "%s"\n' "$$MRD_PS2_TARGET" > "$$tmp"; \
	  mv -fT "$$tmp" '$@'
endif
$(MRD_BOOT_C): private CFLAGS += -DOS_INSTALLED_FIRST=1
# Selection is private to these objects. Recheck when changing profiles
# in the same directory, including the return to the no-issuer build.
$(MRD_BOOT)/main.obj: private CFLAGS += $(if $(filter 1,$(INSTALLED_AUTHORITY)),-DOS_INSTALLED_AUTHORITY=1)
$(MRD_BOOT)/ipc.obj: src/kernel/ipc.rs $(SHELL_CONFIG) $(RES_RULES) mrd-program-force
	@mkdir -p '$(@D)'
	$(RUSTC) $(RUST_KERNEL_FLAGS) --target x86_64-unknown-uefi -C no-redzone=yes -C opt-level=s \
	    --cfg os_installed_init $(if $(filter 1,$(INSTALLED_AUTHORITY)),--cfg os_installed_authority) \
	    $(if $(filter 1,$(IPC_EVENTS)),--cfg os_ipc_events) \
	    $(if $(filter 1,$(IPC_WRITABLE)),--cfg os_ipc_writable) \
	    $(if $(filter 1,$(IPC_DISCOVERY)),--cfg os_ipc_discovery) \
	    $(if $(filter 1,$(IPC_RECV_WORKER)),--cfg os_ipc_recv_worker) $< -o $@
MRD_INIT_RUST := $(RUST_KERNEL_FLAGS) --target x86_64-unknown-uefi -C no-redzone=yes -C opt-level=s \
                 --cfg os_installed_init --cfg os_native_context --cfg os_native_gate --cfg os_service_tasks $(MRD_COMMAND_RUST) \
                 $(if $(filter 1,$(NATIVE_HANDLES)),--cfg os_native_handles) \
                 $(if $(filter 1,$(NATIVE_WAIT_IPC)),--cfg os_native_wait_ipc) \
                 $(if $(filter 1,$(NATIVE_STREAMS)),--cfg os_native_streams)
ifneq ($(filter 1,$(INSTALLED_HOSTNAME) $(INSTALLED_MONOTONIC) $(INSTALLED_SLEEP)),)
# Only the deployment codec and dispatcher share these options. Give
# each combination its own object so in-place profile changes are safe.
override MRD_QUERY_FLAGS := $(if $(filter 1,$(INSTALLED_HOSTNAME)),--cfg os_installed_hostname) \
    $(if $(filter 1,$(INSTALLED_MONOTONIC)),--cfg os_installed_monotonic) \
    $(if $(filter 1,$(INSTALLED_SLEEP)),--cfg os_installed_sleep)
override MRD_QUERY_ABI := $(MRD_BOOT)/$(if $(filter 1,$(INSTALLED_HOSTNAME)),hostname-)$(if $(filter 1,$(INSTALLED_MONOTONIC)),monotonic-)$(if $(filter 1,$(INSTALLED_SLEEP)),sleep-)abi.obj
MRD_BOOT_REPLACED += $(BUILD)/obj/src/kernel/native_abi.rs.obj
MRD_BOOT_SYSTEM += $(MRD_QUERY_ABI)
$(MRD_BOOT)/process.obj: private MRD_INIT_RUST += $(MRD_QUERY_FLAGS)
$(MRD_BOOT)/process.obj: $(if $(filter 1,$(INSTALLED_HOSTNAME)),src/kernel/installed_hostname.rs) \
                         $(if $(filter 1,$(INSTALLED_MONOTONIC)),src/kernel/installed_monotonic.rs)
$(MRD_QUERY_ABI): src/kernel/native_abi.rs src/kernel/native_values.rs sdk/rust/native_v1.rs $(SHELL_CONFIG) $(RES_RULES)
	@mkdir -p '$(@D)'
	$(RUSTC) $(RUST_KERNEL_FLAGS) --target x86_64-unknown-uefi -C no-redzone=yes -C opt-level=s \
	    $(MRD_QUERY_FLAGS) $< -o $@
endif
ifeq ($(INSTALLED_COMMAND_POLICY),1)
override MRD_COMMAND_POLICY_FILE := $(MRD_INSTALL)/command-ipc.v1
MRD_BOOT_SYSTEM += $(MRD_BOOT)/command-policy.obj
$(MRD_BOOT)/main.obj: private CFLAGS += -DOS_INSTALLED_COMMAND_POLICY=1
$(MRD_BOOT)/process.obj: private MRD_INIT_RUST += --cfg os_installed_command_policy
$(MRD_BOOT)/process.obj: src/kernel/installed_command_policy.rs
$(MRD_BOOT)/command-policy.obj: src/resources/installed_command_policy.rs $(RES_RULES) mrd-program-force
	@test -d '$(MRD_INSTALL)' && test ! -L '$(MRD_INSTALL)' && \
	    test "$$(stat -c %u:%a '$(MRD_INSTALL)')" = "$$(id -u):700" && \
	    test -f '$(MRD_COMMAND_POLICY_FILE)' && test ! -L '$(MRD_COMMAND_POLICY_FILE)' && \
	    test "$$(stat -c %u:%a:%h:%s '$(MRD_COMMAND_POLICY_FILE)')" = "$$(id -u):400:1:320" || \
	    { echo 'expected private deployment directory and independent read-only command-ipc.v1' >&2; exit 1; }
	@mkdir -p '$(@D)'
	MERIDIAN_COMMAND_POLICY_V1='$(abspath $(MRD_COMMAND_POLICY_FILE))' \
	$(RUSTC) $(RUST_KERNEL_FLAGS) --target x86_64-unknown-uefi -C no-redzone=yes $< -o $@
endif
$(MRD_BOOT)/process.obj: src/kernel/process.rs src/kernel/process_init.rs src/kernel/process_init_calls.rs \
                       $(if $(filter 1,$(NATIVE_STREAMS)),src/kernel/installed_session.rs) \
                       $(if $(filter 1,$(INSTALLED_COMMAND)),src/kernel/installed_command.rs) \
                       $(if $(filter 1,$(INSTALLED_COMMAND_IPC)),src/kernel/installed_command_ipc.rs src/kernel/installed_command_ipc.h) \
                       $(if $(filter 1,$(INSTALLED_COMMAND_TRACE)),src/kernel/installed_command_trace.rs) \
                       $(if $(filter 1,$(INSTALLED_OUTPUT)),src/kernel/installed_output.rs src/kernel/installed_output.h) \
                       $(if $(filter 1,$(INSTALLED_MOUNT_TRACE)),src/kernel/installed_mount_trace.rs) \
                       $(if $(filter 11,$(INSTALLED_LOGIN_FILES)$(NATIVE_STREAMS)),src/kernel/installed_login_frame.rs) \
                       src/kernel/installed_children.rs src/kernel/installed_child_io.rs src/kernel/installed_loan_wait.rs \
                       src/kernel/installed_storage_ipc.rs src/kernel/installed_authority.rs \
                       src/kernel/installed_providers.rs src/kernel/installed_supervisor.rs \
                       src/kernel/init_values.rs src/resources/installed_pins.rs $(RES_RULES) \
                       $(BUILD)/obj/src/kernel/process.rs.obj $(MRD_PROGRAM_FILES) mrd-program-force
	@mkdir -p '$(@D)'
	$(mrd_program_pins) \
	MERIDIAN_NATIVE_CLOCK='$(abspath $(BUILD)/native-clock.elf)' \
	MERIDIAN_NATIVE_PARENT='$(abspath $(BUILD)/native-parent.elf)' \
	MERIDIAN_NATIVE_CHILD='$(abspath $(BUILD)/native-child.elf)' \
	$(RUSTC) $(MRD_INIT_RUST) $(if $(filter 1,$(INSTALLED_LOGIN_FILES)),--cfg os_installed_login_files) $(if $(filter 1,$(INSTALLED_AUTHORITY)),--cfg os_installed_authority) \
	    $(if $(filter 1,$(INSTALLED_COMMAND_TRACE)),--cfg os_installed_command_trace) \
	    $(if $(filter 1,$(INSTALLED_MOUNT_TRACE)),--cfg os_installed_mount_trace) \
	    $(if $(filter 1,$(INSTALLED_MOUNT_PERIODIC_TRACE)),--cfg os_installed_mount_periodic_trace) \
	    $(if $(filter 1,$(NATIVE_WAIT_DIAG)),--cfg os_native_wait_diag) \
	    $(if $(filter 1,$(NATIVE_SESSIONS)),--cfg os_native_sessions) $< -o $@
$(MRD_BOOT)/space.obj: src/kernel/user_space.rs src/kernel/init_values.rs \
                     $(BUILD)/obj/src/kernel/user_space.rs.obj $(RES_RULES)
	@mkdir -p '$(@D)'
	$(RUSTC) $(MRD_INIT_RUST) $< -o $@
endif
endif
MRD_BOOT_HASH := $(addprefix $(BUILD)/obj/src/vendor/bearssl/,dec32be.c.obj enc32be.c.obj sha2small.c.obj notice.S.obj)
ifeq ($(INSTALLED_TRUST_RDSEED),1)
# Use the existing HAL, policy and licensed library once. The C and
# Rust consumers are already rebuilt on both profile edges.
MRD_BOOT_HASH += $(addprefix $(BUILD)/obj/src/vendor/bearssl/,hmac.c.obj hmac_drbg.c.obj) \
    $(addprefix $(BUILD)/obj/src/,arch/x86_64/entropy.c.obj kernel/random_drbg.c.obj kernel/random.rs.obj)
$(MRD_BOOT)/modules.obj: private CFLAGS += -DOS_INSTALLED_TRUST_RDSEED=1
$(MRD_BOOT)/process.obj: private MRD_INIT_RUST += --cfg os_installed_login_random
$(MRD_BOOT)/protected-console.obj: private RUST_KERNEL_FLAGS += --cfg os_installed_login_random
endif
DEPS += $(MRD_BOOT_C:.obj=.d) $(MRD_BOOT_HASH:.obj=.d)
$(MRD_BOOT)/main.obj: src/boot/installed/main.c $(VERSION_HEADER) $(if $(filter 1,$(EXT4_PROBE)),mrd-program-force)
$(MRD_BOOT)/reader.obj: src/boot/installed/reader.c $(VERSION_HEADER)
$(MRD_BOOT)/slot.obj: src/resources/installed_slot.c
$(MRD_BOOT_C): $(SHELL_CONFIG) $(RES_RULES)
$(MRD_BOOT_C):
	@mkdir -p '$(@D)'
	$(CLANG) $(ARCH_FLAGS) $(CFLAGS) -MMD -MP -MF $(@:.obj=.d) -c $< -o $@

# Keep the bare deployment codec in one codegen unit so fixed-size
# slice operations are inlined without importing hosted panic helpers.
$(MRD_BOOT_CODEC): src/resources/installed_root.rs src/resources/system_manifest.rs rust-toolchain.toml $(SHELL_CONFIG) $(RES_RULES)
	@mkdir -p '$(@D)'
	$(RUSTC) $(filter-out --emit=obj,$(RUST_KERNEL_FLAGS)) --target x86_64-unknown-uefi -C no-redzone=yes \
	    $(if $(filter 1,$(EXT4_PROBE)),--cfg mrd_system_manifest_v1 -C codegen-units=1) --crate-name meridian_installed_root $< -o $@

$(MRD_BOOT)/reader.rs.obj: src/boot/installed/reader.rs src/boot/installed/selection.rs \
                           src/kernel/installed_view.rs src/kernel/installed_io.rs src/kernel/installed_storage.rs \
                           src/kernel/installed_storage_broker.rs src/kernel/installed_storage_ipc.rs src/kernel/installed_login_files.rs \
                           src/resources/install_pe.rs $(MRD_BOOT_CODEC) $(SHELL_CONFIG) $(RES_RULES)
	$(if $(filter 1,$(EXT4_PROBE)),$(mrd_program_pins)) \
	$(RUSTC) $(RUST_KERNEL_FLAGS) --target x86_64-unknown-uefi -C no-redzone=yes \
	    $(if $(filter 1,$(EXT4_PROBE)),--cfg os_installed_selection) $(MRD_COMMAND_RUST) $(if $(filter 1,$(INSTALLED_LOGIN_FILES)),--cfg os_installed_login_files) \
	    $(if $(filter 1,$(INSTALLED_DEFAULTS)),--cfg os_installed_defaults) \
	    $(if $(filter 1,$(INSTALLED_AUTHORITY)),--cfg os_installed_authority) \
	    $(if $(filter 111,$(EXT4_PROBE)$(NATIVE_GATE)$(SERVICE_TASKS)),--cfg os_installed_broker) \
	    $(if $(filter 1,$(INSTALLED_MOUNT_TRACE)),--cfg os_installed_mount_trace) \
	    $(if $(filter 1,$(INSTALLED_MOUNT_PERIODIC_TRACE)),--cfg os_installed_mount_periodic_trace) \
	    --extern meridian_installed_root=$(MRD_BOOT_CODEC) $< -o $@

ifeq ($(EXT4_PROBE)$(NATIVE_GATE)$(SERVICE_TASKS),111)
# The files option is deployment-only, not an ordinary shell setting.
$(MRD_BOOT)/reader.obj: private CFLAGS += $(if $(filter 1,$(INSTALLED_LOGIN_FILES)),-DOS_INSTALLED_LOGIN_FILES=1)
$(MRD_BOOT)/reader.obj $(MRD_BOOT)/ext4-system.obj: mrd-program-force
# Switching the optional command profile must not reuse incompatible
# visitor buffers, reservations or maps, even in the same build directory.
$(MRD_BOOT)/scheduler.obj $(MRD_BOOT)/space.obj: mrd-program-force
ifeq ($(PROTECTED_CONSOLE),1)
$(MRD_BOOT)/main.obj: private CFLAGS += -DOS_PROTECTED_CONSOLE=1
MRD_BOOT_SYSTEM += $(MRD_BOOT)/protected-console.obj
$(MRD_BOOT)/protected-console.obj: src/kernel/protected_console.rs src/kernel/protected_console.h \
                                  src/kernel/init_values.rs src/kernel/native_stream.rs \
                                  src/resources/installed_pins.rs $(RES_RULES) $(MRD_PROGRAM_FILES) mrd-program-force
	@mkdir -p '$(@D)'
	$(mrd_program_pins) \
	$(RUSTC) $(RUST_KERNEL_FLAGS) --target x86_64-unknown-uefi -C no-redzone=yes -C opt-level=s $< -o $@
endif
endif

# Separate, private owner library: build only, no activation data or
# provider is linked into the deployment template by this target.
.PHONY: installed-login-owner
ifeq ($(INSTALLED_LOGIN_FILES)$(PROTECTED_CONSOLE),11)
$(MRD_BOOT)/protected-console.obj: private RUST_KERNEL_FLAGS += --cfg os_installed_login_files
installed-login-owner: $(MRD_LOGIN_LIB)/liblogin_owner.rlib
$(MRD_LOGIN_LIB)/liblogin_owner.rlib: $(PASS_SRC)/resident_v1.rs $(PASS_SRC)/custody_v1.rs \
    $(if $(filter 1,$(INSTALLED_LOGIN_WORKER)),$(PASS_SRC)/verifier_v1.rs $(PASS_SRC)/session_v1.rs $(PASS_SRC)/runtime_v1.rs) \
    src/kernel/init_values.rs src/kernel/installed_authority.h src/kernel/installed_session.h \
    src/kernel/protected_console.h $(MRD_LOGIN_LIB)/liblogin_password.rlib $(MRD_BOOT_CODEC) $(RES_RULES)
	$(RUSTC) $(MRD_LOGIN_RUST) --crate-name login_owner \
	    --extern meridian_installed_root=$(MRD_BOOT_CODEC) \
	    --extern first_account=$(MRD_LOGIN_LIB)/libfirst_account.rlib \
	    --extern logind=$(MRD_LOGIN_LIB)/liblogind.rlib \
	    --extern login_password=$(MRD_LOGIN_LIB)/liblogin_password.rlib \
	    -L dependency=$(MRD_LOGIN_LIB) "$<" -o "$@"
else
installed-login-owner:
	@echo 'installed-login-owner requires INSTALLED_LOGIN_FILES=1 and PROTECTED_CONSOLE=1' >&2; exit 1
endif

ifeq ($(INSTALLED_LOGIN_WORKER),1)
# Include the actual verifier, scheduler reservation and console rendezvous
# only in this explicit deployment. No registration or approval is implied.
$(MRD_BOOT)/scheduler.obj $(MRD_BOOT)/main.obj: private CFLAGS += -DOS_INSTALLED_VERIFIER=1
$(MRD_BOOT)/process.obj $(MRD_BOOT)/space.obj: private MRD_INIT_RUST += --cfg os_installed_verifier
$(MRD_BOOT)/protected-console.obj: private RUST_KERNEL_FLAGS += --cfg os_installed_verifier
$(MRD_BOOT)/process.obj: src/kernel/installed_login_open.rs src/kernel/installed_login_runtime.rs
$(MRD_BOOT)/space.obj: src/kernel/native_stream_io.rs
MRD_BOOT_SYSTEM += $(addprefix $(MRD_LOGIN_LIB)/,liblogin_owner.rlib liblogin_password.rlib liblogind.rlib libfirst_account.rlib)
endif

# Only the template replaces the maintenance entry. Link the existing
# SHA-256 implementation and notice once, with or without RNG.
MRD_BOOT_OBJS := $(filter-out $(MRD_BOOT_REPLACED),$(OBJECTS)) \
    $(MRD_BOOT_C) $(MRD_BOOT_SYSTEM) $(MRD_BOOT)/reader.rs.obj $(MRD_BOOT_CODEC) $(filter-out $(OBJECTS),$(MRD_BOOT_HASH))
$(MRD_INSTALL)/kernel.base: private override OBJECTS := $(MRD_BOOT_OBJS)
$(MRD_INSTALL)/kernel.base: $(MRD_BOOT_OBJS) $(SHELL_CONFIG) $(RES_RULES)
	$(call mrd_link_kernel,$(MRD_INSTALL),/include:os_installed_root_slot_v1)
else
.PHONY: $(MRD_INSTALL)/kernel.base
$(MRD_INSTALL)/kernel.base:
	@echo 'installed-root-base requires EARLY_ELF=1 EARLY_RUN=0' >&2; exit 1
endif

# rustc also records absolute source names in host library metadata.
# Remap both sides of these offline links only. The existing configuration
# stamp tracks both edges of REPRODUCIBLE, including standalone tool builds.
override MRD_TOOL_MAP := $(if $(filter 1,$(REPRODUCIBLE)),--remap-path-prefix "$$(pwd -P)=/MeridianOS")
$(MRD_INSTALL)/libmeridian_installed_root.rlib: src/resources/installed_root.rs src/resources/system_manifest.rs \
                                              rust-toolchain.toml $(SHELL_CONFIG) $(RES_RULES)
	@mkdir -p '$(@D)'
	$(RUSTC) $(MRD_TOOL_MAP) --edition=2021 --crate-type=rlib --crate-name meridian_installed_root \
	    --cfg mrd_system_manifest_v1 -D warnings $< -o $@

$(MRD_INSTALL)/mrd-installed-root: src/resources/install_bundle.rs src/resources/install_pe.rs \
                                   src/resources/system_package.rs \
                                   $(MRD_INSTALL)/libmeridian_installed_root.rlib $(RES_RULES)
	$(RUSTC) $(MRD_TOOL_MAP) --edition=2021 -D warnings --extern meridian_installed_root=$(MRD_INSTALL)/libmeridian_installed_root.rlib $< -o $@

# This opt-in only extends the Linux host receiver. Do not build this
# second reader into a kernel, the maintenance tools or a generic envelope.
INSTALLED_ROOT_IMAGE ?= 0
INSTALLED_ROOT_DIRS ?= 0
ifeq ($(INSTALLED_ROOT_DIRS),1)
ifneq ($(INSTALLED_ROOT_IMAGE),1)
$(error INSTALLED_ROOT_DIRS=1 requires INSTALLED_ROOT_IMAGE=1)
endif
else ifneq ($(INSTALLED_ROOT_DIRS),0)
$(error INSTALLED_ROOT_DIRS must be 0 or 1)
endif
override MRD_ROOT_IMAGE_DEPS :=
override MRD_ROOT_IMAGE_RUST :=
ifeq ($(INSTALLED_ROOT_IMAGE),1)
# Keep the ordinary, login and optional target directory profiles
# separate even across switches in the same build directory.
override MRD_SAMPLE_RUST := $(if $(filter 1,$(INSTALLED_LOGIN_FILES)),--cfg mrd_offline_login)
override MRD_DIRS_RUST := $(if $(filter 1,$(INSTALLED_ROOT_DIRS)),--cfg mrd_offline_dirs)
override MRD_ROOT_LIB := $(MRD_INSTALL)/libmeridian_root_probe$(if $(MRD_SAMPLE_RUST),_login)$(if $(MRD_DIRS_RUST),_dirs).rlib
override MRD_GPT_LIB := $(MRD_INSTALL)/libmeridian_gpt_probe.rlib
override MRD_ROOT_IMAGE_DEPS := $(MRD_ROOT_LIB) $(MRD_GPT_LIB) src/resources/root_image.rs src/resources/uefi_image.rs
override MRD_ROOT_IMAGE_RUST := --cfg mrd_offline_root $(MRD_SAMPLE_RUST) $(MRD_DIRS_RUST) --extern meridian_root_probe=$(MRD_ROOT_LIB) \
                               --extern meridian_gpt_probe=$(MRD_GPT_LIB)
$(MRD_GPT_LIB): src/kernel/partuuid.rs src/resources/gpt_readback.rs rust-toolchain.toml $(SHELL_CONFIG) $(RES_RULES)
	@mkdir -p '$(@D)'
	$(RUSTC) $(MRD_TOOL_MAP) --edition=2021 --crate-type=rlib --crate-name meridian_gpt_probe \
	    --cfg mrd_offline_root -D warnings $< -o $@
$(MRD_ROOT_LIB): src/kernel/ext4_probe.rs src/kernel/vfs_read_abi.rs src/kernel/installed_io.rs \
                 src/resources/root_readback.rs rust-toolchain.toml $(SHELL_CONFIG) $(RES_RULES)
	@mkdir -p '$(@D)'
	$(RUSTC) $(MRD_TOOL_MAP) --edition=2021 --crate-type=rlib --crate-name meridian_root_probe \
	    --cfg mrd_offline_root $(MRD_SAMPLE_RUST) $(MRD_DIRS_RUST) -D warnings $< -o $@
else ifneq ($(INSTALLED_ROOT_IMAGE),0)
$(error INSTALLED_ROOT_IMAGE must be 0 or 1)
endif

# Build GPT-only templates in a fresh private directory, from the very
# kernel whose zero-slot digest is pinned in this recipe. The receiver never runs
# NASM/Python, reopens a kernel by name, or accepts external boot code.
INSTALLED_DUAL_IMAGE ?= 0
override mrd_gpt_boot :=
ifeq ($(INSTALLED_DUAL_IMAGE),1)
ifneq ($(INSTALLED_ROOT_IMAGE),1)
$(error INSTALLED_DUAL_IMAGE=1 requires INSTALLED_ROOT_IMAGE=1)
endif
override MRD_ROOT_IMAGE_DEPS += src/resources/legacy_image.rs $(TOOLS)/scripts/bios_image.py \
    src/boot/bios/mbr.asm src/boot/bios/stage2.asm src/boot/bios/gpt.inc
override MRD_ROOT_IMAGE_RUST += --cfg mrd_offline_dual
override mrd_gpt_boot = src=$$(pwd -P)/src/boot/bios; \
    dir=$$(mktemp -d '$(MRD_INSTALL)/.gpt.XXXXXXXX'); trap 'rm -rf -- "$$dir"' EXIT; \
    $(PYTHON) -B '$(TOOLS)/scripts/bios_image.py' layout '$(MRD_INSTALL)/kernel.base' "$$dir/bios-kernel.inc"; \
    (cd "$$dir" && $(NASM) -DBOOT_GPT=1 -f bin -Wall -Werror -I"$$src/" "$$src/mbr.asm" -o mbr.bin && \
        $(NASM) -DBOOT_GPT=1 -f bin -Wall -Werror -I"$$src/" "$$src/stage2.asm" -o stage2.bin); \
    digest=$$(sha256sum < '$(MRD_INSTALL)/kernel.base'); test "$${digest%% *}" = "$$MERIDIAN_DEPLOYED_KERNEL_SHA256"; \
    MERIDIAN_GPT_BOOT=$$(cd "$$dir" && pwd -P); export MERIDIAN_GPT_BOOT;
else ifneq ($(INSTALLED_DUAL_IMAGE),0)
$(error INSTALLED_DUAL_IMAGE must be 0 or 1)
endif

# A build-specific, strict counterpart to the generic envelope tool.
# Keep the offline codec unchanged; no candidate path supplies a build pin.
ifeq ($(EARLY_ELF)$(EARLY_RUN)$(EXT4_PROBE)$(SHELL_LOCALE),1011)
installed-root-programs: $(MRD_INSTALL)/mrd-installed-programs
$(MRD_INSTALL)/libmeridian_elf.rlib: src/arch/x86_64/early_elf.rs src/kernel/early_plan.rs \
                                     rust-toolchain.toml $(SHELL_CONFIG) $(RES_RULES)
	@mkdir -p '$(@D)'
	$(RUSTC) $(MRD_TOOL_MAP) --edition=2021 --crate-type=rlib --crate-name meridian_elf \
	    --cfg mrd_pinned_programs -D warnings $< -o $@

$(MRD_INSTALL)/mrd-installed-programs: src/resources/install_bundle.rs src/resources/install_pe.rs \
        src/resources/system_package.rs src/resources/installed_pins.rs $(RES_RULES) $(MRD_ROOT_IMAGE_DEPS) \
        $(MRD_INSTALL)/libmeridian_installed_root.rlib $(MRD_INSTALL)/libmeridian_elf.rlib \
        $(MRD_INSTALL)/kernel.base $(EARLY_IMAGE) $(VERSION_HEADER) $(MRD_PROGRAM_FILES) \
        src/resources/defaults.conf LICENSE $(RES_FILE) mrd-program-force
	$(mrd_program_pins) \
	$(call mrd_pin,KERNEL,$(MRD_INSTALL)/kernel.base) \
	$(mrd_gpt_boot) \
	$(call mrd_pin,EARLY,$(EARLY_IMAGE)) \
	$(call mrd_pin,DEFAULTS,src/resources/defaults.conf) \
	$(call mrd_pin,LICENSE,LICENSE) \
	$(call mrd_pin,TTY,$(RES_FILE)) \
	version=$$(cut -d '"' -f2 < '$(VERSION_HEADER)'); export MERIDIAN_DEPLOYED_VERSION="$$version"; \
	$(RUSTC) $(MRD_TOOL_MAP) --edition=2021 -D warnings --cfg mrd_pinned_programs $(MRD_COMMAND_RUST) $(MRD_ROOT_IMAGE_RUST) \
	    --extern meridian_installed_root=$(MRD_INSTALL)/libmeridian_installed_root.rlib \
	    --extern meridian_elf=$(MRD_INSTALL)/libmeridian_elf.rlib $< -o $@
else
installed-root-programs:
	@echo 'installed-root-programs requires EARLY_ELF=1 EARLY_RUN=0 EXT4_PROBE=1 SHELL_LOCALE=1' >&2; exit 1
endif

# D-029 test CD, never an input to the installer or the two Live targets.
# The independent receipt is data, not Make expressions or shell syntax.
ifneq ($(filter installed-root-iso,$(MAKECMDGOALS)),)
ifneq ($(MAKECMDGOALS):$(value BUILD),installed-root-iso:build)
$(error invoke installed-root-iso alone with BUILD=build)
endif
ifneq ($(origin MRD_SEALED_BYTES):$(origin MRD_SEALED_SHA256),environment:environment)
$(error pass MRD_SEALED_BYTES and MRD_SEALED_SHA256 in the environment before make)
endif
override export MRD_SEALED_BYTES := $(value MRD_SEALED_BYTES)
override export MRD_SEALED_SHA256 := $(value MRD_SEALED_SHA256)
ifneq ($(shell for d in build build/installed-root build/installed-root/received; do \
    test ! -L "$$d" && test -d "$$d" || echo invalid; done),)
$(error expected an unlinked build/installed-root/received directory)
endif
endif

# Use the same verified bytes for the BIOS copy table, optical payload
# and EFI fallback file. Work inside a fresh directory so no stale NASM
# include or old media file can be selected. Only two boot images go in.
# Read back both physical extents from the catalog. xorriso may patch
# only bytes [8,64) of the BIOS shim, including its own LBA at byte 12.
.PHONY: installed-root-iso
installed-root-iso: $(TOOLS)/scripts/bios_image.py $(MRD_INSTALL)/mrd-installed-root src/boot/bios/mbr.asm src/boot/bios/stage2.asm
	@set -euf; export LC_ALL=C; umask 077; \
	  base=build/installed-root; in=$$base/received; \
	  test "$$(stat -c '%a:%u' "$$in")" = "700:$$(id -u)" || \
	    { echo 'installed-root-iso: private receiver directory required' >&2; exit 1; }; \
	  (cd "$$in"; ../mrd-installed-root verify "$$MRD_SEALED_BYTES" "$$MRD_SEALED_SHA256"); \
	  out=$$base/deployment-$$MRD_SEALED_SHA256.iso; \
	  test ! -e "$$out" && test ! -L "$$out" || \
	    { echo 'installed-root-iso: destination exists' >&2; exit 1; }; \
	  dir=$$(mktemp -d "$$base/.iso.XXXXXXXX"); trap 'rm -rf -- "$$dir"' EXIT; \
	  pe=$$dir/kernel.sealed; cdimg=$$dir/root/bios-cd.img; esp=$$dir/root/esp.img; \
	  mkdir "$$dir/root"; cp "$$in/kernel.sealed" "$$pe"; \
	  digest=$$(sha256sum < "$$pe"); test "$${digest%% *}" = "$$MRD_SEALED_SHA256"; \
	  $(PYTHON) -B '$<' layout "$$pe" "$$dir/bios-kernel.inc"; \
	  src=$$PWD/src/boot/bios; (cd "$$dir"; \
	    $(NASM) -DBOOT_CD=1 -f bin -Wall -Werror "$$src/mbr.asm" -o shim; \
	    $(NASM) -DBOOT_CD=1 -f bin -Wall -Werror "$$src/stage2.asm" -o stage2); \
	  test "$$(stat -c %s "$$dir/shim")" = 2048; test "$$(stat -c %s "$$dir/stage2")" = 16384; \
	  cat "$$dir/shim" "$$dir/stage2" "$$pe" > "$$cdimg"; truncate -s %2048 "$$cdimg"; \
	  mkfs.vfat --invariant -F 16 -s 1 -C "$$esp" 16384; \
	  mmd -i "$$esp" ::/EFI ::/EFI/BOOT; mcopy -i "$$esp" "$$pe" ::/EFI/BOOT/BOOTX64.EFI; \
	  $(XORRISO) -no_rc -as mkisofs -iso-level 3 $(if $(REPRO_ISO_DATE),--set_all_file_dates $(REPRO_ISO_DATE)) \
	    -full-iso9660-filenames -volid MRD_DEPLOY \
	    -b bios-cd.img -no-emul-boot -boot-load-size 4 -boot-info-table \
	    -eltorito-alt-boot -e esp.img -no-emul-boot -boot-load-size 32768 \
	    -o "$$dir/test.iso" "$$dir/root"; \
	  $(XORRISO) -no_rc -indev "$$dir/test.iso" -report_el_torito plain > "$$dir/catalog"; \
	  cat "$$dir/catalog"; \
	  lbas=$$(awk '/^El Torito boot img :/ { n++; if ($$8 != "y" || $$9 != "none" || $$13 !~ /^[1-9][0-9]*$$/) exit 1; \
	    if ($$6 == 1 && $$7 == "BIOS" && $$12 == 4) b=$$13; \
	    if ($$6 == 2 && $$7 == "UEFI" && $$12 == 32768) e=$$13 } \
	    END { if (n != 2 || !b || !e) exit 1; print b,e }' "$$dir/catalog"); \
	  set -- $$lbas; blocks=$$(( $$(stat -c %s "$$cdimg") / 2048 )); \
	  test "$$2" -ge "$$(($$1 + blocks))"; \
	  dd status=none if="$$dir/test.iso" of="$$dir/bios" bs=2048 skip="$$1" count="$$blocks"; \
	  test "$$(od -An -tu4 --endian=little -j12 -N4 "$$dir/bios")" -eq "$$1"; \
	  cmp -n 8 "$$cdimg" "$$dir/bios"; cmp -i 64 "$$cdimg" "$$dir/bios"; \
	  dd status=none if="$$dir/test.iso" of="$$dir/fat" bs=2048 skip="$$2" count=8192; \
	  cmp "$$esp" "$$dir/fat"; mcopy -i "$$dir/fat" ::/EFI/BOOT/BOOTX64.EFI "$$dir/efi"; \
	  cmp "$$pe" "$$dir/efi"; chmod 0444 "$$dir/test.iso"; \
	  ln -T "$$dir/test.iso" "$$out"; sha256sum "$$out"

.PHONY: live-resources mrd-resource-force
ifeq ($(SHELL_LOCALE),1)
live-resources: $(RES_FILE)
	@test -f '$(RES_FILE)' && test ! -L '$(RES_FILE)'
	$(RES_TOOL) check < '$(RES_FILE)'
else
live-resources:
	@echo 'live-resources requires SHELL_LOCALE=1' >&2; exit 1
endif

$(RES)/catalog.o: src/resources/catalog.c src/resources/types.h src/boot/cksum.h src/kernel/locale_catalog.h \
                  src/kernel/shell_glyphs.h include/os/shell_modules.h $(SHELL_CONFIG) $(RES_RULES)
	@mkdir -p '$(@D)'
	$(HOST_CC) -std=c17 $(SHELL_FLAGS) -Iinclude -Wall -Wextra -Werror -c $< -o $@

$(RES)/libmeridian_manifest.rlib: src/resources/manifest.rs rust-toolchain.toml $(RES_RULES)
	@mkdir -p '$(@D)'
	$(RUSTC) --edition=2021 --crate-type=rlib --crate-name meridian_manifest -D warnings $< -o $@

$(RES_TOOL): src/resources/bundle.rs src/resources/profile.rs $(RES)/catalog.o $(RES)/libmeridian_manifest.rlib $(RES_RULES)
	$(RUSTC) --edition=2021 -D warnings --extern meridian_manifest=$(RES)/libmeridian_manifest.rlib \
	  -C link-arg=$(RES)/catalog.o $< -o $@

$(RES_FILE): $(RES_TOOL)
	@set -eu; tmp=$$(mktemp '$@.XXXXXXXX'); trap 'rm -f "$$tmp"' EXIT; \
	  $(RES_TOOL) pack > "$$tmp"; $(RES_TOOL) check < "$$tmp"; \
	  chmod 0444 "$$tmp"; mv -f "$$tmp" '$@'

# Compare on each invocation: changing a resource option in the same BUILD
# directory must not leave stale objects, and cached .inc files are not inputs.
$(LIVE)/resource-mode: mrd-resource-force
	@mkdir -p '$(@D)'
	@set -eu; tmp=$$(mktemp '$@.XXXXXXXX'); trap 'rm -f "$$tmp"' EXIT; \
	  printf '%s\n' '$(LIVE_RESOURCES)$(if $(filter 1,$(LIVE_RESOURCE_READ)),+read)' > "$$tmp"; \
	  if ! cmp -s "$$tmp" '$@'; then mv -f "$$tmp" '$@'; fi
$(LIVE_EFI): $(LIVE)/resource-mode

mrd_verify_fat = :
mrd_verify_cd = :
mrd_copy_dir = :
mrd_copy_fat = :
ifeq ($(LIVE_RESOURCES),1)
ifneq ($(SHELL_LOCALE),1)
$(error LIVE_RESOURCES=1 requires SHELL_LOCALE=1)
endif
$(RES)/mrd_header_v1.inc: private RESOURCE_KIND := header
$(RES)/mrd_font_v1.inc: private RESOURCE_KIND := font
$(RES)/mrd_locale_v1.inc: private RESOURCE_KIND := locale
$(RES)/mrd_header_v1.inc $(RES)/mrd_font_v1.inc $(RES)/mrd_locale_v1.inc: $(RES_FILE) mrd-resource-force | live-resources
	@set -eu; tmp=$$(mktemp '$@.XXXXXXXX'); trap 'rm -f "$$tmp"' EXIT; \
	  $(RES_TOOL) $(RESOURCE_KIND) < '$(RES_FILE)' > "$$tmp"; \
	  if test -L '$@' || ! cmp -s "$$tmp" '$@'; then mv -f "$$tmp" '$@'; fi

MRD_BOUNCE := 0x10000
MRD_ASM = -DMRD_LIVE_BOUNCE=$(MRD_BOUNCE) -DMRD_DATA_BYTES=$$(wc -c < '$(RES_FILE)')
MRD_CFLAGS := -DOS_LIVE_RESOURCE_PRELOAD_V1=1 -DMRD_LIVE_BOUNCE=$(MRD_BOUNCE)
$(CD_STAGE2) $(USB_STAGE2): src/boot/bios/live_data.inc $(RES_FILE) $(RES_RULES) | live-resources
$(LIVE)/resource-data.obj: src/resources/live.c $(RES)/mrd_header_v1.inc \
                           $(RES)/mrd_font_v1.inc $(RES)/mrd_locale_v1.inc $(RES_RULES) $(SHELL_CONFIG)
	@mkdir -p '$(@D)'
	$(CLANG) -I$(RES) $(ARCH_FLAGS) $(CFLAGS) -Oz -DOS_LIVE_RESOURCE_TABLES_V1=1 \
	  -MMD -MP -MF $(@:.obj=.d) -c $< -o $@
# Fit page-backed RAMFS plus system language in the fixed BIOS Live budget.
# Only the Live locale front end changes; the embedded ordinary PE does not.
ifeq ($(RAMFS_PAGES)$(CONFIG_LANGUAGE),11)
$(LIVE)/resource-kernel-locale.obj: private CFLAGS += -Oz
endif
$(LIVE)/resource-kernel-%.obj: src/kernel/%.c $(RES_RULES) $(SHELL_CONFIG)
	@mkdir -p '$(@D)'
	$(CLANG) $(ARCH_FLAGS) $(CFLAGS) $(MRD_CFLAGS) -MMD -MP -MF $(@:.obj=.d) -c $< -o $@
$(LIVE)/resource-boot-%.obj: src/boot/%.c $(RES_RULES) $(SHELL_CONFIG)
	@mkdir -p '$(@D)'
	$(CLANG) $(ARCH_FLAGS) $(CFLAGS) $(MRD_CFLAGS) -MMD -MP -MF $(@:.obj=.d) -c $< -o $@
DEPS += $(addprefix $(LIVE)/resource-,data.d kernel-text.d kernel-locale.d boot-uefi.d boot-bios.d)
LIVE_OBJECTS := $(subst $(BUILD)/obj/src/kernel/text.c.obj,$(LIVE)/resource-kernel-text.obj,$(LIVE_OBJECTS))
LIVE_OBJECTS := $(subst $(BUILD)/obj/src/kernel/locale.c.obj,$(LIVE)/resource-kernel-locale.obj,$(LIVE_OBJECTS))
LIVE_OBJECTS := $(subst $(BUILD)/obj/src/boot/uefi.c.obj,$(LIVE)/resource-boot-uefi.obj,$(LIVE_OBJECTS))
LIVE_OBJECTS := $(subst $(BUILD)/obj/src/boot/bios.c.obj,$(LIVE)/resource-boot-bios.obj,$(LIVE_OBJECTS))
LIVE_OBJECTS += $(LIVE)/resource-data.obj

# Rebuild the reader when toggling this option in place. Only replace the
# two Live Shell objects; preserve the Live storage help flags if selected.
$(LIVE)/resource-data.obj: $(LIVE)/resource-mode
ifeq ($(LIVE_RESOURCE_READ),1)
MRD_SHELL := $(LIVE)/resource-kernel-shell.obj $(LIVE)/resource-kernel-shell_file_commands.obj
$(LIVE)/resource-data.obj $(MRD_SHELL): private CFLAGS += -DOS_LIVE_RESOURCE_READ_V1=1
$(MRD_SHELL): private CFLAGS += -Oz $(LIVE_STORAGE_DIAG_FLAGS)
DEPS += $(MRD_SHELL:.obj=.d)
LIVE_OBJECTS := $(subst $(LIVE)/disk-diag-shell.obj,$(LIVE)/resource-kernel-shell.obj,$(LIVE_OBJECTS))
LIVE_OBJECTS := $(subst $(BUILD)/obj/src/kernel/shell.c.obj,$(LIVE)/resource-kernel-shell.obj,$(LIVE_OBJECTS))
LIVE_OBJECTS := $(subst $(BUILD)/obj/src/kernel/shell_file_commands.c.obj,$(LIVE)/resource-kernel-shell_file_commands.obj,$(LIVE_OBJECTS))
endif

# Place data first so the limited BIOS reader uses only fixed sectors in
# this build's own ESP. Reject unexpected extents instead of guessing them.
mrd_verify_fat = $(RES_TOOL) fat$(2) < "$(1)"
mrd_verify_cd = awk -v n=$$(($$(wc -c < "$$dir/root/bios-cd.img") / 2048)) \
  '/^El Torito boot img :/ && $$6 == 1 { b=$$13 } \
   /^El Torito boot img :/ && $$6 == 2 { e=$$13 } \
   END { exit !(b > 0 && e == b + n) }' "$$dir/catalog"
$(ISO) $(USB): $(RES_FILE) LICENSE src/resources/resources.mk | live-resources
mrd_copy_dir = mkdir -p "$(1)/MERIDIAN"; \
  cp '$(RES_FILE)' "$(1)/MERIDIAN/MERIDIAN.RSC"; cp LICENSE "$(1)/MERIDIAN/LICENSE.TXT"; \
  $(RES_TOOL) check < "$(1)/MERIDIAN/MERIDIAN.RSC"; cmp LICENSE "$(1)/MERIDIAN/LICENSE.TXT"
mrd_copy_fat = mmd -i "$(1)" ::/MERIDIAN; \
  mcopy -i "$(1)" '$(RES_FILE)' ::/MERIDIAN/MERIDIAN.RSC; \
  mcopy -i "$(1)" LICENSE ::/MERIDIAN/LICENSE.TXT; \
  mcopy -i "$(1)" ::/MERIDIAN/MERIDIAN.RSC "$$dir/mrd-check"; \
  mcopy -i "$(1)" ::/MERIDIAN/LICENSE.TXT "$$dir/mrd-license"; \
  $(RES_TOOL) check < "$$dir/mrd-check"; cmp LICENSE "$$dir/mrd-license"
else ifneq ($(LIVE_RESOURCES),0)
$(error LIVE_RESOURCES must be 0 or 1)
endif

# One list for the preview and the optional staging tree. Only these fixed
# relative names become host operands, never absolute paths read from a TSV.
override mrd_layout_files = \
  $(call $(1),src/resources/defaults.conf,etc/meridian/defaults.conf,0644,defaults); \
  $(call $(1),$(2),usr/share/meridian/MERIDIAN.RSC,0444,tty); \
  $(call $(1),LICENSE,usr/share/meridian/LICENSE,0444,license)
mrd_layout_file = file='$(1)'; $(call mrd_layout_row,$(2),$(3),$(4))
mrd_layout_row = test ! -L "$$file" && test -f "$$file" && test -s "$$file" || \
    { echo "root-layout: expected a regular, nonempty $$file" >&2; exit 1; }; \
  bytes=$$(wc -c < "$$file"); digest=$$(sha256sum < "$$file"); \
  printf 'file\t/%s\t%s\t0\t0\t%s\t%s\t%s\n' '$(1)' '$(2)' '$(3)' "$$bytes" "$${digest%% *}"

define mrd_layout_marker
printf '# Meridian OS\troot-layout-preview\t%s\n' "$$version"
endef

define mrd_layout_header
$(mrd_layout_marker); \
  printf 'kind\tpath\tmode\tuid\tgid\trole\tbytes\tsha256\n'; \
  printf 'dir\t%s\t0755\t0\t0\tsystem\t-\t-\n' / /bin /sbin /lib /boot /etc /etc/meridian \
    /usr /usr/bin /usr/sbin /usr/lib /usr/share /usr/share/meridian /var /mnt /media /opt; \
  printf 'dir\t/root\t0700\t0\t0\tprivate\t-\t-\n'; \
  printf 'dir\t/home\t0755\t0\t0\thome-choice\t-\t-\n'; \
  printf 'dir\t/boot/efi\t0700\t0\t0\tesp\t-\t-\n'; \
  printf 'dir\t%s\t0755\t0\t0\tvirtual\t-\t-\n' /dev /proc /sys; \
  printf 'dir\t/run\t0755\t0\t0\tvolatile\t-\t-\n'; \
  printf 'dir\t/tmp\t1777\t0\t0\ttemporary\t-\t-\n'
endef

.PHONY: root-layout
root-layout: live-resources $(VERSION_HEADER) LICENSE src/resources/defaults.conf
	@set -eu; export LC_ALL=C; \
	  version=$$(cut -d '"' -f2 < '$(VERSION_HEADER)'); \
	  report='$(BUILD)/root-layout.tsv'; tmp=$$(mktemp "$$report.XXXXXXXX"); \
	  trap 'rm -f "$$tmp"' EXIT; \
	  { $(mrd_layout_header); \
	    $(call mrd_layout_files,mrd_layout_file,$(RES_FILE)); \
	  } > "$$tmp"; \
	  chmod 0444 "$$tmp"; mv -fT "$$tmp" "$$report"

# A fresh producer avoids stale .o, .cfg, tool or report inputs. Keep the
# sub-make indirect: a dry run must not execute the directory transaction.
# Pass exported options, not command-line overrides of internal output paths.
# REPRODUCIBLE applies to boot media, not this host-side resource build.
mrd_stage_make = $(MAKE) --no-print-directory -s -j1
mrd_stage_file = case '/$(2)/' in *//*|*/./*|*/../*) echo 'root-stage: unsafe name' >&2; exit 1;; esac; \
  file="$$out/root/$(2)"; install -D -m $(3) -- "$(1)" "$$file"; \
  test "$$(stat -c '0%a:%h' "$$file")" = '$(3):1'; cmp -- "$(1)" "$$file"; \
  $(if $(filter tty,$(4)),"$$work/live-resources/mrd-resource" check < "$$file";) \
  $(call mrd_layout_row,$(2),$(3),$(4))
mrd_inventory = find -P "$(1)" -xdev -printf '%D %y %m %U %G %n %P\0' > "$$tmp/list"; \
  sort -z "$$tmp/list" > "$$tmp/$(2)"

.PHONY: root-stage
root-stage:
	@set -eu; export LC_ALL=C; umask 077; \
	  base=build/root-stage; \
	  test ! -L build && test ! -L "$$base" || { echo 'root-stage: linked output directory' >&2; exit 1; }; \
	  mkdir -p "$$base"; tmp=$$(mktemp -d "$$base/.new.XXXXXXXX"); \
	  trap 'rm -rf -- "$$tmp"' EXIT; \
	  work=$$tmp/input; out=$$tmp/output; mkdir -m 0700 "$$out"; \
	  MAKEFLAGS= MFLAGS= $(mrd_stage_make) BUILD="$$work" REPRODUCIBLE=0 root-layout; \
	  report=$$out/root-layout.tsv; mv -T "$$work/root-layout.tsv" "$$report"; \
	  { $(call mrd_layout_files,mrd_stage_file,$$work/live-resources/MERIDIAN.RSC); } > "$$tmp/copied"; \
	  bad=$$(find -P "$$out/root" -type d ! -perm 0755 -printf x -quit); test -z "$$bad"; \
	  grep '^file[[:space:]]' "$$report" > "$$tmp/expected"; cmp "$$tmp/expected" "$$tmp/copied"; \
	  key=$$(sha256sum < "$$report"); key=$${key%% *}; \
	  printf '%s' "$$key" | grep -zEq '^[0-9a-f]{64}$$'; dest=$$base/$$key; \
	  mv -nT --no-copy "$$out" "$$dest"; \
	  test ! -L "$$dest" && test -d "$$dest" || { echo 'root-stage: invalid destination' >&2; exit 1; }; \
	  if test -d "$$out"; then \
	    $(call mrd_inventory,$$out,new); $(call mrd_inventory,$$dest,old); \
	    cmp -s "$$tmp/new" "$$tmp/old" && diff -qr --no-dereference "$$out" "$$dest" || \
	      { echo 'root-stage: existing tree differs, not replaced' >&2; exit 1; }; \
	  fi; \
	  echo "root-stage: $$dest"

# Detached receipt: the caller supplies the previously reviewed version
# and digest. Reconstruct canonical TSV bytes from fixed names, never from
# paths in the receipt. Check the reviewed size before hashing each body.
mrd_receipt_file = file="$$out/root/$(2)"; \
  test "$$(stat -c '0%a' "$$file")" = '$(3)' || \
    { echo 'root-stage-check: wrong mode for $(2)' >&2; exit 1; }; \
  size=$$(stat -c %s "$$file"); \
  grep -Fq -- "$$(printf '\t%s\t%s\t' '$(4)' "$$size")" "$$report" || \
    { echo 'root-stage-check: wrong size for $(2)' >&2; exit 1; }; \
  row=$$(set -eu; $(call mrd_layout_row,$(2),$(3),$(4))); \
  grep -Fxq -- "$$row" "$$report" || \
    { echo 'root-stage-check: file differs: $(2)' >&2; exit 1; }; \
  printf '%s\n' "$$row"

# The four mandatory regular files imply exactly six parent directories
# within the wrapper. No valid path descends below depth five. The fixed
# preview, even with a 48-byte version and 20-digit sizes, fits in 4 KiB.
.PHONY: root-stage-check
root-stage-check:
	@set -euf; export LC_ALL=C; \
	  version="$$VERSION"; pattern='$(mrd_version_pattern)'; $(mrd_check_version); \
	  key="$$ROOT_STAGE_SHA256"; \
	  printf '%s' "$$key" | grep -zEq '^[0-9a-f]{64}$$' || \
	    { echo 'root-stage-check: expected independent ROOT_STAGE_SHA256' >&2; exit 1; }; \
	  out="build/root-stage/$$key"; report="$$out/root-layout.tsv"; \
	  for dir in build build/root-stage "$$out"; do \
	    test ! -L "$$dir" && test -d "$$dir" || \
	      { echo 'root-stage-check: missing or linked directory' >&2; exit 1; }; \
	  done; \
	  test "$$(stat -c %a "$$out")" = 700 || \
	    { echo 'root-stage-check: private directory expected' >&2; exit 1; }; \
	  owner=$$(stat -c '%d:%u:%g' "$$out"); \
	  items=$$(find -P "$$out" -xdev -mindepth 1 -maxdepth 5 \
	    \( -type d -perm 0755 -o -type f -links 1 \) -printf '%D:%U:%G ' -o -printf '! ' -quit); \
	  required=; for n in 1 2 3 4 5 6 7 8 9 10; do required="$$required$$owner "; done; \
	  test "$$items" = "$$required" || \
	    { echo 'root-stage-check: unexpected entries, type, mode, links or ownership' >&2; exit 1; }; \
	  test -f "$$report" && test "$$(stat -c %a "$$report")" = 444 && \
	    test "$$(stat -c %s "$$report")" -le 4096 || \
	    { echo 'root-stage-check: invalid preview' >&2; exit 1; }; \
	  actual=$$(sha256sum < "$$report"); test "$${actual%% *}" = "$$key" || \
	    { echo 'root-stage-check: preview digest mismatch' >&2; exit 1; }; \
	  IFS= read -r marker < "$$report" && test "$$marker" = "$$($(mrd_layout_marker))" || \
	    { echo 'root-stage-check: preview version mismatch' >&2; exit 1; }; \
	  expected=$$(set -eu; $(mrd_layout_header); $(call mrd_layout_files,mrd_receipt_file,)); \
	  printf '%s\n' "$$expected" | cmp -s - "$$report" || \
	    { echo 'root-stage-check: version, layout or contents differ' >&2; exit 1; }; \
	  echo "root-stage-check: $$version $$key"
