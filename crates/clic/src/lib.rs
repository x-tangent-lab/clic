//! Unified CLI arguments, environment variables, multi-format configuration
//! files, and TTY-safe interactive prompts from a single `#[derive(Clic)]`
//! Rust struct.

#![cfg_attr(
    all(feature = "derive", feature = "toml", feature = "json"),
    doc = include_str!("../README.md")
)]
#![cfg_attr(
    not(all(feature = "derive", feature = "toml", feature = "json")),
    doc = "Unified CLI, environment variable, multi-format config file, and interactive prompt library."
)]
#![warn(missing_docs)]

#[cfg(not(unix))]
compile_error!("clic only supports Unix platforms (Linux and macOS)");

#[allow(missing_docs)]
mod cli;
#[allow(missing_docs)]
mod env;
pub mod error;
pub mod format;
pub(crate) use clic_syntax::kebab;
pub mod packs;
pub mod prompt;
#[allow(missing_docs)]
mod remap;
pub(crate) use clic_syntax::remap_pattern;
#[allow(missing_docs)]
mod render;
pub mod run;
#[allow(missing_docs)]
mod schema;
#[cfg(feature = "serde")]
pub mod serde_bridge;
pub mod tree;
pub mod value;

/// Internal plumbing shared with `clic-derive` and `clic-ffi`. Not part of the
/// public API.
#[doc(hidden)]
#[allow(missing_docs)]
pub mod __private {
    /// Internal marker sealing derive-only traits (`Clic`, `Flatten`,
    /// `Subcommand`) so external callers cannot hand-implement them.
    pub trait Sealed {}

    pub mod cli {
        pub use crate::cli::*;
    }
    pub mod env {
        pub use crate::env::*;
    }
    pub mod kebab {
        pub use crate::kebab::*;
    }
    pub mod remap {
        pub use crate::remap::*;
    }
    pub mod render {
        pub use crate::render::*;
    }
    pub mod schema {
        pub use crate::schema::*;
    }
}

use std::collections::BTreeMap;
use std::path::PathBuf;

