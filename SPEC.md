# clic Specification

Architectural invariants, scope boundaries, and cross-cutting contracts for `clic`.

Detailed references:

- User overview, feature flags, and runnable examples: [`README.md`](README.md)
- `#[derive(Clic)]` naming and attribute reference: [`crates/clic/src/lib.rs`](crates/clic/src/lib.rs)
- Layer precedence and auto-discovery order: [`crates/clic/src/run.rs`](crates/clic/src/run.rs)
- Formats, CLI grammar, env mapping, option packs, prompting, and exit codes: module headers in [`crates/clic/src/format/mod.rs`](crates/clic/src/format/mod.rs), [`crates/clic/src/cli.rs`](crates/clic/src/cli.rs), [`crates/clic/src/env.rs`](crates/clic/src/env.rs), [`crates/clic/src/packs.rs`](crates/clic/src/packs.rs), [`crates/clic/src/prompt.rs`](crates/clic/src/prompt.rs), and [`crates/clic/src/error.rs`](crates/clic/src/error.rs)

## 1. Core Invariants

1. **One schema:** A single root `#[derive(Clic)]` struct (or FFI JSON schema compiled into the same `CommandSpec`) drives CLI parsing, config file keys, environment variable bindings, interactive prompts, defaults, validation, `--help`, config templates, and shell completions.
2. **Format-agnostic tree, merge first, materialize once:** Every layer writes into one origin-tracked tree (`Table`, `List`, `Scalar`, `Typed`) carrying provenance (`file:line`, `env VAR`, `cli arg`, `prompt`, or `default`). Type conversion, defaults, declarative constraints, cross-field relations, and custom validators run once on the merged tree and collect all independent errors together.
3. **Minimal dependencies:** `clic` owns its CLI parser, env mapper, RFC 8259 JSON parser, line-oriented Unix terminal prompter, schema/remap collision engine, zero-dependency `clic-derive` proc-macro, and zero-dependency `clic-ffi` C-ABI bridge. Its only default third-party dependency is `toml`.

## 2. Out of Scope

- Full-screen TUIs, multi-pane forms, fuzzy-search widgets, or interactive editing of dynamic `BTreeMap<String, Struct>` tables (callers plug custom UIs into `clic::Prompter`).
- Application-specific domain logic or knowledge of downstream projects.
- List-of-tables merging (`[[items]]` / `[{...}]` is forbidden across all formats; named tables use `BTreeMap<String, T>` with explicit ordering via `clic::ordered`).
- Non-Unix platforms (`clic` enforces `#[cfg(unix)]` at compile time and targets Linux and macOS).

## 3. Cross-Cutting Design Contracts

### Tree & shape rules

- Structs and maps materialize only from tables; lists and tuples materialize only from lists; lists of tables are refused across all formats and inline overrides.
- `Null` (from JSON or YAML) removes an inherited key from lower layers or yields `None` for `Option<T>`.
- Duplicate keys are rejected as syntax errors in every built-in config format (TOML, JSON, YAML).
- Tree and key-path nesting depth is capped uniformly at `128` across config parsers, CLI dotted flags, environment variables, and programmatic `set_at`.
- Relative `clic::Path` and `clic::Written` values resolve against the folder of the specific config file that wrote that entry, or `cwd` for env/CLI/prompt entries. `clic::Path`, `PathBuf`, and `OsString` preserve non-UTF-8 Unix bytes losslessly.
- `discover(walk_up)` stops walking ancestor directories at filesystem (`st_dev`) or owner (`st_uid`) boundaries.

### Compile-time & runtime schema validation

- `assert_valid_spec` (compile-time `const fn` in `#[derive(Clic)]`) and `validate_command_spec` (runtime validator in `clic-ffi`) enforce the same invariants:
  - No duplicate field keys, long flags, short flags, subcommand names, or environment variable bindings in any active command path.
  - No collisions with active built-in meta-flags or boolean `--no-<flag>` negations, and no global/subcommand option shadowing.
  - At most one trailing variadic positional per scope.
  - Non-empty `redacted` marker.
  - Every `min`/`max`/`non_empty` constraint fits its field's type (`min <= max`, integer bounds fit integers, float bounds fit floats, `non_empty` fits strings/paths/lists/maps).
  - `conflicts_with` and `requires` target existing fields in scope and never declare or target fields with an active default value, keeping `parse_from` and direct `.validate()` consistent.
  - `#[clic(default)]` / `#[clic(default = ...)]` is rejected on nested `#[derive(Clic)]` struct fields (defaults belong on the nested struct's own fields; an all-defaulted nested struct is optional automatically).
  - Remap rules (`#[clic(remap(...))]`) expand static captures through one shared `const fn` trie engine and reject leading dynamic wildcards, leaf/branch collisions, dynamic/static sibling clashes, non-leaf `short` flags, hard-disabled CLI targets, and self-remaps.

### Secrets & interactive terminal safety

- `Secret<T>` redacts itself in `Debug` (`"<redacted>"`), omits `Display`, refuses CLI arguments unless `allow_cli` is set, redacts values in `--print-config` / `--print-default-config` / `--help` with the command's `redacted` marker, and rejects loading a secret equal to that marker with `ErrorKind::Validation` unless overridden by a higher layer.
- Config-file error snippets are suppressed for lines belonging to a secret entry (and for syntax errors in files parsed for a command holding secrets) so sibling errors never echo a secret on the same line.
- Interactive prompting fails before issuing any prompt when an active scope is missing a required field that cannot be prompted.
- Secret prompts disable terminal echo via POSIX `termios` + `sigaction` on macOS and Linux (`gnu`/`musl` on supported architectures), falling back to `stty` on other Unix targets; if echo cannot be disabled, prompting returns an I/O error rather than reading plaintext, and Ctrl-C (`SIGINT`) / EOF restores terminal state and returns `ErrorKind::Cancelled`.

### Rendering & round-trip contract

- `--print-config [toml|json]` omits config-restricted fields (`cli_only`, `env_only`, `no_config`, and fields in `no_config` scopes without `config` opt-in), resolves `-v`/`-q` verbosity flags into the effective `verbosity` level with CLI provenance, evaluates schema default expressions via `Value::to_node`, sanitizes all TOML-forbidden control characters in comments, formats extreme finite floats without scientific-notation loss, and fails explicitly with `ErrorKind::Operation` on non-finite floats in JSON output.

### Workspace & language bindings contract

- Workspace crates: `crates/clic/` (`x-tangent-lab-clic`, core library), `crates/clic-syntax/` (`x-tangent-lab-clic-syntax`, internal shared kebab/remap helpers), `crates/clic-derive/` (`x-tangent-lab-clic-derive`, internal proc-macro re-exported by `clic`), and `crates/clic-ffi/` (`x-tangent-lab-clic-ffi`, C-ABI bridge).
- `clic-ffi` compiles schemas into an arena-owned `CompiledCommand` inside a bounded cache (freeing all allocations on rejection or eviction) and fails closed if a host validator callback returns no response.
- Native single-struct bindings (`bindings/python/` and `bindings/mojo/`) delegate parsing, discovery, layering, validation, help, templates, completions, and prompting to `clic-ffi`, load `libclic_ffi` exclusively from `CLIC_FFI_LIB` or beside their own package directory, and keep their package manifests and lockfiles version-synced with `Cargo.toml`.
