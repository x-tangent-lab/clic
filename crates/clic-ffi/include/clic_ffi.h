/*
 * C ABI declarations for libclic_ffi: schema compilation, parsing, direct
 * value validation, and synchronous host callback hooks.
 */

#ifndef CLIC_FFI_H
#define CLIC_FFI_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Expected value returned by clic_abi_version(). */
#define CLIC_ABI_VERSION 3u

/* Opaque handle to a compiled and validated command schema. */
typedef struct ClicSchema ClicSchema;

/*
 * Result writer supplied by libclic_ffi to host callbacks so the host can
 * synchronously copy UTF-8 JSON bytes into Rust-owned memory.
 */
typedef void (*ClicWriteResult)(
    void *rust_ctx,
    const char *ptr,
    size_t len
);

/*
 * Generic synchronous callback invoked for custom prompters, custom config
 * formats, custom field validators, and custom leaf parsers.
 *
 * The callback reads a NUL-terminated UTF-8 JSON request from req_json and
 * passes its UTF-8 JSON response to write_result(rust_ctx, ptr, len) before
 * returning.
 */
typedef void (*ClicCallback)(
    void *user_data,
    const char *req_json,
    ClicWriteResult write_result,
    void *rust_ctx
);

/*
 * Optional host-language callback table passed to *_with_hooks and *_compiled
 * entrypoints. Callers must initialize struct_size to sizeof(ClicHooks). Any
 * callback field may be NULL.
 */
typedef struct ClicHooks {
    size_t struct_size;
    void *user_data;
    ClicCallback prompt_cb;
    ClicCallback format_cb;
    ClicCallback validate_cb;
    ClicCallback parse_cb;
} ClicHooks;

/* Returns CLIC_ABI_VERSION so bindings can verify compatibility at load time. */
uint32_t clic_abi_version(void);

/*
 * Compiles and validates a JSON command schema once into an opaque ClicSchema
 * handle written to *out_handle. Returns a NUL-terminated JSON status string
 * ({"status":"ok"} on success, or an error object on failure) that must be
 * freed with clic_free(). On failure, *out_handle is set to NULL.
 */
char *clic_compile_schema(const char *schema_json, ClicSchema **out_handle);

/* Frees a ClicSchema handle returned by clic_compile_schema(). Safe on NULL. */
void clic_free_schema(ClicSchema *handle);

/*
 * Runs clic's full parsing pipeline against a one-shot JSON request containing
 * an inline "schema" object. The returned JSON string must be freed with
 * clic_free().
 */
char *clic_run(const char *request_json);

/* Like clic_run(), supplying optional synchronous host callbacks (may be NULL). */
char *clic_run_with_hooks(const char *request_json, const ClicHooks *hooks);

/*
 * Runs clic's full parsing pipeline against a precompiled ClicSchema handle
 * (request_json omits "schema"). The returned JSON string must be freed with
 * clic_free().
 */
char *clic_run_compiled(
    const ClicSchema *handle,
    const char *request_json,
    const ClicHooks *hooks
);

/*
 * Validates a directly constructed value object against an inline "schema"
 * object. The returned JSON string must be freed with clic_free().
 */
char *clic_validate(const char *request_json);

/* Like clic_validate(), supplying optional host validator hooks (may be NULL). */
char *clic_validate_with_hooks(const char *request_json, const ClicHooks *hooks);

/*
 * Validates a directly constructed value object against a precompiled
 * ClicSchema handle (request_json omits "schema"). The returned JSON string
 * must be freed with clic_free().
 */
char *clic_validate_compiled(
    const ClicSchema *handle,
    const char *request_json,
    const ClicHooks *hooks
);

/* Frees a NUL-terminated JSON string returned by any clic_* entrypoint. Safe on NULL. */
void clic_free(char *ptr);

#ifdef __cplusplus
}
#endif

#endif /* CLIC_FFI_H */