/// Derives [`Clic`], [`Value`], [`Flatten`] (on named structs), [`Value`] +
/// [`CheckConstraints`] (on single-field newtype structs), and [`Value`] +
/// [`Subcommand`] (on enums, including multi-field tuple variants for value
/// enums), checking CLI flag collisions at compile time.
///
/// Doc comments (`///`) on structs, fields, and enum variants automatically
/// populate `--help`, interactive prompt labels, and `--print-default-config`
/// templates.
///
/// # Naming conventions
///
/// Every struct field maps automatically to one canonical name per surface:
///
/// | Rust field | Config key | CLI flag | Env var (prefix `APP`) |
/// |---|---|---|---|
/// | `read_timeout` | `read_timeout` | `--read-timeout` | `APP_READ_TIMEOUT` |
/// | `server.read_timeout` | `server.read_timeout` | `--server.read-timeout` | `APP_SERVER__READ_TIMEOUT` |
/// | `routes["api"].target` | `routes.api.target` | `--routes.api.target` | `APP_ROUTES__API__TARGET` |
///
/// Enum variants map from `PascalCase` to `kebab-case` on the CLI and in value
/// enums (`DbMigrate` -> `db-migrate`) and `snake_case` in config/env sections
/// (`db_migrate`, `APP_DB_MIGRATE__*`).
///
/// # Container attributes (`#[clic(...)]` on structs)
///
/// - `name = "..."` — Command name shown in usage, help, completions, and
///   default config paths (defaults to `CARGO_BIN_NAME`, then `CARGO_PKG_NAME`,
///   or the struct name in kebab-case).
/// - `version` / `version = "..."` — Enables `-V` / `--version` (bare
///   `version` reads `CARGO_PKG_VERSION`).
/// - `about = "..."` — Command description (falls back to struct `///` doc;
///   compact `-h` shows the first line while `--help` preserves full multi-line
///   paragraphs).
/// - `before_help = "..."` / `after_help = "..."` — Optional text blocks
///   displayed before the header and after built-in options in `--help`.
/// - `env_prefix = "APP"` / `no_env` — Environment variable prefix (defaults to
///   uppercase snake_case of `name`), or disables automatic `<PREFIX>_*` env
///   binding by default while allowing per-field `#[clic(env)]` or
///   `#[clic(env = "VAR")]` opt-ins.
/// - `no_cli` — Disables CLI arguments by default for the struct (and its
///   descendants) while allowing per-field `#[clic(cli)]` / `#[clic(cli_only)]`
///   / `#[clic(allow_cli)]` opt-ins or `remap(...)` aliases.
/// - `no_config` — Disables config files by default while allowing per-field
///   `#[clic(config)]` / `#[clic(config_only)]` opt-ins. When no field anywhere
///   in the command opts into config files, `-c`/`--config`, `--no-config`,
///   `<PREFIX>_CONFIG`, `--print-config`, `--print-config-diff`,
///   `--print-default-config`, and `--print-schema` are disabled automatically
///   (freeing `-c`/`--config` for user fields).
/// - `remap("canonical.path" => "cli.alias", short = 'x', exclusive, hidden, deprecated)` —
///   Repeatable CLI argument remapping rule supporting concrete leaves, concrete
///   prefixes, dynamic `BTreeMap` captures (`*`), and reordered captures
///   (`{1}`..=`{8}`). `exclusive` rejects the original canonical CLI path with
///   a hint to the remapped flag. `hidden` omits the remap from `--help`,
///   completions, and typo suggestions while still accepting it on the CLI.
///   `deprecated` / `deprecated = "..."` emits a [`WarningKind::Deprecated`]
///   warning when the remap is used. All collisions (including against
///   built-ins, fields, subcommands, and other remaps) are checked at compile
///   time.
/// - `validate = path::to::fn` — Repeatable container-level validator
///   `fn(&Self) -> Result<(), E>` where `E: ToString`, supported on named
///   structs, newtype structs, and enums. Runs after field materialization in
///   both `parse*` and [`Clic::validate`].
/// - `strict_env` — Promotes unknown `<PREFIX>_*` env var warnings to hard
///   [`ErrorKind::Deserialize`] errors.
/// - `discover(system, user, walk_up, local, stop_at = [".git"])` — Opt-in
///   config file auto-discovery layers (any non-empty subset; `stop_at` stops
///   `walk_up` after including a directory containing any listed boundary
///   marker).
/// - `config_name = "app"` / `config_name = [".apprc", "app"]` — Stem(s)
///   searched by `walk_up` / `local` discovery (defaults to `name`).
/// - `interactive` — Prompts on a terminal for missing required fields (still
///   gated on TTY, `CI`, and `--no-interactive`).
/// - `redacted = "<redacted>"` — Non-empty placeholder string used to redact
///   [`Secret<T>`] values in `--help`, `--print-default-config`, and
///   `--print-config` (defaults to `"<redacted>"`). Loading a secret value
///   equal to this marker from any source is rejected with
///   [`ErrorKind::Validation`] (or re-prompted interactively).
/// - `overrides = "flag" | "bare" | "both"` — Controls how user fields are
///   passed on the CLI: POSIX `--flag` / `--a.b=v` (`"flag"`, default), bare
///   `key=value` / `a.b=value` with `--...` reserved strictly for built-in
///   meta-flags (`"bare"`), or both (`"both"`).
/// - `meta(...)` — Configures built-in meta-flags in one place:
///   - `prefix` / `prefix = "my"` — Prefixes `clic`-specific built-ins
///     (`no_config`, `unset`, `interactive`, `no_interactive`, `print_config`,
///     `print_config_diff`, `print_default_config`, `print_schema`,
///     `completions`) with `--<prefix>-*` (bare `prefix` uses `"clic"`;
///     universal `--help`, `--version`, `--config`, and the `help` subcommand
///     stay unprefixed unless explicitly renamed).
///   - Individual renames: `help = "..."`, `version = "..."`, `config = "..."`,
///     `no_config = "..."`, `unset = "..."`, `interactive = "..."` (also sets
///     `no_interactive = "no-<name>"` unless set explicitly),
///     `no_interactive = "..."`, `print_config = "..."`,
///     `print_config_diff = "..."`, `print_default_config = "..."`,
///     `print_schema = "..."`, `completions = "..."`,
///     `help_subcommand = "..."`. Explicit renames override `prefix`.
///   - Individual disables: `<flag> = false` (except `help` and `version`),
///     plus `short_help = false`, `short_version = false`,
///     `short_config = false`.
///
/// # Field attributes (`#[clic(...)]` on struct or variant fields)
///
/// - `short = 'p'` / `long = "name"` — Short flag (`-p`, any printable ASCII
///   character other than `-` or `=`) and custom long flag (including exact
///   literal dotted flags such as `--http1.1`).
/// - `alias = "..."` / `hidden_alias = "..."` / `short_alias = 'x'` —
///   Repeatable visible or hidden CLI option aliases (collision-checked at
///   compile time).
/// - `negate_short = 'P'` / `negate_long = "no-pager"` — Explicit negation
///   flag(s) for a `bool` option (mutually exclusive with `no_negate`;
///   `negate_long` replaces automatic `--no-<long>`).
/// - `local` — Restricts an option to its declaring command scope (before
///   entering a child subcommand), letting subcommands reuse its flags.
/// - `num_args = N` — Consumes `N` separate CLI tokens per occurrence (`N = 2`
///   for `BTreeMap`/`HashMap` `KEY VALUE` entries, or `N = 2|3` for tuples and
///   lists of tuples).
/// - `help_heading = "..."` — Groups this option (or nested struct's leaves)
///   under a custom section heading in `--help`.
/// - `value_name = "..."` — Overrides the `<placeholder>` label in `--help`
///   for flags and positionals.
/// - `value_hint = "path" | "dir" | "command" | "hostname"` — Semantic shell
///   completion hint for value-taking options and positionals.
/// - `positional` (optionally paired with `trailing`, `trigger = fn`,
///   `parse_args = fn`, or `last`) — Positional CLI argument (a trailing
///   `Vec<T>` collects remaining positionals; `positional, trailing` stops flag
///   parsing after the first captured token; `trigger = fn(&OsStr) -> bool`
///   hands off remaining tokens unconditionally once an unmatched token matches
///   the predicate — even after a variadic positional — with full rollback if
///   part of a short-flag cluster fails; `parse_args = fn(&[OsString]) ->
///   Result<T, E>` parses the captured raw token slice into any custom type;
///   `positional, last` collects only arguments after `--`).
/// - `default_missing_value = "..."` — Optional value for a value-taking flag
///   when passed bare (`--flag` / `-f`); explicit values require `--flag=val`
///   or attached `-fval`.
/// - `delimiter = ','` — Splits CLI items and environment variable values on
///   the given delimiter char for list, set, and array fields.
/// - `subcommand` — Marks a subcommand enum field (`Cmd` or `Option<Cmd>`).
/// - `flatten` — Lifts another `#[derive(Clic)]` struct or standard option pack
///   ([`Verbosity`], [`Color`], [`Format`]) into the parent scope.
/// - `count` — Countable flag (e.g. `-v`, `-vvv` -> `1`, `3`; implicitly
///   defaults to `0`).
/// - `default` / `default = <expr>` — Fallback value when omitted (`bool`,
///   `Option<T>`, all-defaulted nested structs, [`Verbosity`], [`Color`], and
///   [`Format`] have implicit defaults automatically). Disallowed on nested
///   `#[derive(Clic)]` struct fields: place defaults on the nested struct's own
///   fields, or wrap in `Option<T>` for optional groups with required fields.
/// - `cli` / `config` / `env` / `env = "VAR"` / `env = ["NEW", "OLD"]` —
///   Per-field opt-ins overriding an enclosing `no_cli`, `no_config`, or
///   `no_env`, or explicit custom env var(s) in priority order (first set wins).
/// - `prompt` / `prompt = "Label"` / `prompt(confirm)` /
///   `prompt("Label", confirm)` / `no_prompt` — Per-field interactive prompt
///   control (`confirm` requires double-entry verification on new input).
/// - `cli_only` / `config_only` / `env_only` / `no_cli` / `no_config` / `no_env`
///   — Source layer restrictions (individual disables combine freely in any
///   order and apply recursively into nested structs, maps, lists, and tuples).
/// - `allow_cli` — Allows a [`Secret<T>`] field to be passed on the CLI.
/// - `secret_file` — Opts a [`Secret<T>`] field into `<VAR>_FILE` environment
///   variable(s) and `--<flag>-file <path>` (or dotted `--section.<flag>-file`)
///   file-backed secret loading without exposing secret bytes on the command
///   line (strips at most one trailing `\n` or `\r\n`, rejects setting both
///   `<VAR>` and `<VAR>_FILE` in the environment).
/// - `min = <n>` / `max = <n>` / `gt = <n>` / `lt = <n>` / `non_empty` /
///   `min_len = <n>` / `max_len = <n>` / `unique` — Built-in declarative
///   numeric (including full `u128`), length, and list uniqueness bounds.
/// - `validate = path::to::fn` — Custom validator `fn(&T) -> Result<(), E>`
///   where `E: ToString` (repeatable).
/// - `from_str` — Parses the field's leaf type via [`std::str::FromStr`]
///   (composing through `Option`, `Secret`, `Box`, `Arc`, `Vec`, `BTreeSet`,
///   `HashSet`, `[T; N]`, `BTreeMap`, and `HashMap`).
/// - `parse = path::to::fn` — Parses the field's leaf type via a custom
///   `fn(&str) -> Result<T, E>` where `E: Display` (composing through the same
///   standard wrappers and containers).
/// - `conflicts_with = "other"` / `requires = "other"` — Cross-field relations
///   supporting both sibling names and dotted nested paths (`"tls.cert"`), and
///   working on explicitly-provided defaulted fields (repeatable).
/// - `hidden` — Omits the option from `--help` and completions while still
///   accepting it.
/// - `deprecated` / `deprecated = "..."` — Marks the option as deprecated in
///   `--help` and `--print-default-config` and emits a structured
///   [`WarningKind::Deprecated`] warning with source provenance when explicitly
///   supplied.
/// - `no_negate` — Disables automatic `--no-<flag>` negation on a `bool` field
///   (useful for flags like `no_cache: bool` or when pairing `proxy: bool`
///   with a custom `no_proxy` option).
///
/// # Variant attributes (`#[clic(...)]` on enum variants)
///
/// - `name = "..."` — Overrides the derived kebab-case CLI / variant name.
/// - `before_help = "..."` / `after_help = "..."` — Optional text blocks shown
///   in subcommand `--help`.
/// - `hidden` — Omits a subcommand variant from `--help`, completions,
///   templates, schema export, and typo suggestions while still accepting it.
/// - `alias = "..."` / `hidden_alias = "..."` — Repeatable visible or hidden
///   subcommand CLI aliases (collision-checked at compile time).
/// - `default` — Marks at most one subcommand variant as the default when
///   omitted on the CLI.
/// - `external` — Marks at most one single-field list variant
///   (`External(Vec<OsString>)` or `External(Vec<String>)`) to capture
///   unrecognized subcommand tokens and all remaining CLI arguments verbatim.
/// - `deprecated` / `deprecated = "..."` — Marks a value-enum variant or
///   subcommand as deprecated, annotating `--help` and emitting a structured
///   [`WarningKind::Deprecated`] warning when selected.
/// - `validate = path::to::fn` — Repeatable variant-level validator
///   `fn(&Enum) -> Result<(), E>` running when that variant is active (in both
///   `parse*` and [`Clic::validate`]).
/// - `no_cli` / `no_config` / `no_env` — Scope-level source defaults for a
///   subcommand variant.
/// - `remap("from" => "to", short = 'x', exclusive, hidden, deprecated)` —
///   Subcommand-scoped CLI argument remap (repeatable).
///
/// # Example
///
/// ```rust
/// use clic::{Clic, Outcome};
///
/// #[derive(Debug, PartialEq, Clic)]
/// enum Mode {
///     Fast,
///     Safe,
/// }
///
/// #[derive(Debug, PartialEq, Clic)]
/// #[clic(name = "demo", version = "1.0.0")]
/// struct Demo {
///     /// Listening port
///     #[clic(short = 'p', default = 8080, min = 1, max = 65535)]
///     port: u16,
///     /// Execution mode
///     #[clic(default = Mode::Fast)]
///     mode: Mode,
///     /// Positional input files
///     #[clic(positional, default)]
///     files: Vec<String>,
/// }
///
/// let Outcome::Run(parsed) =
///     Demo::parse_from(["-p", "3000", "--mode", "safe", "a.txt", "b.txt"], Vec::<(&str, &str)>::new())
///         .unwrap()
/// else {
///     panic!("expected Run");
/// };
/// assert_eq!(parsed.value.port, 3000);
/// assert_eq!(parsed.value.mode, Mode::Safe);
/// assert_eq!(parsed.value.files, ["a.txt", "b.txt"]);
/// ```
///
/// # Compile-time conflict checks
///
/// Built-in flag collisions fail at compile time unless resolved with
/// `#[clic(meta(...))]`, `#[clic(long = "...")]`, `#[clic(config_only)]`, or
/// `#[clic(overrides = "bare")]`:
///
/// ```compile_fail
/// use clic::Clic;
///
/// #[derive(Clic)]
/// #[clic(name = "bad")]
/// struct Bad {
///     config: String,
/// }
/// ```
///
/// Duplicate renamed built-in flags in `#[clic(meta(...))]` also fail at compile time:
///
/// ```compile_fail
/// use clic::Clic;
///
/// #[derive(Clic)]
/// #[clic(name = "bad", meta(unset = "dup", config = "dup"))]
/// struct BadMeta {
///     port: u16,
/// }
/// ```
///
/// Flattened option packs participate in compile-time collision checking too:
///
/// ```compile_fail
/// use clic::{Clic, Verbosity};
///
/// #[derive(Clic)]
/// #[clic(name = "bad")]
/// struct Bad {
///     #[clic(flatten)]
///     verbosity: Verbosity,
///     #[clic(short = 'v')]
///     other: String,
/// }
///
/// let _ = <Bad as Clic>::SPEC;
/// ```
///
/// Subcommands cannot shadow global flags:
///
/// ```compile_fail
/// use clic::Clic;
///
/// #[derive(Clic)]
/// enum Cmd {
///     Run {
///         #[clic(short = 'p')]
///         port: u16,
///     },
/// }
///
/// #[derive(Clic)]
/// #[clic(name = "bad")]
/// struct Bad {
///     #[clic(short = 'p')]
///     port: u16,
///     #[clic(subcommand)]
///     cmd: Cmd,
/// }
///
/// let _ = <Bad as Clic>::SPEC;
/// ```
///
/// Subcommand newtype variants must wrap a `#[derive(Clic)]` struct:
///
/// ```compile_fail
/// use clic::Clic;
///
/// #[derive(Clic)]
/// enum NotSub {
///     Custom(u16),
/// }
///
/// #[derive(Clic)]
/// #[clic(name = "bad")]
/// struct Bad {
///     #[clic(subcommand)]
///     cmd: NotSub,
/// }
///
/// let _ = <Bad as Clic>::SPEC;
/// ```
///
/// Positionals cannot follow a variadic `Vec<T>` positional:
///
/// ```compile_fail
/// use clic::Clic;
///
/// #[derive(Clic)]
/// struct Bad {
///     #[clic(positional)]
///     many: Vec<String>,
///     #[clic(positional)]
///     after: String,
/// }
/// ```
///
/// Root `no_config` without any per-field `#[clic(config)]` opt-in cannot be
/// combined with `discover(...)`:
///
/// ```compile_fail
/// use clic::Clic;
///
/// #[derive(Clic)]
/// #[clic(name = "bad", no_config, discover(local))]
/// struct Bad {
///     port: u16,
/// }
/// ```
///
/// Dynamic `BTreeMap` remaps cannot place a dynamic capture at the root (`"*"`):
///
/// ```compile_fail
/// use std::collections::BTreeMap;
/// use clic::Clic;
///
/// #[derive(Clic)]
/// #[clic(name = "bad", remap("forwards.*" => "*"))]
/// struct Bad {
///     #[clic(default)]
///     forwards: BTreeMap<String, String>,
/// }
/// ```
///
/// Reordered remaps collide at compile time if an expanded static root matches
/// a scalar option:
///
/// ```compile_fail
/// use std::collections::BTreeMap;
/// use clic::Clic;
///
/// #[derive(Default, Clic)]
/// struct Fwd {
///     #[clic(default)]
///     listen: String,
///     #[clic(default)]
///     to: String,
/// }
///
/// #[derive(Clic)]
/// #[clic(name = "bad", remap("forwards.{1}.{2}" => "{2}.{1}"))]
/// struct Bad {
///     #[clic(default)]
///     listen: String,
///     #[clic(default)]
///     forwards: BTreeMap<String, Fwd>,
/// }
/// ```
///
/// Merging into an existing static namespace fails at compile time if an
/// expanded static child collides with an existing field in that namespace:
///
/// ```compile_fail
/// use std::collections::BTreeMap;
/// use clic::Clic;
///
/// #[derive(Default, Clic)]
/// struct Fwd {
///     #[clic(default)]
///     listen: String,
///     #[clic(default)]
///     to: String,
/// }
///
/// #[derive(Default, Clic)]
/// struct Other {
///     #[clic(default)]
///     to: String,
/// }
///
/// #[derive(Clic)]
/// #[clic(name = "bad", remap("forwards.{1}.{2}" => "other.{2}.{1}"))]
/// struct Bad {
///     other: Other,
///     #[clic(default)]
///     forwards: BTreeMap<String, Fwd>,
/// }
/// ```
///
/// A dynamic capture cannot be placed directly under an existing static struct
/// namespace, nor can a remap descend into an existing `BTreeMap`:
///
/// ```compile_fail
/// use std::collections::BTreeMap;
/// use clic::Clic;
///
/// #[derive(Default, Clic)]
/// struct Other {
///     #[clic(default)]
///     host: String,
/// }
///
/// #[derive(Clic)]
/// #[clic(name = "bad", remap("forwards.*" => "other.*"))]
/// struct Bad {
///     other: Other,
///     #[clic(default)]
///     forwards: BTreeMap<String, String>,
/// }
/// ```
///
/// ```compile_fail
/// use std::collections::BTreeMap;
/// use clic::Clic;
///
/// #[derive(Default, Clic)]
/// struct Fwd {
///     #[clic(default)]
///     to: String,
/// }
///
/// #[derive(Clic)]
/// #[clic(name = "bad", remap("forwards.{1}.{2}" => "other.{2}.{1}"))]
/// struct Bad {
///     #[clic(default)]
///     other: BTreeMap<String, String>,
///     #[clic(default)]
///     forwards: BTreeMap<String, Fwd>,
/// }
/// ```
///
/// Hard field-level `no_cli` fields cannot be exposed via `remap(...)`, and
/// overlapping remap prefixes fail at compile time:
///
/// ```compile_fail
/// use clic::Clic;
///
/// #[derive(Default, Clic)]
/// struct Inner {
///     #[clic(no_cli, default)]
///     secret_port: u16,
/// }
///
/// #[derive(Clic)]
/// #[clic(name = "bad", remap("inner.secret_port" => "port"))]
/// struct Bad {
///     inner: Inner,
/// }
/// ```
///
/// ```compile_fail
/// use std::collections::BTreeMap;
/// use clic::Clic;
///
/// #[derive(Default, Clic)]
/// struct Fwd {
///     #[clic(default)]
///     to: String,
/// }
///
/// #[derive(Clic)]
/// #[clic(
///     name = "bad",
///     remap("forwards.web" => "web"),
///     remap("forwards.web.to" => "web.to"),
/// )]
/// struct Bad {
///     #[clic(default)]
///     forwards: BTreeMap<String, Fwd>,
/// }
/// ```
///
/// Nested `#[derive(Clic)]` struct fields cannot carry `#[clic(default)]` or
/// `#[clic(default = ...)]`; defaults belong on the nested struct's own fields
/// (or use `Option<T>` for optional groups with required fields):
///
/// ```compile_fail
/// use clic::Clic;
///
/// #[derive(Default, Clic)]
/// struct Inner {
///     #[clic(default = 8080)]
///     port: u16,
/// }
///
/// #[derive(Clic)]
/// struct Bad {
///     #[clic(default)]
///     inner: Inner,
/// }
/// ```
///
/// ```compile_fail
/// use clic::Clic;
///
/// #[derive(Default, Clic)]
/// struct Inner {
///     #[clic(default = 8080)]
///     port: u16,
/// }
///
/// #[derive(Clic)]
/// struct Bad {
///     #[clic(default = Inner { port: 9000 })]
///     inner: Inner,
/// }
/// ```
///
/// `#[clic(redacted = "")]` is rejected at compile time because an empty
/// redaction placeholder would collide with blank inputs:
///
/// ```compile_fail
/// use clic::Clic;
///
/// #[derive(Clic)]
/// #[clic(redacted = "")]
/// struct Bad {
///     #[clic(default = "ok")]
///     name: String,
/// }
/// ```
///
/// `#[clic(no_negate)]` is only valid on boolean fields:
///
/// ```compile_fail
/// use clic::Clic;
///
/// #[derive(Clic)]
/// struct Bad {
///     #[clic(no_negate, default = "x")]
///     name: String,
/// }
/// ```
///
/// `#[clic(remap(...))]` is only supported on root commands and subcommands,
/// not on nested or flattened structs:
///
/// ```compile_fail
/// use clic::Clic;
///
/// #[derive(Default, Clic)]
/// #[clic(remap("port" => "p"))]
/// struct Inner {
///     #[clic(default = 8080)]
///     port: u16,
/// }
///
/// #[derive(Clic)]
/// struct Bad {
///     inner: Inner,
/// }
/// ```
///
/// A user field cannot collide with the active `<PREFIX>_CONFIG` environment
/// variable unless `meta(config = ...)` renames/disables it or the field
/// disables/renames its env binding:
///
/// ```compile_fail
/// use clic::Clic;
///
/// #[derive(Clic)]
/// #[clic(name = "svc", overrides = "bare")]
/// struct Bad {
///     config: Option<String>,
/// }
/// ```
///
/// `#[clic(from_str)]` and `#[clic(parse = ...)]` are mutually exclusive and
/// cannot be combined with `count`, `flatten`, or `subcommand`:
///
/// ```compile_fail
/// use clic::Clic;
///
/// fn parse_u(s: &str) -> Result<u16, std::num::ParseIntError> { s.parse() }
///
/// #[derive(Clic)]
/// struct Bad {
///     #[clic(from_str, parse = parse_u)]
///     port: u16,
/// }
/// ```
///
/// ```compile_fail
/// use clic::Clic;
///
/// #[derive(Clic)]
/// struct Bad {
///     #[clic(count, from_str)]
///     v: u8,
/// }
/// ```
///
/// ```compile_fail
/// use clic::Clic;
///
/// fn parse_s(s: &str) -> Result<String, std::convert::Infallible> { Ok(s.to_owned()) }
///
/// #[derive(Clic)]
/// struct Bad {
///     #[clic(flatten, parse = parse_s)]
///     v: String,
/// }
/// ```
///
/// Tuple structs must have exactly one inner field (newtype pattern), only
/// support container-level `validate`, and multi-field tuple enum variants
/// cannot be used as `#[clic(subcommand)]`:
///
/// ```compile_fail
/// use clic::Clic;
///
/// #[derive(Clic)]
/// struct Pair(u16, String);
/// ```
///
/// ```compile_fail
/// use clic::Clic;
///
/// #[derive(Clic)]
/// #[clic(name = "bad")]
/// struct BadNewtype(u16);
/// ```
///
/// ```compile_fail
/// use clic::Clic;
///
/// #[derive(Clic)]
/// enum TupleCmd {
///     Interval(u64, String),
/// }
///
/// #[derive(Clic)]
/// #[clic(name = "bad")]
/// struct Bad {
///     #[clic(subcommand)]
///     cmd: TupleCmd,
/// }
///
/// let _ = <Bad as Clic>::SPEC;
/// ```
///
/// Derive-only traits ([`Clic`], [`Flatten`], [`Subcommand`]) are sealed and
/// cannot be hand-implemented outside `#[derive(Clic)]`:
///
/// ```compile_fail
/// use clic::{Flatten, Subcommand};
///
/// struct Manual;
/// impl Flatten for Manual {}
/// ```
///
/// ```compile_fail
/// use clic::Subcommand;
///
/// enum ManualCmd { Run }
/// impl Subcommand for ManualCmd {}
/// ```
///
/// Numeric bound literals with incompatible or overflowing Rust type suffixes
/// are rejected at compile time:
///
/// ```compile_fail
/// use clic::Clic;
///
/// #[derive(Clic)]
/// struct BadNegUnsigned {
///     #[clic(min = -1u8)]
///     n: i16,
/// }
/// ```
///
/// ```compile_fail
/// use clic::Clic;
///
/// #[derive(Clic)]
/// struct BadOverflowSuffix {
///     #[clic(max = 300u8)]
///     n: u16,
/// }
/// ```
#[cfg(feature = "derive")]
pub use clic_derive::Clic;

