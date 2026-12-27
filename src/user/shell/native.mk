# An explicit user-space target only. No installation or image admission.
MRDSH := $(BUILD)/native-mrdsh
MRDSH_RULES := src/user/shell/native.mk Makefile
MRDSH_LINK := src/user/x86_64/mrdsh.ld
MRDSH_C := $(addprefix $(MRDSH)/,program.o loop.o bytes.o start_data.o start_pack.o decimal.o)
MRDSH_OBJECTS := $(MRDSH)/entry.o $(MRDSH_C) $(MRDSH)/parse.o

.PHONY: native-mrdsh
native-mrdsh: $(MRDSH)/mrdsh

$(MRDSH)/entry.o: src/user/x86_64/mrdsh.S $(MRDSH_RULES)
	@mkdir -p "$(@D)"
	$(CLANG) --target=$(SDK_TARGET) -c "$<" -o "$@"

# Give every object the same explicit no-red-zone and position-independent
# profile. Do not assume the standalone SDK archive uses these flags.
$(MRDSH)/program.o: src/user/shell/program.c src/user/shell/program.h src/user/shell/shell.h
$(MRDSH)/loop.o: src/user/shell/loop.c src/user/shell/shell.h
$(MRDSH)/bytes.o: sdk/src/bytes.c
$(MRDSH)/start_data.o: sdk/src/start_data.c
$(MRDSH)/start_pack.o: sdk/src/start_pack.c
$(MRDSH)/decimal.o: sdk/src/decimal.c
$(MRDSH_C): $(SDK_BYTES_HEADERS) $(MSH_TARGET)/clang.rsp $(MRDSH_RULES)
	@mkdir -p "$(@D)"
	$(CLANG) @"$(MSH_TARGET)/clang.rsp" -std=c17 -Oz -mno-red-zone -fpie -I"$(SDK)/include" \
	    -c "$(filter %.c,$^)" -o "$@"

$(MRDSH)/parse.o: src/user/shell/parse.rs $(SDK_COMMAND) $(SDK_BYTES_RUST) $(MSH_TARGET)/rustc.rsp $(MRDSH_RULES)
	@mkdir -p "$(@D)"
	$(RUSTC) @"$(MSH_TARGET)/rustc.rsp" -C no-redzone=yes -C relocation-model=pic "$<" -o "$@"

$(MRDSH)/mrdsh: $(MRDSH_OBJECTS) $(MRDSH_LINK) $(MRDSH_RULES)
	$(LD_LLD) -m elf_x86_64 -static --orphan-handling=error --fatal-warnings \
	    -T "$(MRDSH_LINK)" $(MRDSH_OBJECTS) -o "$@.tmp"
	chmod 0444 "$@.tmp"
	mv -f "$@.tmp" "$@"

# Separate post-login front end. Never substitute it for the ordinary
# stream-only artifact or let a profile switch reuse stale objects.
MRDSH_CMD := $(BUILD)/native-mrdsh-command
MRDSH_CMD_OBJS := $(MRDSH)/entry.o $(MRDSH_CMD)/program.o $(MRDSH_CMD)/loop.o \
    $(filter-out $(MRDSH)/program.o $(MRDSH)/loop.o,$(MRDSH_C)) $(MRDSH)/parse.o
.PHONY: native-mrdsh-command
native-mrdsh-command: $(MRDSH_CMD)/mrdsh

$(MRDSH_CMD)/program.o: src/user/shell/program.c src/user/shell/program.h
$(MRDSH_CMD)/loop.o: src/user/shell/loop.c
$(MRDSH_CMD)/program.o $(MRDSH_CMD)/loop.o: src/user/shell/shell.h $(SDK_BYTES_HEADERS) \
        $(MSH_TARGET)/clang.rsp $(MRDSH_RULES)
	@mkdir -p "$(@D)"
	$(CLANG) @"$(MSH_TARGET)/clang.rsp" -std=c17 -Oz -mno-red-zone -fpie -I"$(SDK)/include" \
	    -DMRD_INSTALLED_COMMAND=1 -c "$(filter %.c,$^)" -o "$@"

