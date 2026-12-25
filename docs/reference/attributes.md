# Schema & Attribute Reference

Complete attribute, type, default, and `ParseOptions` / `ConfigLayer` lookup across Rust (`#[derive(Clic)]`), Python (`@clic.command`), and Mojo (`ClicCommand` / `Opt`).

---

## 1. Root Command Attributes

| Purpose | Rust `#[clic(...)]` | Python `@clic.command(...)` | Mojo `Command(...)` |
|---|---|---|---|
| Command name | `name = "..."` | `name="..."` | `name="..."` |
| Version string | `version` / `version = "..."` | `version="..."` | `version="..."` |
| Summary text | `about = "..."` (or `///` doc) | `about="..."` (or docstring) | `about="..."` |
| Pre-/post-help text | `before_help = "..."`, `after_help = "..."` | `before_help="..."`, `after_help="..."` | `before_help="..."`, `after_help="..."` |
| Env var prefix | `env_prefix = "APP"` | `env_prefix="APP"` | `env_prefix="APP"` |
| Disable auto env / CLI / config | `no_env`, `no_cli`, `no_config` | `no_env=True`, `no_cli=True`, `no_config=True` | `no_env=True`, `no_cli=True`, `no_config=True` |
| CLI argument remaps | `remap("from" => "to", ...)` (repeatable) | `remaps=(Remap(...),)` | `remaps=[Remap(...)]` |
| Fail on unknown `<PREFIX>_*` | `strict_env` | `strict_env=True` | `strict_env=True` |
| Auto-discovery layers | `discover(system, user, walk_up, local, stop_at = [...])` | `discover=Discover(...)` or tuple | `discover=Discover(...)` |
| Local / walk-up stems | `config_name = "s"` or `["a", "b"]` | `config_name="s"` or `("a", "b")` | `config_name="s"` or `config_names=[...]` |
| Interactive prompting | `interactive` | `interactive=True` | `interactive=True` |
| CLI override syntax | `overrides = "flag" \| "bare" \| "both"` | `overrides="flag"\|"bare"\|"both"` | `overrides="flag"\|"bare"\|"both"` |
| Built-in meta-flags | `meta(...)` | `meta=Meta(...)` | `meta=Meta(...)` |
| Secret redaction marker | `redacted = "<redacted>"` | `redacted="<redacted>"` | `redacted=Optional(...)` |
| Container validator | `validate = fn` (repeatable) | `validate=fn` or `(fn1, fn2)` | Implement `ClicValidate` |

Nested structs (non-root), flattened structs, and newtype/enum containers:

- **Rust:** Nested/flattened named structs accept `about`, `before_help`, `after_help`, `no_cli`, `no_config`, `no_env`, `validate` (subcommand structs also accept `remap`). Newtype structs and enums accept container `validate` only.
- **Python:** Use `@clic.subcommand(...)` on subcommand or nested section dataclasses, and `@clic.variant(...)` on value-enum payload dataclasses.
- **Mojo:** Implement `ClicSubcommand` returning `SubcommandInfo(...)`, `ClicVariant` returning `VariantInfo(...)`, `ClicValidate` for container validation, or wrap a flattened struct in `Flatten[S, no_cli=..., no_config=..., no_env=...]`.

---

## 2. Subcommand & Enum Variant Attributes

