# clic Specification

`clic` is a Rust framework for defining a command-line interface and gathering all of its input parameters—from **config files (TOML, JSON, optional YAML, or pluggable formats), environment variables, CLI arguments, and optional interactive prompts**—in a single typed Rust structure.

## 1. Philosophy & Scope

### Core principle

1. **One schema:** A single root Rust structure (composed of nested structs, maps, and subcommand enums via `#[derive(Clic)]`) defines CLI flags, positionals, subcommands, config keys, environment variables, interactive prompts, types, defaults, validation rules, and help text.
2. **Format-agnostic tree, merge first, materialize once:** All sources write into one origin-tracked tree (`Table`, `List`, `Scalar`, `Typed`) carrying exact provenance (`file:line`, `env VAR`, `cli arg`, or `prompt`). Defaults, type checks, required-field checks, and cross-field constraints run once on the final merged tree and collect all errors together.
3. **Zero external bloat:** `clic` owns its CLI parser, env mapper, zero-dep JSON parser, line-oriented interactive prompter, schema engine, and zero-dependency `clic-derive` proc-macro. Its only default third-party dependency is `toml`.

### In scope

- Declaring an entire CLI (root options, nested structs, `BTreeMap` named collections, enums, positionals, arbitrarily nested subcommands) via `#[derive(Clic)]`.
- Combining defaults, opt-in discovered config files, explicit `--config` files, environment variables, CLI arguments, and opt-in TTY-safe interactive prompts with clear precedence and exact provenance.
- Multi-format config files: **TOML** and **JSON** built-in (both with exact `file:line` spans), optional **YAML** behind a feature flag, and a small `ConfigFormat` trait for plugging in any other format.
- Type checking, custom validation, cross-field constraints, and relative filesystem path resolution (`clic::Path`, `clic::Written`).
- Automated standard CLI behaviors enabled by default (with prefixing, individual renaming, and opt-out via `#[clic(meta(...))]`, plus optional bare `key=value` syntax via `#[clic(overrides = "bare" | "both")]`): `--help`, `--version`, `--config`, `--no-config`, `--unset`, `--interactive`, `--no-interactive`, `--print-config`, `--print-default-config`, `--completions`, `clic::Secret<T>`, standardized exit codes, and opt-in standard option packs (`Verbosity`, `Color`, `Format`).
- Pure, testable library entrypoints (`parse_from`, `parse_with`) alongside zero-boilerplate `main()` entrypoints (`parse`, `parse_details`, `parse_with_options`, `parse_details_with`).

### Out of scope

- Full-screen TUIs, multi-pane interactive forms, fuzzy-search widgets, or interactive editing of dynamic `BTreeMap<String, Struct>` tables (callers who want a rich TUI can plug one into `clic::Prompter`).
- Business logic or knowledge of any application using `clic`.
- List-of-tables merging (`[[items]]` / `[{...}]` stays forbidden across all formats; named tables in `BTreeMap` + `clic::ordered` remain the single merge rule).
- Backwards compatibility with `0.2` (`1.0` is a clean major-version redesign).

---

## 2. The Single-Structure Model (`#[derive(Clic)]`)

A CLI is defined by standard Rust `struct`s and `enum`s annotated with `#[derive(Clic)]`. Doc comments (`///`) become help text, prompt labels, and comments in generated config templates.

### 2.1 Root command & metadata

The root `struct` declares command-level metadata via `#[clic(...)]`:

| Attribute | Purpose | Default |
|---|---|---|
| `name = "..."` | Command name shown in usage, help, completions, and default config paths | `CARGO_BIN_NAME`, then `CARGO_PKG_NAME` (or struct name in kebab-case) |
| `version = "..."` / `version` | Enables `-V` / `--version`; bare `version` reads `CARGO_PKG_VERSION` | Disabled unless set |
| `about = "..."` | Command summary (falls back to struct `///` doc) | Struct doc comment |
| `env_prefix = "APP"` / `no_env` | Environment variable prefix (`APP_*`), or disable automatic `<PREFIX>_*` binding by default while allowing per-field `env` / `env = "VAR"` opt-ins | Uppercase snake_case of `name` |
| `no_cli` | Disables CLI arguments by default for the scope (and its descendants) while allowing per-field `cli` / `cli_only` / `allow_cli` opt-ins or `remap(...)` aliases | Off |
| `no_config` | Disables config files by default while allowing per-field `config` / `config_only` opt-ins; when no field in the command accepts config files, `-c`/`--config`, `--no-config`, `<PREFIX>_CONFIG`, and `--print-default-config` are disabled automatically (freeing `-c`/`--config` for user fields) and combining with `discover(...)` fails at compile time | Off |
| `remap("from" => "to", short = 'x', exclusive)` | Repeatable CLI argument remapping rule (concrete leaves, concrete prefixes, dynamic `BTreeMap` captures `*`, and reordered `{1}`..=`{8}` captures) with compile-time trie collision checking; `exclusive` rejects the canonical CLI path with a hint | None |
| `strict_env` | Turns unknown `<PREFIX>_*` env var warnings into hard errors | Off (warnings by default) |
| `discover(...)` | Opt-in config file auto-discovery layers (`system`, `user`, `local`, `walk_up`) | None (explicit `--config` only) |
| `config_name = "app"` | Filename stem used by `local` / `walk_up` discovery (checks enabled extensions) | `<name>` |
| `interactive` | Prompts on a TTY for any missing required fields (still respects `CI` and `--no-interactive`) | Off (enabled on demand via `--interactive` or per-field `prompt`) |
| `overrides = "flag" \| "bare" \| "both"` | Controls CLI syntax for user fields: POSIX `--flag` / `--a.b=v` (`"flag"`), bare `key=value` / `a.b=value` with `--...` reserved exclusively for built-in meta-flags (`"bare"`), or both (`"both"`) | `"flag"` |
| `meta(...)` | Configures built-in meta-flags: `prefix` / `prefix = "..."` (bare `prefix` uses `"clic"`), individual renames (`help`, `version`, `config`, `no_config`, `unset`, `interactive`, `no_interactive`, `print_config`, `print_default_config`, `completions = "..."`), individual disables (`<flag> = false`), and short-flag disables (`short_help = false`, `short_version = false`, `short_config = false`) | Unprefixed defaults enabled when their feature is enabled |

### 2.2 Fields & naming conventions

Every struct field has one canonical name per surface:

| Rust field | Config key (TOML / JSON / YAML) | CLI flag | Env var (with prefix `APP`) |
|---|---|---|---|
| `read_timeout` | `read_timeout` | `--read-timeout` | `APP_READ_TIMEOUT` |
| `server.read_timeout` | `server.read_timeout` | `--server.read-timeout` | `APP_SERVER__READ_TIMEOUT` |
| `forwards["web"].to` | `forwards.web.to` | `--forwards.web.to` | `APP_FORWARDS__WEB__TO` |

Field-level `#[clic(...)]` attributes:

| Attribute | Purpose |
|---|---|
| `short = 'p'` | Single-character short flag (`-p`). Checked for collisions at compile time. |
| `long = "name"` | Override CLI long flag name. |
| `positional` | Accepts value positionally on the CLI (still readable from config files, env, and prompts unless restricted). A trailing `Vec<T>` positional collects remaining positionals. |
| `subcommand` | Marks a field whose type is a subcommand `enum` (may be `Option<Cmd>` if running without a subcommand is allowed). |
| `flatten` | Lifts a nested `#[derive(Clic)]` struct's fields (such as a standard option pack) into the parent's CLI, config, and env scope, preserving declaration order. |
| `count` | Countable flag (`-v`, `-vvv` -> `1`, `3`), implicitly defaulting to `0`. |
| `default` / `default = <expr>` | Default value used if no layer sets the field (`bool`, `Option<T>`, all-defaulted nested structs, and option packs have implicit defaults). Shown in `--help`, prompts, and `--print-default-config`. |
| `cli` / `config` / `env` / `env = "CUSTOM_VAR"` | Opt a field back into CLI, config files, or automatic `<PREFIX>_*` env binding under an enclosing `no_cli`/`no_config`/`no_env`, or bind an explicit custom env var. |
| `prompt` / `prompt = "Label"` / `no_prompt` | Opt a specific field into interactive prompting when missing (with optional custom label), or exclude a field from `--interactive`. |
| `cli_only` / `config_only` / `env_only` / `no_cli` / `no_config` / `no_env` | Restrict which sources may supply this field (individual disables combine freely in any order and are enforced recursively into nested structs, maps, lists, and tuples). |
| `allow_cli` | Permits a `clic::Secret<T>` field to be passed on the CLI (disallowed by default). |
| `min = ...` / `max = ...` / `non_empty` | Built-in declarative constraints, shown in `--help` and checked during prompting too. |
| `validate = path::to::fn` | Custom validator `fn(&T) -> Result<(), String>` run after merging (and per-field during prompting). |
| `conflicts_with = "other"` / `requires = "other"` | Cross-field constraints checked on the final merged tree. |
| `hidden` | Hides the option from `--help` and completions (still accepted). |

