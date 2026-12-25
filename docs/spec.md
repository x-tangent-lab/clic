# clic Specification

Normative specification of `clic`'s scope, data model, layer precedence, schema validation contract, secret and terminal safety guarantees, diagnostic contract, and cross-language C-ABI bridge.

For attribute lookup tables, CLI/env grammar details, introspection flags, and task recipes, see [`reference/attributes.md`](reference/attributes.md), [`reference/cli-and-env.md`](reference/cli-and-env.md), [`reference/introspection.md`](reference/introspection.md), and [`guide.md`](guide.md).

---

## 1. Scope and Non-Goals

`clic` gathers, merges, validates, and materializes typed application configuration from four input surfaces — config files, environment variables, CLI arguments, and optional TTY prompts — driven by one typed schema.

### In Scope

- A single command schema defining CLI options, positionals, subcommands, config file keys, environment variable bindings, defaults, declarative constraints, cross-field relations, custom validators, help text, default config templates, JSON Schema export, and shell completions.
- Origin-tracked merging across TOML, JSON, YAML, and caller-supplied formats (`ConfigFormat`) with full multi-error collection.
- Unix targets (`Linux` and `macOS`), enforced at compile time via `#[cfg(unix)]`.
- Native Rust (`clic`), C ABI (`clic-ffi`), Python (`x-tangent-lab-clic`), and Mojo (`x-tangent-lab-clic-mojo`) sharing one core engine.

### Out of Scope

- Full-screen TUIs, multi-pane forms, fuzzy-search pickers, or interactive editing of dynamic map entries (callers attach custom UIs through `Prompter`).
- Application-specific domain logic or awareness of downstream projects.
- Positional list-of-tables merging (`[[items]]` / `[{...}]`); structured collections use named tables (`BTreeMap<K, V>`) with optional explicit ordering via `clic::ordered`.
- Non-Unix platforms (Windows is rejected at compile time).

---

## 2. Core Architectural Invariants

1. **One schema:** A single root `#[derive(Clic)]` struct in Rust — or a JSON schema compiled into the same `CommandSpec` in `clic-ffi` — drives parsing, discovery, prompting, validation, `--help`, `--print-config*`, `--print-default-config`, `--print-schema`, and `--completions`.
2. **Format-agnostic tree, merge first, materialize once:** Every source layer writes into one origin-tracked tree (`Table`, `List`, `Scalar`, `Typed`). Type conversion, default substitution, source-layer checks, declarative constraints, cross-field relations, and custom validators execute once against the final merged tree and collect all independent issues into a single `Error`.
3. **Minimal dependency graph:** `clic` owns its CLI parser, environment mapper, RFC 8259 JSON parser (with exact byte/line spans), line-oriented Unix terminal prompter, compile-time and runtime schema/remap collision engine, zero-dependency `clic-derive` proc-macro, shared zero-dependency `clic-syntax` crate, and zero-dependency `clic-ffi` C-ABI bridge. Its only default third-party runtime dependency is `toml` (with `saphyr` and `serde` opt-in).

---

## 3. Data Model and Origin-Tracked Tree

Every input layer translates into a recursive tree rooted at `Table = BTreeMap<String, Entry>`.

### Nodes and Scalars

| Construct | Variants / Fields | Role |
|---|---|---|
| `Node` | `Table(Table)`, `List(Vec<Entry>)`, `Scalar(Scalar)`, `Typed { value: String, parse_error: Option<String> }` | Format-agnostic value representation. Structured config parsers produce `Table`, `List`, and `Scalar`; CLI, env, and prompt values produce `Typed` (or inline-parsed `Table`/`List`/`Scalar` for structured targets). |
| `Scalar` | `String(String)`, `OsString(OsString)`, `Int(i128)`, `Uint(u128)`, `Float(f64)`, `Bool(bool)`, `Null` | Typed leaf values preserving full 128-bit integer ranges and lossless non-UTF-8 Unix bytes (`OsString`). |
| `Entry` | `node: Node`, `from: Rc<Origin>`, `at: Option<usize>` | Pairs each node with provenance and an optional byte offset into config source text. |
| `Origin` | `kind: SourceKind`, `name: String`, `folder: Option<PathBuf>`, `text: Option<String>`, secret-line set, `from_secret_file: bool` | Tracks `SourceKind` (`Default`, `File`, `Env`, `Cli`, `Prompt`), file line-start index, base directory for relative path resolution, and secret-line redaction state. |

