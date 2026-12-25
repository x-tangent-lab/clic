# CLI, Environment, and Config Discovery Reference

Complete syntax and resolution rules for CLI tokens, remaps, built-in meta-flags, environment variables, configuration formats, and file auto-discovery.

---

## 1. CLI Token Grammar

### Flags and Values (`overrides = "flag"` or `"both"`)

- **Long flags:** `--port 8080` or `--port=8080`. Underscores and hyphens inside long/dotted flag segments match schema keys (`read_timeout` -> `--read-timeout`). Exact literal dotted long flags (such as `--http1.0`, `--http1.1`) match in scope before dotted path splitting.
- **Short flags:** `-p 8080` or attached `-p8080`. Any printable ASCII character other than `-` or `=` is valid (including punctuation such as `-#`, `-?`, `-:`).
- **Field flag aliases:** Repeatable `alias`, `hidden_alias`, and `short_alias` bind additional long/short spellings to the same field (visible aliases appear in `--help`, completions, and typo suggestions; bare mode also matches `alias` and `hidden_alias`).
- **Clustered short flags:** Booleans (including `negate_short`) and countable flags cluster (`-vq`, `-vvv`, `-Px`). A value-taking short flag may end a cluster (`-vp8080` or `-vp 8080`).
- **Boolean negation:** Every `bool` flag automatically accepts `--no-<flag>` (and `--no-<alias>`) as well as `--<flag>=true` / `--<flag>=false`, unless the field sets `no_negate`. Fields may also specify explicit `negate_short` (e.g. `-P`) and custom `negate_long` (replacing `--no-<flag>`). Positive and negative occurrences apply left-to-right (last flag wins).
- **Scope-local options (`local`):** An option marked `local` is accepted only in its declaring command scope (before entering a child subcommand), omitted from child `Global options:`, and may be freely reused by child subcommands.
- **Multi-argument flags (`num_args = N`):** Consumes `N` separate space-delimited CLI tokens per occurrence (inline `=val` is rejected): `num_args = 2` on `BTreeMap`/`HashMap` reads `KEY VALUE` pairs; `num_args = 2` or `3` on tuples or lists of tuples reads `N` tuple elements per occurrence.
- **Countable flags (`count`):** Each occurrence increments by `1` (`-v` -> `1`, `-vvv` -> `3`). Passing `--verbose=3` sets the count directly.
- **Optional flag values (`default_missing_value`):** Passing `--flag` or `-f` bare applies `default_missing_value`. Explicit values must be attached (`--flag=val` or `-fval`) so a following positional or subcommand is never swallowed.
- **Lists (`Vec<T>`, sets, arrays):**
  - Repeating a flag (`--tag a --tag b`) replaces any lower-layer list on the first CLI occurrence and appends subsequent CLI occurrences.
  - Inline array syntax (`--tag='["a", "b"]'`) sets the list whole.
  - When `delimiter = ','` is set, CLI values without a leading `[` split on the delimiter (`--tag a,b`).
- **Dotted nested overrides:** Target any nested struct, subcommand, or map leaf via `--section.key=value` or `--routes.api.target=10.0.0.1:80`. Quoted path segments (`--routes."api.v1".target=...`) escape dots or special characters using TOML/JSON basic-string escapes (`\"`, `\\`, `\n`, `\r`, `\t`, `\b`, `\f`, `\uXXXX`).
- **Map flags (`BTreeMap`, `HashMap`):** Accept dotted paths (`--labels.env=prod`), inline tables (`--routes.api='{ to = "127.0.0.1:80" }'`), or repeated `KEY=VALUE` entries (`--labels env=prod --labels tier=web`).
- **Removing inherited keys (`--unset`):** `--unset <dotted.path>` removes an entry written by a lower layer or an earlier CLI argument. Fails with `ErrorKind::Operation` if nothing exists at that path or an intermediate segment is not a table.
- **Secret file flags (`secret_file`):** For a `Secret<T>` field with `secret_file`, `--<flag>-file <path>` (or dotted `--section.<flag>-file <path>`) loads the secret from `<path>` relative to `cwd`, stripping at most one trailing `\n` or `\r\n`.

### Bare Overrides (`overrides = "bare"` or `"both"`)

- `"flag"` (default): Standard POSIX `--long` / `-s` flags.
- `"bare"`: User fields accept `key=value` / `section.key=value` tokens only; `--...` flags are reserved exclusively for built-in meta-flags.
- `"both"`: Accepts both POSIX flags and bare `key=value` overrides.

### Positionals, `--`, and Subcommands

