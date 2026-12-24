# clic Documentation

Index of the specification, guides, reference manuals, and architecture decision records for `clic`.

## Reading Path

- **Start here:** [`README.md`](../README.md) — overview, installation, quick start, feature flags, and workspace packages.
- **Architecture & invariants:** [`spec.md`](spec.md) — normative specification of the data model, layer precedence, schema validation contract, secret/TTY safety rules, diagnostics, and C-ABI parity.
- **Task recipes:** [`guide.md`](guide.md) — practical guides for layered config, subcommands, named maps, secrets, collision avoidance, custom extensions, option packs, and deterministic testing.

## Reference Manuals

| Document | Scope |
|---|---|
| [`reference/attributes.md`](reference/attributes.md) | Canonical naming rules, container/field/variant attributes across Rust, Python, and Mojo, supported types, implicit defaults, and `ParseOptions` / `ConfigLayer` APIs. |
| [`reference/cli-and-env.md`](reference/cli-and-env.md) | CLI token grammar, `overrides`, `remap(...)` patterns, built-in `meta(...)` flags, environment variable mapping, config formats, and auto-discovery paths. |
| [`reference/introspection.md`](reference/introspection.md) | `--help` / `-h` / `help`, `--version`, `--print-config*`, `--print-default-config`, `--print-schema`, `--completions`, offline renderers, JSON/ANSI diagnostics, and `clic::exit` codes. |

## Architecture Decision Records

| ADR | Decision |
|---|---|
| [`adr/0001-format-agnostic-tree-and-no-list-of-tables.md`](adr/0001-format-agnostic-tree-and-no-list-of-tables.md) | Merge inputs into one format-agnostic origin-tracked tree and forbid lists of tables. |
| [`adr/0002-zero-dependency-derive-and-syntax-crate.md`](adr/0002-zero-dependency-derive-and-syntax-crate.md) | Keep `clic-derive` zero-dependency and share syntax rules through `clic-syntax`. |
| [`adr/0003-json-c-abi-and-bounded-schema-arena.md`](adr/0003-json-c-abi-and-bounded-schema-arena.md) | Expose non-Rust bindings over a panic-safe JSON C ABI backed by an arena-owned schema cache. |
| [`adr/0004-fail-closed-secrets-and-unix-tty-prompting.md`](adr/0004-fail-closed-secrets-and-unix-tty-prompting.md) | Enforce fail-closed secret redaction and direct Unix `termios` / `sigaction` no-echo prompting. |

## Language Guides & Policies

- **Rust crate & examples:** [`crates/clic/src/lib.rs`](../crates/clic/src/lib.rs), [`crates/clic/examples/demo.rs`](../crates/clic/examples/demo.rs), [`crates/clic/examples/custom_format.rs`](../crates/clic/examples/custom_format.rs)
- **C ABI (`clic-ffi`):** [`crates/clic-ffi/README.md`](../crates/clic-ffi/README.md), [`crates/clic-ffi/include/clic_ffi.h`](../crates/clic-ffi/include/clic_ffi.h)
- **Python bindings:** [`bindings/python/README.md`](../bindings/python/README.md)
- **Mojo bindings:** [`bindings/mojo/README.md`](../bindings/mojo/README.md)
- **Agent bundles:** [`llms.txt`](../llms.txt), [`llms-full.txt`](../llms-full.txt)
- **Policies:** [`CHANGELOG.md`](../CHANGELOG.md), [`CONTRIBUTING.md`](../CONTRIBUTING.md), [`SECURITY.md`](../SECURITY.md)
