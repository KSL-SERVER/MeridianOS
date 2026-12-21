CLANG ?= clang
CLANGXX ?= clang++
RUSTC ?= rustc
HOST_CXX ?= c++
HOST_CC ?= cc
LLD_LINK ?= lld-link
NASM ?= nasm
XORRISO ?= xorriso
PYTHON ?= python3
BUILD ?= build
# Only consume the reviewed GitHub archive snapshot, never the moving main.
TOOLS_URL := https://raw.githubusercontent.com/SDCOM-0415/MeridianOS-archive
# Release label for diagnostics only; raw URLs always pin the full commit.
TOOLS_REF := archive-snapshot-1e0f8af
TOOLS_COMMIT := 1e0f8af18dbf9bf11da62aa5f7c1f7ce18d38eda
# SHA-256:relative-path is both the download allowlist and the integrity pin.
TOOLS_SHA256 := \
    50a1237653dbb5c864e845e6ac1562f6ee53777e21cc6a04a31523a030cbf511:scripts/bios_image.py \
    4cb39f92e41fdc3bee1e7160802a77c799f10e55eb834bc3b39eb339a1da30d3:scripts/qemu.py \
    b0726905d936afb736c064ff2f77f11bf67c02f9f76a713e035960ca40a0ba3a:scripts/virtio_test_image.py \
    5049cee5e675a85dfdb22934c83fae003c741576864790e1380e1edfa68f04a2:tests/boot_map.c \
    7a9031213e66704d9c350264919e2f15ebd504fd835b4388de26aada26ff492b:tests/console.c \
    ffed6d53111f094d13240ed2aa06fde0679adf975466e578353dd61b490fae98:tests/shell.c \
    ded530ece3e4fb26aef840b4da675da736319410ca980b6b09ec9f3a96827f14:tests/surface.c \
    610d787ef8d7634aef0ef284f9e75b323815b6aab3c0a1a53326e71ee28a4fb8:tests/tty.c \
    9984d02a8bdb6cee75459d8df95696bbe5518e1a670f50384dd968b00e357b40:tests/test_bios_image.py \
    0c7dc8088a183c770df9b1e8771898cbb0aa6637741618443528e6b63270791c:tests/test_qemu.py \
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
CD_BOOT := $(BUILD)/bios-cd-boot.bin
CD_STAGE2 := $(BUILD)/bios-cd-stage2.bin
BIOS_LAYOUT := $(BUILD)/bios-kernel.inc
VIRTIO_TEST := $(BUILD)/virtio-test.img
FREESTANDING := -O2 -g -gcodeview -ffreestanding -fno-builtin \
          -fno-stack-protector -mno-stack-arg-probe -mno-red-zone \
          -mno-sse -mno-sse2 -mno-mmx -Wall -Wextra -Werror
CFLAGS := -std=c17 $(FREESTANDING)
CXXFLAGS_GUEST := -std=c++17 $(FREESTANDING) -fno-exceptions -fno-rtti \
    -fno-threadsafe-statics -fno-use-cxa-atexit