- **Regular positionals (`positional`):** Filled in declaration order. A final `Vec<T>` positional collects remaining positionals.
- **Trailing variadic positional (`trailing`):** Stops flag parsing after the first token captured into the trailing positional, passing subsequent flag-like tokens (`--foo`) verbatim into the list.
- **Conditional trailing trigger & custom tail parser (`trigger`, `parse_args`):** Adding `trigger = fn(&OsStr) -> bool` on a `positional, trailing` field allows it to follow a variadic positional and capture all remaining raw tokens starting at the first unmatched token matching `trigger` (before `--`; built-in meta-flags and known options match first, and partially matched short-flag clusters roll back cleanly before capture). Adding `parse_args = fn(&[OsString]) -> Result<T, E>` parses the captured raw token slice (or a config string array) directly into `T`, `Option<T>`, `Box<T>`, or `Arc<T>`.
- **Post-separator positionals (`last`):** Populated strictly from tokens appearing after `--`.
- **End-of-flags (`--`):** Marks all following tokens as positional arguments.
- **Subcommands:** Matched by canonical kebab-case name, visible `alias`, or `hidden_alias`. Global options may appear before or after the subcommand name. Unrecognized subcommand verbs route to an `external` variant if declared, otherwise fail with `ErrorKind::Usage` and a typo suggestion.

---

## 2. CLI Argument Remapping (`remap`)

Remaps rewrite concise CLI flags into canonical schema paths on root commands and subcommands.

### Pattern Syntax

- **Concrete leaf or prefix:** `remap("routes.web.to" => "to", short = 't')` or `remap("routes.web" => "web")`.
- **Single-wildcard capture (`*`):** Captures a `BTreeMap` key or static segment (`remap("routes.*" => "r.*")`).
- **Numbered captures (`{1}`..=`{8}`):** Capture and reorder up to `8` segments (`remap("routes.{1}.{2}" => "route.{2}.{1}")`). Wildcard `*` and numbered `{n}` cannot be mixed in the same pattern.
- **Limits:** Maximum `16` segments per path (`MAX_REMAP_SEGS = 16`), maximum `8` captures (`MAX_REMAP_CAPTURES = 8`).

### Modifiers

| Modifier | Effect |
|---|---|
| `short = 't'` | Attaches a short flag (valid only on single-segment concrete remaps). |
| `exclusive` | Rejects the original canonical CLI path with a hint pointing to the remapped flag. |
| `hidden` | Accepts the remap on the CLI while omitting it from `--help`, completions, and typo suggestions. |
| `deprecated` / `deprecated = "..."` | Annotates `--help` and emits `WarningKind::Deprecated` when invoked. |

Boolean remaps automatically inherit `--no-<alias>` negation unless the target field sets `no_negate`.

---

## 3. Built-In Meta-Flags (`meta(...)`)

| Setting | Default Flag | Short | Active When | Disableable |
|---|---|---|---|---|
| `help` | `--help` | `-h` (`short_help`) | Always | Short only (`short_help = false`) |
| `version` | `--version` | `-V` (`short_version`) | Command sets `version` | Short only (`short_version = false`) |
| `config` | `--config` | `-c` (`short_config`) | `spec.accepts_config()` | Yes (`config = false` also disables `-c` and `<PREFIX>_CONFIG`) |
| `no_config` | `--no-config` | — | `discover.any()` and `accepts_config()` | Yes |
| `unset` | `--unset` | — | Always | Yes |
| `interactive` | `--interactive` | — | `interactive` feature | Yes |
| `no_interactive` | `--no-interactive` | — | `interactive` feature | Yes |
| `print_config` | `--print-config` | — | `spec.accepts_config()` | Yes |
| `print_config_diff` | `--print-config-diff` | — | `spec.accepts_config()` | Yes |
| `print_default_config` | `--print-default-config` | — | `spec.accepts_config()` | Yes |
| `print_schema` | `--print-schema` | — | `spec.accepts_config()` | Yes |
| `completions` | `--completions` | — | `completions` feature | Yes |
| `help_subcommand` | `help` (verb) | — | Scope has non-external subcommands | Yes |

- **`prefix` / `prefix = "my"`:** Prefixes `clic`-specific flags (`no_config`, `unset`, `interactive`, `no_interactive`, `print_config`, `print_config_diff`, `print_default_config`, `print_schema`, `completions`) with `--<prefix>-*` (bare `prefix` uses `"clic"`). Universal `--help`, `--version`, `--config`, and `help` stay unprefixed unless explicitly renamed.
- **Renaming `interactive`:** Setting `interactive = "ask"` automatically sets `no_interactive = "no-ask"` unless `no_interactive` is explicitly specified.

---

## 4. Environment Variable Mapping

