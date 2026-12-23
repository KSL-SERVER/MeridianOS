#ifndef MERIDIAN_SDK_ABI_H
#define MERIDIAN_SDK_ABI_H

/* Frozen identifiers for the preview layout, NOT a system ABI version,
 * Linux personality, process-entry contract, or runtime capability probe. */
#define MERIDIAN_SDK_LAYOUT_VERSION 1
#define MERIDIAN_SDK_IS_PREVIEW 1
#define MERIDIAN_SDK_OBJECT_FORMAT "ELF64"
#define MERIDIAN_SDK_CALL_ABI "sysv-amd64"
#define MERIDIAN_SDK_CLANG_TARGET "x86_64-unknown-none-elf"
#define MERIDIAN_SDK_RUST_TARGET "x86_64-unknown-none"

/* This is a compile-time inventory of this SDK's library exports. */
#define MERIDIAN_SDK_BYTES_ABI_V1 1
#define MERIDIAN_SDK_FEATURE_BYTES_V1 (1u << 0)
#define MERIDIAN_SDK_FEATURE_MASK MERIDIAN_SDK_FEATURE_BYTES_V1

#endif
