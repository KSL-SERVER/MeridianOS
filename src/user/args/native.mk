# Independent user target. Even when installed, only its digest is linked
# into the private deployment reader, process ledger and strict packager.
MRD_ARGS := $(BUILD)/native-mrdargs
MRD_ARGS_OBJS := $(addprefix $(MRD_ARGS)/,entry.o args.o bytes.o start_data.o)
MRD_ARGS_RULES := src/user/args/native.mk Makefile
.PHONY: native-mrdargs
native-mrdargs: $(MRD_ARGS)/mrdargs

$(MRD_ARGS)/entry.o: src/user/x86_64/init.S $(MRD_ARGS_RULES)
	@mkdir -p "$(@D)"
	$(CLANG) --target=$(SDK_TARGET) -Dmrd_init_v1=mrd_args_v1 \
	    -Dmrd_init_call_v1=mrd_args_call_v1 -c "$<" -o "$@"

$(MRD_ARGS)/args.o: src/user/args/args.c
$(MRD_ARGS)/bytes.o: sdk/src/bytes.c
$(MRD_ARGS)/start_data.o: sdk/src/start_data.c
$(filter-out $(MRD_ARGS)/entry.o,$(MRD_ARGS_OBJS)): $(SDK_BYTES_HEADERS) $(MSH_TARGET)/clang.rsp $(MRD_ARGS_RULES)
	@mkdir -p "$(@D)"
	$(CLANG) @"$(MSH_TARGET)/clang.rsp" -std=c17 -Oz -mno-red-zone -fpie -I"$(SDK)/include" \
	    -c "$(filter %.c,$^)" -o "$@"

$(MRD_ARGS)/mrdargs: $(MRD_ARGS_OBJS) $(MSH_TARGET)/layout.ld $(MRD_ARGS_RULES)
	$(LD_LLD) -m elf_x86_64 -static --orphan-handling=error --fatal-warnings \
	    --defsym=MERIDIAN_LAYOUT_ENTRY=_start -T "$(MSH_TARGET)/layout.ld" $(MRD_ARGS_OBJS) -o "$@.tmp"
	chmod 0444 "$@.tmp"
	mv -f "$@.tmp" "$@"

# Explicit IPC program, never substitute it for the ordinary mrdargs.
MRD_ARGS_IPC := $(BUILD)/native-mrdargs-ipc
MRD_ARGS_IPC_OBJS := $(filter-out $(MRD_ARGS)/args.o,$(MRD_ARGS_OBJS)) $(MRD_ARGS_IPC)/args.o
.PHONY: native-mrdargs-ipc
native-mrdargs-ipc: $(MRD_ARGS_IPC)/mrdargs
$(MRD_ARGS_IPC)/args.o: src/user/args/args.c src/user/args/receipt.h $(SDK_BYTES_HEADERS) \
                        $(MSH_TARGET)/clang.rsp $(MRD_ARGS_RULES)
	@mkdir -p "$(@D)"
	$(CLANG) @"$(MSH_TARGET)/clang.rsp" -std=c17 -Oz -mno-red-zone -fpie -I"$(SDK)/include" \
	    -DMRD_INSTALLED_COMMAND_IPC=1 -c "$<" -o "$@"
$(MRD_ARGS_IPC)/mrdargs: $(MRD_ARGS_IPC_OBJS) $(MSH_TARGET)/layout.ld $(MRD_ARGS_RULES)
	$(LD_LLD) -m elf_x86_64 -static --orphan-handling=error --fatal-warnings \
	    --defsym=MERIDIAN_LAYOUT_ENTRY=_start -T "$(MSH_TARGET)/layout.ld" $(MRD_ARGS_IPC_OBJS) -o "$@.tmp"
	chmod 0444 "$@.tmp"
	mv -f "$@.tmp" "$@"