### 2.3 Subcommands & shared config files

A subcommand `enum` derives `Clic`:

- Variant names become kebab-case CLI subcommands (`Serve` -> `serve`, `DbMigrate` -> `db-migrate`) and snake_case config/env sections (`serve`, `APP_SERVE__*`). Variants (and nested structs) also accept scope-level `no_cli`, `no_config`, `no_env`, and (on command/subcommand scopes) repeatable `remap(...)`.
- Variants may be unit variants, single-field newtypes wrapping a `#[derive(Clic)]` struct, or struct variants—and may themselves contain nested `#[clic(subcommand)]` fields to arbitrary depth.
- **Global options** on parent structs are accepted both before and after the subcommand on the CLI.
- **Shared config files & env:** When running `mytool check`, sections/env vars belonging to *other known subcommands* (e.g. `serve` in config or `MYTOOL_SERVE__LISTEN`) are recognized from the schema and silently ignored, while typos in config files error with suggestions and typos in env vars emit a warning (or error under `strict_env`).
- **Compile-time conflict checks:** `#[derive(Clic)]` rejects duplicate short flags, duplicate long flags, global/subcommand flag name shadowing, built-in flag collisions, and multiple trailing variadic positionals at compile time.

### 2.4 Supported types & format-agnostic tree

| Category | Types |
|---|---|
| Primitives | `bool`, `i8`..`i128`, `isize`, `u8`..`u128`, `usize`, `f32`, `f64`, `char`, `String` |
| Standard library | `Option<T>`, `Box<T>`, `Vec<T>`, `BTreeMap<String, T>`, tuples `(A, B)`, `(A, B, C)`, `PathBuf`, `OsString`, `IpAddr`, `Ipv4Addr`, `Ipv6Addr`, `SocketAddr`, `NonZero*` |
| `clic` core types | `clic::Path`, `clic::Written`, `clic::Secret<T>` |
| Standard option packs | `clic::Verbosity`, `clic::Color`, `clic::Format` |
| User-defined | Any nested `#[derive(Clic)]` struct or enum; any custom leaf implementing `clic::Value` (with `impl_value_from_str!` / `from_str_value`); optional `serde` bridge behind feature `serde`. |

**Intermediate tree representation:** Every input source converts into one format-agnostic tree:
- `Table(BTreeMap<String, Entry>)`
- `List(Vec<Entry>)`
- `Scalar(String | Int(i128) | Uint(u128) | Float(f64) | Bool(bool) | Null)`
- `Typed { value: String, parse_error: Option<String> }` (from CLI, env, or interactive prompts)

**Strict shape rules (uniform across all formats):**
- Structs and maps read only from tables (never positional lists).
- Lists and tuples read only from lists (never tables).
- Lists hold plain values or nested lists; lists containing tables (`[[items]]` in TOML, `[{"a": 1}]` in JSON/YAML) are refused—named structs use `BTreeMap<String, T>` and explicit ordering via `clic::ordered`.
- `Null` (from JSON or YAML) removes/unsets the key from lower layers (or yields `None` for `Option<T>`).
- Unit enum variants accept a kebab-case string or an empty table; non-empty payloads are refused.

---

## 3. Unified Syntax, Formats, Layering & Interactive Prompting

### 3.1 Layer precedence (lowest → highest)