- **Default prefix:** `name` converted to `SCREAMING_SNAKE_CASE` (`my-svc` -> `MY_SVC`). Override with `env_prefix = "APP"` (trailing `_` trimmed) or disable automatic prefixed bindings with `no_env`.
- **Single `_` vs double `__`:** Single `_` separates words within a field name (`APP_READ_TIMEOUT`). Double `__` descends into nested structs, active subcommands, and maps (`APP_SERVE__ROUTES__API__TARGET`). Dynamic map keys parsed from env segments are lowercased.
- **Explicit bindings & fallbacks:** `env = "API_TOKEN"` binds an unprefixed variable. `env = ["NEW_VAR", "OLD_VAR"]` checks variables in order; the first present variable wins.
- **File-backed secrets (`secret_file`):** For any bound variable `<VAR>` (prefixed or explicit), `<VAR>_FILE` loads the secret from disk relative to `cwd` (stripping at most one trailing `\n` or `\r\n`). Setting both `<VAR>` and `<VAR>_FILE` fails with `ErrorKind::Usage`.
- **Lists in env:** Inline array syntax (`APP_TAGS='["a", "b"]'`) parses as a list; if `delimiter` is set and the value does not begin with `[`, it splits on the delimiter (`APP_TAGS=a,b`).
- **Explicit config file list (`<PREFIX>_CONFIG`):** `:`-separated list of file paths evaluated left-to-right. Supports `<fmt>:<path>` hints (such as `json:/tmp/myrc:toml:-`) whenever `<fmt>` matches a registered format extension, contains no `/`, and does not shadow an existing literal file.
- **Inactive subcommands:** Prefixed and explicit env vars belonging to inactive sibling subcommands are silently ignored.
- **Unknown `<PREFIX>_*` variables:** Emit `WarningKind::UnknownEnv` with a nearest-match suggestion by default, or fail with `ErrorKind::Deserialize` under `strict_env`.

---

## 5. Config Formats and Auto-Discovery

### Built-In Formats

| Format | Extensions | Cargo Feature | Default | Notes |
|---|---|---|---|---|
| TOML | `toml` | `toml` | On | Exact key/value line spans; rejects duplicate keys. |
| JSON | `json` | `json` | On | Built-in zero-dependency RFC 8259 parser with line spans; `null` unsets keys; rejects duplicate keys. |
| YAML | `yaml`, `yml` | `yaml` | Off | YAML 1.2 via `saphyr` with anchors/aliases; `null` unsets keys; rejects duplicate keys. |
| Custom | Caller-defined | — | — | Implement `ConfigFormat` and register on `FormatRegistry` / `ParseOptions::with_format`. |

- **Format selection for explicit files (`-c` / `<PREFIX>_CONFIG`):**
  1. `<fmt>:<path>` prefix if `<fmt>` is a registered format without `/` and no literal file with that full name exists.
  2. File path extension (ASCII case-insensitive); unknown explicit extensions fail with `ErrorKind::Usage`.
  3. Extensionless files (`.myapprc`, `/dev/fd/63`) and stdin (`-`) use `FormatRegistry::default_format()` (set via `with_default_format`, or the first registered format).
  4. Stdin (`-`) may be read at most once per parse invocation.

### Auto-Discovery Order (`discover(...)`)

Files are loaded from lowest to highest precedence, deduplicated by absolute path, and skipped when absent. If two matching files exist in the same directory (for example `svc.toml` and `svc.json`, or `.svcrc.toml` and `svc.toml`), discovery fails explicitly with `ErrorKind::Usage`.

1. **`system`:**
   - `<system_config_dir>/<name>/config.<ext>` (default `<system_config_dir>` is `/etc`).
   - Every absolute directory in `$XDG_CONFIG_DIRS` (colon-separated) in reverse order (lowest-to-highest precedence per the XDG Base Directory specification): `<dir>/<name>/config.<ext>`.
2. **`user`:**
   - `$XDG_CONFIG_HOME/<name>/config.<ext>` (used only when `$XDG_CONFIG_HOME` is non-empty and absolute), otherwise `$HOME/.config/<name>/config.<ext>`.
3. **`walk_up`:**
   - Ancestor directories of `cwd` ordered outermost-to-innermost, checking `<dir>/<stem>.<ext>` for each stem in `config_name` (default `[name]`).
   - Stops walking upward when crossing a filesystem (`st_dev`) or owner (`st_uid`) boundary, or immediately after including a directory containing any `stop_at` marker (checked via `symlink_metadata`).
4. **`local`:**
   - `<cwd>/<stem>.<ext>` for each stem in `config_name` (when both `walk_up` and `local` are enabled, `cwd` is checked once at the `local` stage).