### Merge and Shape Rules

- **Recursive table merge (`lay`):** When both lower and upper entries at a key are `Node::Table`, keys merge recursively; upper keys overwrite lower keys while preserving untouched lower keys.
- **Whole-value replacement:** Lists, tuples, scalars, and typed values replace lower entries whole (lists are never concatenated across layers). Within the CLI layer, repeating a list flag (`--tag a --tag b`) replaces any lower-layer list on the first occurrence and appends subsequent CLI occurrences.
- **Null unsetting:** `Scalar::Null` (from JSON or YAML) removes an inherited key from lower layers and strips null keys recursively inside newly inserted tables so `null` behaves identically whether or not a lower layer existed.
- **No lists of tables:** Lists hold plain scalars or nested lists only. Any `Node::Table` inside a `Node::List` (at any nesting depth, from any config format or inline CLI/env override) is rejected with `ErrorKind::Deserialize`.
- **Duplicate-key rejection:** Every built-in config format (TOML, JSON, YAML) rejects duplicate keys within the same table as `ErrorKind::Syntax`.
- **Uniform depth cap (`MAX_TREE_DEPTH = 128`):** Tree and key-path nesting depth is capped at `128` across config parsers, dotted CLI paths, `__`-nested environment variables, and `set_at`.
- **Relative path resolution:** Relative `clic::Path` and `clic::Written` values resolve against `Origin::folder()` — the absolute parent directory of the specific regular config file that wrote that entry, or `cwd` for environment variables, CLI arguments, prompts, stdin (`-`), and non-regular files (`/dev/fd/N`, `/proc/self/fd/N`, FIFOs). Plain `PathBuf` (Rust), `pathlib.Path` (Python), and `std.pathlib.Path` (Mojo) preserve the literal string without directory joining.
- **Non-UTF-8 Unix bytes:** `clic::Path`, `PathBuf`, and `OsString` preserve arbitrary non-UTF-8 Unix byte sequences losslessly from CLI arguments and environment variables.

---

## 4. Layer Precedence and Execution Pipeline

For a normal run, `clic` resolves configuration in strict lowest-to-highest precedence order:

```text
1. Schema defaults (explicit `default` / `default = expr` and implicit type defaults)
2. Programmatic base layers (`ConfigLayer::before_discovered`) in registration order
3. Auto-discovered config files (opt-in `discover(...)`, skipped on `--no-config`):
     3a. `system`: `<system_config_dir>/<name>/config.<ext>`, then `$XDG_CONFIG_DIRS` (lowest -> highest)
     3b. `user`: `$XDG_CONFIG_HOME/<name>/config.<ext>` (fallback `$HOME/.config/<name>/config.<ext>`)
     3c. `walk_up`: ancestor directories top-down to `cwd`, stopping at `st_dev`, `st_uid`, or `stop_at` boundaries
     3d. `local`: `./<config_stem>.<ext>`
4. Programmatic overlay layers (`ConfigLayer` without `before_discovered`) in registration order
5. `<PREFIX>_CONFIG` environment variable (`:`-separated list, left-to-right)
6. `-c` / `--config` CLI flags (left-to-right; supports `-` for stdin once and `<fmt>:<path>` hints)
7. Environment variables (custom `env = ...` fallbacks, then `<PREFIX>_*` with `__` nesting)
8. CLI arguments (flags, dotted overrides, bare overrides, remaps, positionals, `--unset`) left-to-right
9. Interactive prompts (TTY-only, when enabled) for remaining missing required fields
```

### Pipeline Ordering Rules