| Purpose | Rust `#[clic(...)]` on variant | Python `@clic.subcommand` / `@clic.variant` | Mojo `SubcommandInfo` / `VariantInfo` |
|---|---|---|---|
| CLI / variant name | `name = "..."` | `name="..."` | `name="..."` |
| Summary text | `///` doc | docstring | `about="..."` |
| Pre-/post-help text | `before_help = "..."`, `after_help = "..."` | `before_help="..."`, `after_help="..."` | `before_help="..."`, `after_help="..."` |
| Visible / hidden aliases | `alias = "..."`, `hidden_alias = "..."` | `aliases=(...)`, `hidden_aliases=(...)` | `aliases=[...]`, `hidden_aliases=[...]` |
| Hide subcommand | `hidden` | `hidden=True` | `hidden=True` |
| Default subcommand | `default` | `default=True` | `default=True` |
| Catch-all external verb | `external` (on `V(Vec<OsString \| String>)`) | `external=True` | `external=True` |
| Scope source disables | `no_cli`, `no_config`, `no_env` | `no_cli=True`, `no_config=True`, `no_env=True` | `no_cli=True`, `no_config=True`, `no_env=True` |
| Subcommand remaps | `remap(...)` | `remaps=(Remap(...),)` | `remaps=[Remap(...)]` |
| Deprecation notice | `deprecated` / `deprecated = "..."` | `deprecated=True \| "..."` | `is_deprecated=True` / `deprecated="..."` |
| Variant validator | `validate = fn` | `validate=fn` | Implement `ClicValidate` |
| Newtype value-enum variant | 1-field tuple variant `Remote(String)` | `@clic.variant(newtype=True)` | `VariantInfo(newtype=True)` |

---

## 3. Field Attributes

| Category | Purpose | Rust `#[clic(...)]` | Python `clic.opt(...)` | Mojo `Opt[T, ...]` |
|---|---|---|---|---|
| **Naming & help** | Short / long flag | `short = 'p'`, `long = "..."` | `short="p"`, `long="..."` | `short="p"`, `long="..."` |
| | Flag aliases | `alias = "..."`, `hidden_alias = "..."`, `short_alias = 'x'` | `aliases=(...)`, `hidden_aliases=(...)`, `short_aliases=(...)` | `aliases="a,b"`, `hidden_aliases="..."`, `short_aliases="x,y"` |
| | Explicit bool negation | `negate_short = 'P'`, `negate_long = "no-pager"` | `negate_short="P"`, `negate_long="no-pager"` | `negate_short="P"`, `negate_long="no-pager"` |
| | Scope-local option | `local` | `local=True` | `local=True` |
| | Multi-argument flag | `num_args = 2` (or `3`) | `num_args=2` (or `3`) | `num_args=2` (or `3`) |
| | Description | `///` doc | `doc="..."` | `doc="..."` |
| | Custom `--help` section | `help_heading = "..."` | `help_heading="..."` | `help_heading="..."` |
| | Placeholder label | `value_name = "..."` | `value_name="..."` | `value_name="..."` |
| | Completion hint | `value_hint = "path"\|"dir"\|"command"\|"hostname"` | `value_hint="..."` | `value_hint="..."` |
| | Hide from help/completions | `hidden` | `hidden=True` | `hidden=True` |
| | Deprecate field | `deprecated` / `deprecated = "..."` | `deprecated=True \| "..."` | `is_deprecated=True` / `deprecated="..."` |
| **Structure** | Positional argument | `positional` (+ optional `trailing`, `trigger = fn`, `parse_args = fn`, or `last`) | `positional=True` (+ `trailing` / `last`) | `positional=True` (+ `trailing` / `last`) |
| | Subcommand enum field | `subcommand` | `subcommand=True` | `Subcommand[*Variants, required=True]` |
| | Flatten child struct / pack | `flatten` | `flatten=True` (packs auto-flatten) | `Flatten[S, ...]` (packs auto-flatten) |
| | Countable flag (`-vvv`) | `count` | `count=True` | `count=True` |
| | Optional bare flag value | `default_missing_value = "..."` | `default_missing_value="..."` | `default_missing_value="..."` |
| | List split delimiter | `delimiter = ','` | `delimiter=","` | `delimiter=","` |
| | Disable `--no-<flag>` | `no_negate` | `no_negate=True` | `no_negate=True` |
| **Defaults** | Fallback value | `default` / `default = expr` | Dataclass default / `default_factory` | `default=...` / `default_empty=True` |
| **Sources** | Opt into CLI / config / env | `cli`, `config`, `env` | `cli=True`, `config=True`, `env=True` | `cli=True`, `config=True`, `env_opt_in=True` |
| | Custom env var(s) | `env = "VAR"` / `env = ["A", "B"]` | `env="VAR"` / `env=("A", "B")` | `env="VAR"` (comma-separated for fallbacks) |
| | Restrict / disable source | `cli_only`, `config_only`, `env_only`, `no_cli`, `no_config`, `no_env` | Same boolean kwargs | Same boolean params |
| | Secret CLI / file opt-in | `allow_cli`, `secret_file` | `allow_cli=True`, `secret_file=True` | `allow_cli=True`, `secret_file=True` |
| **Prompting** | Force / customize prompt | `prompt`, `prompt = "Label"`, `prompt(confirm, label = "...")` | `prompt=True \| "Label"`, `prompt_confirm=True` | `prompt=True`, `prompt_label="..."`, `prompt_confirm=True` |
| | Never prompt | `no_prompt` | `no_prompt=True` | `no_prompt=True` |
| **Validation** | Numeric bounds | `min`, `max`, `gt`, `lt` | `min`, `max`, `gt`, `lt` | `min`/`max`/`gt`/`lt` (+ `*_i128`, `*_u128`, `*_float`) |
| | Length & uniqueness | `non_empty`, `min_len`, `max_len`, `unique` | `non_empty=True`, `min_len`, `max_len`, `unique=True` | `non_empty=True`, `min_len`, `max_len`, `unique=True` |
| | Cross-field relations | `conflicts_with = "f"`, `requires = "f"` | `conflicts_with="f" \| (...)`, `requires="f" \| (...)` | `conflicts_with="a,b"`, `requires="a,b"` |
| | Custom leaf parser | `from_str`, `parse = fn` | `parse=fn` | `parse=fn`, `type_name="..."` |
| | Custom validator | `validate = fn` (repeatable) | `validate=fn` or `(fn1, fn2)` | `validate=fn` |
| **Binding-specific** | Integer width / choices | Native Rust types / enums | `bits="u8".."u128"\|"i8".."i128"\|"f32"\|"f64"` | `choices="a,b,c"` |

