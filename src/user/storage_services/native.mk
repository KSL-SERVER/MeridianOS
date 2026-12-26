# Optional installed-system executables only. No boot or installer dependency.
STORAGE_USER := src/user/storage_services
STORAGE_OUT := $(BUILD)/native-storage-services
STORAGE_TARGET := sdk/targets/x86_64
STORAGE_COMMON := $(addprefix $(STORAGE_OUT)/,entry.o service.o bytes.o start_data.o)
STORAGE_C := $(filter-out $(STORAGE_OUT)/entry.o,$(STORAGE_COMMON)) \
             $(STORAGE_OUT)/mountd.o $(STORAGE_OUT)/deviced.o
STORAGE_FLAGS := @"$(STORAGE_TARGET)/clang.rsp" -std=c17 -Oz -mno-red-zone -fpie -I"$(SDK)/include"

.PHONY: native-storage-services native-mountd native-deviced
native-storage-services: native-mountd native-deviced
native-mountd: $(BUILD)/native-mountd/mountd
native-deviced: $(BUILD)/native-deviced/deviced

# Reuse the D-028 adapter. The storage entry takes only the start record
# and its length. No private binding pointer crosses the startup boundary.
$(STORAGE_OUT)/entry.o: src/user/x86_64/init.S $(STORAGE_USER)/native.mk Makefile
	@mkdir -p "$(@D)"
	$(CLANG) --target=$(SDK_TARGET) -Dmrd_init_v1=mrd_storage_entry_v1 \
	    -Dmrd_init_call_v1=mrd_storage_call_v1 -c "$<" -o "$@"

$(STORAGE_OUT)/service.o: $(STORAGE_USER)/service.c
$(STORAGE_OUT)/service.o: private STORAGE_FLAGS += -DMRD_STORAGE_ELF=1
$(STORAGE_OUT)/mountd.o: $(STORAGE_USER)/mountd.c
$(STORAGE_OUT)/deviced.o: $(STORAGE_USER)/deviced.c
$(STORAGE_OUT)/bytes.o: sdk/src/bytes.c
$(STORAGE_OUT)/start_data.o: sdk/src/start_data.c
$(STORAGE_C): $(STORAGE_USER)/service.h $(SDK_BYTES_HEADERS) $(STORAGE_TARGET)/clang.rsp \
              $(STORAGE_USER)/native.mk Makefile
	@mkdir -p "$(@D)"
	$(CLANG) $(STORAGE_FLAGS) -c "$(filter %.c,$^)" -o "$@"

$(BUILD)/native-mountd/mountd: $(STORAGE_OUT)/mountd.o
$(BUILD)/native-deviced/deviced: $(STORAGE_OUT)/deviced.o
$(BUILD)/native-mountd/mountd $(BUILD)/native-deviced/deviced: $(STORAGE_COMMON) \
        $(STORAGE_TARGET)/layout.ld $(STORAGE_USER)/native.mk Makefile
	@mkdir -p "$(@D)"
	$(LD_LLD) -m elf_x86_64 -static --orphan-handling=error --fatal-warnings \
	    --defsym=MERIDIAN_LAYOUT_ENTRY=_start -T "$(STORAGE_TARGET)/layout.ld" \
	    $(STORAGE_COMMON) $(STORAGE_OUT)/$(@F).o -o "$@.tmp"
	chmod 0444 "$@.tmp"
	mv -f "$@.tmp" "$@"
