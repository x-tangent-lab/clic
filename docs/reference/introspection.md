# Introspection, Diagnostics, and Exit Codes Reference

Complete reference for built-in CLI meta-actions, offline Rust renderers, structured diagnostics (plain text, ANSI, JSON), typo suggestions, and standardized exit codes.

---

## 1. Help and Version

- **`-h` (compact help):** Renders single-line summaries (first line of `about` and field doc comments), usage synopsis, options, and subcommands.
- **`--help` (detailed help):** Preserves full multi-line paragraphs for `about`, `before_help`, `after_help`, and field/subcommand docs, plus defaults, bound constraints, possible enum values, environment variable names, deprecation tags, and custom `help_heading` sections.
- **`help [subcommand...]` subcommand:** Active in scopes with non-external subcommands (configurable or disableable via `meta(help_subcommand = ...)`). Prints detailed help for the targeted subcommand path.
- **Line wrapping:** Honors the `COLUMNS` environment variable (positive integer) first, then `ParseOptions::with_help_width(cols)`, then detected `stdout` terminal width on process entrypoints (`try_parse` / `parse`).
- **`-V` / `--version`:** Active when the command sets `version`. Prints `<name> <version>\n` to `stdout` and exits `0`.

---

## 2. Effective Configuration (`--print-config` & `--print-config-diff`)

Both flags are active when `spec.accepts_config()` is `true`, run the full layering, prompting, and validation pipeline, then emit the effective configuration to `stdout` and exit `0`:

- **`--print-config [fmt]`:** Prints all config-eligible keys in the active command scope (including defaults).
- **`--print-config-diff [fmt]`:** Prints only keys that differ from defaults (entries not originating from `SourceKind::Default`).
- **Format selection:** Defaults to `toml` (`--print-config=toml` or `--print-config toml`). Supports `toml`, `json`, `yaml` (when `yaml` feature is enabled), and any registered custom `ConfigFormat` implementing `serialize()`.
- **TOML provenance comments:**
  - Lists loaded config files in precedence order (`# Config files loaded (lowest -> highest precedence):`).
  - Notes active subcommands (`# Active subcommand: ...`).
  - Appends per-key provenance (`# default`, `# from file.toml:4`, `# from env APP_PORT`, `# from cli --port 9000`, `# from prompt`).
  - Sanitizes TOML-forbidden control characters (`U+0000..=U+0008`, `U+000A..=U+001F`, `U+007F`) so every comment line remains valid TOML.
- **Redaction and special cases:**
  - `Secret<T>` fields emit the command's `redacted` marker (default `"<redacted>"`) and omit raw CLI argument values from provenance (`# from cli`).
  - Config-restricted fields (`cli_only`, `env_only`, `no_config`, or fields in `no_config` scopes without `config` opt-in) are omitted.
  - Flattened `Verbosity` packs resolve `-v`/`-q`/`--verbosity` into the effective `verbosity` level with the winning layer's provenance.
  - Non-finite floats (`NaN`, `±Infinity`) fail explicitly with `ErrorKind::Operation` when rendering JSON output (RFC 8259 forbids non-finite JSON numbers).

---

## 3. Default Config Templates and JSON Schema

- **`--print-default-config [fmt]`:** Generates a starter configuration template from the schema, evaluated default expressions (`Value::to_node`), and `///` doc comments (scoped to any subcommand path preceding the flag). Secret fields emit the command's `redacted` marker. Active only when `spec.accepts_config()` is `true`.
- **`--print-schema`:** Emits a JSON Schema Draft 2020-12 document (`"$schema": "https://json-schema.org/draft/2020-12/schema"`) describing valid configuration files for the root command or active subcommand path, including types, defaults, enum variants, numeric/length/uniqueness constraints, descriptions, and `deprecated` annotations. Active only when `spec.accepts_config()` is `true`.

---

## 4. Shell Completions (`--completions <shell>`)

Enabled by the default `completions` Cargo feature. Generates a self-contained completion script for:

- `bash`
- `zsh`
- `fish`

Unknown shell names fail with `ErrorKind::Usage`. Generated scripts complete:

- Root and arbitrarily nested subcommands plus visible `alias`es (omitting `hidden` subcommands and `hidden_alias`es).
- Long flags, short flags, boolean `--no-<flag>` negations, `--<flag>-file` secret-file flags, and visible `remap(...)` aliases.
- Built-in active meta-flags (respecting `meta(...)` prefixes, renames, and disables).
- Enum variant values and shell-specific completion directives for `value_hint` (`"path"`, `"dir"`, `"command"`, `"hostname"`) and path-typed fields.

---

## 5. Offline Rust Renderers and Output Helpers

