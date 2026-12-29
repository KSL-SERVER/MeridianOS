CLANG ?= clang
CLANGXX ?= clang++
RUSTC ?= rustc
HOST_CXX ?= c++
HOST_CC ?= cc
LLD_LINK ?= lld-link
SDK_AR ?= ar
NASM ?= nasm
XORRISO ?= xorriso
PYTHON ?= python3
BUILD ?= build
# Staging starts without reading any previous build output (including .d
# files). Its private sub-build uses normal root-layout and resource rules.
ifneq ($(filter root-stage,$(MAKECMDGOALS)),)
ifneq ($(MAKECMDGOALS):$(value BUILD),root-stage:build)
$(error invoke root-stage alone with BUILD=build)
endif
ifneq ($(shell find -P src include LICENSE rust-toolchain.toml ! -type d ! -type f -printf x -quit || echo error),)
$(error root-stage requires a source tree without links or special files)
endif
endif
# Receipt checks must neither include generated dependencies nor rebuild
# anything when a file is missing. The expected digest is literal input.
ifneq ($(filter root-stage-check,$(MAKECMDGOALS)),)
ifneq ($(MAKECMDGOALS):$(value BUILD),root-stage-check:build)
$(error invoke root-stage-check alone with BUILD=build)
endif
# Command-line assignments are normalized by Make before this file is read.
ifneq ($(origin VERSION):$(origin ROOT_STAGE_SHA256),environment:environment)
$(error pass VERSION and ROOT_STAGE_SHA256 in the environment before make)
endif
override export VERSION := $(value VERSION)
override export ROOT_STAGE_SHA256 := $(value ROOT_STAGE_SHA256)
# No boot media is built here; never infer dates or invoke media helpers.
override REPRODUCIBLE := 0
endif
REPRODUCIBLE ?= 0
override REPRODUCIBLE := $(value REPRODUCIBLE)
override REPRO_ISO_DATE :=
ifeq ($(REPRODUCIBLE),1)
# Keep the paths in the compiler and linker command records relative and
# stable. Treat the epoch as data, including on make versions which do not
# export command-line assignments to $(shell ...).
ifneq ($(value BUILD),build)
$(error REPRODUCIBLE=1 requires BUILD=build)
endif
override export TZ := UTC
override export LC_ALL := C
override export SOURCE_DATE_EPOCH := $(value SOURCE_DATE_EPOCH)
# Make can drop embedded newlines when preparing a shell command.
ifeq ($(SOURCE_DATE_EPOCH),$(strip $(SOURCE_DATE_EPOCH)))
override REPRO_ISO_DATE := $(shell export LC_ALL=C TZ=UTC; \
    epoch='$(subst ','"'"',$(SOURCE_DATE_EPOCH))'; \
    printf '%s' "$$epoch" | grep -zEq '^[1-9][0-9]{8,9}$$' && \
    test "$$epoch" -ge 315532800 && test "$$epoch" -le 2147483647 && \
    date -u -d "@$$epoch" +%Y%m%d%H%M%S00)
endif
ifeq ($(REPRO_ISO_DATE),)
$(error REPRODUCIBLE=1 requires decimal SOURCE_DATE_EPOCH in 315532800..2147483647)
endif
else ifneq ($(REPRODUCIBLE),0)
$(error REPRODUCIBLE must be 0 or 1)
endif
SHELL_TOOLS ?= 1
EXT4_PROBE ?= $(SHELL_TOOLS)
ifneq ($(EXT4_PROBE),0)
ifneq ($(EXT4_PROBE)$(SHELL_TOOLS),11)
$(error EXT4_PROBE must be 0 or 1 and requires SHELL_TOOLS=1)
endif
endif
EXT4_DIR_DIAG ?= 0
ifeq ($(EXT4_DIR_DIAG),1)
ifneq ($(EXT4_PROBE)$(SHELL_TOOLS),11)
$(error EXT4_DIR_DIAG=1 requires EXT4_PROBE=1 and SHELL_TOOLS=1)
endif
else ifneq ($(EXT4_DIR_DIAG),0)
$(error EXT4_DIR_DIAG must be 0 or 1)
endif
# Independent Live-only observation; never changes ordinary ext4 mounts.
EXT4_JOURNAL_CHECK ?= 0
ifeq ($(EXT4_JOURNAL_CHECK),1)
ifneq ($(EXT4_PROBE),1)
$(error EXT4_JOURNAL_CHECK=1 requires EXT4_PROBE=1)
endif
else ifneq ($(EXT4_JOURNAL_CHECK),0)
$(error EXT4_JOURNAL_CHECK must be 0 or 1)
endif
# Live-only, trusted deployment check. Nothing runs automatically.
EXT4_RSC_CHECK ?= 0
ifeq ($(EXT4_RSC_CHECK),1)
ifneq ($(EXT4_PROBE)$(LIVE_RESOURCES),11)
$(error EXT4_RSC_CHECK=1 requires EXT4_PROBE=1 and LIVE_RESOURCES=1)
endif
else ifneq ($(EXT4_RSC_CHECK),0)
$(error EXT4_RSC_CHECK must be 0 or 1)
endif
SHELL_RAMFS ?= 1
SHELL_FAT32 ?= 1
MBR_CHAIN_DIAG ?= 0
ifneq ($(MBR_CHAIN_DIAG),0)
ifneq ($(MBR_CHAIN_DIAG)$(SHELL_TOOLS),11)
$(error MBR_CHAIN_DIAG must be 0 or 1 and requires SHELL_TOOLS=1)
endif
endif
DISK_INFO ?= 0
ifneq ($(DISK_INFO),0)
ifneq ($(DISK_INFO)$(SHELL_TOOLS),11)
$(error DISK_INFO must be 0 or 1 and requires SHELL_TOOLS=1)
endif
endif
GPT_COPY_DIAG ?= 0
ifneq ($(GPT_COPY_DIAG),0)
ifneq ($(GPT_COPY_DIAG)$(SHELL_TOOLS),11)
$(error GPT_COPY_DIAG must be 0 or 1 and requires SHELL_TOOLS=1)
endif
endif
FAT32_DIR_DIAG ?= 0
ifneq ($(FAT32_DIR_DIAG),0)
ifneq ($(FAT32_DIR_DIAG)$(SHELL_TOOLS)$(SHELL_FAT32),111)
$(error FAT32_DIR_DIAG must be 0 or 1 and requires SHELL_TOOLS=1 and SHELL_FAT32=1)
endif
endif
SHELL_LOCALE ?= 1
INSTALLER ?= 1
AHCI ?= 1
EDU_MSI ?= 0
RP_MSIX ?= 0
NVME_PROBE ?= 0
UEFI_ROOT_OBSERVE ?= 0
# Append only cached Virtio information to the existing pci tree.
VIRTIO_STATE_DIAG ?= 0
ifneq ($(VIRTIO_STATE_DIAG),0)
ifneq ($(VIRTIO_STATE_DIAG)$(SHELL_TOOLS),11)
$(error VIRTIO_STATE_DIAG must be 0 or 1 and requires SHELL_TOOLS=1)
endif
endif
# Append cached AHCI information without sending another device command.
AHCI_STATE_DIAG ?= 0
ifneq ($(AHCI_STATE_DIAG),0)
ifneq ($(AHCI_STATE_DIAG)$(AHCI)$(SHELL_TOOLS),111)
$(error AHCI_STATE_DIAG must be 0 or 1 and requires AHCI=1 and SHELL_TOOLS=1)
endif
endif
# Read-only Q35 inventory extension. Never activates VT-d or EDU DMA.
EDU_VTD_PLAN ?= 0
ifneq ($(EDU_VTD_PLAN),0)
ifneq ($(EDU_VTD_PLAN),1)
$(error EDU_VTD_PLAN must be 0 or 1)
endif
ifeq ($(SHELL_TOOLS),0)
$(error EDU_VTD_PLAN=1 requires SHELL_TOOLS=1)
endif
endif
# A CPU capability bit is not a deployment trust policy.
TRUST_RDSEED ?= 0
ifneq ($(TRUST_RDSEED),0)
ifneq ($(TRUST_RDSEED),1)
$(error TRUST_RDSEED must be 0 or 1)
endif
endif
SHELL_SELECTION := $(SHELL_TOOLS) $(SHELL_RAMFS) $(SHELL_FAT32) $(SHELL_LOCALE) $(INSTALLER) $(AHCI) $(EDU_MSI) $(RP_MSIX) $(NVME_PROBE) $(UEFI_ROOT_OBSERVE)
ifneq ($(words $(filter 0 1,$(SHELL_SELECTION))),10)
$(error SHELL_TOOLS, SHELL_RAMFS, SHELL_FAT32, SHELL_LOCALE, INSTALLER, AHCI, EDU_MSI, RP_MSIX NVME_PROBE and UEFI_ROOT_OBSERVE must each be 0 or 1)
endif
ifeq ($(EDU_MSI)$(SHELL_TOOLS),10)
$(error EDU_MSI=1 requires SHELL_TOOLS=1)
endif
ifeq ($(RP_MSIX)$(SHELL_TOOLS),10)
$(error RP_MSIX=1 requires SHELL_TOOLS=1)
endif
SHELL_FLAGS := -DOS_SHELL_TOOLS=$(SHELL_TOOLS) -DOS_EXT4_PROBE=$(EXT4_PROBE) -DOS_SHELL_RAMFS=$(SHELL_RAMFS) \
    -DOS_SHELL_FAT32=$(SHELL_FAT32) -DOS_SHELL_LOCALE=$(SHELL_LOCALE) -DOS_SHELL_INSTALLER=$(INSTALLER) \
    -DOS_VIRTIO_STATE_DIAG=$(VIRTIO_STATE_DIAG) -DOS_AHCI_STATE_DIAG=$(AHCI_STATE_DIAG) -DOS_AHCI=$(AHCI) -DOS_EDU_MSI=$(EDU_MSI) -DOS_RP_MSIX=$(RP_MSIX) -DOS_NVME_PROBE=$(NVME_PROBE) -DOS_UEFI_ROOT_OBSERVE=$(UEFI_ROOT_OBSERVE) -DOS_TRUST_RDSEED=$(TRUST_RDSEED)
ifeq ($(EDU_VTD_PLAN),1)
SHELL_FLAGS += -DOS_EDU_VTD_PLAN=1
endif
# Trusted built-in module diagnostic; no consumer runs automatically.
MODULE_STOP_DIAG ?= 0
ifeq ($(MODULE_STOP_DIAG),1)
SHELL_FLAGS += -DOS_MODULE_STOP_DIAG=1
MODULE_STOP_DIAG_LINK := /include:os_module_stop_snapshot_v1
else ifneq ($(MODULE_STOP_DIAG),0)
$(error MODULE_STOP_DIAG must be 0 or 1)
endif
SHELL_CONFIG := $(BUILD)/shell-modules.cfg
# An explicit trusted VFS data snapshot, independent of trial and root paths.
VFS_EXT4_DATA ?= 0
ifeq ($(VFS_EXT4_DATA),1)
ifneq ($(EXT4_PROBE),1)
$(error VFS_EXT4_DATA=1 requires EXT4_PROBE=1)
endif
ifeq ($(SHELL_RAMFS)$(SHELL_FAT32),00)
$(error VFS_EXT4_DATA=1 requires SHELL_RAMFS=1 or SHELL_FAT32=1)
endif
SHELL_FLAGS += -DOS_VFS_EXT4_DATA=1
else ifneq ($(VFS_EXT4_DATA),0)
$(error VFS_EXT4_DATA must be 0 or 1)
endif
LIVE_STORAGE_DIAG_FLAGS := -DOS_FAT32_DIR_DIAG=$(FAT32_DIR_DIAG) -DOS_MBR_CHAIN_DIAG=$(MBR_CHAIN_DIAG) -DOS_GPT_COPY_DIAG=$(GPT_COPY_DIAG)
ifeq ($(EXT4_DIR_DIAG),1)
LIVE_STORAGE_DIAG_FLAGS += -DOS_EXT4_DIR_DIAG=1
endif
ifeq ($(EXT4_RSC_CHECK),1)
LIVE_STORAGE_DIAG_FLAGS += -DOS_EXT4_RSC_CHECK=1
endif
ifeq ($(EXT4_JOURNAL_CHECK),1)
LIVE_STORAGE_DIAG_FLAGS += -DOS_EXT4_JOURNAL_CHECK=1
endif
ifeq ($(DISK_INFO),1)
LIVE_STORAGE_DIAG_FLAGS += -DOS_DISK_INFO=1
endif
VERSION_HEADER := $(BUILD)/generated/os_build_version.h
# Pass literal input to the recipe as data, never as Make or shell source.
override VERSION := $(value VERSION)
export VERSION
# Only consume the reviewed GitHub archive snapshot, never the moving main.
TOOLS_URL := https://raw.githubusercontent.com/SDCOM-0415/MeridianOS-archive
# Release label for diagnostics only; raw URLs always pin the full commit.
TOOLS_REF := tools-20261222-gnu-rm
TOOLS_COMMIT := f3a1cfb25e45ccb2795ba2ca961be5f6f23e22da
# SHA-256:relative-path is both the download allowlist and the integrity pin.
TOOLS_SHA256 := \
    99bf82f996c3394a1efa0fef3333a21cb28c0781a139a7201cf55e0c0180976b:scripts/bios_image.py \
    d311e3e24c2907f5d7306f82c5b655d34669bfbd84c010fd15e1b183037454e9:scripts/qemu.py \
    b0726905d936afb736c064ff2f77f11bf67c02f9f76a713e035960ca40a0ba3a:scripts/virtio_test_image.py \
    5049cee5e675a85dfdb22934c83fae003c741576864790e1380e1edfa68f04a2:tests/boot_map.c \
    7a9031213e66704d9c350264919e2f15ebd504fd835b4388de26aada26ff492b:tests/console.c \
    edc47e0f2d1c0c80f05bd3b6fb41bb3a9728227bdc8e06e5921798c1ab6c7cfb:tests/shell.c \
    ded530ece3e4fb26aef840b4da675da736319410ca980b6b09ec9f3a96827f14:tests/surface.c \
    610d787ef8d7634aef0ef284f9e75b323815b6aab3c0a1a53326e71ee28a4fb8:tests/tty.c \
    6b0f64c5b07a653b592fb3b64e285bb99e07f8f15e7134fe4095bf6cf13bfaf4:tests/test_bios_image.py \
    f91c63ce1d0614fdb96b7f3f1573480289d6826d207164da0a23b95818837981:tests/test_qemu.py \
    769733c76dfe527f2c036f741958efd8b068699feacac87924e83ed775b5e5cf:tests/test_virtio_test_image.py
TOOLS_FILES := $(foreach item,$(TOOLS_SHA256),$(word 2,$(subst :, ,$(item))))
TOOLS := $(BUILD)/meridian-tools/$(TOOLS_COMMIT)
QEMU := $(PYTHON) -B $(TOOLS)/scripts/qemu.py --build $(BUILD)

TARGET := x86_64-pc-win32-coff
EFI := $(BUILD)/esp/EFI/BOOT/BOOTX64.EFI
BIOS := $(BUILD)/meridian-bios.img
BIOS_MBR := $(BUILD)/bios-mbr.bin
BIOS_STAGE2 := $(BUILD)/bios-stage2.bin
ISO := $(BUILD)/MeridianOS-x86_64.iso
USB := $(BUILD)/MeridianOS-x86_64-usb.img
USB_MBR := $(BUILD)/bios-usb-mbr.bin
USB_STAGE2 := $(BUILD)/bios-usb-stage2.bin
USB_ESP_LBA := 2048
USB_ESP_SECTORS := 129024
LIVE := $(BUILD)/live
LIVE_EFI := $(LIVE)/BOOTX64.EFI
INSTALL_LBA := 4131
CD_BOOT := $(BUILD)/bios-cd-boot.bin
CD_STAGE2 := $(BUILD)/bios-cd-stage2.bin
BIOS_LAYOUT := $(BUILD)/bios-kernel.inc
VIRTIO_TEST := $(BUILD)/virtio-test.img
# The separately requested SDK does not enter OBJECTS, early.img, or media.
SDK := $(BUILD)/sdk
SDK_DIST := $(BUILD)/sdk-dist
SDK_TARGET := x86_64-unknown-none-elf
SDK_ABI_HEADER := $(SDK)/include/meridian/abi.h
SDK_BYTES_HEADER := $(SDK)/include/meridian/bytes.h
SDK_START_DATA_HEADER := $(SDK)/include/meridian/start_data.h
SDK_START_PACK_HEADER := $(SDK)/include/meridian/start_pack.h
SDK_DECIMAL_HEADER := $(SDK)/include/meridian/decimal.h
SDK_BYTES_HEADERS := $(SDK_ABI_HEADER) $(SDK_BYTES_HEADER) $(SDK_START_DATA_HEADER) $(SDK_DECIMAL_HEADER) \
                     $(SDK_START_PACK_HEADER) $(SDK)/include/meridian/native.h \
                     $(SDK)/include/meridian/native_args.h
SDK_BYTES_RUST := sdk/rust/bytes_v1.rs sdk/rust/start_data_v1.rs sdk/rust/decimal_v1.rs \
                  sdk/rust/start_pack_v1.rs sdk/rust/native_v1.rs sdk/rust/native_args_v1.rs
SDK_BYTES_ARCHIVE := $(SDK)/lib/libmeridian_bytes_v1.a
SDK_BYTES_OBJECTS := $(SDK)/obj/bytes.o $(SDK)/obj/byte_text.o $(SDK)/obj/start_data.o $(SDK)/obj/decimal.o \
                     $(SDK)/obj/start_pack.o
SDK_SCOPE := $(BUILD)/sdk-scope
SDK_SCOPE_HEADER := $(SDK_SCOPE)/include/meridian/scope.h
SDK_SCOPE_RUST_FFI := $(SDK_SCOPE)/share/meridian/rust/scope_v1.rs
SDK_SCOPE_ARCHIVE := $(SDK_SCOPE)/lib/libmeridian_scope_v1.a
SDK_SCOPE_OBJECT := $(BUILD)/sdk-objects/scope.o
SDK_ARENA := $(BUILD)/sdk-arena
SDK_ARENA_HEADER := $(SDK_ARENA)/include/meridian/arena.h
SDK_ARENA_ARCHIVE := $(SDK_ARENA)/lib/libmeridian_arena_v1.a
SDK_ARENA_OBJECT := $(BUILD)/sdk-objects/arena.o
SDK_ARENA_RUST := $(addprefix $(SDK_ARENA)/share/meridian/rust/,arena_v1.rs arena.rs)
FREESTANDING := -O2 -g -gcodeview -ffreestanding -fno-builtin \
          -fno-stack-protector -mno-stack-arg-probe -mno-red-zone \
          -mno-sse -mno-sse2 -mno-mmx -Wall -Wextra -Werror
CFLAGS := -std=c17 $(FREESTANDING)
CXXFLAGS_GUEST := -std=c++17 $(FREESTANDING) -fno-exceptions -fno-rtti \
    -fno-threadsafe-statics -fno-use-cxa-atexit
SOURCES := $(sort $(wildcard src/arch/x86_64/*.c src/arch/x86_64/*.S src/boot/*.c src/boot/*.S src/kernel/*.c))
IPC_CLOCK_QUERY ?= 0
ifeq ($(IPC_CLOCK_QUERY),0)
SOURCES := $(filter-out src/kernel/ipc_clock.c,$(SOURCES))
else ifneq ($(IPC_CLOCK_QUERY),1)
$(error IPC_CLOCK_QUERY must be 0 or 1)
endif
# MBR chain parser is a Live-only object when explicitly enabled.
SOURCES := $(filter-out src/arch/x86_64/mbr_chain.c,$(SOURCES))
ifeq ($(TRUST_RDSEED),1)
SOURCES += src/vendor/bearssl/dec32be.c src/vendor/bearssl/enc32be.c \
    src/vendor/bearssl/sha2small.c src/vendor/bearssl/hmac.c src/vendor/bearssl/hmac_drbg.c \
    src/vendor/bearssl/notice.S
else
SOURCES := $(filter-out src/arch/x86_64/entropy.c src/kernel/random_drbg.c,$(SOURCES))
endif
ifeq ($(AHCI),0)
SOURCES := $(filter-out src/arch/x86_64/ahci.c,$(SOURCES))
endif
ifneq ($(EDU_VTD_PLAN),1)
SOURCES := $(filter-out src/arch/x86_64/vtd_plan.c,$(SOURCES))
endif
ifneq ($(EDU_MSI),1)
SOURCES := $(filter-out src/arch/x86_64/edu_msi.c,$(SOURCES))
endif
ifneq ($(UEFI_ROOT_OBSERVE),1)
SOURCES := $(filter-out src/boot/uefi_root_observe.c src/boot/uefi_root_resources.c,$(SOURCES))
endif
ifneq ($(NVME_PROBE),1)
SOURCES := $(filter-out src/arch/x86_64/nvme_probe.c,$(SOURCES))
endif
ifneq ($(RP_MSIX),1)
SOURCES := $(filter-out src/arch/x86_64/rp_msix.c,$(SOURCES))
endif
ifeq ($(SHELL_TOOLS),0)
SOURCES := $(filter-out src/kernel/shell_tools.c src/arch/x86_64/platform.c,$(SOURCES))
endif
ifeq ($(SHELL_LOCALE),0)
SOURCES := $(filter-out src/kernel/locale.c,$(SOURCES))
endif
ifeq ($(SHELL_RAMFS)$(SHELL_FAT32),00)
SOURCES := $(filter-out src/kernel/shell_files.c,$(SOURCES))
endif
ifeq ($(INSTALLER),0)
SOURCES := $(filter-out src/boot/install.c,$(SOURCES))
endif
# A private, one-shot Ring 3 call is not part of the normal boot profile.
EARLY_RUN ?= 0
ifeq ($(EARLY_RUN),0)
SOURCES := $(filter-out src/arch/x86_64/early_run.c src/kernel/early_proc.c,$(SOURCES))
else ifneq ($(EARLY_RUN),1)
$(error EARLY_RUN must be 0 or 1)
endif
# The ordinary gate and early launcher have different trap ownership.
NATIVE_GATE ?= 0
ifeq ($(NATIVE_GATE),0)
SOURCES := $(filter-out src/arch/x86_64/native_gate.c src/arch/x86_64/native_entry.S,$(SOURCES))
else ifneq ($(NATIVE_GATE),1)
$(error NATIVE_GATE must be 0 or 1)
endif
OBJECTS := $(addprefix $(BUILD)/obj/,$(addsuffix .obj,$(SOURCES)))
# First native program: standalone, optionally carried by the two PEs.
EARLY_ELF ?= 1
EARLY_IMAGE := $(BUILD)/early.img
ifeq ($(EARLY_ELF),1)
OBJECTS += $(BUILD)/obj/src/boot/early.asm.obj $(BUILD)/obj/src/arch/x86_64/early_elf.rs.obj
OBJECTS += $(BUILD)/obj/src/kernel/user_space.rs.obj
else ifneq ($(EARLY_ELF),0)
$(error EARLY_ELF must be 0 or 1)
endif
ifeq ($(EARLY_RUN),1)
OBJECTS += $(BUILD)/obj/src/kernel/early_proc.rs.obj
endif
ifeq ($(EARLY_RUN)$(EARLY_ELF),10)
$(error EARLY_RUN=1 requires EARLY_ELF=1)
endif
SHELL_FLAGS += -DOS_EARLY_ELF=$(EARLY_ELF) -DOS_EARLY_RUN=$(EARLY_RUN)
# Explicit harness-only execution of a disk copy of this boot's built-in ELF.
EXT4_RUN_SAMPLE ?= 0
ifeq ($(EXT4_RUN_SAMPLE),1)
ifneq ($(EXT4_PROBE)$(EARLY_ELF)$(EARLY_RUN),111)
$(error EXT4_RUN_SAMPLE=1 requires EXT4_PROBE=1 EARLY_ELF=1 EARLY_RUN=1)
endif
else ifneq ($(EXT4_RUN_SAMPLE),0)
$(error EXT4_RUN_SAMPLE must be 0 or 1)
endif
SHELL_FLAGS += -DOS_EXT4_RUN_SAMPLE=$(EXT4_RUN_SAMPLE)
PIXEL_CPP := src/ui/pixel_codec.cpp
OBJECTS += $(BUILD)/obj/$(PIXEL_CPP).obj
RUST_TTY := src/kernel/tty_input.rs
RUST_KERNEL_FLAGS := --edition=2021 --crate-type=lib --emit=obj -D warnings -C panic=abort \
    -C opt-level=2 -C no-vectorize-loops -C no-vectorize-slp
RUST_RAMFS := src/kernel/ramfs.rs
OBJECTS += $(BUILD)/obj/$(RUST_TTY).obj
OBJECTS += $(BUILD)/obj/src/kernel/module.rs.obj $(BUILD)/obj/src/kernel/clock.rs.obj
ACCOUNT_DIRECTORY ?= 1
ifeq ($(ACCOUNT_DIRECTORY),1)
OBJECTS += $(BUILD)/obj/src/kernel/accounts.rs.obj
else ifneq ($(ACCOUNT_DIRECTORY),0)
$(error ACCOUNT_DIRECTORY must be 0 or 1)
endif
SHELL_FLAGS += -DOS_ACCOUNT_DIRECTORY=$(ACCOUNT_DIRECTORY)
# Explicit, read-only volatile directory seed. No account or boot consumer.
ACCOUNT_SEED ?= 0
ifeq ($(ACCOUNT_SEED),1)
ifneq ($(ACCOUNT_DIRECTORY)$(SHELL_RAMFS),11)
$(error ACCOUNT_SEED=1 requires ACCOUNT_DIRECTORY=1 and SHELL_RAMFS=1)
endif
SHELL_FLAGS += -DOS_ACCOUNT_SEED=1
OBJECTS += $(BUILD)/obj/src/kernel/accounts/seed.c.obj
else ifneq ($(ACCOUNT_SEED),0)
$(error ACCOUNT_SEED must be 0 or 1)
endif
SERVICE_PLAN ?= 1
ifeq ($(SERVICE_PLAN),1)
OBJECTS += $(BUILD)/obj/src/kernel/service_plan.rs.obj
else ifneq ($(SERVICE_PLAN),0)
$(error SERVICE_PLAN must be 0 or 1)
endif
SHELL_FLAGS += -DOS_SERVICE_PLAN=$(SERVICE_PLAN)
# Caller-owned pure retry arithmetic. IPC_CLOCK_QUERY can consume it on explicit begin.
SERVICE_RETRY_POLICY ?= 0
ifeq ($(SERVICE_RETRY_POLICY),1)
OBJECTS += $(BUILD)/obj/src/kernel/service_retry.rs.obj
SHELL_FLAGS += -DOS_SERVICE_RETRY_POLICY=1
else ifneq ($(SERVICE_RETRY_POLICY),0)
$(error SERVICE_RETRY_POLICY must be 0 or 1)
endif
PTY_PAIRS ?= 1
ifeq ($(PTY_PAIRS),1)
OBJECTS += $(BUILD)/obj/src/kernel/pty.rs.obj
else ifneq ($(PTY_PAIRS),0)
$(error PTY_PAIRS must be 0 or 1)
endif
SHELL_FLAGS += -DOS_PTY_PAIRS=$(PTY_PAIRS)
# Explicit, isolated maintenance queries; the consumer is not a Shell.
PTY_TTY_QUERY ?= 0
ifeq ($(PTY_TTY_QUERY),1)
ifneq ($(PTY_PAIRS),1)
$(error PTY_TTY_QUERY=1 requires PTY_PAIRS=1)
endif
SHELL_FLAGS += -DOS_PTY_TTY_QUERY=1
OBJECTS += $(BUILD)/obj/src/kernel/pty/query.c.obj
else ifneq ($(PTY_TTY_QUERY),0)
$(error PTY_TTY_QUERY must be 0 or 1)
endif
PTY_LINE_CLEAR ?= 0
ifeq ($(PTY_LINE_CLEAR),1)
ifneq ($(PTY_PAIRS),1)
$(error PTY_LINE_CLEAR=1 requires PTY_PAIRS=1)
endif
SHELL_FLAGS += -DOS_PTY_LINE_CLEAR_ENABLED=1
else ifneq ($(PTY_LINE_CLEAR),0)
$(error PTY_LINE_CLEAR must be 0 or 1)
endif
PIPE_PAIRS ?= 1
ifeq ($(PIPE_PAIRS),1)
OBJECTS += $(BUILD)/obj/src/kernel/pipe.rs.obj
else ifneq ($(PIPE_PAIRS),0)
$(error PIPE_PAIRS must be 0 or 1)
endif
SHELL_FLAGS += -DOS_PIPE_PAIRS=$(PIPE_PAIRS)
PIPE_FDS ?= $(PIPE_PAIRS)
ifeq ($(PIPE_FDS),1)
ifneq ($(PIPE_PAIRS),1)
$(error PIPE_FDS=1 requires PIPE_PAIRS=1)
endif
else ifneq ($(PIPE_FDS),0)
$(error PIPE_FDS must be 0 or 1)
endif
SHELL_FLAGS += -DOS_PIPE_FDS=$(PIPE_FDS)
CIVIL_TIME ?= 1
ifeq ($(CIVIL_TIME),1)
OBJECTS += $(BUILD)/obj/src/kernel/civil_time.rs.obj
else ifneq ($(CIVIL_TIME),0)
$(error CIVIL_TIME must be 0 or 1)
endif
SHELL_FLAGS += -DOS_CIVIL_TIME=$(CIVIL_TIME)
# Optional, bounded IANA time-zone data for the maintenance TTY.
TIME_ZONES ?= 0
ifeq ($(TIME_ZONES),1)
ifneq ($(CIVIL_TIME)$(SHELL_TOOLS),11)
$(error TIME_ZONES=1 requires CIVIL_TIME=1 and SHELL_TOOLS=1)
endif
OBJECTS += $(BUILD)/obj/src/kernel/time_zones.rs.obj
SHELL_FLAGS += -DOS_TIME_ZONES=1
else ifneq ($(TIME_ZONES),0)
$(error TIME_ZONES must be 0 or 1)
endif
CONFIG_SNAPSHOT ?= 1
ifeq ($(CONFIG_SNAPSHOT),1)
OBJECTS += $(BUILD)/obj/src/kernel/config.rs.obj
else ifneq ($(CONFIG_SNAPSHOT),0)
$(error CONFIG_SNAPSHOT must be 0 or 1)
endif
SHELL_FLAGS += -DOS_CONFIG_SNAPSHOT=$(CONFIG_SNAPSHOT)
# Explicit, session-only adoption of an already published system locale.
CONFIG_LANGUAGE ?= 0
ifeq ($(CONFIG_LANGUAGE),1)
ifneq ($(CONFIG_SNAPSHOT)$(SHELL_LOCALE),11)
$(error CONFIG_LANGUAGE=1 requires CONFIG_SNAPSHOT=1 and SHELL_LOCALE=1)
endif
SHELL_FLAGS += -DOS_CONFIG_LANGUAGE=1
else ifneq ($(CONFIG_LANGUAGE),0)
$(error CONFIG_LANGUAGE must be 0 or 1)
endif
OBJECTS += $(BUILD)/obj/src/kernel/sched_policy.rs.obj
# BSP service-loop interleaving; no extra IRQ polling or priority class.
SCHED_TTY_BUDGET ?= 0
ifeq ($(SCHED_TTY_BUDGET),1)
SHELL_FLAGS += -DOS_SCHED_TTY_BUDGET=1
else ifneq ($(SCHED_TTY_BUDGET),0)
$(error SCHED_TTY_BUDGET must be 0 or 1)
endif
OBJECTS += $(BUILD)/obj/src/kernel/sync.rs.obj
OBJECTS += $(BUILD)/obj/src/kernel/timer.rs.obj
OBJECTS += $(BUILD)/obj/src/kernel/irq.rs.obj
OBJECTS += $(BUILD)/obj/src/kernel/kvmem.rs.obj
OBJECTS += $(BUILD)/obj/src/kernel/mmio.rs.obj
# Internal, optional bounded IPC primitive; no boot initialization.
IPC_ENDPOINTS ?= 1
ifeq ($(IPC_ENDPOINTS),1)
OBJECTS += $(BUILD)/obj/src/kernel/ipc.rs.obj
else ifneq ($(IPC_ENDPOINTS),0)
$(error IPC_ENDPOINTS must be 0 or 1)
endif
SHELL_FLAGS += -DOS_IPC_ENDPOINTS=$(IPC_ENDPOINTS)
# Private process ownership only; no image execution or user entry.
PROCESS_TASKS ?= 0
ifeq ($(PROCESS_TASKS),1)
ifneq ($(EARLY_ELF)$(IPC_ENDPOINTS),11)
$(error PROCESS_TASKS=1 requires EARLY_ELF=1 and IPC_ENDPOINTS=1)
endif
SHELL_FLAGS += -DOS_PROCESS_TASKS=1
OBJECTS += $(BUILD)/obj/src/kernel/process.rs.obj
else ifneq ($(PROCESS_TASKS),0)
$(error PROCESS_TASKS must be 0 or 1)
endif
# Stages a private process's inactive stack; no automatic caller or hardware entry.
NATIVE_CONTEXT ?= 0
ifeq ($(NATIVE_CONTEXT),1)
ifneq ($(PROCESS_TASKS),1)
$(error NATIVE_CONTEXT=1 requires PROCESS_TASKS=1)
endif
SHELL_FLAGS += -DOS_NATIVE_CONTEXT=1
OBJECTS += $(BUILD)/obj/src/kernel/native_abi.rs.obj
else ifneq ($(NATIVE_CONTEXT),0)
$(error NATIVE_CONTEXT must be 0 or 1)
endif
# Private process credentials. No authority is registered by default.
NATIVE_SESSIONS ?= 0
ifeq ($(NATIVE_SESSIONS),1)
ifneq ($(NATIVE_CONTEXT),1)
$(error NATIVE_SESSIONS=1 requires NATIVE_CONTEXT=1)
endif
SHELL_FLAGS += -DOS_NATIVE_SESSIONS=1
else ifneq ($(NATIVE_SESSIONS),0)
$(error NATIVE_SESSIONS must be 0 or 1)
endif
# Private by-value IPC for prepared kernel callbacks. No implicit caller.
NATIVE_HANDLES ?= 0
ifeq ($(NATIVE_HANDLES),1)
ifneq ($(NATIVE_CONTEXT),1)
$(error NATIVE_HANDLES=1 requires NATIVE_CONTEXT=1)
endif
SHELL_FLAGS += -DOS_NATIVE_HANDLES=1
else ifneq ($(NATIVE_HANDLES),0)
$(error NATIVE_HANDLES must be 0 or 1)
endif
# Isolated PTY for an already authorized ordinary session. No auto-start.
NATIVE_STREAMS ?= 0
ifeq ($(NATIVE_STREAMS),1)
ifneq ($(NATIVE_SESSIONS)$(NATIVE_HANDLES)$(PTY_PAIRS),111)
$(error NATIVE_STREAMS=1 requires NATIVE_SESSIONS=1 NATIVE_HANDLES=1 PTY_PAIRS=1)
endif
SHELL_FLAGS += -DOS_NATIVE_STREAMS=1
else ifneq ($(NATIVE_STREAMS),0)
$(error NATIVE_STREAMS must be 0 or 1)
endif
ifeq ($(NATIVE_GATE),1)
ifneq ($(NATIVE_CONTEXT)$(EARLY_RUN),10)
$(error NATIVE_GATE=1 requires NATIVE_CONTEXT=1 and EARLY_RUN=0)
endif
SHELL_FLAGS += -DOS_NATIVE_GATE=1
endif
NATIVE_CLOCK_DIAG ?= 0
ifeq ($(NATIVE_CLOCK_DIAG),1)
ifneq ($(NATIVE_GATE),1)
$(error NATIVE_CLOCK_DIAG=1 requires NATIVE_GATE=1)
endif
SHELL_FLAGS += -DOS_NATIVE_CLOCK_DIAG=1
$(BUILD)/obj/src/kernel/main.c.obj: private CFLAGS += -Isdk/include -Oz
else ifneq ($(NATIVE_CLOCK_DIAG),0)
$(error NATIVE_CLOCK_DIAG must be 0 or 1)
endif
# An explicit pair of built-in images; no loose file or console launcher.
NATIVE_WAIT_DIAG ?= 0
ifeq ($(NATIVE_WAIT_DIAG),1)
ifneq ($(NATIVE_GATE),1)
$(error NATIVE_WAIT_DIAG=1 requires NATIVE_GATE=1)
endif
SHELL_FLAGS += -DOS_NATIVE_WAIT_DIAG=1
$(BUILD)/obj/src/kernel/main.c.obj: private CFLAGS += -Isdk/include -Oz
else ifneq ($(NATIVE_WAIT_DIAG),0)
$(error NATIVE_WAIT_DIAG must be 0 or 1)
endif
# Isolated two-clock diagnostic. No general ABI or launcher changes.
NATIVE_CLOCK_FX ?= 0
ifeq ($(NATIVE_CLOCK_FX),1)
ifneq ($(NATIVE_CLOCK_DIAG)$(NATIVE_WAIT_DIAG),10)
$(error NATIVE_CLOCK_FX=1 requires NATIVE_CLOCK_DIAG=1 and NATIVE_WAIT_DIAG=0)
endif
SHELL_FLAGS += -DOS_NATIVE_CLOCK_FX=1
else ifneq ($(NATIVE_CLOCK_FX),0)
$(error NATIVE_CLOCK_FX must be 0 or 1)
endif
# Only the exact diagnostic pair can receive this explicit one-way channel.
NATIVE_WAIT_IPC ?= 0
ifeq ($(NATIVE_WAIT_IPC),1)
ifneq ($(NATIVE_WAIT_DIAG)$(NATIVE_HANDLES),11)
$(error NATIVE_WAIT_IPC=1 requires NATIVE_WAIT_DIAG=1 and NATIVE_HANDLES=1)
endif
SHELL_FLAGS += -DOS_NATIVE_WAIT_IPC=1
else ifneq ($(NATIVE_WAIT_IPC),0)
$(error NATIVE_WAIT_IPC must be 0 or 1)
endif
# Same fixed channel and roles, but only exit cleanup closes the child side.
NATIVE_WAIT_IPC_EXIT ?= 0
ifeq ($(NATIVE_WAIT_IPC_EXIT),1)
ifneq ($(NATIVE_WAIT_IPC),1)
$(error NATIVE_WAIT_IPC_EXIT=1 requires NATIVE_WAIT_IPC=1)
endif
SHELL_FLAGS += -DOS_NATIVE_WAIT_IPC_EXIT=1
else ifneq ($(NATIVE_WAIT_IPC_EXIT),0)
$(error NATIVE_WAIT_IPC_EXIT must be 0 or 1)
endif
# Opt-in, private bridge. No boot caller, user execution or module registration.
SERVICE_TASKS ?= 0
ifeq ($(SERVICE_TASKS),1)
ifneq ($(PROCESS_TASKS)$(SERVICE_PLAN),11)
$(error SERVICE_TASKS=1 requires PROCESS_TASKS=1 and SERVICE_PLAN=1)
endif
SHELL_FLAGS += -DOS_SERVICE_TASKS=1
else ifneq ($(SERVICE_TASKS),0)
$(error SERVICE_TASKS must be 0 or 1)
endif
IPC_RECV_WORKER ?= $(IPC_CLOCK_QUERY)
ifeq ($(IPC_RECV_WORKER),1)
ifneq ($(IPC_ENDPOINTS),1)
$(error IPC_RECV_WORKER=1 requires IPC_ENDPOINTS=1)
endif
SHELL_FLAGS += -DOS_IPC_RECV_WORKER=1
else ifneq ($(IPC_RECV_WORKER),0)
$(error IPC_RECV_WORKER must be 0 or 1)
endif
IPC_DISCOVERY ?= $(IPC_ENDPOINTS)
ifeq ($(IPC_DISCOVERY),1)
ifneq ($(IPC_ENDPOINTS),1)
$(error IPC_DISCOVERY=1 requires IPC_ENDPOINTS=1)
endif
else ifneq ($(IPC_DISCOVERY),0)
$(error IPC_DISCOVERY must be 0 or 1)
endif
SHELL_FLAGS += -DOS_IPC_DISCOVERY=$(IPC_DISCOVERY)
# Private anonymous storage; linked but no initialization or boot action.
ANON_OBJECTS ?= 1
ifeq ($(ANON_OBJECTS),1)
OBJECTS += $(BUILD)/obj/src/kernel/anon_object.rs.obj
else ifneq ($(ANON_OBJECTS),0)
$(error ANON_OBJECTS must be 0 or 1)
endif
SHELL_FLAGS += -DOS_ANON_OBJECTS=$(ANON_OBJECTS)
ANON_VIEWS ?= $(ANON_OBJECTS)
ifeq ($(ANON_VIEWS),1)
ifneq ($(ANON_OBJECTS),1)
$(error ANON_VIEWS=1 requires ANON_OBJECTS=1)
endif
else ifneq ($(ANON_VIEWS),0)
$(error ANON_VIEWS must be 0 or 1)
endif
SHELL_FLAGS += -DOS_ANON_VIEWS=$(ANON_VIEWS)
ANON_QUOTAS ?= 0
ifeq ($(ANON_QUOTAS),1)
ifneq ($(ANON_OBJECTS),1)
$(error ANON_QUOTAS=1 requires ANON_OBJECTS=1)
endif
SHELL_FLAGS += -DOS_ANON_QUOTAS=1
else ifneq ($(ANON_QUOTAS),0)
$(error ANON_QUOTAS must be 0 or 1)
endif
EVENT_SETS ?= 1
ifeq ($(EVENT_SETS),1)
OBJECTS += $(BUILD)/obj/src/kernel/event_set.rs.obj
else ifneq ($(EVENT_SETS),0)
$(error EVENT_SETS must be 0 or 1)
endif
MEM_PRESSURE_EVENTS ?= 0
ifneq ($(MEM_PRESSURE_EVENTS),0)
ifneq ($(MEM_PRESSURE_EVENTS)$(EVENT_SETS),11)
$(error MEM_PRESSURE_EVENTS must be 0 or 1 and requires EVENT_SETS=1)
endif
endif
SHELL_FLAGS += -DOS_EVENT_SETS=$(EVENT_SETS) -DOS_MEM_PRESSURE_EVENTS=$(MEM_PRESSURE_EVENTS)
IPC_EVENTS ?= $(if $(filter 11,$(IPC_ENDPOINTS)$(EVENT_SETS)),1,0)
ifeq ($(IPC_EVENTS),1)
ifneq ($(IPC_ENDPOINTS)$(EVENT_SETS),11)
$(error IPC_EVENTS=1 requires IPC_ENDPOINTS=1 and EVENT_SETS=1)
endif
else ifneq ($(IPC_EVENTS),0)
$(error IPC_EVENTS must be 0 or 1)
endif
SHELL_FLAGS += -DOS_IPC_EVENTS=$(IPC_EVENTS)
ifeq ($(IPC_CLOCK_QUERY),1)
ifneq ($(IPC_EVENTS)$(IPC_RECV_WORKER)$(SHELL_TOOLS),111)
$(error IPC_CLOCK_QUERY=1 requires IPC_EVENTS=1, IPC_RECV_WORKER=1 and SHELL_TOOLS=1)
endif
SHELL_FLAGS += -DOS_IPC_CLOCK_QUERY=1
endif
IPC_WRITABLE ?= 0
ifeq ($(IPC_WRITABLE),1)
ifneq ($(IPC_EVENTS),1)
$(error IPC_WRITABLE=1 requires IPC_EVENTS=1)
endif
SHELL_FLAGS += -DOS_IPC_WRITABLE=1
else ifneq ($(IPC_WRITABLE),0)
$(error IPC_WRITABLE must be 0 or 1)
endif
# Configuration publication and its event bridge also build independently.
CONFIG_EVENTS ?= $(if $(filter 11,$(CONFIG_SNAPSHOT)$(EVENT_SETS)),1,0)
ifeq ($(CONFIG_EVENTS),1)
ifneq ($(CONFIG_SNAPSHOT)$(EVENT_SETS),11)
$(error CONFIG_EVENTS=1 requires CONFIG_SNAPSHOT=1 and EVENT_SETS=1)
endif
else ifneq ($(CONFIG_EVENTS),0)
$(error CONFIG_EVENTS must be 0 or 1)
endif
SHELL_FLAGS += -DOS_CONFIG_EVENTS=$(CONFIG_EVENTS)
# Optional one-slot typed observer for cooperative kernel worker exit.
WORKER_EVENTS ?= $(EVENT_SETS)
ifeq ($(WORKER_EVENTS),1)
ifneq ($(EVENT_SETS),1)
$(error WORKER_EVENTS=1 requires EVENT_SETS=1)
endif
else ifneq ($(WORKER_EVENTS),0)
$(error WORKER_EVENTS must be 0 or 1)
endif
SHELL_FLAGS += -DOS_WORKER_EVENTS=$(WORKER_EVENTS)
# The bridge can be cut without removing either provider.
PIPE_FD_EVENTS ?= $(if $(filter 11,$(PIPE_FDS)$(EVENT_SETS)),1,0)
ifeq ($(PIPE_FD_EVENTS),1)
ifneq ($(PIPE_FDS)$(EVENT_SETS),11)
$(error PIPE_FD_EVENTS=1 requires PIPE_FDS=1 and EVENT_SETS=1)
endif
else ifneq ($(PIPE_FD_EVENTS),0)
$(error PIPE_FD_EVENTS must be 0 or 1)
endif
SHELL_FLAGS += -DOS_PIPE_FD_EVENTS=$(PIPE_FD_EVENTS)
PIPE_FD_WRITABLE ?= $(PIPE_FD_EVENTS)
ifeq ($(PIPE_FD_WRITABLE),1)
ifneq ($(PIPE_FD_EVENTS),1)
$(error PIPE_FD_WRITABLE=1 requires PIPE_FD_EVENTS=1)
endif
else ifneq ($(PIPE_FD_WRITABLE),0)
$(error PIPE_FD_WRITABLE must be 0 or 1)
endif
SHELL_FLAGS += -DOS_PIPE_FD_WRITABLE=$(PIPE_FD_WRITABLE)
ifeq ($(PTY_PAIRS)$(EVENT_SETS),11)
SHELL_FLAGS += -DOS_PTY_EVENTS=1
else
SHELL_FLAGS += -DOS_PTY_EVENTS=0
endif
PTY_WRITABLE ?= $(if $(filter 11,$(PTY_PAIRS)$(EVENT_SETS)),1,0)
ifeq ($(PTY_WRITABLE),1)
ifneq ($(PTY_PAIRS)$(EVENT_SETS),11)
$(error PTY_WRITABLE=1 requires PTY_PAIRS=1 and EVENT_SETS=1)
endif
else ifneq ($(PTY_WRITABLE),0)
$(error PTY_WRITABLE must be 0 or 1)
endif
SHELL_FLAGS += -DOS_PTY_WRITABLE=$(PTY_WRITABLE)
# Optional master transaction readiness; reuses the typed PTY write source.
PTY_INPUT_READY ?= 0
ifeq ($(PTY_INPUT_READY),1)
ifneq ($(PTY_WRITABLE),1)
$(error PTY_INPUT_READY=1 requires PTY_WRITABLE=1)
endif
SHELL_FLAGS += -DOS_PTY_INPUT_READY=1
else ifneq ($(PTY_INPUT_READY),0)
$(error PTY_INPUT_READY must be 0 or 1)
endif
RAMFS_FDS ?= $(SHELL_RAMFS)
ifeq ($(RAMFS_FDS),1)
ifneq ($(SHELL_RAMFS),1)
$(error RAMFS_FDS=1 requires SHELL_RAMFS=1)
endif
else ifneq ($(RAMFS_FDS),0)
$(error RAMFS_FDS must be 0 or 1)
endif
SHELL_FLAGS += -DOS_RAMFS_FDS=$(RAMFS_FDS)
RAMFS_NOTIFY ?= $(if $(filter 11,$(RAMFS_FDS)$(EVENT_SETS)),1,0)
ifeq ($(RAMFS_NOTIFY),1)
ifneq ($(RAMFS_FDS)$(EVENT_SETS),11)
$(error RAMFS_NOTIFY=1 requires RAMFS_FDS=1 and EVENT_SETS=1)
endif
else ifneq ($(RAMFS_NOTIFY),0)
$(error RAMFS_NOTIFY must be 0 or 1)
endif
SHELL_FLAGS += -DOS_RAMFS_NOTIFY=$(RAMFS_NOTIFY)
# Opt in to four independent VFS subscriptions; default retains one.
RAMFS_MULTI_WATCH ?= 0
ifeq ($(RAMFS_MULTI_WATCH),1)
ifneq ($(RAMFS_NOTIFY),1)
$(error RAMFS_MULTI_WATCH=1 requires RAMFS_NOTIFY=1)
endif
SHELL_FLAGS += -DOS_RAMFS_MULTI_WATCH=1
else ifneq ($(RAMFS_MULTI_WATCH),0)
$(error RAMFS_MULTI_WATCH must be 0 or 1)
endif
RAMFS_RENAME ?= $(SHELL_RAMFS)
ifeq ($(RAMFS_RENAME),1)
ifneq ($(SHELL_RAMFS),1)
$(error RAMFS_RENAME=1 requires SHELL_RAMFS=1)
endif
else ifneq ($(RAMFS_RENAME),0)
$(error RAMFS_RENAME must be 0 or 1)
endif
SHELL_FLAGS += -DOS_RAMFS_RENAME=$(RAMFS_RENAME)
# Explicit trusted-kernel RAMFS removal with the existing watcher.
RAMFS_DELETE_NOTIFY ?= 0
ifeq ($(RAMFS_DELETE_NOTIFY),1)
ifneq ($(SHELL_RAMFS)$(RAMFS_NOTIFY),11)
$(error RAMFS_DELETE_NOTIFY=1 requires SHELL_RAMFS=1 and RAMFS_NOTIFY=1)
endif
else ifneq ($(RAMFS_DELETE_NOTIFY),0)
$(error RAMFS_DELETE_NOTIFY must be 0 or 1)
endif
SHELL_FLAGS += -DOS_RAMFS_DELETE_NOTIFY=$(RAMFS_DELETE_NOTIFY)
# Per-terminal consumer of the existing, explicitly selected RAMFS feed.
RAMFS_WATCH_SHELL ?= 0
ifeq ($(RAMFS_WATCH_SHELL),1)
ifneq ($(RAMFS_NOTIFY),1)
$(error RAMFS_WATCH_SHELL=1 requires RAMFS_NOTIFY=1)
endif
SHELL_FLAGS += -DOS_RAMFS_WATCH_SHELL=1
else ifneq ($(RAMFS_WATCH_SHELL),0)
$(error RAMFS_WATCH_SHELL must be 0 or 1)
endif
# Also feed successful maintenance-Shell writes to the existing watches.
RAMFS_SHELL_COMMIT ?= 0
ifeq ($(RAMFS_SHELL_COMMIT),1)
ifneq ($(RAMFS_WATCH_SHELL),1)
$(error RAMFS_SHELL_COMMIT=1 requires RAMFS_WATCH_SHELL=1)
endif
SHELL_FLAGS += -DOS_RAMFS_SHELL_COMMIT=1
else ifneq ($(RAMFS_SHELL_COMMIT),0)
$(error RAMFS_SHELL_COMMIT must be 0 or 1)
endif
# Trusted caller-owned versioned snapshot refresh; no shared content store.
RAMFS_REFRESH ?= 0
ifeq ($(RAMFS_REFRESH),1)
ifneq ($(SHELL_RAMFS),1)
$(error RAMFS_REFRESH=1 requires SHELL_RAMFS=1)
endif
SHELL_FLAGS += -DOS_RAMFS_REFRESH=1
else ifneq ($(RAMFS_REFRESH),0)
$(error RAMFS_REFRESH must be 0 or 1)
endif
# Trusted regular-file timestamps from the running wall clock.
RAMFS_TIMES ?= 0
ifeq ($(RAMFS_TIMES),1)
ifneq ($(SHELL_RAMFS),1)
$(error RAMFS_TIMES=1 requires SHELL_RAMFS=1)
endif
SHELL_FLAGS += -DOS_RAMFS_TIMES=1
else ifneq ($(RAMFS_TIMES),0)
$(error RAMFS_TIMES must be 0 or 1)
endif
# Internal, explicit RAMFS-only import; no default path or boot action.
CONFIG_IMPORT ?= $(if $(filter 11,$(CONFIG_SNAPSHOT)$(RAMFS_FDS)),1,0)
ifeq ($(CONFIG_IMPORT),1)
ifneq ($(CONFIG_SNAPSHOT)$(RAMFS_FDS),11)
$(error CONFIG_IMPORT=1 requires CONFIG_SNAPSHOT=1 and RAMFS_FDS=1)
endif
else ifneq ($(CONFIG_IMPORT),0)
$(error CONFIG_IMPORT must be 0 or 1)
endif
SHELL_FLAGS += -DOS_CONFIG_IMPORT=$(CONFIG_IMPORT)
# Internal, explicit read-only import from the unique installed DATA source.
CONFIG_DATA_IMPORT ?= $(if $(filter 11,$(CONFIG_SNAPSHOT)$(SHELL_FAT32)),1,0)
ifeq ($(CONFIG_DATA_IMPORT),1)
ifneq ($(CONFIG_SNAPSHOT)$(SHELL_FAT32),11)
$(error CONFIG_DATA_IMPORT=1 requires CONFIG_SNAPSHOT=1 and SHELL_FAT32=1)
endif
else ifneq ($(CONFIG_DATA_IMPORT),0)
$(error CONFIG_DATA_IMPORT must be 0 or 1)
endif
SHELL_FLAGS += -DOS_CONFIG_DATA_IMPORT=$(CONFIG_DATA_IMPORT)
ifneq ($(filter 1,$(CONFIG_IMPORT) $(CONFIG_DATA_IMPORT)),)
OBJECTS += $(BUILD)/obj/src/kernel/config/import.c.obj
endif
RAMFS_DIR_FDS ?= $(SHELL_RAMFS)
ifeq ($(RAMFS_DIR_FDS),1)
ifneq ($(SHELL_RAMFS),1)
$(error RAMFS_DIR_FDS=1 requires SHELL_RAMFS=1)
endif
else ifneq ($(RAMFS_DIR_FDS),0)
$(error RAMFS_DIR_FDS must be 0 or 1)
endif
SHELL_FLAGS += -DOS_RAMFS_DIR_FDS=$(RAMFS_DIR_FDS)
# Optional volatile one-page RAMFS bodies and immutable large reads.
RAMFS_PAGES ?= 0
ifeq ($(RAMFS_PAGES),1)
ifneq ($(SHELL_RAMFS),1)
$(error RAMFS_PAGES=1 requires SHELL_RAMFS=1)
endif
SHELL_FLAGS += -DOS_RAMFS_PAGES=1
else ifneq ($(RAMFS_PAGES),0)
$(error RAMFS_PAGES must be 0 or 1)
endif
ARCH_FLAGS := --target=$(TARGET) -Iinclude -I$(BUILD)/generated $(SHELL_FLAGS)
ifeq ($(REPRODUCIBLE),1)
# CodeView records both the compilation directory and S_OBJNAME. Pass the
# latter to cc1 explicitly: the driver alone can leave the record empty.
override REPRO_BASE_FLAGS := $(ARCH_FLAGS)
override ARCH_FLAGS = -ffile-compilation-dir=/MeridianOS \
    $(if $(filter %.S.obj,$@),,-Xclang -object-file-name=/MeridianOS/$@) $(REPRO_BASE_FLAGS)
override LLD_LINK := $(LLD_LINK) /pdbsourcepath:/MeridianOS
endif
OBJECTS += $(BUILD)/obj/src/kernel/slab.rs.obj
OBJECTS += $(BUILD)/obj/src/kernel/dma.rs.obj
OBJECTS += $(BUILD)/obj/src/kernel/pci_io.rs.obj
ifeq ($(TRUST_RDSEED),1)
OBJECTS += $(BUILD)/obj/src/kernel/random.rs.obj
endif
ifeq ($(SHELL_TOOLS),1)
OBJECTS += $(BUILD)/obj/src/kernel/partuuid.rs.obj
endif
ifeq ($(EXT4_PROBE),1)
OBJECTS += $(BUILD)/obj/src/kernel/ext4_probe.rs.obj
endif
ifneq ($(SHELL_RAMFS)$(SHELL_FAT32),00)
OBJECTS += $(BUILD)/obj/src/kernel/vfs_read.rs.obj
endif
ifeq ($(SHELL_RAMFS),1)
OBJECTS += $(BUILD)/obj/$(RUST_RAMFS).obj
endif
ifeq ($(SHELL_FAT32),1)
OBJECTS += $(BUILD)/obj/src/kernel/fat32.rs.obj
endif
HOST_RAMFS := $(BUILD)/host/ramfs.o
HOST_CLOCK := $(BUILD)/host/clock.o
HOST_TTY := $(BUILD)/host/tty_input.o
HOST_PIXEL := $(BUILD)/host/pixel_codec.o
DEPS := $(OBJECTS:.obj=.d)

.PHONY: all sdk sdk-dist sdk-scope sdk-arena iso live-usb usb tools tools-dir uefi bios clean run run-bios debug debug-bios check smoke smoke-uefi smoke-bios
all: uefi bios $(VIRTIO_TEST)

sdk: $(SDK_BYTES_HEADERS) $(SDK_BYTES_ARCHIVE)

# Host-side relocatable component settings shared by the SDK handoffs.
# No startup files, target core, host toolchain or build caches.
SDK_COMPONENT_FILES := clang.rsp cxx.rsp rustc.rsp component.ld
SDK_COMPONENT_DIR := share/meridian/targets/x86_64
sdk-dist: $(addprefix $(SDK_DIST)/include/meridian/,$(notdir $(SDK_BYTES_HEADERS))) \
          $(SDK_DIST)/lib/libmeridian_bytes_v1.a $(SDK_DIST)/share/meridian/BUILDING.md \
          $(addprefix $(SDK_DIST)/share/meridian/rust/,$(notdir $(SDK_BYTES_RUST))) \
          $(addprefix $(SDK_DIST)/$(SDK_COMPONENT_DIR)/,$(SDK_COMPONENT_FILES))

$(SDK_DIST)/$(SDK_COMPONENT_DIR)/%: sdk/targets/x86_64/%
	@mkdir -p "$(@D)"
	cp "$<" "$@"

$(SDK_BYTES_HEADERS): $(SDK)/include/meridian/%.h: sdk/include/meridian/%.h
	@mkdir -p "$(@D)"
	cp "$<" "$@"

$(SDK_DIST)/include/meridian/%.h: $(SDK)/include/meridian/%.h
	@mkdir -p "$(@D)"
	cp "$<" "$@"

$(SDK_DIST)/lib/libmeridian_bytes_v1.a: $(SDK_BYTES_ARCHIVE)
	@mkdir -p "$(@D)"
	cp "$<" "$@"

$(SDK_DIST)/share/meridian/BUILDING.md: sdk/BUILDING.md
	@mkdir -p "$(@D)"
	cp "$<" "$@"

$(SDK_DIST)/share/meridian/rust/%.rs: sdk/rust/%.rs
	@mkdir -p "$(@D)"
	cp "$<" "$@"

$(SDK)/obj/start_data.o: $(SDK_START_DATA_HEADER)
$(SDK)/obj/start_pack.o: $(SDK_START_PACK_HEADER) $(SDK_START_DATA_HEADER)
$(SDK)/obj/decimal.o: $(SDK_DECIMAL_HEADER)
$(SDK_BYTES_OBJECTS): $(SDK)/obj/%.o: sdk/src/%.c $(SDK_ABI_HEADER) $(SDK_BYTES_HEADER) Makefile
	@mkdir -p "$(@D)"
	$(CLANG) --target=$(SDK_TARGET) -std=c17 -O2 -ffreestanding -fno-builtin \
	    -fno-stack-protector -fno-ident -fno-unwind-tables -fno-asynchronous-unwind-tables \
	    -Wall -Wextra -Werror -I"$(SDK)/include" -c "$<" -o "$@"

$(SDK_BYTES_ARCHIVE): $(SDK_BYTES_OBJECTS)
	@mkdir -p "$(@D)"
	rm -f "$@.tmp"
	$(SDK_AR) rcsD "$@.tmp" $^
	mv -f "$@.tmp" "$@"

# Standalone three-language project. Staging needs no Rust installation;
# the copied project builds standalone relocatable components.
SDK_COMMAND := sdk/rust/command_v1.rs
SDK_LINES := $(BUILD)/sdk-lines
SDK_LINES_INPUTS := README.md lines.h lines.c input.c lifetime.cpp fold.rs \
                    arguments.h arguments.rs tail.c
.PHONY: sdk-lines
sdk-lines: sdk sdk-scope sdk-arena
	@mkdir -p "$(SDK_LINES)/include/meridian" "$(SDK_LINES)/lib" "$(SDK_LINES)/rust" "$(SDK_LINES)/$(SDK_COMPONENT_DIR)"
	cp -p $(addprefix sdk/targets/x86_64/,$(SDK_COMPONENT_FILES)) "$(SDK_LINES)/$(SDK_COMPONENT_DIR)/"
	cp -p $(addprefix sdk/examples/lines/,Makefile $(SDK_LINES_INPUTS)) "$(SDK_LINES)/"
	cp -p $(SDK_BYTES_HEADERS) "$(SDK_SCOPE_HEADER)" "$(SDK_ARENA_HEADER)" "$(SDK_LINES)/include/meridian/"
	cp -p "$(SDK_BYTES_ARCHIVE)" "$(SDK_SCOPE_ARCHIVE)" "$(SDK_ARENA_ARCHIVE)" "$(SDK_LINES)/lib/"
	cp -p $(SDK_BYTES_RUST) $(SDK_COMMAND) "$(SDK_LINES)/rust/"

# Optional user-space foreground Shell component. Not linked into the kernel,
# the early sample, or media. Its private runtime callbacks are not a trap.
LD_LLD ?= ld.lld
NM ?= nm
MSH := $(BUILD)/native-shell
MSH_TARGET := sdk/targets/x86_64
.PHONY: native-shell
native-shell: $(MSH)/shell.o

$(MSH)/parse.o: src/user/shell/parse.rs $(SDK_COMMAND) $(SDK_BYTES_RUST) $(MSH_TARGET)/rustc.rsp Makefile
	@mkdir -p "$(@D)"
	$(RUSTC) @"$(MSH_TARGET)/rustc.rsp" "$<" -o "$@"

$(MSH)/loop.o: src/user/shell/loop.c src/user/shell/shell.h $(SDK_BYTES_HEADERS) $(MSH_TARGET)/clang.rsp Makefile
	@mkdir -p "$(@D)"
	$(CLANG) @"$(MSH_TARGET)/clang.rsp" -mno-red-zone -fpie -std=c17 -I"$(SDK)/include" -c "$<" -o "$@"

$(MSH)/shell.o: $(MSH)/loop.o $(MSH)/parse.o $(SDK_BYTES_ARCHIVE) $(MSH_TARGET)/component.ld Makefile
	$(LD_LLD) -m elf_x86_64 -r -static -T "$(MSH_TARGET)/component.ld" $(filter %.o %.a,$^) -o "$@.tmp"
	@missing=$$($(NM) -u "$@.tmp") || exit 1; \
	    if test -n "$$missing"; then printf '%s\n' "$$missing" >&2; exit 1; fi
	mv -f "$@.tmp" "$@"

include src/user/shell/native.mk
include src/user/args/native.mk
include src/user/init/native.mk
include src/user/logind/native.mk
include src/user/login_password/native.mk

# Optional sysroot for static components. Reuse the three existing archives;
# ship neither host tools nor startup objects nor a Rust toolchain sysroot.
SDK_ROOT_USR := $(BUILD)/sdk-sysroot/usr
SDK_ROOT_SHARE := $(SDK_ROOT_USR)/share/meridian
SDK_ROOT_PC := meridian-bytes.pc meridian-arena.pc meridian-scope.pc
.PHONY: sdk-sysroot
sdk-sysroot: sdk sdk-scope sdk-arena
	@mkdir -p "$(SDK_ROOT_USR)/include/meridian" "$(SDK_ROOT_USR)/lib/pkgconfig" \
	    "$(SDK_ROOT_SHARE)/rust" "$(SDK_ROOT_SHARE)/examples/lines" "$(SDK_ROOT_USR)/$(SDK_COMPONENT_DIR)"
	cp -p $(SDK_BYTES_HEADERS) "$(SDK_SCOPE_HEADER)" "$(SDK_ARENA_HEADER)" "$(SDK_ROOT_USR)/include/meridian/"
	cp -p "$(SDK_BYTES_ARCHIVE)" "$(SDK_SCOPE_ARCHIVE)" "$(SDK_ARENA_ARCHIVE)" "$(SDK_ROOT_USR)/lib/"
	cp -p $(addprefix sdk/targets/x86_64/,$(SDK_ROOT_PC)) "$(SDK_ROOT_USR)/lib/pkgconfig/"
	cp -p $(SDK_BYTES_RUST) $(SDK_COMMAND) "$(SDK_SCOPE_RUST_FFI)" $(SDK_ARENA_RUST) "$(SDK_ROOT_SHARE)/rust/"
	cp -p $(addprefix sdk/targets/x86_64/,$(SDK_COMPONENT_FILES) layout.ld) "$(SDK_ROOT_USR)/$(SDK_COMPONENT_DIR)/"
	cp -p $(addprefix sdk/examples/lines/,$(SDK_LINES_INPUTS)) "$(SDK_ROOT_SHARE)/examples/lines/"
	cp -p sdk/SYSROOT.md sdk/BUILDING.md sdk/SCOPE.md sdk/ARENA.md "$(SDK_ROOT_SHARE)/"

include src/user/storage_services/native.mk

# Optional standalone C++17 library; not part of the bytes dist or guest.
sdk-scope: $(SDK_SCOPE_HEADER) $(SDK_SCOPE_ARCHIVE) $(SDK_SCOPE_RUST_FFI) \
           $(SDK_SCOPE)/share/meridian/SCOPE.md

$(SDK_SCOPE_HEADER): sdk/include/meridian/scope.h
	@mkdir -p "$(@D)"
	cp "$<" "$@"

$(SDK_SCOPE)/share/meridian/SCOPE.md: sdk/SCOPE.md
	@mkdir -p "$(@D)"
	cp "$<" "$@"

$(SDK_SCOPE_RUST_FFI): sdk/rust/scope_v1.rs
	@mkdir -p "$(@D)"
	cp "$<" "$@"

$(SDK_SCOPE_OBJECT): sdk/src/scope.cpp $(SDK_SCOPE_HEADER) Makefile
	@mkdir -p "$(@D)"
	$(CLANGXX) --target=$(SDK_TARGET) -std=c++17 -O2 -ffreestanding -fno-builtin -nostdinc++ \
	    -fno-exceptions -fno-rtti -fno-threadsafe-statics -fno-use-cxa-atexit \
	    -fno-stack-protector -fno-ident -fno-unwind-tables -fno-asynchronous-unwind-tables \
	    -Wall -Wextra -Werror -I"$(SDK_SCOPE)/include" -c "$<" -o "$@"

$(SDK_SCOPE_ARCHIVE): $(SDK_SCOPE_OBJECT)
	@mkdir -p "$(@D)"
	rm -f "$@.tmp"
	$(SDK_AR) rcsD "$@.tmp" "$<"
	mv -f "$@.tmp" "$@"

# Optional caller-buffer arena; not part of the bytes dist or guest.
sdk-arena: $(SDK_ARENA_HEADER) $(SDK_ARENA_ARCHIVE) $(SDK_ARENA_RUST) \
           $(SDK_ARENA)/share/meridian/ARENA.md

$(SDK_ARENA_HEADER): sdk/include/meridian/arena.h
	@mkdir -p "$(@D)"
	cp "$<" "$@"

$(SDK_ARENA)/share/meridian/ARENA.md: sdk/ARENA.md
	@mkdir -p "$(@D)"
	cp "$<" "$@"

$(SDK_ARENA_RUST): $(SDK_ARENA)/share/meridian/rust/%.rs: sdk/rust/%.rs
	@mkdir -p "$(@D)"
	cp "$<" "$@"

$(SDK_ARENA_OBJECT): sdk/src/arena.c $(SDK_ARENA_HEADER) Makefile
	@mkdir -p "$(@D)"
	$(CLANG) --target=$(SDK_TARGET) -std=c17 -O2 -ffreestanding -fno-builtin \
	    -fno-stack-protector -fno-ident -fno-unwind-tables -fno-asynchronous-unwind-tables \
	    -Wall -Wextra -Werror -I"$(SDK_ARENA)/include" -c "$<" -o "$@"

$(SDK_ARENA_ARCHIVE): $(SDK_ARENA_OBJECT)
	@mkdir -p "$(@D)"
	rm -f "$@.tmp"
	$(SDK_AR) rcsD "$@.tmp" "$<"
	mv -f "$@.tmp" "$@"

# A bridge object must be rebuilt when either optional module is switched in
# the same build directory. Keep the default Make target above these rules.
ifeq ($(PTY_PAIRS)$(EVENT_SETS),11)
$(BUILD)/obj/src/kernel/pty.rs.obj $(BUILD)/obj/src/kernel/event_set.rs.obj: RUST_MODULE_FLAGS := --cfg os_pty_events
endif
ifeq ($(PTY_WRITABLE),1)
$(BUILD)/obj/src/kernel/pty.rs.obj $(BUILD)/obj/src/kernel/event_set.rs.obj: RUST_MODULE_FLAGS += --cfg os_pty_writable
endif
ifeq ($(PTY_INPUT_READY),1)
# The PTY unit is linked into Live twice. Keep the default provider unchanged.
$(BUILD)/obj/src/kernel/pty.rs.obj: RUST_MODULE_FLAGS += --cfg os_pty_input_ready -C opt-level=s
endif
ifeq ($(PTY_TTY_QUERY),1)
$(BUILD)/obj/src/kernel/pty.rs.obj: private RUST_MODULE_FLAGS += --cfg os_pty_tty_query
$(BUILD)/obj/src/kernel/pty.rs.obj: src/kernel/pty/query.rs
$(BUILD)/obj/src/kernel/pty/query.c.obj: private CFLAGS += -Oz
$(BUILD)/obj/src/kernel/pty/query.c.obj: $(VERSION_HEADER)
endif
ifeq ($(PTY_LINE_CLEAR),1)
$(BUILD)/obj/src/kernel/pty.rs.obj: RUST_MODULE_FLAGS += --cfg os_pty_line_clear
endif
$(BUILD)/obj/src/kernel/process.rs.obj: private RUST_MODULE_FLAGS += -C opt-level=s
$(BUILD)/obj/src/kernel/sched_policy.rs.obj: $(SHELL_CONFIG)
ifeq ($(SCHED_TTY_BUDGET),1)
$(BUILD)/obj/src/kernel/sched_policy.rs.obj: private RUST_MODULE_FLAGS += --cfg os_sched_tty_budget
endif
$(BUILD)/obj/src/kernel/pty.rs.obj $(BUILD)/obj/src/kernel/event_set.rs.obj $(BUILD)/obj/src/kernel/timer.rs.obj: $(SHELL_CONFIG)
ifeq ($(MEM_PRESSURE_EVENTS),1)
$(BUILD)/obj/src/kernel/event_set.rs.obj: RUST_MODULE_FLAGS += --cfg os_mem_pressure_events
endif
ifeq ($(WORKER_EVENTS),1)
$(BUILD)/obj/src/kernel/event_set.rs.obj $(BUILD)/obj/src/kernel/timer.rs.obj: RUST_MODULE_FLAGS += --cfg os_worker_events
endif
ifeq ($(PIPE_FDS),1)
$(BUILD)/obj/src/kernel/pipe.rs.obj: RUST_MODULE_FLAGS := --cfg os_pipe_fds
endif
ifeq ($(PIPE_FD_EVENTS),1)
$(BUILD)/obj/src/kernel/pipe.rs.obj $(BUILD)/obj/src/kernel/event_set.rs.obj: RUST_MODULE_FLAGS += --cfg os_pipe_fd_events
endif
ifeq ($(PIPE_FD_WRITABLE),1)
$(BUILD)/obj/src/kernel/pipe.rs.obj $(BUILD)/obj/src/kernel/event_set.rs.obj: RUST_MODULE_FLAGS += --cfg os_pipe_fd_writable
endif
$(BUILD)/obj/src/kernel/pipe.rs.obj: $(SHELL_CONFIG) src/kernel/pipe_fd.rs
ifeq ($(IPC_EVENTS),1)
$(BUILD)/obj/src/kernel/ipc.rs.obj $(BUILD)/obj/src/kernel/event_set.rs.obj: RUST_MODULE_FLAGS += --cfg os_ipc_events
endif
ifeq ($(IPC_WRITABLE),1)
$(BUILD)/obj/src/kernel/ipc.rs.obj $(BUILD)/obj/src/kernel/event_set.rs.obj: RUST_MODULE_FLAGS += --cfg os_ipc_writable
endif
ifeq ($(IPC_DISCOVERY),1)
$(BUILD)/obj/src/kernel/ipc.rs.obj: RUST_MODULE_FLAGS += --cfg os_ipc_discovery
endif
ifeq ($(IPC_RECV_WORKER),1)
$(BUILD)/obj/src/kernel/ipc.rs.obj: RUST_MODULE_FLAGS += --cfg os_ipc_recv_worker
endif
$(BUILD)/obj/src/kernel/ipc.rs.obj: $(SHELL_CONFIG)
ifeq ($(ANON_VIEWS),1)
$(BUILD)/obj/src/kernel/anon_object.rs.obj: RUST_MODULE_FLAGS += --cfg os_anon_views
endif
ifeq ($(ANON_QUOTAS),1)
$(BUILD)/obj/src/kernel/anon_object.rs.obj: RUST_MODULE_FLAGS += --cfg os_anon_quotas
endif
$(BUILD)/obj/src/kernel/anon_object.rs.obj: $(SHELL_CONFIG)

ifeq ($(CONFIG_EVENTS),1)
$(BUILD)/obj/src/kernel/config.rs.obj $(BUILD)/obj/src/kernel/event_set.rs.obj: RUST_MODULE_FLAGS += --cfg os_config_events
endif
ifneq ($(filter 1,$(CONFIG_IMPORT) $(CONFIG_DATA_IMPORT)),)
$(BUILD)/obj/src/kernel/config.rs.obj: RUST_MODULE_FLAGS += --cfg os_config_import
endif
$(BUILD)/obj/src/kernel/config.rs.obj: $(SHELL_CONFIG)
ifeq ($(ACCOUNT_SEED),1)
$(BUILD)/obj/src/kernel/accounts.rs.obj: private RUST_MODULE_FLAGS += --cfg os_account_seed -C opt-level=s
$(BUILD)/obj/src/kernel/accounts.rs.obj: src/kernel/accounts/seed.rs
$(BUILD)/obj/src/kernel/accounts/seed.c.obj: private CFLAGS += -Oz
endif
$(BUILD)/obj/src/kernel/accounts.rs.obj: $(SHELL_CONFIG)

# The receipt checker shares the syntax but never infers a version from Git.
mrd_version_pattern = ^v[0-9]+\.[0-9]+\.[0-9]+$$
define mrd_check_version
if [ "$${#version}" -gt 48 ] || { [ "$$version" != dev ] && ! printf '%s' "$$version" | grep -zEq "$$pattern"; }; then \
  echo 'Expected VERSION=dev or vMAJOR.MINOR.PATCH (48 characters maximum)' >&2; exit 1; \
fi
endef

# Re-evaluate on every build (including a tag change without a checkout).
# Only touch the header if the value changed, so incremental builds stay cheap.
.PHONY: version-force
$(VERSION_HEADER): version-force
	@set -eu; export LC_ALL=C; \
	  version=$$VERSION; pattern='$(mrd_version_pattern)'; \
	  if [ -z "$$version" ] && [ -e .git ]; then \
	    version=$$(git tag --points-at HEAD --sort=-version:refname --list 'v*' 2>/dev/null | grep -Em1 "$$pattern" || :); \
	  fi; \
	  version=$${version:-dev}; \
	  $(mrd_check_version); \
	  mkdir -p '$(@D)'; \
	  printf '#define OS_BUILD_VERSION "%s"\n' "$$version" > '$@.tmp'; \
	  if cmp -s '$@.tmp' '$@'; then rm '$@.tmp'; else mv '$@.tmp' '$@'; fi

$(BUILD)/obj/src/kernel/main.c.obj $(BUILD)/obj/src/kernel/shell_tools.c.obj: $(VERSION_HEADER)

.PHONY: shell-config-force
$(SHELL_CONFIG): shell-config-force
	@mkdir -p $(@D)
	@printf '%s\n' '$(SHELL_FLAGS) $(LIVE_STORAGE_DIAG_FLAGS)$(if $(REPRO_ISO_DATE), repro=$(SOURCE_DATE_EPOCH))' > $@.tmp; \
	   if cmp -s $@.tmp $@; then rm $@.tmp; else mv $@.tmp $@; fi
uefi: $(EFI)
bios: $(BIOS)
iso: $(ISO)
live-usb usb: $(USB)

tools-dir:
	@printf '%s\n' '$(TOOLS)'

# Fetch only the listed raw files. Verify the entire tree before publishing
# it atomically, and use the same trusted manifest on offline cache hits.
tools:
	@set -eu; \
	printf '%s\n' '$(TOOLS_COMMIT)' | grep -Eq '^[0-9a-f]{40}$$' || \
		{ echo 'Expected a full archive tool commit SHA' >&2; exit 1; }; \
	verify() { (cd "$$1" && printf '%s\n' $(TOOLS_SHA256) | sed 's/:/  /' | sha256sum --strict --quiet -c -); }; \
	if [ ! -d "$(TOOLS)" ]; then \
		mkdir -p "$(dir $(TOOLS))"; \
		tmp=$$(mktemp -d "$(dir $(TOOLS)).fetch.XXXXXXXX"); \
		trap 'rm -rf -- "$$tmp"' EXIT; \
		curl -q --fail --silent --show-error --location --max-redirs 5 --proto '=https' --proto-redir '=https' \
			--connect-timeout 15 --max-time 45 --max-filesize 1048576 --retry 2 --retry-max-time 90 \
			--parallel --parallel-max 4 --fail-early --create-dirs \
			$(foreach file,$(TOOLS_FILES),--output "$$tmp/$(file)" "$(TOOLS_URL)/$(TOOLS_COMMIT)/$(file)"); \
		verify "$$tmp"; \
		mv -T "$$tmp" "$(TOOLS)" || test -d "$(TOOLS)"; \
	fi; \
	verify "$(TOOLS)" || \
		{ echo 'Damaged tools cache; run make clean and retry' >&2; exit 1; }; \
	echo "Meridian OS tools: $(TOOLS_REF) @ $(TOOLS_COMMIT)"

# Validate even cached inputs without forcing a rebuild on every invocation.
$(TOOLS)/%: | tools
	@test -f "$@"

# The Live PE includes the installed PE verbatim. Prefer compact code in
# the interactive Shell front end with Clang -Oz in both copies.
SHELL_SIZE_SOURCES := shell.c shell_disk.c shell_file_commands.c shell_files.c shell_glob.c shell_tools.c
$(addprefix $(BUILD)/obj/src/kernel/,$(addsuffix .obj,$(SHELL_SIZE_SOURCES))): private CFLAGS += -Oz
# The loader and PCI discovery code also occur twice in the Live PE.
# Keep the fixed BIOS payload bound without shrinking the driver set.
$(BUILD)/obj/src/boot/uefi.c.obj: private CFLAGS += -Oz
$(addprefix $(BUILD)/obj/src/arch/x86_64/,madt.c.obj pcie.c.obj pci_io.c.obj): private CFLAGS += -Oz
# Keep the optional IPC clock controller within the fixed BIOS Live limit.
$(BUILD)/obj/src/kernel/ipc_clock.c.obj: private CFLAGS += -Oz
# Optional QEMU root-port driver.
$(BUILD)/obj/src/arch/x86_64/rp_msix.c.obj: private CFLAGS += -Oz

$(BUILD)/obj/%.c.obj: %.c Makefile $(SHELL_CONFIG)
	@mkdir -p $(@D)
	$(CLANG) $(ARCH_FLAGS) $(CFLAGS) -MMD -MP -MF $(@:.obj=.d) -c $< -o $@

.PHONY: early
early: $(EARLY_IMAGE)

$(EARLY_IMAGE): src/user/x86_64/first.asm Makefile
	@mkdir -p $(@D)
	$(NASM) -f bin -Wall -Werror $< -o $@

$(BUILD)/native-clock.elf: src/user/x86_64/clock.asm Makefile $(SHELL_CONFIG)
	@mkdir -p $(@D)
	$(NASM) -f bin -Wall -Werror -DCLOCK_FX=$(NATIVE_CLOCK_FX) $< -o $@

$(BUILD)/native-parent.elf $(BUILD)/native-child.elf: $(BUILD)/native-%.elf: src/user/x86_64/wait.asm Makefile $(SHELL_CONFIG)
	@mkdir -p $(@D)
	$(NASM) -f bin -Wall -Werror -DPROGRAM_$*=1 -DWAIT_IPC=$(NATIVE_WAIT_IPC) \
	    -DWAIT_IPC_EXIT=$(NATIVE_WAIT_IPC_EXIT) $< -o $@

$(BUILD)/obj/src/boot/early.asm.obj: src/boot/early.asm $(EARLY_IMAGE) Makefile
	@mkdir -p $(@D)
	$(NASM) -f win64 -Wall -Werror -DEARLY_IMAGE='"$(EARLY_IMAGE)"' \
		-DEARLY_SUM=$$(cksum < '$(EARLY_IMAGE)' | cut -d' ' -f1) $< -o $@

$(BUILD)/obj/src/vendor/bearssl/notice.S.obj: src/vendor/bearssl/LICENSE.txt

$(BUILD)/obj/%.S.obj: %.S Makefile $(SHELL_CONFIG)
	@mkdir -p $(@D)
	$(CLANG) $(ARCH_FLAGS) -g -MMD -MP -MF $(@:.obj=.d) -c $< -o $@

$(BUILD)/obj/%.cpp.obj: %.cpp Makefile $(SHELL_CONFIG)
	@mkdir -p $(@D)
	$(CLANGXX) $(ARCH_FLAGS) $(CXXFLAGS_GUEST) -MMD -MP -MF $(@:.obj=.d) -c $< -o $@

$(HOST_PIXEL): $(PIXEL_CPP) include/os/pixel_codec.h Makefile
	@mkdir -p $(@D)
	$(HOST_CXX) -std=c++17 -ffreestanding -fno-exceptions -fno-rtti -Iinclude -Wall -Wextra -Werror -c $< -o $@

$(BUILD)/obj/src/kernel/ramfs.rs.obj $(BUILD)/obj/src/kernel/fat32.rs.obj: src/kernel/edit_text.rs src/kernel/remove_args.rs src/kernel/vfs_read_abi.rs
$(BUILD)/obj/src/kernel/fat32.rs.obj $(BUILD)/obj/src/kernel/fat32_diag.rs.obj: src/kernel/fat32_lfn.rs
# The deployment reuses the bounded snapshot pool. Its provider ABI
# must be compiled with exactly the same flags as module_services.c.
VFS_OBJECTS := $(BUILD)/obj/src/kernel/vfs_read.rs.obj $(BUILD)/installed-root/boot/vfs.obj
ifeq ($(RAMFS_FDS),1)
$(VFS_OBJECTS): RUST_MODULE_FLAGS := --cfg os_ramfs_fds
endif
ifeq ($(RAMFS_DIR_FDS),1)
$(VFS_OBJECTS): RUST_MODULE_FLAGS += --cfg os_ramfs_dir_fds
endif
ifeq ($(RAMFS_NOTIFY),1)
$(VFS_OBJECTS) $(BUILD)/obj/src/kernel/event_set.rs.obj $(BUILD)/obj/src/kernel/ramfs.rs.obj: RUST_MODULE_FLAGS += --cfg os_ramfs_notify
endif
ifeq ($(RAMFS_MULTI_WATCH),1)
$(VFS_OBJECTS): RUST_MODULE_FLAGS += --cfg os_ramfs_multi_watch
endif
ifeq ($(RAMFS_SHELL_COMMIT),1)
$(BUILD)/obj/src/kernel/ramfs.rs.obj $(VFS_OBJECTS): private RUST_MODULE_FLAGS += --cfg os_ramfs_shell_commit
endif
$(VFS_OBJECTS): $(SHELL_CONFIG) src/kernel/ramfs_fd.rs src/kernel/vfs_ramfs_watch.rs src/kernel/vfs_dir/ramfs_dir_fd.rs src/kernel/vfs_read_abi.rs src/kernel/vfs_trial.rs src/kernel/vfs_dir.rs
ifeq ($(VFS_EXT4_DATA),1)
$(VFS_OBJECTS) $(BUILD)/obj/src/kernel/ext4_probe.rs.obj: private RUST_MODULE_FLAGS += --cfg os_vfs_ext4_data
endif
ifeq ($(RAMFS_RENAME),1)
$(BUILD)/obj/src/kernel/ramfs.rs.obj $(VFS_OBJECTS): RUST_MODULE_FLAGS += --cfg os_ramfs_rename
endif
ifeq ($(RAMFS_DELETE_NOTIFY),1)
$(BUILD)/obj/src/kernel/ramfs.rs.obj $(VFS_OBJECTS): RUST_MODULE_FLAGS += --cfg os_ramfs_delete_notify
endif
ifeq ($(RAMFS_REFRESH),1)
$(BUILD)/obj/src/kernel/ramfs.rs.obj: RUST_MODULE_FLAGS += --cfg os_ramfs_refresh
endif
ifeq ($(RAMFS_TIMES),1)
$(BUILD)/obj/src/kernel/ramfs.rs.obj: src/kernel/ramfs_times.rs
$(BUILD)/obj/src/kernel/ramfs.rs.obj: private RUST_MODULE_FLAGS += --cfg os_ramfs_times
endif
ifeq ($(SHELL_RAMFS),1)
$(VFS_OBJECTS): RUST_MODULE_FLAGS += --cfg os_ramfs_conditional
endif
ifeq ($(RAMFS_PAGES),1)
$(BUILD)/obj/src/kernel/ramfs.rs.obj $(VFS_OBJECTS): src/kernel/ramfs_page.rs
$(VFS_OBJECTS): src/kernel/vfs_ramfs_cache.rs
# Keep both copies of the extended private provider bridge compact.
# No change to default builds or to Rust, boot and driver flags.
$(BUILD)/obj/src/kernel/module_services.c.obj $(LIVE)/module_services.obj: private CFLAGS += -Oz
$(BUILD)/obj/src/kernel/ramfs.rs.obj $(VFS_OBJECTS): private RUST_MODULE_FLAGS += --cfg os_ramfs_pages
endif
$(BUILD)/obj/src/kernel/ramfs.rs.obj: $(SHELL_CONFIG)
$(BUILD)/obj/src/kernel/ext4_probe.rs.obj: $(SHELL_CONFIG) src/kernel/vfs_read_abi.rs
# Only the maintenance catalog calls the empty-root metadata observation.
$(BUILD)/obj/src/kernel/ext4_probe.rs.obj: private RUST_MODULE_FLAGS += --cfg os_ext4_root_diag

$(BUILD)/obj/src/arch/x86_64/early_elf.rs.obj $(BUILD)/obj/src/kernel/user_space.rs.obj: src/kernel/early_plan.rs
$(BUILD)/obj/src/kernel/user_space.rs.obj: $(SHELL_CONFIG) src/arch/x86_64/user_tables.rs src/kernel/user_copy.rs
$(BUILD)/obj/src/kernel/early_proc.rs.obj: src/kernel/user_copy.rs

$(BUILD)/obj/src/kernel/process.rs.obj: $(SHELL_CONFIG)
$(BUILD)/obj/src/kernel/native_abi.rs.obj: $(SHELL_CONFIG) src/kernel/native_values.rs sdk/rust/native_v1.rs
ifeq ($(NATIVE_CONTEXT),1)
$(BUILD)/obj/src/kernel/process.rs.obj: src/kernel/process_native.rs src/kernel/native_values.rs \
    src/kernel/user_copy.rs src/arch/x86_64/native_context.rs sdk/rust/native_v1.rs
$(BUILD)/obj/src/kernel/process.rs.obj $(BUILD)/obj/src/kernel/user_space.rs.obj: private RUST_MODULE_FLAGS += --cfg os_native_context
# The Live PE also embeds the installed PE. Keep both copies compact.
$(BUILD)/obj/src/kernel/native_abi.rs.obj $(BUILD)/obj/src/kernel/user_space.rs.obj: private RUST_MODULE_FLAGS += -C opt-level=s
endif
ifeq ($(NATIVE_GATE),1)
$(BUILD)/obj/src/kernel/process.rs.obj: $(BUILD)/native-clock.elf
$(BUILD)/obj/src/kernel/process.rs.obj: private export MERIDIAN_NATIVE_CLOCK := $(abspath $(BUILD)/native-clock.elf)
$(BUILD)/obj/src/kernel/process.rs.obj $(BUILD)/obj/src/kernel/user_space.rs.obj: src/arch/x86_64/native_frame.rs
$(BUILD)/obj/src/kernel/process.rs.obj $(BUILD)/obj/src/kernel/user_space.rs.obj: private RUST_MODULE_FLAGS += --cfg os_native_gate
$(BUILD)/obj/src/arch/x86_64/native_gate.c.obj: private CFLAGS += -Oz
# Only this optional profile carries the gate twice (Live + installed).
# Compact existing event delivery without changing the enabled modules.
$(BUILD)/obj/src/kernel/event_set.rs.obj: private RUST_MODULE_FLAGS += -C opt-level=s
endif
ifeq ($(NATIVE_CLOCK_FX),1)
$(BUILD)/obj/src/kernel/process.rs.obj: private RUST_MODULE_FLAGS += --cfg os_native_clock_fx
endif
ifeq ($(NATIVE_WAIT_DIAG),1)
$(BUILD)/obj/src/kernel/process.rs.obj: src/kernel/native_family.rs $(BUILD)/native-parent.elf $(BUILD)/native-child.elf
$(BUILD)/obj/src/kernel/process.rs.obj: private RUST_MODULE_FLAGS += --cfg os_native_wait_diag
$(BUILD)/obj/src/kernel/process.rs.obj: private export MERIDIAN_NATIVE_PARENT := $(abspath $(BUILD)/native-parent.elf)
$(BUILD)/obj/src/kernel/process.rs.obj: private export MERIDIAN_NATIVE_CHILD := $(abspath $(BUILD)/native-child.elf)
endif
ifeq ($(NATIVE_WAIT_DIAG)$(NATIVE_HANDLES),11)
# Keep both Live copies while retaining every module and the BIOS limit.
$(BUILD)/obj/src/kernel/pty.rs.obj: private RUST_MODULE_FLAGS += -C opt-level=z
$(BUILD)/obj/src/kernel/scheduler.c.obj: private CFLAGS += -Oz
endif
ifeq ($(NATIVE_WAIT_IPC),1)
$(BUILD)/obj/src/kernel/process.rs.obj: src/kernel/native_family_ipc.rs
$(BUILD)/obj/src/kernel/process.rs.obj $(BUILD)/obj/src/kernel/user_space.rs.obj: private RUST_MODULE_FLAGS += --cfg os_native_wait_ipc
endif
$(BUILD)/obj/src/kernel/sync.rs.obj: $(SHELL_CONFIG)
ifeq ($(NATIVE_HANDLES),1)
$(BUILD)/obj/src/kernel/process.rs.obj: src/kernel/native_handles.rs src/kernel/native_channel.rs
$(BUILD)/obj/src/kernel/user_space.rs.obj: src/kernel/native_transaction.rs
$(BUILD)/obj/src/kernel/process.rs.obj $(BUILD)/obj/src/kernel/user_space.rs.obj: src/kernel/native_delivery.rs
$(BUILD)/obj/src/kernel/process.rs.obj $(BUILD)/obj/src/kernel/user_space.rs.obj: private RUST_MODULE_FLAGS += --cfg os_native_handles
$(BUILD)/obj/src/kernel/pipe.rs.obj: private RUST_MODULE_FLAGS += -C opt-level=s
endif
ifneq ($(filter 1,$(NATIVE_HANDLES) $(NATIVE_WAIT_DIAG) $(NATIVE_CLOCK_FX)),)
# Compact the registries and synchronization code in both copies of the Live PE.
$(BUILD)/obj/src/kernel/sync.rs.obj $(BUILD)/obj/src/kernel/module.rs.obj: private RUST_MODULE_FLAGS += -C opt-level=s
endif
ifeq ($(NATIVE_SESSIONS),1)
$(BUILD)/obj/src/kernel/process.rs.obj: src/kernel/native_sessions.rs
$(BUILD)/obj/src/kernel/process.rs.obj: private RUST_MODULE_FLAGS += --cfg os_native_sessions
# Both copies of the Live image carry account metadata and PTY support.
$(BUILD)/obj/src/kernel/accounts.rs.obj: private RUST_MODULE_FLAGS += -C opt-level=s
ifeq ($(NATIVE_WAIT_DIAG)$(NATIVE_HANDLES),11)
# Keep the pair's -z for PTY. Compact two additional, unchanged modules
# only when the session ledger and the family/handle code occur together.
$(BUILD)/obj/src/kernel/anon_object.rs.obj $(BUILD)/obj/src/kernel/config.rs.obj: private RUST_MODULE_FLAGS += -C opt-level=s
else
$(BUILD)/obj/src/kernel/pty.rs.obj: private RUST_MODULE_FLAGS += -C opt-level=s
endif
endif
ifeq ($(NATIVE_STREAMS),1)
$(BUILD)/obj/src/kernel/process.rs.obj: src/kernel/native_session_pty.rs
# Live includes two copies of the terminal and registry front ends.
# Keep the same providers, optimization of the PTY itself and BIOS limit.
$(addprefix $(BUILD)/obj/src/kernel/,tty.c.obj text.c.obj module_services.c.obj console.c.obj): private CFLAGS += -Oz
ifeq ($(NATIVE_GATE),1)
# Only this combination carries two copies of the hardware path as well.
$(BUILD)/obj/src/kernel/memory.c.obj: private CFLAGS += -Oz
endif
$(BUILD)/obj/src/kernel/user_space.rs.obj: src/kernel/native_stream_io.rs
$(BUILD)/obj/src/kernel/process.rs.obj $(BUILD)/obj/src/kernel/user_space.rs.obj: src/kernel/native_stream.rs
$(BUILD)/obj/src/kernel/process.rs.obj $(BUILD)/obj/src/kernel/user_space.rs.obj: private RUST_MODULE_FLAGS += --cfg os_native_streams
endif
$(BUILD)/obj/src/kernel/service_plan.rs.obj: src/kernel/service_order.rs
ifeq ($(SERVICE_TASKS),1)
$(BUILD)/obj/src/kernel/service_plan.rs.obj: src/kernel/service_tasks.rs
$(BUILD)/obj/src/kernel/process.rs.obj: src/kernel/process_service.rs
$(BUILD)/obj/src/kernel/service_plan.rs.obj $(BUILD)/obj/src/kernel/process.rs.obj: private RUST_MODULE_FLAGS += --cfg os_service_tasks
$(BUILD)/obj/src/kernel/service_plan.rs.obj: private RUST_MODULE_FLAGS += -C opt-level=s
endif
$(BUILD)/obj/src/kernel/service_plan.rs.obj $(BUILD)/obj/src/kernel/service_retry.rs.obj: $(SHELL_CONFIG)
ifeq ($(SERVICE_RETRY_POLICY)$(IPC_CLOCK_QUERY),11)
# Live contains an installed PE as well as its own copy of these query dependencies.
$(BUILD)/obj/src/kernel/service_plan.rs.obj $(BUILD)/obj/src/kernel/service_retry.rs.obj: private RUST_MODULE_FLAGS += -C opt-level=s
endif
# Keep IPC compact in both copies for process and early-exit profiles.
ifneq ($(filter 1,$(EARLY_RUN) $(SERVICE_TASKS) $(NATIVE_CONTEXT))$(filter 11,$(SERVICE_RETRY_POLICY)$(IPC_CLOCK_QUERY)),)
$(BUILD)/obj/src/kernel/ipc.rs.obj: private RUST_MODULE_FLAGS += -C opt-level=s
endif
$(BUILD)/obj/src/kernel/pty.rs.obj $(BUILD)/obj/src/kernel/pipe.rs.obj: src/kernel/byte_ring.rs

$(BUILD)/obj/src/kernel/module.rs.obj: $(SHELL_CONFIG)
ifeq ($(MODULE_STOP_DIAG),1)
$(BUILD)/obj/src/kernel/module.rs.obj: RUST_MODULE_FLAGS += --cfg os_module_stop_diag
endif

$(BUILD)/obj/%.rs.obj: %.rs rust-toolchain.toml Makefile
	@mkdir -p $(@D)
	$(RUSTC) $(RUST_KERNEL_FLAGS) $(RUST_MODULE_FLAGS) --target x86_64-unknown-uefi -C no-redzone=yes $< -o $@

$(BUILD)/obj/src/kernel/clock.rs.obj $(BUILD)/obj/src/kernel/civil_time.rs.obj: src/kernel/calendar_math.rs
$(BUILD)/obj/src/kernel/time_zones.rs.obj: src/kernel/calendar_math.rs
$(BUILD)/obj/src/kernel/time_zones.rs.obj: private RUST_MODULE_FLAGS += -C opt-level=z

$(HOST_CLOCK): src/kernel/clock.rs include/os/clock.h rust-toolchain.toml Makefile src/kernel/calendar_math.rs
	@mkdir -p $(@D)
	$(RUSTC) $(RUST_KERNEL_FLAGS) $< -o $@

$(HOST_TTY): $(RUST_TTY) include/os/tty_input.h rust-toolchain.toml Makefile
	@mkdir -p $(@D)
	$(RUSTC) $(RUST_KERNEL_FLAGS) $< -o $@

$(HOST_RAMFS): $(RUST_RAMFS) src/kernel/edit_text.rs src/kernel/remove_args.rs src/kernel/vfs_read_abi.rs include/os/ramfs.h rust-toolchain.toml Makefile
	@mkdir -p $(@D)
	$(RUSTC) $(RUST_KERNEL_FLAGS) $< -o $@

# Keep the ordinary PE and the separately requested D-029 template on
# the same link profile. Each output has its own map and PDB directory.
define mrd_link_kernel
$(LLD_LINK) /subsystem:efi_application /entry:efi_main /machine:x64 /nodefaultlib \
		/base:0x200000 /export:os_bios_entry /noimplib /dynamicbase /fixed:no /Brepro /timestamp:0 /map:$(1)/kernel.map \
		/debug /pdb:$(1)/kernel.pdb /pdbaltpath:kernel.pdb $(MODULE_STOP_DIAG_LINK) /out:$@ $(OBJECTS) $(2)
endef

$(EFI): $(OBJECTS) Makefile $(SHELL_CONFIG)
	@mkdir -p $(@D)
	$(call mrd_link_kernel,$(BUILD))

$(BIOS_LAYOUT): $(TOOLS)/scripts/bios_image.py $(EFI)
	$(PYTHON) -B $< layout $(EFI) $@

$(BIOS_MBR): src/boot/bios/mbr.asm
	@mkdir -p $(@D)
	$(NASM) -f bin -Wall -Werror $< -o $@

$(BIOS_STAGE2): src/boot/bios/stage2.asm $(BIOS_LAYOUT)
	$(NASM) -f bin -Wall -Werror -I$(BUILD)/ $< -o $@

$(BIOS): $(TOOLS)/scripts/bios_image.py $(EFI) $(BIOS_MBR) $(BIOS_STAGE2)
	$(PYTHON) -B $< image $(EFI) $(BIOS_MBR) $(BIOS_STAGE2) $@

$(CD_BOOT): src/boot/bios/mbr.asm Makefile
	@mkdir -p $(@D)
	$(NASM) -DBOOT_CD=1 -f bin -Wall -Werror $< -o $@

# Live media never inherit an installed disk's persistence policy. Select
# this at link time for both optical and USB boot (even INSTALLER=0), not
# by looking for a disk marker or a currently available installer module.
$(LIVE)/storage.obj: src/arch/x86_64/virtio_blk.c Makefile $(SHELL_CONFIG)
	@mkdir -p $(@D)
	$(CLANG) $(ARCH_FLAGS) $(CFLAGS) $(LIVE_STORAGE_DIAG_FLAGS) -DOS_LIVE_MEDIA=1 -MMD -MP -MF $(@:.obj=.d) -c $< -o $@
DEPS += $(LIVE)/storage.d

LIVE_OBJECTS := $(filter-out $(BUILD)/obj/src/arch/x86_64/virtio_blk.c.obj $(BUILD)/obj/src/boot/install.c.obj,$(OBJECTS)) $(LIVE)/storage.obj
ifeq ($(GPT_COPY_DIAG),1)
$(LIVE)/partuuid.obj: src/kernel/partuuid.rs src/kernel/gpt_copy_diag.rs rust-toolchain.toml Makefile $(SHELL_CONFIG)
	@mkdir -p $(@D)
	$(RUSTC) $(RUST_KERNEL_FLAGS) --cfg os_gpt_copy_diag --target x86_64-unknown-uefi -C no-redzone=yes $< -o $@
LIVE_OBJECTS := $(subst $(BUILD)/obj/src/kernel/partuuid.rs.obj,$(LIVE)/partuuid.obj,$(LIVE_OBJECTS))
endif
ifeq ($(MBR_CHAIN_DIAG),1)
LIVE_OBJECTS += $(BUILD)/obj/src/arch/x86_64/mbr_chain.c.obj
endif
ifneq ($(filter 1,$(EXT4_RSC_CHECK) $(EXT4_DIR_DIAG) $(EXT4_JOURNAL_CHECK)),)
$(LIVE)/ext4_probe.obj: src/kernel/ext4_probe.rs src/kernel/ext4_rsc.rs src/kernel/ext4_dir_self.rs src/kernel/ext4_journal.rs src/kernel/vfs_read_abi.rs rust-toolchain.toml Makefile $(SHELL_CONFIG)
	@mkdir -p $(@D)
	$(RUSTC) $(RUST_KERNEL_FLAGS) --cfg os_ext4_root_diag $(if $(filter 1,$(VFS_EXT4_DATA)),--cfg os_vfs_ext4_data) \
	    $(if $(filter 1,$(EXT4_RSC_CHECK)),--cfg os_ext4_rsc_check) \
	    $(if $(filter 1,$(EXT4_JOURNAL_CHECK)),--cfg os_ext4_journal_check) \
	    $(if $(filter 1,$(EXT4_DIR_DIAG)),--cfg os_ext4_dir_diag) --target x86_64-unknown-uefi -C no-redzone=yes $< -o $@
LIVE_OBJECTS := $(subst $(BUILD)/obj/src/kernel/ext4_probe.rs.obj,$(LIVE)/ext4_probe.obj,$(LIVE_OBJECTS))
endif
ifeq ($(EXT4_RSC_CHECK),1)
$(LIVE)/resource-data.obj: private CFLAGS += -DOS_EXT4_RSC_CHECK=1
endif
ifneq ($(filter 1,$(FAT32_DIR_DIAG) $(MBR_CHAIN_DIAG) $(GPT_COPY_DIAG) $(EXT4_DIR_DIAG) $(EXT4_RSC_CHECK) $(EXT4_JOURNAL_CHECK) $(DISK_INFO)),)
# Optional diagnostic tails belong only to Live, not its embedded system.
ifeq ($(EXT4_DIR_DIAG),1)
# The directory and resource checks must still fit together in BIOS Live.
$(LIVE)/module_services.obj: private CFLAGS += -Oz
endif

$(LIVE)/module_services.obj: src/kernel/module_services.c Makefile $(SHELL_CONFIG)
	@mkdir -p $(@D)
	$(CLANG) $(ARCH_FLAGS) $(CFLAGS) $(LIVE_STORAGE_DIAG_FLAGS) -DOS_LIVE_MEDIA=1 -MMD -MP -MF $(@:.obj=.d) -c $< -o $@
DEPS += $(LIVE)/module_services.d
LIVE_OBJECTS := $(filter-out $(BUILD)/obj/src/kernel/module_services.c.obj,$(LIVE_OBJECTS)) \
    $(LIVE)/module_services.obj
endif
ifeq ($(FAT32_DIR_DIAG),1)
LIVE_OBJECTS += $(BUILD)/obj/src/kernel/fat32_diag.rs.obj
endif
ifneq ($(filter 1,$(FAT32_DIR_DIAG) $(MBR_CHAIN_DIAG) $(GPT_COPY_DIAG) $(EXT4_DIR_DIAG) $(EXT4_JOURNAL_CHECK) $(DISK_INFO)),)
$(LIVE)/disk-diag-%.obj: src/kernel/%.c Makefile $(SHELL_CONFIG) $(VERSION_HEADER)
	@mkdir -p $(@D)
	$(CLANG) $(ARCH_FLAGS) $(CFLAGS) -Oz $(LIVE_STORAGE_DIAG_FLAGS) -MMD -MP -MF $(@:.obj=.d) -c $< -o $@
DEPS += $(LIVE)/disk-diag-shell.d $(LIVE)/disk-diag-shell_tools.d
LIVE_OBJECTS := $(subst $(BUILD)/obj/src/kernel/shell.c.obj,$(LIVE)/disk-diag-shell.obj,$(LIVE_OBJECTS))
LIVE_OBJECTS := $(subst $(BUILD)/obj/src/kernel/shell_tools.c.obj,$(LIVE)/disk-diag-shell_tools.obj,$(LIVE_OBJECTS))
endif

# Embed the ordinary system, not another copy of the Live policy.
ifeq ($(INSTALLER),1)
$(LIVE)/stage2.bin: src/boot/bios/stage2.asm $(BIOS_LAYOUT) Makefile
	@mkdir -p $(@D)
	$(NASM) -DINSTALL_LBA=$(INSTALL_LBA) -f bin -Wall -Werror -I$(BUILD)/ $< -o $@

# Non-overlapping inactive boot slots on installer-owned system volumes.
# Keep these in sync with the checked upgrade layout in install_io.h.
$(LIVE)/mbr-b.bin $(LIVE)/mbr-c.bin: src/boot/bios/mbr.asm Makefile
	@mkdir -p $(@D)
	$(NASM) -DUPGRADE_STAGE=$(if $(filter %-b.bin,$@),128,160) -f bin -Wall -Werror $< -o $@

$(LIVE)/stage-b.bin $(LIVE)/stage-c.bin: src/boot/bios/stage2.asm $(BIOS_LAYOUT) Makefile
	@mkdir -p $(@D)
	$(NASM) -DINSTALL_LBA=$(if $(filter %-b.bin,$@),8222,10270) -f bin -Wall -Werror -I$(BUILD)/ $< -o $@

$(LIVE)/payload.obj: src/boot/bios/payload.asm $(EFI) $(BIOS_MBR) $(LIVE)/stage2.bin Makefile \
                     $(LIVE)/mbr-b.bin $(LIVE)/mbr-c.bin $(LIVE)/stage-b.bin $(LIVE)/stage-c.bin
	$(NASM) -f win64 -Wall -Werror -DPE_FILE='"$(EFI)"' -DMBR_FILE='"$(BIOS_MBR)"' \
		-DSTAGE2_FILE='"$(LIVE)/stage2.bin"' -DPE_SUM=$$(cksum < '$(EFI)' | cut -d' ' -f1) \
		-DMBR_B='"$(LIVE)/mbr-b.bin"' -DMBR_C='"$(LIVE)/mbr-c.bin"' \
		-DSTAGE_B='"$(LIVE)/stage-b.bin"' -DSTAGE_C='"$(LIVE)/stage-c.bin"' \
		-DMBR_B_SUM=$$(cksum < '$(LIVE)/mbr-b.bin' | cut -d' ' -f1) \
		-DMBR_C_SUM=$$(cksum < '$(LIVE)/mbr-c.bin' | cut -d' ' -f1) \
		-DSTAGE_B_SUM=$$(cksum < '$(LIVE)/stage-b.bin' | cut -d' ' -f1) \
		-DSTAGE_C_SUM=$$(cksum < '$(LIVE)/stage-c.bin' | cut -d' ' -f1) $< -o $@

$(LIVE)/install.obj: src/boot/install.c src/boot/upgrade.inc src/boot/cksum.h include/os/install_io.h include/os/install.h include/os/data_layout.h Makefile $(SHELL_CONFIG) $(VERSION_HEADER)
	@mkdir -p $(@D)
	$(CLANG) $(ARCH_FLAGS) $(CFLAGS) -DOS_LIVE_INSTALLER -DOS_INSTALL_LBA=$(INSTALL_LBA) -c $< -o $@

LIVE_OBJECTS += $(LIVE)/install.obj $(LIVE)/payload.obj
endif
include src/resources/resources.mk

$(LIVE_EFI): $(LIVE_OBJECTS) Makefile $(SHELL_CONFIG)
	$(LLD_LINK) /subsystem:efi_application /entry:efi_main /machine:x64 /nodefaultlib \
		/base:0x200000 /export:os_bios_entry /noimplib /dynamicbase /fixed:no /Brepro /timestamp:0 /map:$(LIVE)/kernel.map \
		/debug /pdb:$(LIVE)/kernel.pdb /pdbaltpath:kernel.pdb $(MODULE_STOP_DIAG_LINK) /out:$@ $(LIVE_OBJECTS)

$(LIVE)/bios-kernel.inc: $(TOOLS)/scripts/bios_image.py $(LIVE_EFI)
	$(PYTHON) -B $< layout $(LIVE_EFI) $@

MEDIA_EFI := $(LIVE_EFI)
MEDIA_LAYOUT := $(LIVE)/bios-kernel.inc
MEDIA_INCLUDE := $(LIVE)

$(CD_STAGE2): src/boot/bios/stage2.asm $(MEDIA_LAYOUT) Makefile $(SHELL_CONFIG)
	$(NASM) $(MRD_ASM) -DBOOT_CD=1 -f bin -Wall -Werror -I$(MEDIA_INCLUDE)/ $< -o $@

# Optical image only: an El Torito CD is not a disk-emulation or hybrid USB image.
$(ISO): $(MEDIA_EFI) $(BIOS) $(CD_BOOT) $(CD_STAGE2) Makefile
	@set -eu; dir=$$(mktemp -d '$(@D)/iso.XXXXXX'); trap 'rm -rf "$$dir"' EXIT; \
	  mkdir -p "$$dir/root/EFI/BOOT"; \
	  cp '$(MEDIA_EFI)' "$$dir/root/EFI/BOOT/BOOTX64.EFI"; \
	  cp '$(BIOS)' "$$dir/root/meridian-bios.img"; \
	  cat '$(CD_BOOT)' '$(CD_STAGE2)' '$(MEDIA_EFI)' > "$$dir/root/bios-cd.img"; \
	  truncate -s %2048 "$$dir/root/bios-cd.img"; \
	  truncate -s 16M "$$dir/root/esp.img"; \
	  mkfs.vfat -F 16 -s 1 "$$dir/root/esp.img"; \
	  $(call mrd_copy_fat,$$dir/root/esp.img); \
	  mmd -i "$$dir/root/esp.img" ::/EFI ::/EFI/BOOT; \
	  mcopy -i "$$dir/root/esp.img" '$(MEDIA_EFI)' ::/EFI/BOOT/; \
	  $(call mrd_copy_dir,$$dir/root); \
	  $(call mrd_verify_fat,$$dir/root/esp.img,16); \
	  $(XORRISO) -as mkisofs -iso-level 3 $(if $(REPRO_ISO_DATE),--set_all_file_dates $(REPRO_ISO_DATE)) \
	    -full-iso9660-filenames -volid MERIDIANOS \
	    -b bios-cd.img -no-emul-boot -boot-load-size 4 -boot-info-table \
	    -eltorito-alt-boot -e esp.img -no-emul-boot -boot-load-size 32768 \
	    -o "$$dir/meridian.iso" "$$dir/root"; \
	  $(XORRISO) -indev "$$dir/meridian.iso" -report_el_torito plain > "$$dir/catalog"; \
	  cat "$$dir/catalog"; \
	  awk '/^El Torito boot img :/ && $$6 == 1 && $$7 == "BIOS" && $$8 == "y" && $$9 == "none" && $$12 == 4 { b=1 } \
	       /^El Torito boot img :/ && $$6 == 2 && $$7 == "UEFI" && $$8 == "y" && $$9 == "none" && $$12 == 32768 { e=1 } \
	       END { exit !(b && e) }' "$$dir/catalog"; \
	  $(mrd_verify_cd); \
	  mv "$$dir/meridian.iso" '$@'

# Raw USB disk, not the optical ISO. Use the same Live PE in the BIOS
# gap and removable-media EFI filesystem; neither depends on a target disk.
$(USB_MBR): src/boot/bios/mbr.asm Makefile
	@mkdir -p $(@D)
	$(NASM) -DBOOT_USB=1 -DUSB_ESP_LBA=$(USB_ESP_LBA) -DUSB_ESP_SECTORS=$(USB_ESP_SECTORS) \
		-f bin -Wall -Werror $< -o $@

$(USB_STAGE2): src/boot/bios/stage2.asm $(MEDIA_LAYOUT) Makefile $(SHELL_CONFIG)
	$(NASM) $(MRD_ASM) $(if $(MRD_ASM),-DMRD_USB_BASE=$(USB_ESP_LBA) -DMRD_USB_SECTORS=$(USB_ESP_SECTORS)) -f bin -Wall -Werror -I$(MEDIA_INCLUDE)/ $< -o $@

$(USB): $(TOOLS)/scripts/bios_image.py $(MEDIA_EFI) $(USB_MBR) $(USB_STAGE2) Makefile
	@set -eu; dir=$$(mktemp -d '$(@D)/usb.XXXXXXXX'); trap 'rm -rf -- "$$dir"' EXIT; \
	  prefix_bytes=$$(( $(USB_ESP_LBA) * 512 )); esp_bytes=$$(( $(USB_ESP_SECTORS) * 512 )); \
	  $(PYTHON) -B '$<' image '$(MEDIA_EFI)' '$(USB_MBR)' '$(USB_STAGE2)' "$$dir/prefix"; \
	  test "$$(wc -c < "$$dir/prefix")" -le "$$prefix_bytes"; \
	  truncate -s "$$prefix_bytes" "$$dir/prefix"; \
	  truncate -s "$$esp_bytes" "$$dir/esp"; \
	  mkfs.vfat --invariant -F 32 -S 512 -s 1 -h $(USB_ESP_LBA) "$$dir/esp"; \
	  $(call mrd_copy_fat,$$dir/esp); \
	  mmd -i "$$dir/esp" ::/EFI ::/EFI/BOOT; \
	  mcopy -i "$$dir/esp" '$(MEDIA_EFI)' ::/EFI/BOOT/BOOTX64.EFI; \
	  mcopy -i "$$dir/esp" ::/EFI/BOOT/BOOTX64.EFI "$$dir/efi-copy"; \
	  cmp '$(MEDIA_EFI)' "$$dir/efi-copy"; \
	  $(call mrd_verify_fat,$$dir/esp,32); \
	  cat "$$dir/prefix" "$$dir/esp" > "$$dir/meridian.img"; \
	  test "$$(wc -c < "$$dir/meridian.img")" -eq "$$(( prefix_bytes + esp_bytes ))"; \
	  mv "$$dir/meridian.img" '$@'

$(VIRTIO_TEST): $(TOOLS)/scripts/virtio_test_image.py Makefile
	@mkdir -p $(@D)
	$(PYTHON) -B $< $@

$(BUILD)/test-surface: $(TOOLS)/tests/surface.c src/kernel/surface.c include/os/surface.h include/os/boot.h $(HOST_PIXEL) Makefile
	@mkdir -p $(@D)
	$(HOST_CC) -std=c17 -Iinclude -Wall -Wextra -Werror $(filter %.c,$^) $(HOST_PIXEL) -o $@

$(BUILD)/test-boot-map: $(TOOLS)/tests/boot_map.c src/boot/map.c src/kernel/memory.c src/kernel/slab.h include/os/boot.h include/os/memory.h src/boot/loader.h src/boot/uefi.h Makefile
	@mkdir -p $(@D)
	$(HOST_CC) -std=c17 -Iinclude -Isrc/boot -Wall -Wextra -Werror $(filter %.c,$^) -o $@

$(BUILD)/test-tty: $(TOOLS)/tests/tty.c src/kernel/tty.c include/os/tty.h $(HOST_TTY) Makefile
	@mkdir -p $(@D)
	$(HOST_CC) -std=c17 -Iinclude -Wall -Wextra -Werror $(filter %.c,$^) $(HOST_TTY) -o $@

$(BUILD)/test-console: $(TOOLS)/tests/console.c src/kernel/console.c src/kernel/text.c src/kernel/surface.c src/kernel/tty.c src/kernel/shell_glyphs.h $(wildcard include/os/*.h) $(HOST_PIXEL) $(HOST_TTY) Makefile $(SHELL_CONFIG)
	@mkdir -p $(@D)
	$(HOST_CC) -std=c17 $(SHELL_FLAGS) -Iinclude -Wall -Wextra -Werror $(filter %.c,$^) $(HOST_PIXEL) $(HOST_TTY) -o $@

$(BUILD)/test-shell: $(VERSION_HEADER) $(TOOLS)/tests/shell.c src/kernel/shell.c src/kernel/shell_help.h src/kernel/shell_text.h src/kernel/tty_identity.h src/kernel/shell_tools.c src/kernel/shell_files.c src/kernel/shell_glob.c src/kernel/shell_file_commands.c src/kernel/tty.c src/kernel/locale.c src/kernel/locale_catalog.h src/arch/x86_64/platform.c src/arch/x86_64/clock.c $(wildcard include/os/*.h) $(HOST_TTY) $(HOST_RAMFS) $(HOST_CLOCK) Makefile
	@mkdir -p $(@D)
	$(HOST_CC) -std=c17 -DOS_SHELL_HOST_TEST -Iinclude -I$(BUILD)/generated -Wall -Wextra -Werror $(filter %.c,$^) $(HOST_TTY) $(HOST_RAMFS) $(HOST_CLOCK) -o $@

ifeq ($(SHELL_TOOLS)$(SHELL_RAMFS)$(SHELL_LOCALE)$(INSTALLER),1111)
HOST_SHELL_TEST := $(BUILD)/test-shell
endif
check: $(BUILD)/test-surface $(BUILD)/test-boot-map $(BUILD)/test-tty $(BUILD)/test-console $(HOST_SHELL_TEST)
	$(BUILD)/test-surface
	$(BUILD)/test-boot-map
	$(BUILD)/test-tty
	$(BUILD)/test-console
	$(if $(HOST_SHELL_TEST),$(HOST_SHELL_TEST),@echo "Full configuration Shell unit test omitted (optional modules disabled)")
	PYTHONPATH="$(abspath $(TOOLS))" $(PYTHON) -B -m unittest discover -s $(TOOLS)/tests -p 'test_*.py'

run: $(EFI) $(VIRTIO_TEST) $(TOOLS)/scripts/qemu.py
	$(QEMU) run

run-bios: $(BIOS) $(VIRTIO_TEST) $(TOOLS)/scripts/qemu.py
	$(QEMU) --firmware bios run

debug: $(EFI) $(VIRTIO_TEST) $(TOOLS)/scripts/qemu.py
	$(QEMU) debug

debug-bios: $(BIOS) $(VIRTIO_TEST) $(TOOLS)/scripts/qemu.py
	$(QEMU) --firmware bios debug

smoke: smoke-uefi smoke-bios

smoke-uefi: $(EFI) $(VIRTIO_TEST) $(TOOLS)/scripts/qemu.py
	$(QEMU) smoke

smoke-bios: $(BIOS) $(VIRTIO_TEST) $(TOOLS)/scripts/qemu.py
	$(QEMU) --firmware bios smoke

clean:
	rm -rf -- '$(BUILD)'

ifeq ($(filter root-stage root-stage-check installed-root-iso,$(MAKECMDGOALS)),)
-include $(DEPS)
endif