ARCH_FLAGS := --target=$(TARGET) -Iinclude
SOURCES := $(sort $(wildcard src/arch/x86_64/*.c src/arch/x86_64/*.S src/boot/*.c src/boot/*.S src/kernel/*.c))
OBJECTS := $(addprefix $(BUILD)/obj/,$(addsuffix .obj,$(SOURCES)))
PIXEL_CPP := src/ui/pixel_codec.cpp
OBJECTS += $(BUILD)/obj/$(PIXEL_CPP).obj
RUST_TTY := src/kernel/tty_input.rs
RUST_TTY_FLAGS := --edition=2021 --crate-type=lib --emit=obj -D warnings -C panic=abort \
    -C opt-level=2 -C no-vectorize-loops -C no-vectorize-slp
OBJECTS += $(BUILD)/obj/$(RUST_TTY).obj
HOST_TTY := $(BUILD)/host/tty_input.o
HOST_PIXEL := $(BUILD)/host/pixel_codec.o
DEPS := $(OBJECTS:.obj=.d)

.PHONY: all iso tools tools-dir uefi bios clean run run-bios debug debug-bios check smoke smoke-uefi smoke-bios
all: uefi bios $(VIRTIO_TEST)
uefi: $(EFI)
bios: $(BIOS)
iso: $(ISO)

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

$(BUILD)/obj/%.c.obj: %.c
	@mkdir -p $(@D)
	$(CLANG) $(ARCH_FLAGS) $(CFLAGS) -MMD -MP -MF $(@:.obj=.d) -c $< -o $@

$(BUILD)/obj/%.S.obj: %.S
	@mkdir -p $(@D)
	$(CLANG) $(ARCH_FLAGS) -g -MMD -MP -MF $(@:.obj=.d) -c $< -o $@

$(BUILD)/obj/%.cpp.obj: %.cpp Makefile
	@mkdir -p $(@D)
	$(CLANGXX) $(ARCH_FLAGS) $(CXXFLAGS_GUEST) -MMD -MP -MF $(@:.obj=.d) -c $< -o $@

$(HOST_PIXEL): $(PIXEL_CPP) include/os/pixel_codec.h Makefile
	@mkdir -p $(@D)
	$(HOST_CXX) -std=c++17 -ffreestanding -fno-exceptions -fno-rtti -Iinclude -Wall -Wextra -Werror -c $< -o $@

$(BUILD)/obj/%.rs.obj: %.rs rust-toolchain.toml Makefile
	@mkdir -p $(@D)
	$(RUSTC) $(RUST_TTY_FLAGS) --target x86_64-unknown-uefi -C no-redzone=yes $< -o $@

$(HOST_TTY): $(RUST_TTY) include/os/tty_input.h rust-toolchain.toml Makefile
	@mkdir -p $(@D)
	$(RUSTC) $(RUST_TTY_FLAGS) $< -o $@

$(EFI): $(OBJECTS) Makefile
	@mkdir -p $(@D)
	$(LLD_LINK) /subsystem:efi_application /entry:efi_main /machine:x64 /nodefaultlib \
		/base:0x200000 /export:os_bios_entry /noimplib /dynamicbase /fixed:no /Brepro /timestamp:0 /map:$(BUILD)/kernel.map \
		/debug /pdb:$(BUILD)/kernel.pdb /pdbaltpath:kernel.pdb /out:$@ $(OBJECTS)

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

$(CD_STAGE2): src/boot/bios/stage2.asm $(BIOS_LAYOUT) Makefile
	$(NASM) -DBOOT_CD=1 -f bin -Wall -Werror -I$(BUILD)/ $< -o $@

# Optical image only: an El Torito CD is not a disk-emulation or hybrid USB image.
$(ISO): $(EFI) $(BIOS) $(CD_BOOT) $(CD_STAGE2) Makefile
	@set -eu; dir=$$(mktemp -d '$(@D)/iso.XXXXXX'); trap 'rm -rf "$$dir"' EXIT; \
	  mkdir -p "$$dir/root/EFI/BOOT"; \
	  cp '$(EFI)' "$$dir/root/EFI/BOOT/BOOTX64.EFI"; \
	  cp '$(BIOS)' "$$dir/root/meridian-bios.img"; \
	  cat '$(CD_BOOT)' '$(CD_STAGE2)' '$(EFI)' > "$$dir/root/bios-cd.img"; \
	  truncate -s %2048 "$$dir/root/bios-cd.img"; \
	  truncate -s 16M "$$dir/root/esp.img"; \
	  mkfs.vfat -F 16 -s 1 "$$dir/root/esp.img"; \
	  mmd -i "$$dir/root/esp.img" ::/EFI ::/EFI/BOOT; \
	  mcopy -i "$$dir/root/esp.img" '$(EFI)' ::/EFI/BOOT/; \
	  $(XORRISO) -as mkisofs -iso-level 3 -full-iso9660-filenames -volid MERIDIANOS \
	    -b bios-cd.img -no-emul-boot -boot-load-size 4 -boot-info-table \
	    -eltorito-alt-boot -e esp.img -no-emul-boot -boot-load-size 32768 \
	    -o "$$dir/meridian.iso" "$$dir/root"; \
	  $(XORRISO) -indev "$$dir/meridian.iso" -report_el_torito plain > "$$dir/catalog"; \
	  cat "$$dir/catalog"; \
	  awk '/^El Torito boot img :/ && $$6 == 1 && $$7 == "BIOS" && $$8 == "y" && $$9 == "none" && $$12 == 4 { b=1 } \
	       /^El Torito boot img :/ && $$6 == 2 && $$7 == "UEFI" && $$8 == "y" && $$9 == "none" && $$12 == 32768 { e=1 } \
	       END { exit !(b && e) }' "$$dir/catalog"; \
	  mv "$$dir/meridian.iso" '$@'

$(VIRTIO_TEST): $(TOOLS)/scripts/virtio_test_image.py Makefile
	@mkdir -p $(@D)
	$(PYTHON) -B $< $@

$(BUILD)/test-surface: $(TOOLS)/tests/surface.c src/kernel/surface.c include/os/surface.h include/os/boot.h $(HOST_PIXEL) Makefile
	@mkdir -p $(@D)
	$(HOST_CC) -std=c17 -Iinclude -Wall -Wextra -Werror $(filter %.c,$^) $(HOST_PIXEL) -o $@

$(BUILD)/test-boot-map: $(TOOLS)/tests/boot_map.c src/boot/map.c src/kernel/memory.c include/os/boot.h include/os/memory.h src/boot/loader.h src/boot/uefi.h Makefile
	@mkdir -p $(@D)
	$(HOST_CC) -std=c17 -Iinclude -Isrc/boot -Wall -Wextra -Werror $(filter %.c,$^) -o $@

$(BUILD)/test-tty: $(TOOLS)/tests/tty.c src/kernel/tty.c include/os/tty.h $(HOST_TTY) Makefile
	@mkdir -p $(@D)
	$(HOST_CC) -std=c17 -Iinclude -Wall -Wextra -Werror $(filter %.c,$^) $(HOST_TTY) -o $@

$(BUILD)/test-console: $(TOOLS)/tests/console.c src/kernel/console.c src/kernel/text.c src/kernel/surface.c src/kernel/tty.c $(wildcard include/os/*.h) $(HOST_PIXEL) $(HOST_TTY) Makefile
	@mkdir -p $(@D)
	$(HOST_CC) -std=c17 -Iinclude -Wall -Wextra -Werror $(filter %.c,$^) $(HOST_PIXEL) $(HOST_TTY) -o $@

$(BUILD)/test-shell: $(TOOLS)/tests/shell.c src/kernel/shell.c src/kernel/tty.c $(wildcard include/os/*.h) $(HOST_TTY) Makefile
	@mkdir -p $(@D)
	$(HOST_CC) -std=c17 -Iinclude -Wall -Wextra -Werror $(filter %.c,$^) $(HOST_TTY) -o $@

check: $(BUILD)/test-surface $(BUILD)/test-boot-map $(BUILD)/test-tty $(BUILD)/test-console $(BUILD)/test-shell
	$(BUILD)/test-surface
	$(BUILD)/test-boot-map
	$(BUILD)/test-tty
	$(BUILD)/test-console
	$(BUILD)/test-shell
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

-include $(DEPS)
