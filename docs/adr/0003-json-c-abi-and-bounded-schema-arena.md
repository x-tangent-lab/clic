# ADR 0003: Panic-Safe JSON C ABI and Bounded Schema Arena

Scope: Explains the design of `clic-ffi` (`clic_ffi.h`, ABI v3) for exposing `clic` to Python, Mojo, and other non-Rust host languages.

## Status

Accepted

## Context

Non-Rust bindings (Python, Mojo, C/C++) need the exact same CLI parsing, config discovery, layering, validation, help rendering, completions, and interactive prompting behavior as Rust without reimplementing the engine in each language. Exposing dozens of Rust structs directly over FFI creates fragile ABI coupling, memory-ownership leaks on error paths, and cross-allocator deallocation bugs. Meanwhile, `clic`'s core `CommandSpec` expects `&'static` slices and strings designed for Rust's compile-time `const` descriptors.

## Decision

1. **JSON wire protocol over a narrow C ABI (ABI v3):** `crates/clic-ffi` exports a small panic-safe C surface (`clic_abi_version`, `clic_compile_schema`, `clic_free_schema`, `clic_run*`, `clic_validate*`, `clic_free`). Every `extern "C"` entrypoint wraps execution in `catch_unwind` and returns heap-allocated NUL-terminated UTF-8 JSON freed via `clic_free`.
2. **Synchronous versioned callbacks (`ClicHooks`):** Host custom formats, prompters, validators, and leaf parsers use one uniform callback signature taking a JSON request and invoking a Rust-provided `write_result(rust_ctx, ptr, len)` writer so host languages never allocate memory that Rust must free. `ClicHooks.struct_size == sizeof(ClicHooks)` guards ABI compatibility.
3. **Arena-owned `CompiledCommand` and bounded FIFO cache:** Compiling a JSON schema allocates all strings and slices in a dedicated `SchemaArena` stored as the last field of `CompiledCommand` (ensuring Rust drops `spec` and `root` before freeing backing allocations). Invalid schemas, freed `ClicSchema` handles, and evicted entries from the 64-slot one-shot cache (`MAX_CACHED_SCHEMAS = 64`) release every allocation cleanly without `Box::leak`.

## Consequences

- Python and Mojo bindings stay thin and zero-dependency while sharing 100% of `clic`'s core logic and error messages.
- Long-running host processes running dynamic schemas cannot leak memory across repeated compiles or validation failures.
- Serialization crosses JSON per parse invocation, which is negligible relative to CLI startup and config file I/O; callers running tight validation loops reuse a precompiled `ClicSchema` handle via `clic_compile_schema`.