pub use crate::error::{Error, ErrorKind, Issue, Warning, WarningKind, exit, suggest};
pub use crate::format::{ConfigFormat, FormatRegistry};
pub use crate::packs::{Color, Format, LogLevel, Verbosity};
#[cfg(feature = "interactive")]
pub use crate::prompt::TerminalPrompter;
pub use crate::prompt::{NoPrompt, PromptKind, PromptRequest, Prompter};
pub use crate::run::{Clic, ConfigLayer, ParseOptions, write_outcome, write_outcome_colored};
#[cfg(feature = "serde")]
pub use crate::serde_bridge::Serde;
#[doc(hidden)]
pub use crate::value::{CheckConstraints, CheckUnique, SubcommandField};
pub use crate::value::{Flatten, MapKey, Path, Secret, Subcommand, Value, Written};

/// Result of parsing a command's configuration: the typed value, loaded config
/// files (in load order), and any non-fatal warnings.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parsed<T> {
    /// Materialized command value.
    pub value: T,
    /// Configuration file paths loaded in precedence order (lowest to highest).
    pub files: Vec<PathBuf>,
    /// Non-fatal warnings emitted during parsing.
    pub warnings: Vec<Warning>,
}

impl<T> Parsed<T> {
    /// Transforms the parsed value while preserving loaded files and warnings.
    pub fn map<U>(self, f: impl FnOnce(T) -> U) -> Parsed<U> {
        Parsed {
            value: f(self.value),
            files: self.files,
            warnings: self.warnings,
        }
    }
}