- **Early meta-actions:** `--version`, `--help` / `-h` / `help`, `--print-default-config`, `--print-schema`, and `--completions` execute immediately after CLI scanning and return `Outcome::Exit { stdout, code: 0 }` without loading config files, reading environment variables, or prompting.
- **Late meta-actions (`--print-config`, `--print-config-diff`):** Run the full pipeline (config layers, env, CLI, interactive prompts, and materialization/validation), then render the effective configuration and return `Outcome::Exit { stdout, code: 0 }`.
- **Disabled config surface (`no_config`):** When the root command sets `no_config` and no descendant field opts back in with `config` / `config_only`, `spec.accepts_config()` is `false`: no config layers are loaded and `-c`/`--config`, `--no-config`, `<PREFIX>_CONFIG`, `--print-config`, `--print-config-diff`, `--print-default-config`, and `--print-schema` are disabled automatically.
- **Interactive subcommand selection:** When prompting selects a subcommand that was not given on the CLI, `clic` re-parses environment variables for that active subcommand and merges them **below** existing CLI and prompt entries (`merge_env_below_cli`) before prompting for the subcommand's remaining fields.
- **Inactive subcommand hygiene:** Environment variables and config sections belonging to inactive sibling subcommands are ignored. CLI dotted/bare entries targeting an inactive sibling subcommand fail with `ErrorKind::Usage`.

For exact discovery paths, ambiguity errors, `<fmt>:<path>` rules, and CLI/env syntax, see [`reference/cli-and-env.md`](reference/cli-and-env.md).

---

## 5. Type System, Naming, and Materialization Contract

### Canonical Surface Mapping

Every struct field derives one deterministic name per surface unless overridden by attributes:

| Schema Identifier | Config Key | CLI Flag | Env Var (prefix `APP`) |
|---|---|---|---|
| `read_timeout` | `read_timeout` | `--read-timeout` | `APP_READ_TIMEOUT` |
| `net.read_timeout` | `net.read_timeout` | `--net.read-timeout` | `APP_NET__READ_TIMEOUT` |
| `routes["api"].to` | `routes.api.to` | `--routes.api.to` | `APP_ROUTES__API__TO` |
| Enum variant `DbMigrate` | `db_migrate` (subcommand) / `db-migrate` (value enum) | `db-migrate` | `APP_DB_MIGRATE__*` |

### Implicit Defaults

Only the following types are optional without an explicit `default` attribute:

- `bool` (`false`)
- `Option<T>` (`None`)
- Standard option packs: `Verbosity` (`LogLevel::Warn`), `Color` (`Color::Auto`), `Format` (`Format::Text`)
- `Box<T>` and `Arc<T>` when `T` has an implicit default
- Nested `#[derive(Clic)]` structs whose fields all have explicit or implicit defaults and have no required subcommand
- Single-field newtype `#[derive(Clic)]` structs wrapping an implicitly-defaulted `T`
- Any field marked `count` (`0`)

`Vec<T>`, sets, maps, arrays, `String`, numbers, `LogLevel`, `Secret<T>`, and `Serde<T>` have **no** implicit default and must be provided or annotated with `default`.

### Single-Pass Validation and `.validate()` Parity

Materialization executes in a single pass over the merged tree using `ReadCtx`:

1. **Source-layer enforcement:** Every entry is checked against effective scope and field source rules (`cli_only`, `config_only`, `env_only`, `no_cli`, `no_config`, `no_env`, and opt-ins `cli`, `config`, `env`, `allow_cli`, `secret_file`). Disallowed sources fail with `ErrorKind::Operation`.
2. **Type conversion & unknown-key checks:** Every struct rejects unknown config keys with `ErrorKind::Deserialize` and a nearest-match suggestion. Maps validate keys via `MapKey`.
3. **Declarative constraints:** `min`, `max`, `gt`, `lt` (including full `i128` / `u128` / `f64`), `non_empty`, `min_len`, `max_len`, and `unique` run on every materialized value.
4. **Cross-field relations:** `conflicts_with` and `requires` check sibling and dotted nested paths (supporting explicitly-provided defaulted fields).
5. **Custom validators:** Field-level, variant-level, and container-level `validate` callbacks run after their target values materialize.
6. **Direct `.validate()` parity:** Calling `cli.validate()` (Rust / Python) or `clic.validate(cli)` / `clic.check(cli)` (Mojo) runs steps 3–5 recursively on directly constructed instances without applying source-layer restrictions.