1. Schema defaults
2. Auto-discovered config files (only if opted in via `discover(...)` and `--no-config` not given):
   - System: `/etc/<name>/config.<ext>`
   - User: `$XDG_CONFIG_HOME/<name>/config.<ext>` (fallback `~/.config/<name>/config.<ext>`)
   - Walk-up: parent directories from root down to cwd (if `walk_up` enabled)
   - Local: `./<config_name>.<ext>`
3. Explicit config files: `<PREFIX>_CONFIG` env var (platform path-list separated), then `--config` / `-c <file>` flags in CLI order
4. Environment variables (`<PREFIX>_*`)
5. CLI arguments (flags, dotted overrides, positionals, `--unset`) applied left-to-right
6. Interactive prompts (TTY-only, when opted in or `--interactive` passed) for missing values

- **Discovered files** are silently skipped if absent, error (`Io` / `Syntax`) if unreadable or malformed, and error explicitly if multiple enabled formats exist for the same stem in the same directory.
- **Explicit files** (`--config` and `<PREFIX>_CONFIG`) always error (`Io`) if missing.
- **Merging:** Tables merge recursively key-by-key across formats; scalars and lists replace lower layers whole; JSON/YAML `null` clears an inherited key.
- **Relative paths:** `clic::Path` and `clic::Written` resolve relative paths against the directory of the specific config file that wrote that entry, or against the current working directory when written by an env var, CLI arg, or interactive prompt. `clic::Path`, `PathBuf`, and `OsString` preserve non-UTF-8 paths losslessly on Unix (`clic::Written` stores UTF-8 `text: String`).

### 3.2 Config file formats

| Format | Extensions | Feature | Implementation & spans |
|---|---|---|---|
| **TOML** | `.toml` | `toml` (default on) | `toml` crate with exact key/value byte offsets (`file.toml:line`) |
| **JSON** | `.json` | `json` (default on) | Built-in zero-dependency parser with exact byte offsets (`file.json:line`); `null` unsets/clears |
| **YAML** | `.yaml`, `.yml` | `yaml` (opt-in, off by default) | Maintained YAML parser crate with line spans; `null`/`~` unsets/clears |
| **Custom** | User-defined | Always available | Pluggable `clic::ConfigFormat` trait parsing `(path, text) -> Result<Table, Error>` |

### 3.3 CLI argument grammar

- **Long flags:** `--key value`, `--key=value`.
- **Short flags:** `-k value`, `-k=value`, `-kvalue` or clustered booleans/counters `-vq`, `-vvv`.
- **Boolean negation:** Every `bool` flag automatically supports `--no-<key>` (and `--<key>=true|false`).
- **Dotted nested overrides:** `--section.key=value`, `--section.key value`, `--map.name.field=value`, or full inline TOML `--map.name='{a=1, b=2}'`. Schema-known segments accept kebab-case; dynamic `BTreeMap` keys keep exact spelling (quoted if containing `.` or `=`).
- **Lists on CLI:** Repeat the flag (`--allow a --allow b`) or pass an inline array (`--allow='["a", "b"]'`, `--allow=[]`). Any CLI occurrence replaces lower-layer lists whole.
- **Removing inherited keys:** `--unset <path>` removes a key set by a lower layer or earlier CLI arg (`ErrorKind::Operation` if nothing is at `<path>`).
- **Schema-guided inline values:** Scalar fields (`String`, `Path`, numbers, `bool`, `FromStr` types, unit enums) preserve raw CLI/env text verbatim (so `--filter '[]'` and `API_TOKEN="'secret'"` stay literal strings). Structured targets (structs, maps, tuples, payload enums, `Serde<T>`, and `[...]` list overrides) parse inline TOML/JSON values; invalid structured syntax surfaces `ErrorKind::Syntax`.
- **Negative numeric positionals:** Tokens like `-5` or `-3.14` flow to an open positional slot unless a matching short flag is declared.
- **End-of-flags `--`:** Everything after `--` is parsed strictly as positional arguments.
- **Override syntax (`#[clic(overrides = "flag" | "bare" | "both")]`):**
  - `"flag"` (default): POSIX flags and dotted `--a.b.c=val` overrides.
  - `"bare"`: `--...` and `-h`/`-V`/`-c` are reserved exclusively for built-in meta-flags; user fields use bare `key=value` / `a.b.c=value` assignments (including quoted map keys, repeatable lists `tags=a tags=b`, inline arrays/tables, and `--` to pass literal `key=value` positionals).
  - `"both"`: accepts both POSIX flags and bare `key=value` overrides; an unknown `foo=bar` token falls through cleanly to an open positional slot.