/// Pure parsing outcome returned by non-exiting entrypoints (`parse_from`,
/// `parse_with`, `try_parse`, `try_parse_with`).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome<T> {
    /// Parsing succeeded and the application should run with this value.
    Run(Parsed<T>),
    /// A built-in meta-action (`--help`, `--version`, `--print-config`,
    /// `--print-default-config`, `--completions`) produced output and should
    /// exit with `code`.
    #[non_exhaustive]
    Exit {
        /// Rendered text to write to `stdout`.
        stdout: String,
        /// Process exit code (`0` on success).
        code: u8,
    },
}

impl<T> Outcome<T> {
    /// Transforms the value inside [`Outcome::Run`] while leaving
    /// [`Outcome::Exit`] untouched.
    pub fn map<U>(self, f: impl FnOnce(T) -> U) -> Outcome<U> {
        match self {
            Self::Run(parsed) => Outcome::Run(parsed.map(f)),
            Self::Exit { stdout, code } => Outcome::Exit { stdout, code },
        }
    }
}

/// Renders detailed `--help` output for command `T` at root scope.
pub fn render_help<T: Clic>() -> String {
    crate::render::render_help(&T::SPEC, &[])
}

/// Renders detailed `--help` output for command `T` at a nested subcommand path
/// (such as `&["db", "migrate"]`).
pub fn render_help_for<T: Clic>(subcommand_path: &[&str]) -> String {
    let owned: Vec<String> = subcommand_path.iter().map(|s| (*s).to_owned()).collect();
    crate::render::render_help(&T::SPEC, &owned)
}

