# Standalone user executable. Deployment pins its digest only, never the ELF.
INIT_OUT := $(BUILD)/native-init
INIT_TARGET := sdk/targets/x86_64
INIT_OBJECTS := $(addprefix $(INIT_OUT)/,entry.o init.o bytes.o start_data.o start_pack.o)
INIT_FLAGS := @"$(INIT_TARGET)/clang.rsp" -std=c17 -Oz -mno-red-zone -fpie -I"$(SDK)/include"

.PHONY: native-init
native-init: $(INIT_OUT)/init

$(INIT_OUT)/entry.o: src/user/x86_64/init.S src/user/init/native.mk Makefile
	@mkdir -p "$(@D)"
	$(CLANG) --target=$(SDK_TARGET) -c "$<" -o "$@"

$(INIT_OUT)/init.o: src/user/init/init.c src/user/init/init.h
$(INIT_OUT)/bytes.o: sdk/src/bytes.c
$(INIT_OUT)/start_data.o: sdk/src/start_data.c
$(INIT_OUT)/start_pack.o: sdk/src/start_pack.c
# Rebuild these SDK sources with the same no-red-zone and PIE profile.
$(filter-out $(INIT_OUT)/entry.o,$(INIT_OBJECTS)): $(SDK_BYTES_HEADERS) $(INIT_TARGET)/clang.rsp src/user/init/native.mk Makefile
	@mkdir -p "$(@D)"
	$(CLANG) $(INIT_FLAGS) -c "$(filter %.c,$^)" -o "$@"

$(INIT_OUT)/init: $(INIT_OBJECTS) $(INIT_TARGET)/layout.ld src/user/init/native.mk Makefile
	$(LD_LLD) -m elf_x86_64 -static --orphan-handling=error --fatal-warnings \
	    --defsym=MERIDIAN_LAYOUT_ENTRY=_start -T "$(INIT_TARGET)/layout.ld" $(INIT_OBJECTS) -o "$@.tmp"
	chmod 0444 "$@.tmp"
	mv -f "$@.tmp" "$@"