- **CLI argument remapping (`#[clic(remap("from" => "to", short = 'x', exclusive))]`):**
  - Maps canonical paths relative to the declaring command or subcommand scope onto shorter or reorganized CLI aliases while leaving config file keys and environment variables canonical.
  - Supports concrete leaves (`"serve.forwards.web.to" => "to", short = 't'`), concrete prefixes (`"serve.forwards.web" => "web"`), dynamic `BTreeMap` captures under static prefixes (`"forwards.*" => "f.*"`), and numbered `{1}`..=`{8}` capture reordering (`"forwards.{1}.{2}" => "{2}.{1}"` or `"forwards.{1}.{2}" => "other.{2}.{1}"`, where static struct/subcommand/enum captures expand at compile time).
  - **Compile-time trie collision rules:** every statically expanded alias must start with a static literal (leading dynamic wildcards like `"forwards.*" => "*"` are rejected); a leaf option cannot share a root with a remap descending under it; remapping into an existing static struct/subcommand namespace is allowed when expanded static children do not collide with existing static fields and the parent is not a `BTreeMap`; a dynamic wildcard cannot share a parent namespace with static siblings; hard field-level `no_cli`/`config_only`/`env_only` targets cannot be remapped.
  - **Non-exclusive vs `exclusive`:** non-exclusive remaps keep the canonical CLI path active alongside the alias; `exclusive` rejects the canonical CLI path (and inline tables writing through it) with `ErrorKind::Usage` pointing to the remapped flag. `--unset` accepts both remapped and canonical paths.

### 3.4 Environment variable mapping

- Prefix `<PREFIX>_` (default uppercase snake_case of command name).
- Single `_` separates words within a field name; double `__` separates nested tables, subcommands, and `BTreeMap` keys.
- Dynamic `BTreeMap` key segments from env vars are lowercased for deterministic matching with config keys.
- Values use the same scalar-or-inline-TOML rule as CLI values.
- **Unknown `<PREFIX>_*` variables** (not matching any declared field, dynamic map, sibling subcommand, or `<PREFIX>_CONFIG`):
  - **Default:** emit a `clic::Warning` (printed to `stderr` by `parse()`, returned in `Parsed::warnings` by `parse_from()`/`parse_with()`) with a `"did you mean ...?"` suggestion when close.
  - **Opt-in strict mode (`#[clic(strict_env)]`):** promotes unknown prefixed env vars to `ErrorKind::Deserialize` errors.

### 3.5 Interactive prompting (`interactive` feature)

- Runs only when prompting is active (`#[clic(interactive)]`, `#[clic(prompt)]`, or `--interactive`) **and** the session is interactive (`stdin` and `stderr` are TTYs via `std::io::IsTerminal`, `CI` is unset/empty, and `--no-interactive` was not passed).
- Prompts print to `stderr`; answers read from `stdin` (keeping `stdout` clean for piping such as `mytool --interactive --print-config > mytool.toml`).
- Supports scalars, `bool`, enums/subcommands (numbered or by name, reloading subcommand env vars before prompting), `clic::Secret<T>` (no-echo terminal input via `stty -echo` on Unix; returns an explicit `Unsupported` I/O error rather than echoing plaintext if echo cannot be disabled), and simple `Vec<T>`. Re-prompts on parse, constraint, and custom `validate` errors; EOF/Ctrl-C returns `ErrorKind::Cancelled`. Complex `BTreeMap<String, Struct>` tables stay config/CLI-only.
- Injectable `clic::Prompter` trait (`TerminalPrompter` for `parse()`, `NoPrompt` for `parse_from()`, custom prompter for tests or third-party TUIs via `parse_with()`).

---

## 4. Built-in Standardized CLI Capabilities

### 4.1 Built-in flags, customization & collision rules