/// Renders `--version` output for command `T`.
pub fn render_version<T: Clic>() -> String {
    crate::render::render_version(&T::SPEC)
}

/// Renders a shell completion script (`"bash"`, `"zsh"`, or `"fish"`) for
/// command `T`.
pub fn render_completions<T: Clic>(shell: &str) -> Result<String, Error> {
    crate::render::render_completions(&T::SPEC, shell)
}

/// Renders a generated default configuration template for command `T` in the
/// requested format (`None` / `Some("toml")`, `Some("json")`, or `Some("yaml")`
/// when the `yaml` feature is enabled).
pub fn render_default_config<T: Clic>(format: Option<&str>) -> Result<String, Error> {
    crate::render::render_print_default_config(&T::SPEC, format)
}

/// Renders a JSON Schema Draft 2020-12 document describing configuration files
/// for command `T`.
pub fn render_schema<T: Clic>() -> String {
    crate::render::render_schema(&T::SPEC)
}

/// Orders entries from a `BTreeMap` according to an optional list of names.
/// Entries not named in `order` are omitted.
///
/// Without `order`, maps of zero or one entry succeed and maps with multiple
/// entries return [`ErrorKind::Order`].
///
/// ```rust
/// use std::collections::BTreeMap;
///
/// let routes: BTreeMap<String, &str> =
///     [("web".into(), ":80"), ("api".into(), ":8080"), ("admin".into(), ":9090")].into();
///
/// // Select and order specific keys; unlisted keys are omitted.
/// let active = clic::ordered(routes, Some(vec!["api".into(), "web".into()])).unwrap();
/// assert_eq!(active, [":8080", ":80"]);
/// ```
pub fn ordered<T>(
    mut named: BTreeMap<String, T>,
    order: Option<Vec<String>>,
) -> Result<Vec<T>, Error> {
    let Some(order) = order else {
        if named.len() > 1 {
            let names: Vec<&str> = named.keys().map(String::as_str).collect();
            let names = names.join("`, `");
            return Err(Error::new(
                ErrorKind::Order,
                format!("`{names}` are several, and nothing says their order"),
            ));
        }
        return Ok(named.into_values().collect());
    };
    let mut things = Vec::with_capacity(order.len());
    for (place, name) in order.iter().enumerate() {
        match named.remove(name) {
            Some(thing) => things.push(thing),
            None if order[..place].contains(name) => {
                return Err(Error::new(
                    ErrorKind::Order,
                    format!("`{name}` is in the order twice"),
                ));
            }
            None => {
                return Err(Error::new(
                    ErrorKind::Order,
                    format!("`{name}` is in the order, and nothing has that name"),
                ));
            }
        }
    }
    Ok(things)
}