---

## 4. Supported Types

### Rust (`Value` and `MapKey`)

- **Primitives & strings:** `bool`, `i8`, `i16`, `i32`, `i64`, `i128`, `isize`, `u8`, `u16`, `u32`, `u64`, `u128`, `usize`, `f32`, `f64`, `char`, `String`, `Cow<'static, str>`, `OsString`.
- **Non-zero integers:** All 12 `std::num::NonZero*` types (`NonZeroI8`..`NonZeroI128`, `NonZeroIsize`, `NonZeroU8`..`NonZeroU128`, `NonZeroUsize`).
- **Network & paths:** `IpAddr`, `Ipv4Addr`, `Ipv6Addr`, `SocketAddr`, `PathBuf` (literal), `clic::Path` (config-relative), `clic::Written` (raw text + origin folder).
- **Wrappers & containers:** `Option<T>`, `Secret<T>`, `Box<T>`, `Arc<T>`, `Serde<T>` (`serde` feature), `Vec<T>`, `BTreeSet<T>`, `HashSet<T, S>`, `[T; N]`, `BTreeMap<K, V>`, `HashMap<K, V, S>`, `(A, B)`, `(A, B, C)`.
- **Derived & packs:** `#[derive(Clic)]` named structs, 1-field newtype structs, unit/payload enums, `LogLevel`, `Verbosity`, `Color`, `Format`, plus `impl_value_from_str!`.
- **Supported `MapKey` types:** `String`, `Cow<'static, str>`, `PathBuf`, `OsString`, `char`, all 12 integer primitives, all 12 `NonZero*` types, `IpAddr`, `Ipv4Addr`, `Ipv6Addr`, `SocketAddr`, derived pure unit enums, and `impl_map_key_from_str!`.

### Python