---

## 6. Compile-Time and Runtime Schema Validation Contract

`assert_valid_spec` (a `const fn` invoked by `#[derive(Clic)]` at compile time) and `validate_command_spec` (invoked by `clic-ffi` when compiling a JSON schema) enforce the same set of invariants:

- **No duplicate identifiers:** No duplicate field keys, long flags, short flags, subcommand names/aliases, or explicit environment variable bindings in any active command path.
- **No built-in or negation collisions:** No user field or remap collides with an active built-in long/short flag (`MetaConfig`), `<PREFIX>_CONFIG`, a sibling boolean's automatic `--no-<flag>` negation, or a `secret_file` field's `--<flag>-file` flag.
- **No shadowing across subcommand depth:** Subcommand flags and short flags cannot shadow flags defined on any enclosing ancestor command unless the ancestor option is marked `local` (restricting it to its own scope before entering child subcommands).
- **Positional invariants:** At most one non-triggered variadic positional (`Vec<T>`) per scope, and no regular positional may appear after a variadic or `trailing` positional. A conditional `trailing` positional with `trigger = fn` may follow a variadic positional and captures all remaining tokens starting at the first unmatched token matching `trigger` (only before `--`, rolling back any half-matched short-flag cluster). `last` positionals only collect tokens after `--`.
- **Subcommand invariants:** At most one `default` subcommand and at most one `external` catch-all subcommand per enum. Subcommand enums cannot use multi-field tuple variants (only unit, struct, or 1-field newtype wrapping a `#[derive(Clic)]` struct, or an `external` list variant).
- **Constraint compatibility:** Every constraint matches its field's type (`min <= max`, integer bounds on integer types, float bounds on floats, `non_empty` / `min_len` / `max_len` on strings/paths/collections, `unique` on lists/tuples).
- **Relation targets:** Every `conflicts_with` and `requires` target resolves to an existing field in scope (sibling or dotted path) and never targets a missing or incompatible path.
- **Nested struct defaults:** `#[clic(default)]` and `#[clic(default = ...)]` are rejected on nested `#[derive(Clic)]` struct fields; defaults belong on the nested struct's own fields, or wrap the nested struct in `Option<T>` when the entire group is optional.
- **Non-empty `redacted` marker:** `redacted = ""` is rejected so blank inputs can never match the redaction sentinel.
- **Boolean-only `no_negate`:** `no_negate` is valid only on boolean fields.
- **Remap trie invariants:** Both compile-time and runtime validation expand static captures through the same `const fn` trie engine (max `16` path segments, max `8` captures `{1}`..=`{8}` or `*`, never mixed in one pattern) and reject:
  - Leading dynamic captures (`"*"` at root) or dynamic captures placed directly under an existing static struct or `BTreeMap`.
  - Leaf/branch prefix collisions and dynamic/static sibling clashes.
  - `short` flags on multi-segment or dynamic remaps.
  - Remaps targeting hard field-level `no_cli` fields, self-remaps, or remaps attached to non-root/non-subcommand structs.

---

## 7. Secrets and Interactive Terminal Safety Contract

### Secret Handling (`Secret<T>`)

