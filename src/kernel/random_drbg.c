/* Only the serialized random.rs provider calls this adapter. All five
 * BearSSL compilation units are byte-for-byte upstream (vendor README). */
#include "../vendor/bearssl/inner.h"

static br_hmac_drbg_context generator;

/* BearSSL 0.6 uses cast function pointers in the default vtables. Supply
 * type-matched callbacks instead, forwarding to the concrete functions.
 * The context's first field is its vtable pointer, per the BearSSL ABI. */
static const br_hash_class digest;
static void init(const br_hash_class **p) {
    br_sha256_context *ctx = (br_sha256_context *)p;
    br_sha256_init(ctx);
    ctx->vtable = &digest;
}
static void update(const br_hash_class **p, const void *data, size_t length) {
    br_sha256_update((br_sha256_context *)p, data, length);
}
static void output(const br_hash_class *const *p, void *out) {
    br_sha256_out((const br_sha256_context *)p, out);
}
static uint64_t state(const br_hash_class *const *p, void *out) {
    return br_sha256_state((const br_sha256_context *)p, out);
}
static void restore(const br_hash_class **p, const void *state_bytes, uint64_t count) {
    br_sha256_set_state((br_sha256_context *)p, state_bytes, count);
}
static const br_hash_class digest = {
    sizeof(br_sha256_context),
    BR_HASHDESC_ID(br_sha256_ID) | BR_HASHDESC_OUT(br_sha256_SIZE)
        | BR_HASHDESC_STATE(32) | BR_HASHDESC_LBLEN(6)
        | BR_HASHDESC_MD_PADDING | BR_HASHDESC_MD_PADDING_BE,
    init, update, output, state, restore
};

void os_drbg_init_v1(const uint64_t seed[6]) {
    br_hmac_drbg_init(&generator, &digest, seed, 48);
}

void os_drbg_reseed_v1(const uint64_t entropy[4]) {
    br_hmac_drbg_update(&generator, entropy, 32);
}

void os_drbg_generate_v1(void *out, size_t length) {
    br_hmac_drbg_generate(&generator, out, length);
}

void os_drbg_clear_v1(void) {
    volatile unsigned char *p = (volatile unsigned char *)&generator;
    for (size_t i = 0; i < sizeof generator; ++i) p[i] = 0;
}