| Flag | `meta(...)` key | Prefixed by `meta(prefix)`? | Behavior | Exit code |
|---|---|---|---|---|
| `-h`, `--help` | `help`, `short_help` | No (universal; renameable) | Renders help for root or active subcommand | `0` |
| `-V`, `--version` | `version`, `short_version` | No (universal; renameable) | Prints `<name> <version>` (when configured) | `0` |
| `-c <file>`, `--config <file>` | `config`, `short_config` | No (universal; renameable/disableable) | Loads an explicit config file (repeatable) | — |
| `--no-config` | `no_config` | Yes (`--<prefix>-no-config`) | Disables auto-discovered config files | — |
| `--unset <path>` | `unset` | Yes (`--<prefix>-unset`) | Removes an inherited key (repeatable) | — |
| `--interactive` / `--no-interactive` | `interactive`, `no_interactive` | Yes (`--<prefix>-interactive` / `--<prefix>-no-interactive`) | Forces or disables interactive prompting | — |
| `--print-config [toml\|json]` | `print_config` | Yes (`--<prefix>-print-config`) | Prints effective config with provenance and redacted secrets | `0` |
| `--print-default-config [toml\|json]` | `print_default_config` | Yes (`--<prefix>-print-default-config`) | Prints generated config template from the schema | `0` |
| `--completions <bash\|zsh\|fish>` | `completions` | Yes (`--<prefix>-completions`) | Emits shell completion script | `0` |

**Collision rules:**
- Built-in flags are **CLI-only** (never occupy config file keys or env vars except `<PREFIX>_CONFIG`), so a `config_only` field named `interactive` never collides.
- Any CLI flag conflict between a user field and an active built-in (or duplicate built-in names in `meta(...)`) fails **at compile time** and points to the resolutions: `#[clic(meta(...))]` (prefix, individual rename, or disable), renaming the field's CLI flag (`#[clic(long = "...")]`), marking the field `#[clic(config_only)]`, or switching to `#[clic(overrides = "bare")]`.

### 4.2 Secrets (`clic::Secret<T>`)

- `Debug` formats as `"<redacted>"`; `Display` is not implemented.
- `.expose(&self) -> &T` and `.into_inner(self) -> T` access the value explicitly.
- `--print-config` prints `"<redacted>"` while preserving provenance (`# from env APP_TOKEN` / `# from prompt`).
- CLI arguments are refused by default (`ErrorKind::Operation`) unless `#[clic(allow_cli)]` is set; interactive prompts disable echo.

### 4.3 Standard option packs (opt-in via `#[clic(flatten)]` or as a field)

- **`clic::Verbosity`**: `-v`/`--verbose` (repeatable: `-v` = `Info`, `-vv` = `Debug`, `-vvv` = `Trace`) and `-q`/`--quiet` (`Quiet`) on CLI, or `verbosity = "quiet"|"error"|"warn"|"info"|"debug"|"trace"` (default `Warn`) in config/env; resolves to `clic::LogLevel` respecting source precedence across layers.
- **`clic::Color`**: `--color auto|always|never` (default `auto`), respects `NO_COLOR`, `CLICOLOR_FORCE`, `CLICOLOR=0`, and `TERM=dumb`, exposes `use_color(is_terminal: bool) -> bool`.
- **`clic::Format`**: `--format text|json` (default `text`).

### 4.4 Standardized exit codes & entrypoints

- `clic::exit`: `OK` (`0`), `ERROR` (`1`), `USAGE` (`2`), `FAILED` (`125`), `exited(code)`, `signaled(sig)`.
- Entrypoints on every root `#[derive(Clic)]` struct: `parse()`, `parse_details()`, `parse_with_options(options)`, `parse_details_with(options)`, `parse_from(args, env)`, `parse_with(args, env, options)`, and `validate(&self)` (for checking directly instantiated Rust structs).

### 4.5 Errors, warnings & provenance (`clic::Error`, `clic::ErrorKind`, `clic::Issue`, `clic::Warning`)

- `ErrorKind`: `Usage`, `Io`, `Syntax`, `Operation`, `Deserialize`, `Validation`, `Order`, `Cancelled`.
- Every `Issue` carries exact origin (`file:line`, `env VAR`, `cli arg`, `prompt`), dotted key path (quoting non-bare keys), and message.
- Nearest-match `"did you mean ...?"` suggestions on unknown flags, config keys, env vars, and enum variants.
- Multi-error collection gathers all independent field and validation errors into a single `Error` (`.issues()`).

