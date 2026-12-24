# ADR 0002: Zero-Dependency Derive Macro and Shared `clic-syntax` Crate

Scope: Explains why `clic-derive` uses zero third-party proc-macro crates and shares syntax logic with `clic` via `clic-syntax`.

## Status

Accepted

## Context

Procedural macros in Rust commonly depend on `syn`, `quote`, and `proc-macro2`, which add tens of thousands of lines of compile-time code and duplicate runtime string/pattern logic (kebab-case conversion, remap pattern validation) between the proc-macro crate and the runtime library. In `clic`, both compile-time `#[derive(Clic)]` expansion and runtime `clic-ffi` JSON schema compilation must enforce identical naming and remap-pattern syntax rules without drifting apart.

## Decision

1. **Hand-written zero-dependency `clic-derive`:** `crates/clic-derive` parses Rust struct/enum token streams directly using `proc_macro` alone, emitting static `CommandSpec` descriptors and `const` assertions calling `clic`'s shared `const fn` validator (`assert_valid_spec`).
2. **Internal zero-dependency `clic-syntax` crate:** `crates/clic-syntax` extracts pure kebab-case conversion (`kebab`) and remap pattern parsing (`remap_pattern`, enforcing `MAX_REMAP_SEGS = 16` and `MAX_REMAP_CAPTURES = 8`) with zero dependencies so both `clic-derive` and `clic` depend on one single source of truth.
3. **Single `const fn` collision engine:** All schema and remap trie checks live in `clic`'s `const fn` validators so compile-time Rust derives and runtime `clic-ffi` schema compilation execute the same rules.

## Consequences

- Clean builds avoid pulling `syn`, `quote`, or `proc-macro2` into the build graph.
- Naming conversions and remap syntax cannot diverge between `#[derive(Clic)]`, runtime parsing, and `clic-ffi`.
- `clic-derive` must explicitly handle Rust syntax constructs (`#[doc = ...]`, raw identifiers, generics, attributes) directly on `proc_macro::TokenStream`, covered by dedicated derive and `compile_fail` tests.