- **Display and Debug:** `Secret<T>` formats as `"<redacted>"` in `Debug` (and Python `str`/`repr`, Mojo `Writable`) and intentionally omits `Display` in Rust; callers retrieve the inner value explicitly via `.expose()`.
- **CLI refusal by default:** Passing a `Secret<T>` field on the command line fails with `ErrorKind::Operation` unless the field sets `allow_cli` or loads a path via `secret_file` (`--<flag>-file <path>`).
- **File-backed secrets (`secret_file`):** Enables `<VAR>_FILE` environment variables and `--<flag>-file <path>` CLI flags. Files are read relative to `cwd`, strip at most one trailing `\n` or `\r\n`, and reject setting both `<VAR>` and `<VAR>_FILE` simultaneously (`ErrorKind::Usage`). Syntax errors inside a secret file never echo raw bytes.
- **Redaction sentinel enforcement:** `--help`, `--print-default-config`, and `--print-config` replace secret values with the command's `redacted` marker (default `"<redacted>"`). Loading a secret value equal to the `redacted` marker from any layer is rejected with `ErrorKind::Validation` (or re-prompted interactively) unless overridden by a higher layer.
- **Diagnostic snippet suppression:** Every config-file line belonging to a secret field is marked in `Origin` so sibling errors on the same line omit the raw source snippet (retaining `file:line`). Syntax errors in any config file parsed for a command containing at least one secret strip all source-line snippets. CLI error origins for secrets omit the raw argument value (`cli` instead of `` `--token=secret` ``).
- **Memory zeroing:** Interactive secret prompt buffers (`PromptLine`) and secret file text buffers are volatile-zeroed with a `SeqCst` compiler fence before drop.

### Interactive Prompting

- **Activation gate:** Prompting runs only when **both** conditions hold:
  1. Requested via `interactive` on the root command, `prompt` on a field, or the `--interactive` CLI flag.
  2. Active session: `Prompter::is_interactive()` returns `true` (`TerminalPrompter` requires `stderr` to be a TTY and either `stdin` to be a TTY or `/dev/tty` openable for reading), `CI` env var is unset/empty, and `--no-interactive` was not passed.
- **Stream separation:** `TerminalPrompter` writes prompts and inline errors (`  ! ...`) to `stderr` and reads from `stdin` (falling back to `/dev/tty` when `stdin` is piped), leaving `stdout` clean for pipelines such as `tool --interactive --print-config > config.toml`.
- **Fail-fast before first prompt:** If an active scope is missing any required field that cannot be prompted (`no_prompt`, `config_only`, `env_only`, or a non-promptable type such as an empty required map), prompting fails immediately without issuing any prompt.
- **Fail-closed no-echo secrets:** `Prompter::prompt_secret` fails closed with `io::ErrorKind::Unsupported` by default. `TerminalPrompter` disables terminal echo directly via POSIX `termios` + `sigaction` on macOS and Linux (`gnu`/`musl` on `x86_64`, `aarch64`, `x86`, `arm`, `riscv64`, `riscv32`, `loongarch64`), falling back to `stty -echo` on other Unix targets. If echo cannot be disabled, prompting returns `ErrorKind::Io` rather than reading plaintext.
- **Cancellation and re-prompting:** Ctrl-C (`SIGINT`) and EOF (`Ctrl-D`) restore terminal state and return `ErrorKind::Cancelled` (exit code `130`). Parse, constraint, or custom validator failures report the message and re-prompt immediately; fields with `prompt(confirm)` require matching double-entry input.

---

## 8. Diagnostics, Rendering, and Exit-Code Contract

- **Multi-issue collection:** Parsing and validation collect all independent `Issue`s into one `Error`. Each `Issue` carries `kind: ErrorKind`, `origin`, `path`, `line`, and `message`.
- **Error categories and exit codes:**

| `ErrorKind` | `as_str()` | Exit Code |
|---|---|---|
| `Usage` | `"usage"` | `2` (`clic::exit::USAGE`) |
| `Io`, `Syntax`, `Operation`, `Deserialize`, `Validation`, `Order` | `"io"`, `"syntax"`, `"operation"`, `"deserialize"`, `"validation"`, `"order"` | `1` (`clic::exit::ERROR`) |
| `Cancelled` | `"cancelled"` | `130` (`clic::exit::signaled(2)`) |

  When an `Error` contains multiple issues, `Error::exit_code()` resolves by precedence: `Cancelled (130)` > `Usage (2)` > `ERROR (1)`.