---

## 5. Workspace, Files & Feature Layout

Two-crate workspace presenting one public library (`clic`):

- `clic` (root crate):
  - `src/lib.rs`: public exports, `Parsed`, `Outcome`, `ordered`, and re-exported `#[derive(Clic)]`.
  - `src/run.rs`: `Clic` trait (`parse`, `parse_details`, `parse_from`, `parse_with`), `ParseOptions`, and the unified layering pipeline.
  - `src/error.rs`: `Error`, `ErrorKind`, `Issue`, `Warning`, `suggest`, and `exit`.
  - `src/tree.rs`: format-agnostic origin-tracked tree (`Table`, `Entry`, `Node`, `Scalar`, `Origin`, `SourceKind`), merging, path formatting/parsing, and list-of-tables validation.
  - `src/schema.rs`, `src/remap.rs`: runtime schema representation (`CommandSpec`, `FieldSpec`, `SubcommandSpec`, `RemapSpec`, `TypeSpec`, `VariantSpec`, `Constraint`, `SourceRule`, `Discover`, `OverrideSyntax`, `MetaConfig`), compile-time `assert_valid_spec`, and static/runtime remap expansion and trie collision checking.
  - `src/value.rs`: `Value`, `Flatten`, `Subcommand`, `SubcommandField`, `CheckConstraints`, `ReadCtx`, built-in readers, `Path`, `Written`, and `Secret<T>`.
  - `src/format/`: `ConfigFormat`, `FormatRegistry`, discovery, `toml.rs`, zero-dep `json.rs`, and optional `yaml.rs`.
  - `src/cli.rs`, `src/env.rs`, `src/packs.rs`: hybrid CLI parser, env mapper, and standard option packs (`Verbosity`/`LogLevel`, `Color`, `Format`).
  - `src/render.rs`, `src/prompt.rs`: `--help`, `--version`, `--print-config`, `--print-default-config`, `--completions`, and `Prompter` / `TerminalPrompter`.
  - `src/serde_bridge.rs`: optional `clic::Serde<T>` adapter behind feature `serde`.
- `derive/` (`clic-derive`): zero-dependency `proc_macro` crate implementing `#[derive(Clic)]`.
- Features: `derive` (default), `toml` (default), `json` (default), `interactive` (default), `completions` (default), `yaml` (opt-in), `serde` (opt-in).

---

## 6. Decisions

- **1.0 unified CLI + config + env + prompt redesign (5 December 2026):** The owner approved replacing the `0.2` API with a single `#[derive(Clic)]` schema generating its own typed reader (no `serde` required by default) through a zero-dep internal `derive/` (`clic-derive`) crate; hybrid POSIX + dotted-override + `--unset` syntax plus opt-in `overrides = "bare" | "both"`; multi-format config files (TOML + zero-dep JSON + opt-in YAML + pluggable `ConfigFormat`); opt-in auto-discovery; unknown prefixed env vars as warnings (with opt-in `strict_env`); multi-error collection; unified `#[clic(meta(...))]` configuration (prefixing, individual renaming, and opt-outs); TTY-safe line-oriented prompting via `Prompter`; `Secret<T>`; standard option packs; and standardized exit codes.
- **1.1 schema-level source controls & CLI argument remapping (6 December 2026):** The owner approved adding backwards-compatible schema-level `no_cli` / `no_config` / `no_env` defaults (on root commands, subcommands, and nested structs) with per-field `cli` / `config` / `env` opt-ins, freely combinable field disables (`no_cli`, `no_config`, `no_env`, `no_prompt`), automatic disabling of `-c`/`--config`/`--no-config`/`<PREFIX>_CONFIG`/`--print-default-config` when root `no_config` has no opted-in fields, and repeatable `#[clic(remap(...))]` rules (non-exclusive and `exclusive`, concrete, dynamic `BTreeMap` `*`, and reordered `{1}`..=`{8}` captures including merging into disjoint existing static namespaces) with 100% compile-time trie collision checking across Rust, `clic-ffi`, Python, and Mojo.
