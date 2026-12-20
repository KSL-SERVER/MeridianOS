CLANG ?= clang
HOST_CC ?= cc
LLD_LINK ?= lld-link
PYTHON ?= python3
BUILD ?= build
TARGET := x86_64-pc-win32-coff
EFI := $(BUILD)/esp/EFI/BOOT/BOOTX64.EFI
CFLAGS := -std=c17 -O2 -g -gcodeview -ffreestanding -fno-builtin \
          -fno-stack-protector -mno-stack-arg-probe -mno-red-zone \
          -mno-sse -mno-sse2 -mno-mmx -Wall -Wextra -Werror
ARCH_FLAGS := --target=$(TARGET) -Iinclude
SOURCES := $(sort $(wildcard src/arch/x86_64/*.c src/arch/x86_64/*.S src/boot/*.c src/boot/*.S src/kernel/*.c))
OBJECTS := $(addprefix $(BUILD)/obj/,$(addsuffix .obj,$(SOURCES)))
DEPS := $(OBJECTS:.obj=.d)

.PHONY: all clean run debug check smoke
all: $(EFI)

$(BUILD)/obj/%.c.obj: %.c
	@mkdir -p $(@D)
	$(CLANG) $(ARCH_FLAGS) $(CFLAGS) -MMD -MP -MF $(@:.obj=.d) -c $< -o $@

$(BUILD)/obj/%.S.obj: %.S
	@mkdir -p $(@D)
	$(CLANG) $(ARCH_FLAGS) -g -MMD -MP -MF $(@:.obj=.d) -c $< -o $@

$(EFI): $(OBJECTS) Makefile
	@mkdir -p $(@D)
	$(LLD_LINK) /subsystem:efi_application /entry:efi_main /machine:x64 /nodefaultlib \
		/base:0x200000 /dynamicbase /fixed:no /Brepro /timestamp:0 /map:$(BUILD)/kernel.map \
		/debug /pdb:$(BUILD)/kernel.pdb /pdbaltpath:kernel.pdb /out:$@ $(OBJECTS)

$(BUILD)/test-surface: tests/surface.c src/kernel/surface.c include/os/surface.h include/os/boot.h Makefile
	@mkdir -p $(@D)
	$(HOST_CC) -std=c17 -Iinclude -Wall -Wextra -Werror tests/surface.c src/kernel/surface.c -o $@

check: $(BUILD)/test-surface
	$(BUILD)/test-surface
	$(PYTHON) -m unittest discover -s tests -p test_qemu.py

run: $(EFI)
	$(PYTHON) scripts/qemu.py --build $(BUILD) run

debug: $(EFI)
	$(PYTHON) scripts/qemu.py --build $(BUILD) debug

smoke: $(EFI)
	$(PYTHON) scripts/qemu.py --build $(BUILD) smoke

clean:
	rm -rf -- '$(BUILD)'

-include $(DEPS)
