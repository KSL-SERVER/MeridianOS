# Run inside a copy of build/sdk-lines. No startup object or process entry.
CLANG ?= clang
CLANGXX ?= clang++
RUSTC ?= rustc
LD_LLD ?= ld.lld
NM ?= nm
SDK_AR ?= ar
TARGET := share/meridian/targets/x86_64
HEADERS := lines.h include/meridian/scope.h include/meridian/arena.h \
           include/meridian/bytes.h include/meridian/abi.h include/meridian/start_data.h
LIBS := lib/libmeridian_scope_v1.a lib/libmeridian_arena_v1.a lib/libmeridian_bytes_v1.a
OBJECTS := out/lines.o out/input.o out/lifetime.o out/fold.o

.DELETE_ON_ERROR:
.PHONY: all library tail
all: out/normalize.o
library: out/libexample_lines_v1.a
tail: out/lines-tail.o

out:
	mkdir -p out

out/tail.o: arguments.h include/meridian/start_pack.h
out/lines.o out/input.o out/tail.o: out/%.o: %.c $(HEADERS) $(TARGET)/clang.rsp Makefile | out
	$(CLANG) @"$(TARGET)/clang.rsp" -std=c17 -Iinclude -c $< -o $@

out/lifetime.o: lifetime.cpp $(HEADERS) $(TARGET)/clang.rsp $(TARGET)/cxx.rsp Makefile | out
	$(CLANGXX) @"$(TARGET)/clang.rsp" @"$(TARGET)/cxx.rsp" -Iinclude -c $< -o $@

out/fold.o: fold.rs rust/bytes_v1.rs $(TARGET)/rustc.rsp Makefile | out
	$(RUSTC) @"$(TARGET)/rustc.rsp" $< -o $@

out/arguments.o: arguments.rs rust/command_v1.rs rust/bytes_v1.rs rust/start_data_v1.rs rust/start_pack_v1.rs \
                 $(TARGET)/rustc.rsp Makefile | out
	$(RUSTC) @"$(TARGET)/rustc.rsp" $< -o $@

out/lines-tail.o: out/tail.o out/arguments.o
out/normalize.o out/lines-tail.o: $(OBJECTS) $(LIBS) $(TARGET)/component.ld Makefile
	$(LD_LLD) -m elf_x86_64 -r -static -T "$(TARGET)/component.ld" $(filter %.o,$^) $(LIBS) -o $@
	@missing=$$($(NM) -u "$@") || exit 1; \
	    if test -n "$$missing"; then printf '%s\n' "$$missing" >&2; exit 1; fi

# Require the closed link above, but leave the SDK libraries to the consumer.
# Start afresh so a previous build cannot leave extra members in the archive.
out/libexample_lines_v1.a: out/normalize.o $(OBJECTS)
	@set -eu; rm -f "$@.tmp"; trap 'rm -f "$@.tmp"' EXIT; \
	    $(SDK_AR) rcsD "$@.tmp" $(OBJECTS); \
	    members=$$($(SDK_AR) t "$@.tmp"); \
	    test "$$members" = "$$(printf '%s\n' $(notdir $(OBJECTS)))"; \
	    mv -f "$@.tmp" "$@"