All offline renderers live at the crate root (`clic::*`) and produce deterministic strings without running a full parse:

| Function | Signature | Purpose |
|---|---|---|
| `render_help` | `fn render_help<T: Clic>() -> String` | Detailed `--help` text for root command `T`. |
| `render_help_for` | `fn render_help_for<T: Clic>(subcommand_path: &[&str]) -> String` | Detailed `--help` text for a nested subcommand path. |
| `render_version` | `fn render_version<T: Clic>() -> String` | `--version` line for `T`. |
| `render_completions` | `fn render_completions<T: Clic>(shell: &str) -> Result<String, Error>` | Completion script for `"bash"`, `"zsh"`, or `"fish"`. |
| `render_default_config` | `fn render_default_config<T: Clic>(format: Option<&str>) -> Result<String, Error>` | Default template in `None`/`Some("toml")`, `Some("json")`, or `Some("yaml")`. |
| `render_schema` | `fn render_schema<T: Clic>() -> String` | JSON Schema Draft 2020-12 document for `T`. |
| `write_outcome` | `fn write_outcome<T>(result, stdout, stderr) -> Result<Parsed<T>, u8>` | Writes warnings/errors/meta-output without ANSI colors and returns exit code on `Err`. |
| `write_outcome_colored` | `fn write_outcome_colored<T>(result, stdout, stderr, color_stdout, color_stderr) -> Result<Parsed<T>, u8>` | Same as `write_outcome`, applying ANSI styling to help (`stdout`) and warnings/errors (`stderr`) while leaving machine-readable meta outputs untouched. |

---

## 6. Structured Diagnostics and Colors

### `Error`, `Issue`, and `Warning`

- **`Error`:** `kind()`, `issues()`, `help()`, `exit_code()`, `to_json()`, `display_colored()`, `Display`, `std::error::Error`.
- **`Issue`:** `kind()`, `origin()`, `path()`, `line()`, `message()`, `to_json()`, `display_colored()`, `Display`.
- **`Warning`:** `kind()`, `origin()`, `path()`, `line()`, `message()`, `to_json()`, `display_colored()`, `Display`.

JSON schemas returned by `.to_json()` (and `serde::Serialize` when the `serde` feature is enabled):

```json
// Issue
{ "kind": "validation", "origin": "app.toml:4", "path": ["serve", "port"], "line": "4 | port = 0", "message": "..." }

// Error
{ "kind": "validation", "exit_code": 1, "message": "...", "issues": [ ... ], "help": null }

// Warning
{ "kind": "unknown_env", "origin": "env APP_PROT", "path": [], "line": null, "message": "...", "formatted": "warning: ..." }
```

### Terminal Color Detection (`Color::Auto`)

Process entrypoints resolve ANSI color enablement through `Color::use_color(is_terminal)` (checking `--color` and `<PREFIX>_COLOR` if the command defines a `color` field):

1. `Color::Always` -> `true`; `Color::Never` -> `false`.
2. `Color::Auto`:
   - Non-empty `NO_COLOR` -> `false`.
   - Non-empty `CLICOLOR_FORCE` (other than `"0"`) -> `true`.
   - `CLICOLOR=0` -> `false`.
   - `TERM=dumb` -> `false`.
   - Otherwise `is_terminal`.

### Typo Suggestions (`clic::suggest`)

`suggest(input, candidates)` computes case-insensitive Optimal String Alignment (Damerau-Levenshtein) distance with an adaptive threshold `(len / 2).clamp(1, 3)` for inputs of length `2..=128`, powering nearest-match hints on unknown CLI flags, subcommands, config keys, environment variables, and enum variants.

---

## 7. Exit Codes (`clic::exit`)

| Constant / Helper | Value / Behavior | Meaning |
|---|---|---|
| `exit::OK` | `0` | Normal success or completed built-in meta-action (`--help`, `--version`, `--print-config*`, `--print-default-config`, `--print-schema`, `--completions`). |
| `exit::ERROR` | `1` | I/O, config syntax, tree operation, deserialization, validation, or ordering error. |
| `exit::USAGE` | `2` | CLI usage error (unknown flag, missing subcommand, invalid flag combination). |
| `exit::FAILED` | `125` | Wrapper command failed to launch or run a child program (matching `env` / `timeout`). |
| `exit::exited(code: i32) -> u8` | Clamps `< 0` or `> 255` to `255` | Shell-compatible child exit status. |
| `exit::signaled(signal: i32) -> u8` | `<= 0` -> `255`, else `exited(128 + signal)` | Shell-compatible signal termination (`SIGINT` = `2` -> `130`, matching `ErrorKind::Cancelled`). |