$(MRDSH_CMD)/mrdsh: $(MRDSH_CMD_OBJS) $(MRDSH_LINK) $(MRDSH_RULES)
	$(LD_LLD) -m elf_x86_64 -static --orphan-handling=error --fatal-warnings \
	    -T "$(MRDSH_LINK)" $(MRDSH_CMD_OBJS) -o "$@.tmp"
	chmod 0444 "$@.tmp"
	mv -f "$@.tmp" "$@"

# The HOME broker variant is separately pinned. No control directions
# are invented by the program or by either of the earlier build profiles.
MRDSH_OUT := $(BUILD)/native-mrdsh-output
MRDSH_OUT_C := $(addprefix $(MRDSH_OUT)/,program.o loop.o output.o)
MRDSH_OUT_OBJS := $(MRDSH)/entry.o $(MRDSH_OUT_C) \
    $(filter-out $(MRDSH)/program.o $(MRDSH)/loop.o,$(MRDSH_C)) $(MRDSH)/parse.o
.PHONY: native-mrdsh-output
native-mrdsh-output: $(MRDSH_OUT)/mrdsh
$(MRDSH_OUT)/program.o: src/user/shell/program.c src/user/shell/program.h
$(MRDSH_OUT)/loop.o: src/user/shell/loop.c
$(MRDSH_OUT)/output.o: src/user/shell/output.c
$(MRDSH_OUT_C): src/user/shell/shell.h $(SDK_BYTES_HEADERS) $(MSH_TARGET)/clang.rsp $(MRDSH_RULES)
	@mkdir -p "$(@D)"
	$(CLANG) @"$(MSH_TARGET)/clang.rsp" -std=c17 -Oz -mno-red-zone -fpie -I"$(SDK)/include" \
	    -DMRD_INSTALLED_COMMAND=1 -DMRD_INSTALLED_OUTPUT=1 -c "$(filter %.c,$^)" -o "$@"
$(MRDSH_OUT)/mrdsh: $(MRDSH_OUT_OBJS) $(MRDSH_LINK) $(MRDSH_RULES)
	$(LD_LLD) -m elf_x86_64 -static --orphan-handling=error --fatal-warnings \
	    -T "$(MRDSH_LINK)" $(MRDSH_OUT_OBJS) -o "$@.tmp"
	chmod 0444 "$@.tmp"
	mv -f "$@.tmp" "$@"

# Optional ordinary IPC client. MHO1 support stays dormant without the
# independent service pair. The mailbox never occupies those slots.
MRDSH_IPC := $(BUILD)/native-mrdsh-ipc
MRDSH_IPC_C := $(addprefix $(MRDSH_IPC)/,program.o loop.o output.o)
MRDSH_IPC_OBJS := $(MRDSH)/entry.o $(MRDSH_IPC_C) \
    $(filter-out $(MRDSH)/program.o $(MRDSH)/loop.o,$(MRDSH_C)) $(MRDSH)/parse.o
.PHONY: native-mrdsh-ipc
native-mrdsh-ipc: $(MRDSH_IPC)/mrdsh
$(MRDSH_IPC)/program.o: src/user/shell/program.c src/user/shell/program.h
$(MRDSH_IPC)/loop.o: src/user/shell/loop.c src/user/args/receipt.h
$(MRDSH_IPC)/output.o: src/user/shell/output.c
$(MRDSH_IPC_C): src/user/shell/shell.h $(SDK_BYTES_HEADERS) $(MSH_TARGET)/clang.rsp $(MRDSH_RULES)
	@mkdir -p "$(@D)"
	$(CLANG) @"$(MSH_TARGET)/clang.rsp" -std=c17 -Oz -mno-red-zone -fpie -I"$(SDK)/include" \
	    -DMRD_INSTALLED_COMMAND=1 -DMRD_INSTALLED_OUTPUT=1 -DMRD_INSTALLED_COMMAND_IPC=1 \
	    -c "$(filter %.c,$^)" -o "$@"
$(MRDSH_IPC)/mrdsh: $(MRDSH_IPC_OBJS) $(MRDSH_LINK) $(MRDSH_RULES)
	$(LD_LLD) -m elf_x86_64 -static --orphan-handling=error --fatal-warnings \
	    -T "$(MRDSH_LINK)" $(MRDSH_IPC_OBJS) -o "$@.tmp"
	chmod 0444 "$@.tmp"
	mv -f "$@.tmp" "$@"