- **Non-fatal warnings:** `Warning` carries `kind: WarningKind` (`UnknownEnv`, `Deprecated`, `Other`), `origin`, `path`, `line`, and `message`. Process entrypoints print warnings to `stderr`.
- **Machine-readable and colored output:** `Error`, `Issue`, and `Warning` expose `.to_json()` (compact RFC 8259 JSON, plus `serde::Serialize` under the `serde` feature) and `.display_colored()` (ANSI escape styling). `write_outcome_colored` never inserts ANSI codes into machine-readable outputs (`--print-config*`, `--print-default-config`, `--print-schema`, `--completions`, `--version`).
- **Rendering round-trip contract:**
  - `--print-config [fmt]` and `--print-config-diff [fmt]` omit config-restricted fields (`cli_only`, `env_only`, `no_config` without `config` opt-in), resolve `-v`/`-q` verbosity flags into the effective `verbosity` level with winning provenance, evaluate default expressions via `Value::to_node`, sanitize all TOML-forbidden control characters in comments, format finite floats without scientific-notation loss, and fail explicitly with `ErrorKind::Operation` on non-finite floats in JSON output.
  - `--print-schema` emits a valid JSON Schema Draft 2020-12 document (`https://json-schema.org/draft/2020-12/schema`).

For full output formats, flags, and offline renderer signatures, see [`reference/introspection.md`](reference/introspection.md).

---

## 9. Workspace Layout and Cross-Language Parity Contract

### Repository Workspace

| Path | Package | Role |
|---|---|---|
| `crates/clic/` | `x-tangent-lab-clic` (`clic`) | Core Rust library |
| `crates/clic-syntax/` | `x-tangent-lab-clic-syntax` (`clic_syntax`) | Internal zero-dependency kebab-case and remap-pattern syntax helpers |
| `crates/clic-derive/` | `x-tangent-lab-clic-derive` (`clic_derive`) | Internal zero-dependency `#[derive(Clic)]` proc-macro |
| `crates/clic-ffi/` | `x-tangent-lab-clic-ffi` (`clic_ffi`) | Panic-safe C-ABI bridge (`cdylib`, `rlib`, `staticlib`, `clic_ffi.h`) |
| `bindings/python/` | `x-tangent-lab-clic` (`import clic`) | Zero-dependency Python `@dataclass` bindings |
| `bindings/mojo/` | `x-tangent-lab-clic-mojo` (`import clic`) | Zero-dependency Mojo compile-time reflected struct bindings |

### C-ABI v3 and Binding Invariants

- **ABI handshake:** `clic_abi_version()` returns `3` (`CLIC_ABI_VERSION`). Bindings verify this version at load time and fail closed on mismatch. `ClicHooks` carries `struct_size == sizeof(ClicHooks)` checked on every call.
- **Panic safety:** Every `extern "C"` entrypoint wraps execution in `catch_unwind` and converts panics into structured JSON error payloads (`status: "error"`, `kind: "operation"`).
- **Arena ownership & bounded cache:** `clic-ffi` compiles JSON schemas into an arena-owned `CompiledCommand` (`_arena: SchemaArena` dropped last so all borrowed `&'static` slices/strings free cleanly on rejection, handle free, or cache eviction). One-shot `clic_run*` / `clic_validate*` calls share a `64`-entry FIFO cache (`MAX_CACHED_SCHEMAS = 64`); callers needing explicit lifetime control compile once with `clic_compile_schema` and reuse the thread-safe `ClicSchema` handle.
- **Fail-closed host callbacks:** Declaring a custom validator (`validate_cb`), custom leaf parser (`parse_cb`), custom format (`format_cb`), or custom prompter (`prompt_cb`) without providing the corresponding callback — or returning an empty response from the host callback — fails closed with a structured error.
- **Native library discovery:** Bindings never load `libclic_ffi` from the current working directory.
  - Python checks `CLIC_FFI_LIB` (fail-closed if set and missing), then beside `clic/ffi.py`.
  - Mojo checks `CLIC_FFI_LIB` (fail-closed if set and missing), then process-linked/preloaded symbols, then `<exe_dir>/libclic_ffi.{so,dylib}`, `<exe_dir>/../lib/libclic_ffi.{so,dylib}`, and finally beside `clic/ffi.mojo`.
- **Version synchronization:** Root `Cargo.toml`, `bindings/python/pyproject.toml` + `uv.lock`, and `bindings/mojo/pyproject.toml` + `uv.lock` share one release version verified in CI.
