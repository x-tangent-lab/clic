# clic-ffi

C-ABI bridge exposing `clic`'s unified CLI, environment variable, multi-format configuration file, and interactive prompt engine to non-Rust language bindings (such as Python, Mojo, or C/C++ consumers).

## Scope

- Exports a panic-safe C ABI ([`include/clic_ffi.h`](https://github.com/x-tangent-lab/clic/blob/main/crates/clic-ffi/include/clic_ffi.h)) checked at load time via `clic_abi_version()`.
- Compiles and validates JSON command schemas once into reusable opaque `ClicSchema` handles (`clic_compile_schema` / `clic_free_schema`) or runs one-shot requests (`clic_run` / `clic_validate`).
- Supports synchronous host callbacks via versioned `ClicHooks` (`struct_size == sizeof(ClicHooks)`) for custom config formats, custom prompters, live custom field validators, and custom leaf parsers.
- All strings returned by `clic_*` entrypoints are heap-allocated NUL-terminated UTF-8 JSON and must be freed with `clic_free`.

For the cross-language specification and C-ABI design rationale, see [`docs/spec.md`](https://github.com/x-tangent-lab/clic/blob/main/docs/spec.md) and [`docs/adr/0003-json-c-abi-and-bounded-schema-arena.md`](https://github.com/x-tangent-lab/clic/blob/main/docs/adr/0003-json-c-abi-and-bounded-schema-arena.md).

## C ABI Entrypoints

- `uint32_t clic_abi_version(void)` — returns `CLIC_ABI_VERSION` (`3`).
- `char *clic_compile_schema(const char *schema_json, ClicSchema **out_handle)` — compiles and validates `schema_json`; writes the opaque handle to `*out_handle` on success (or `NULL` on error) and returns `{"status":"ok"}` or a structured error object.
- `void clic_free_schema(ClicSchema *handle)` — releases a compiled schema handle (no-op on `NULL`).
- `char *clic_run_compiled(const ClicSchema *handle, const char *request_json, const ClicHooks *hooks)` — executes the full CLI/env/config/prompt pipeline against a compiled schema.
- `char *clic_validate_compiled(const ClicSchema *handle, const char *request_json, const ClicHooks *hooks)` — runs declarative bounds, enum, relation, and custom validator checks against directly constructed values.
- `clic_run`, `clic_run_with_hooks`, `clic_validate`, `clic_validate_with_hooks` — one-shot equivalents reading an inline `"schema"` object from `request_json` with bounded internal caching.
- `void clic_free(char *ptr)` — frees a JSON string returned by any entrypoint (no-op on `NULL`).

## JSON Wire Protocol

### Run Request (`clic_run_compiled` / `clic_run_with_hooks`)

```json
{
  "schema": { "...": "required only for clic_run / clic_run_with_hooks" },
  "args": ["--port", "9000", "serve"],
  "env": [["APP_HOST", "0.0.0.0"]],
  "use_process_env": false,
  "cwd": "/path/to/cwd",
  "system_config_dir": "/etc",
  "default_format": "toml",
  "stdin": "port = 9000\n",
  "config_layers": [
    { "kind": "str", "format": "toml", "text": "port = 8080\n", "name": "preset", "before_discovered": true },
    { "kind": "optional_file", "path": "./override.json" }
  ],
  "interactive_tty": false,
  "custom_prompter": false,
  "mock_prompts": ["answer1", null],
  "custom_formats": [{ "id": "fmt0", "extensions": ["kv"], "can_serialize": true }]
}
```

### Run Responses

- **Run:**
  ```json
  {
    "status": "run",
    "values": { "port": 9000 },
    "subcommands": ["serve"],
    "files": ["/etc/app/config.toml"],
    "warnings": [
      {
        "kind": "unknown_env",
        "origin": "env APP_PROT",
        "path": [],
        "line": null,
        "message": "unknown environment variable `APP_PROT`; did you mean `APP_PORT`?",
        "formatted": "warning: env APP_PROT: unknown environment variable `APP_PROT`; did you mean `APP_PORT`?"
      }
    ]
  }
  ```
- **Exit (meta-action such as `--help`, `--version`, `--print-config`, `--completions`):**
  ```json
  { "status": "exit", "stdout": "...", "code": 0 }
  ```
- **Error:**
  ```json
  {
    "status": "error",
    "kind": "usage",
    "exit_code": 2,
    "message": "...",
    "issues": [
      { "kind": "usage", "origin": "`--prot`", "path": [], "line": null, "message": "..." }
    ],
    "help": "Usage: app [OPTIONS]\n..."
  }
  ```

### Validate Request & Response

- **Request:** `{ "values": { ... }, "subcommands": ["serve"] }` (plus `"schema"` for `clic_validate*`).
- **Response:** `{ "status": "ok" }` or the standard `"error"` object.

### Special Value Encodings

- **Non-finite floats:** RFC 8259 JSON has no `NaN`/`Infinity` literals; finite floats travel as JSON numbers while non-finite floats travel as `"NaN"`, `"Infinity"`, or `"-Infinity"` in both directions.
- **Payload value enums:** Unit variants travel as `"variant-name"`; payload variants travel as `{ "variant": "name", "value": ... }`. Payload variants may also declare `"constraints": [...]` validated on both parse and `clic_validate*`.
- **Literal vs resolved paths:** `{ "kind": "path" }` resolves relative to the config file or working directory; `{ "kind": "path", "resolve": false }` preserves the literal path string while keeping `<path>` help placeholders and file completions.
- **`Written` fields:** Travel as `{ "text": "...", "folder": "/dir" | null }` (and accept plain strings on input).

### Synchronous Host Callback Protocol (`ClicHooks`)

Every callback receives NUL-terminated UTF-8 JSON and writes its UTF-8 JSON response via `write_result(rust_ctx, ptr, len)`:

- **`prompt_cb`:**
  - `{ "op": "is_interactive" }` -> `{ "ok": true }`
  - `{ "op": "prompt_line", "prompt": "...", "request": { "prompt", "path", "label", "kind", "choices", "default", "required", "secret" } }` -> `{ "ok": "answer" }` or `{ "ok": null }` (EOF) or `{ "err": "..." }`
  - `{ "op": "prompt_secret", "prompt": "...", "request": { ... } }` -> `{ "ok": "secret" }` or `{ "ok": null }` or `{ "err": "..." }` (must fail closed if echo cannot be disabled)
  - `{ "op": "report_error", "message": "..." }` -> `{}`
- **`format_cb`:**
  - Parse: `{ "id": "fmt0", "op": "parse", "name": "app.kv", "text": "..." }` -> `{ "ok": { ... } }` or `{ "err": "..." }`
  - Serialize (only invoked when descriptor sets `"can_serialize": true`): `{ "id": "fmt0", "op": "serialize", "table": { ... } }` -> `{ "ok": "..." }` or `{ "err": "..." }`
- **`validate_cb`:**
  - `{ "id": "v0", "value": ... }` -> `{ "ok": true }` or `{ "err": "..." }` (fails closed if a schema declares a `"validator"` / `"validators"` without `validate_cb`).
  - Supported on fields (`"validator"` or `"validators"`), root commands, nested structs, subcommands, value enums, and enum variants (`"validators": ["v0", ...]`; scope validators may also use `{ "id": "v0", "fields": ["a", "b"] }` for flattened sub-structs so they still run when unrelated sibling fields fail).
- **`parse_cb`:**
  - Invoked for leaf types declared as `{ "kind": "custom", "name": "duration", "parser": "p0" }`.
  - `{ "id": "p0", "value": "30s" }` -> `{ "ok": <json> }` or `{ "err": "..." }` (fails closed if `parse_cb` is null; error text and raw value are redacted when inside a secret).

### Schema Capabilities & Field/Command Modifiers

- Any field, subcommand, enum variant, or remap may set `"deprecated": true` or `"deprecated": "use --new-flag instead"` to annotate `--help` / `--print-default-config` and emit structured `"warnings"` entries with `"kind": "deprecated"` and exact source provenance when used.
- Any remap may set `"hidden": true` to omit it from `--help`, shell completions, and typo suggestions while continuing to accept it on the CLI.
- Subcommands support `"aliases": [...]`, `"hidden_aliases": [...]`, `"default": true` (default active subcommand when omitted on CLI), and `"external": true` (catch-all capturing unrecognized subcommand tokens and remaining arguments verbatim into `"args"`).
- Fields support `"aliases": [...]`, `"hidden_aliases": [...]`, `"short_aliases": [...]`, `"negate_short": "P"`, `"negate_long": "no-pager"`, `"local": true`, `"num_args": 2` (or `3`), `"trailing": true` (final variadic positional stopping flag parsing), `"last": true` (final positional populated strictly after `--`), `"default_missing_value": "..."` (optional flag value when passed bare without `=value`), `"delimiter": ","` (splitting CLI items and env values for list fields), and `"env": { "mode": "custom", "value": ["NEW_VAR", "OLD_VAR"] }` (ordered fallback env var lists where the first present variable wins). Map flags also accept repeated `KEY=VALUE` entries alongside inline tables and dotted flags.
- Field `"constraints"` support `min_int`, `max_int`, `min_uint`, `max_uint`, `gt_int`, `lt_int`, `gt_uint`, `lt_uint`, `min_float`, `max_float`, `gt_float`, `lt_float`, `non_empty`, `min_len`, `max_len`, and `unique`. `conflicts_with` and `requires` accept dotted sibling paths (`"tls.cert"`) and work on explicitly-provided defaulted fields.
- Command schemas support multi-stem discovery (`"config_name": [".apprc", "app"]` or `"config_names": [...]`), `walk_up` stop markers (`"discover": { "walk_up": true, "stop_at": [".git"] }`), and `"before_help"` / `"after_help"` text blocks. Explicit config flags (`-c` / `<PREFIX>_CONFIG`) accept stdin (`-`), format-hint prefixes (`toml:-`, `json:/dev/fd/63`), and extensionless files via the default format.
- Subcommands support `"before_help"`, `"after_help"`, and `"hidden": true`. Fields support `"help_heading"`, `"value_name"`, `"value_hint"` (`"path"`, `"dir"`, `"command"`, `"hostname"`), `"secret_file": true` (enabling `<VAR>_FILE` and `--<flag>-file <path>` file-backed secret loading), and `"prompt_confirm": true` / `"prompt": { "mode": "always", "label": ..., "confirm": true }` (opt-in double-entry confirmation during interactive prompting). `meta` supports `"print_config_diff"`, `"print_schema"`, and `"help_subcommand"`.

## Build & Test

```bash
cargo build -p x-tangent-lab-clic-ffi --all-features
cargo test -p x-tangent-lab-clic-ffi --all-features
```