- **Primitives & stdlib leaves:** `bool`, `int` (default `i64`, override via `bits`), `float` (default `f64`, override via `bits="f32"`), `str`, `UUID`, `Decimal`, `ipaddress.IPv4Address` / `IPv6Address` / `IPv4Network` / `IPv6Network` / `IPv4Interface` / `IPv6Interface`, `datetime.date`, `datetime.time`, `datetime.datetime`, `datetime.timedelta` (accepts duration strings with `us`, `µs`, `ms`, `s`, `m`, `h`, `d`).
- **Paths & wrappers:** `clic.Path` (config-relative), `pathlib.Path` (literal), `clic.Written`, `Optional[T]` / `T | None`, `clic.Secret[T]`, PEP 695 `type` aliases.
- **Collections & enums:** `list[T]`, `set[T]`, `frozenset[T]`, `tuple[T, ...]` (variadic), `tuple[T1, T2, ...]` (fixed), `dict[str, V]`, `Literal[...]`, `Enum` / `StrEnum`, dataclass unions (algebraic payload value enums and subcommands), `Verbosity`, `Color`, `Format`.

### Mojo

- **Primitives & paths:** All 12 integer widths (`Int8`..`Int128`, `Int`, `UInt8`..`UInt128`, `UInt`), `Float32`, `Float64`, `Bool`, `String`, `clic.Path` (config-relative), `std.pathlib.Path` (literal), `clic.Written`.
- **Wrappers & collections:** `Optional[T]`, `List[T]`, `Set[T]`, `Dict[String, V]` (built-in leaf types), `clic.Map[V]` (arbitrary struct/nested values), `clic.Seq[T]`, `clic.Maybe[T]`, `clic.Tup[*Ts]`, `clic.Secret[T]`, `clic.ValueEnum[*Variants]`, `clic.Subcommand[*Variants, required=True]`, `clic.Flatten[S, ...]`, `Verbosity`, `Color`, `Format`.

---

## 5. Entrypoints, `ParseOptions`, and `ConfigLayer`

### Rust `Clic` Trait Methods

| Method | Process I/O & Exit | Purpose |
|---|---|---|
| `parse()` / `parse_details()` | Reads process args/env, prints output/warnings/errors, calls `process::exit` | Standard `main()` entrypoint (`parse_details` returns `Parsed<T>` with `value`, `files`, `warnings`). |
| `parse_with_options(opts)` / `parse_details_with(opts)` | Same as above | Process entrypoint with custom `ParseOptions`. |
| `try_parse()` / `try_parse_with(opts)` | Reads process args/env; attaches `TerminalPrompter` when `interactive` is enabled; **never exits** | Pair with `write_outcome` / `write_outcome_colored` for `fn main() -> ExitCode`. |
| `parse_from(args, env)` / `parse_with(args, env, opts)` | Pure (no process args/env/TTY/exit) | Library embedding and unit tests. |
| `validate(&self)` | Pure | Runs declarative bounds, relations, and custom validators on a directly constructed struct. |

### `ParseOptions` & `ConfigLayer` Builders

- **`ParseOptions` (Rust):** `new()`, `with_formats(registry)`, `with_format(fmt)`, `with_default_format(ext)`, `with_cwd(path)`, `with_system_config_dir(dir)`, `with_prompter(p)`, `with_config_layer(layer)`, `with_config_str(fmt, text)`, `with_base_config_str(fmt, text)`, `with_config_file(path)`, `with_optional_config_file(path)`, `with_stdin(text)`, `with_help_width(cols)`, plus accessors `formats()`, `cwd()`, `system_config_dir()`.
- **`ConfigLayer` (Rust):** `file(path)`, `optional_file(path)`, `str(fmt, text)`, modifiers `before_discovered()`, `with_name(label)`, `with_format(ext)`, `with_base_dir(dir)`.
- **Python & Mojo:** Expose equivalent `ParseOptions(...)` fields (`cwd`, `system_config_dir`, `formats`, `default_format`, `config_layers`, `stdin`, `help_width`, `prompter`, `mock_prompts`) and `ConfigLayer.file(...)` / `ConfigLayer.optional_file(...)` / `ConfigLayer.str(...)` factories.
