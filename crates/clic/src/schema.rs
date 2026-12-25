//! Runtime CLI and configuration schema descriptors shared by the CLI parser,
//! environment mapper, discovery engine, interactive prompter, help/template
//! renderer, and shell completion generator.

use std::collections::BTreeSet;

use crate::error::{Error, ErrorKind, Issue};
use crate::remap::{
    CanonPath, ConstCheckCtx, ScopeChain, const_check_scope_remaps, is_canon_excluded,
    validate_scope_remaps,
};
use crate::tree::SourceKind;

/// Environment variable prefix configuration for a root command.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnvPrefix {
    /// Derive the prefix from the command name in `SCREAMING_SNAKE_CASE`.
    Auto,
    /// Use an explicit prefix string (such as `"MYAPP"`).
    Custom(&'static str),
    /// Disable automatic environment variable binding for the command.
    Disabled,
}

impl EnvPrefix {
    /// Resolves the effective uppercase prefix for `command_name`, or `None` if
    /// environment variable binding is disabled.
    pub fn resolve(self, command_name: &str) -> Option<String> {
        match self {
            Self::Auto => {
                let prefix: String = command_name
                    .chars()
                    .map(|c| match c {
                        '-' => '_',
                        other => other.to_ascii_uppercase(),
                    })
                    .collect();
                (!prefix.is_empty()).then_some(prefix)
            }
            Self::Custom(prefix) => {
                let trimmed = prefix.trim_end_matches('_');
                (!trimmed.is_empty()).then(|| trimmed.to_owned())
            }
            Self::Disabled => None,
        }
    }
}

/// Opt-in config file auto-discovery layers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Discover {
    /// `/etc/<name>/config.<ext>` and `$XDG_CONFIG_DIRS/<name>/config.<ext>`.
    pub system: bool,
    /// `$XDG_CONFIG_HOME/<name>/config.<ext>` (fallback `~/.config/<name>/config.<ext>`)
    pub user: bool,
    /// Ancestor directories down to cwd, stopping at filesystem (`st_dev`),
    /// owner (`st_uid`), or configured `stop_at` marker boundaries.
    pub walk_up: bool,
    /// `./<config_stem>.<ext>` in the working directory.
    pub local: bool,
    /// Optional boundary file/directory names (such as `&[".git"]`) where
    /// `walk_up` stops after including the directory containing a marker.
    pub stop_at: &'static [&'static str],
}

impl Discover {
    /// Disables all implicit discovery (explicit `--config` only).
    pub const NONE: Self = Self {
        system: false,
        user: false,
        walk_up: false,
        local: false,
        stop_at: &[],
    };

    /// Whether any discovery layer is enabled.
    pub const fn any(&self) -> bool {
        self.system || self.user || self.walk_up || self.local
    }
}

/// Syntax used to pass user field assignments on the CLI.
#[non_exhaustive]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum OverrideSyntax {
    /// Standard POSIX flags (`--port 8080`, `-p 8080`, `--routes.web.tls=true`).
    #[default]
    Flag,
    /// Bare `key=value` / `section.key=value` assignments for user fields;
    /// `--...` flags are reserved exclusively for built-in meta-flags.
    Bare,
    /// Accepts both POSIX `--flag` syntax and bare `key=value` / `section.key=value`
    /// overrides.
    Both,
}

impl OverrideSyntax {
    /// Whether user fields are exposed as POSIX `--long` / `-short` CLI flags.
    pub const fn accepts_flags(self) -> bool {
        !matches!(self, Self::Bare)
    }

    /// Whether user fields may be assigned via bare `key=value` / `a.b=value`.
    pub const fn accepts_bare(self) -> bool {
        !matches!(self, Self::Flag)
    }
}

/// Resolved built-in CLI meta-flag names and short-flag switches.
///
/// Every long flag is stored without leading `--` (`None` disables that
/// built-in). Configured on `#[derive(Clic)]` structs via `#[clic(meta(...))]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MetaConfig {
    /// Long flag name for printing help (defaults to `"help"`).
    pub help: &'static str,
    /// Whether `-h` is bound alongside `help`.
    pub short_help: bool,
    /// Long flag name for printing version when `CommandSpec::version` is set
    /// (defaults to `"version"`).
    pub version: &'static str,
    /// Whether `-V` is bound alongside `version`.
    pub short_version: bool,
    /// Long flag name for explicit config files (`Some("config")` by default;
    /// `None` disables `--config`, `-c`, and `<PREFIX>_CONFIG`).
    pub config: Option<&'static str>,
    /// Whether `-c` is bound alongside `config`.
    pub short_config: bool,
    /// Long flag name for disabling config auto-discovery (`Some("no-config")`
    /// by default; active only when `CommandSpec::discover.any()` is true).
    pub no_config: Option<&'static str>,
    /// Long flag name for removing inherited keys (`Some("unset")` by default).
    pub unset: Option<&'static str>,
    /// Long flag name for forcing interactive prompting (`Some("interactive")`
    /// when the `interactive` feature is enabled).
    pub interactive: Option<&'static str>,
    /// Long flag name for disabling interactive prompting
    /// (`Some("no-interactive")` when the `interactive` feature is enabled).
    pub no_interactive: Option<&'static str>,
    /// Long flag name for printing effective configuration
    /// (`Some("print-config")` by default).
    pub print_config: Option<&'static str>,
    /// Long flag name for printing only non-default effective configuration
    /// keys (`Some("print-config-diff")` by default).
    pub print_config_diff: Option<&'static str>,
    /// Long flag name for printing generated default templates
    /// (`Some("print-default-config")` by default).
    pub print_default_config: Option<&'static str>,
    /// Long flag name for printing the JSON Schema Draft 2020-12 document
    /// (`Some("print-schema")` by default).
    pub print_schema: Option<&'static str>,
    /// Long flag name for shell completion generation (`Some("completions")`
    /// when the `completions` feature is enabled).
    pub completions: Option<&'static str>,
    /// Built-in `help [subcommand...]` verb name active in scopes with
    /// subcommands (`Some("help")` by default; `None` disables it).
    pub help_subcommand: Option<&'static str>,
}

impl MetaConfig {
    /// Standard default built-in flags (unprefixed; `completions`,
    /// `interactive`, and `no_interactive` track their Cargo features).
    pub const DEFAULT: Self = Self {
        help: "help",
        short_help: true,
        version: "version",
        short_version: true,
        config: Some("config"),
        short_config: true,
        no_config: Some("no-config"),
        unset: Some("unset"),
        interactive: if cfg!(feature = "interactive") {
            Some("interactive")
        } else {
            None
        },
        no_interactive: if cfg!(feature = "interactive") {
            Some("no-interactive")
        } else {
            None
        },
        print_config: Some("print-config"),
        print_config_diff: Some("print-config-diff"),
        print_default_config: Some("print-default-config"),
        print_schema: Some("print-schema"),
        completions: if cfg!(feature = "completions") {
            Some("completions")
        } else {
            None
        },
        help_subcommand: Some("help"),
    };

    /// Preset namespacing `clic`-specific built-in flags under `--clic-*` while
    /// keeping universal `--help`, `--version`, and `--config` unprefixed.
    pub const CLIC_PREFIXED: Self = Self {
        no_config: Some("clic-no-config"),
        unset: Some("clic-unset"),
        interactive: if cfg!(feature = "interactive") {
            Some("clic-interactive")
        } else {
            None
        },
        no_interactive: if cfg!(feature = "interactive") {
            Some("clic-no-interactive")
        } else {
            None
        },
        print_config: Some("clic-print-config"),
        print_config_diff: Some("clic-print-config-diff"),
        print_default_config: Some("clic-print-default-config"),
        print_schema: Some("clic-print-schema"),
        completions: if cfg!(feature = "completions") {
            Some("clic-completions")
        } else {
            None
        },
        ..Self::DEFAULT
    };

    /// `const`-compatible check for whether `flag` (without leading `--`)
    /// matches any active built-in long flag.
    pub const fn has_builtin_long(
        &self,
        has_version: bool,
        has_discover: bool,
        flag: &str,
    ) -> bool {
        if str_eq(flag, self.help) {
            return true;
        }
        if has_version && str_eq(flag, self.version) {
            return true;
        }
        if let Some(cfg) = self.config
            && str_eq(flag, cfg)
        {
            return true;
        }
        if has_discover
            && let Some(no_cfg) = self.no_config
            && str_eq(flag, no_cfg)
        {
            return true;
        }
        if let Some(unset) = self.unset
            && str_eq(flag, unset)
        {
            return true;
        }
        if let Some(int) = self.interactive
            && str_eq(flag, int)
        {
            return true;
        }
        if let Some(no_int) = self.no_interactive
            && str_eq(flag, no_int)
        {
            return true;
        }
        if let Some(pc) = self.print_config
            && str_eq(flag, pc)
        {
            return true;
        }
        if let Some(pcd) = self.print_config_diff
            && str_eq(flag, pcd)
        {
            return true;
        }
        if let Some(pdc) = self.print_default_config
            && str_eq(flag, pdc)
        {
            return true;
        }
        if let Some(ps) = self.print_schema
            && str_eq(flag, ps)
        {
            return true;
        }
        if let Some(comp) = self.completions
            && str_eq(flag, comp)
        {
            return true;
        }
        false
    }

    /// `const`-compatible check for whether `short` matches any active built-in
    /// short flag.
    pub const fn has_builtin_short(&self, has_version: bool, short: char) -> bool {
        if self.short_help && short == 'h' {
            return true;
        }
        if has_version && self.short_version && short == 'V' {
            return true;
        }
        if self.config.is_some() && self.short_config && short == 'c' {
            return true;
        }
        false
    }

    /// All active built-in long flag names (without leading `--`).
    pub fn active_long_flags(&self, has_version: bool, has_discover: bool) -> Vec<&'static str> {
        let mut flags = vec![self.help];
        if has_version {
            flags.push(self.version);
        }
        if let Some(config) = self.config {
            flags.push(config);
        }
        if has_discover && let Some(no_cfg) = self.no_config {
            flags.push(no_cfg);
        }
        if let Some(unset) = self.unset {
            flags.push(unset);
        }
        if let Some(int) = self.interactive {
            flags.push(int);
        }
        if let Some(no_int) = self.no_interactive {
            flags.push(no_int);
        }
        if let Some(pc) = self.print_config {
            flags.push(pc);
        }
        if let Some(pcd) = self.print_config_diff {
            flags.push(pcd);
        }
        if let Some(pdc) = self.print_default_config {
            flags.push(pdc);
        }
        if let Some(ps) = self.print_schema {
            flags.push(ps);
        }
        if let Some(comp) = self.completions {
            flags.push(comp);
        }
        flags
    }

    /// All active built-in short flag characters.
    pub fn active_short_flags(&self, has_version: bool) -> Vec<char> {
        let mut shorts = Vec::new();
        if self.short_help {
            shorts.push('h');
        }
        if has_version && self.short_version {
            shorts.push('V');
        }
        if self.config.is_some() && self.short_config {
            shorts.push('c');
        }
        shorts
    }
}

impl Default for MetaConfig {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// One segment in a CLI argument remap's canonical source path or alias pattern.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemapSegment {
    /// Fixed literal path segment (such as `"serve"`, `"forwards"`, `"web"`, `"to"`).
    Literal(&'static str),
    /// Positional capture placeholder (`1`-based: `{1}`, `{2}`, ..., or `*` shorthand).
    Capture(u8),
}

/// CLI argument remapping rule declared on a command or subcommand scope.
///
/// Maps `from` (a canonical dotted path pattern relative to the declaring scope)
/// to `to` (the CLI alias pattern). Static captures (on structs, subcommands, or
/// enums) expand at compile time; dynamic captures (on `BTreeMap` keys) must
/// sit under a static parent namespace so all collisions are verified statically.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RemapSpec {
    /// Canonical target path segments relative to the declaring scope.
    pub from: &'static [RemapSegment],
    /// Remapped CLI alias segments.
    pub to: &'static [RemapSegment],
    /// Optional single-character short flag (concrete single-segment leaves only).
    pub short: Option<char>,
    /// When `true`, the original canonical CLI path matched by `from` is rejected
    /// on the CLI in favor of `to`.
    pub exclusive: bool,
    /// When `true`, this remap is accepted on the CLI but omitted from `--help`,
    /// shell completions, and typo suggestions.
    pub hidden: bool,
    /// Optional deprecation notice (`Some("")` for a bare deprecation without
    /// a custom replacement note).
    pub deprecated: Option<&'static str>,
}

impl RemapSpec {
    /// Blank placeholder used by `#[derive(Clic)]` when concatenating remap
    /// slices in a `const` array.
    #[doc(hidden)]
    pub const PLACEHOLDER: Self = Self {
        from: &[],
        to: &[],
        short: None,
        exclusive: false,
        hidden: false,
        deprecated: None,
    };
}

pub use crate::remap_pattern::{MAX_REMAP_CAPTURES, MAX_REMAP_SEGS};

/// Default placeholder string used when redacting [`crate::Secret`] values in
/// `--print-config`, `--print-default-config`, and `--help`, and rejected if
/// loaded back into a secret field.
pub const DEFAULT_REDACTED: &str = "<redacted>";

/// Complete specification of a root CLI command.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CommandSpec {
    pub name: &'static str,
    pub version: Option<&'static str>,
    pub about: &'static str,
    /// Optional text displayed before the command header in `--help`.
    pub before_help: &'static str,
    /// Optional text displayed after built-in options in `--help`.
    pub after_help: &'static str,
    pub env_prefix: EnvPrefix,
    pub strict_env: bool,
    pub discover: Discover,
    /// Filename stems searched by `walk_up` and `local` discovery.
    /// Empty defaults to `&[self.name]`.
    pub config_names: &'static [&'static str],
    pub interactive: bool,
    pub overrides: OverrideSyntax,
    pub meta: MetaConfig,
    /// Placeholder string used for redacted secrets in generated output and
    /// rejected if loaded back into a secret field.
    pub redacted: &'static str,
    /// When `true`, user CLI arguments are disabled by default unless opted back
    /// in per field (`#[clic(cli)]`, `#[clic(cli_only)]`, `#[clic(allow_cli)]`)
    /// or exposed via a remap.
    pub no_cli: bool,
    /// When `true`, config files are disabled by default unless opted back in
    /// per field (`#[clic(config)]`, `#[clic(config_only)]`). When no field in
    /// the command tree accepts config files, config-file meta-flags and
    /// `<PREFIX>_CONFIG` are disabled automatically.
    pub no_config: bool,
    /// When `true`, automatic `<PREFIX>_*` environment binding is disabled by
    /// default unless opted back in per field (`#[clic(env)]`,
    /// `#[clic(env_only)]`, or explicit `#[clic(env = "VAR")]`).
    pub no_env: bool,
    /// CLI argument remapping rules active at root scope.
    pub remaps: &'static [RemapSpec],
    pub fields: &'static [FieldSpec],
    pub subcommands: &'static [SubcommandSpec],
    pub subcommand_required: bool,
}

impl CommandSpec {
    /// Primary filename stem used when searching for local config files.
    pub const fn config_stem(&self) -> &'static str {
        if self.config_names.is_empty() {
            self.name
        } else {
            self.config_names[0]
        }
    }

    /// All filename stems searched by `walk_up` and `local` discovery.
    pub const fn config_stems(&self) -> &[&'static str] {
        if self.config_names.is_empty() {
            core::slice::from_ref(&self.name)
        } else {
            self.config_names
        }
    }

    /// Whether any field in this command (root, nested structs, or subcommands)
    /// accepts config file values.
    pub const fn accepts_config(&self) -> bool {
        if !self.no_config {
            return true;
        }
        scope_accepts_config(self.fields, self.subcommands, true)
    }

    /// Whether any field in this command (root, nested types, or subcommands)
    /// holds a [`Secret`](crate::Secret).
    pub const fn has_secrets(&self) -> bool {
        scope_has_secrets(self.fields, self.subcommands)
    }

    /// Whether root-level automatic environment binding defaults to disabled.
    pub const fn root_no_env(&self) -> bool {
        self.no_env || matches!(self.env_prefix, EnvPrefix::Disabled)
    }

    /// Whether any field in this command opts into automatic `<PREFIX>_*`
    /// environment binding under a `no_env` scope.
    pub const fn has_default_env_opt_in(&self) -> bool {
        scope_has_default_env_opt_in(self.fields, self.subcommands)
    }

    /// Resolves the `<PREFIX>` used for automatic environment variable binding,
    /// returning `None` when `no_env` is active and no field opts into default
    /// prefixed env vars.
    pub fn resolve_active_env_prefix(&self) -> Option<String> {
        if !self.root_no_env() {
            return self.env_prefix.resolve(self.name);
        }
        if !self.has_default_env_opt_in() {
            return None;
        }
        match self.env_prefix {
            EnvPrefix::Custom(p) => EnvPrefix::Custom(p).resolve(self.name),
            EnvPrefix::Auto | EnvPrefix::Disabled => EnvPrefix::Auto.resolve(self.name),
        }
    }

    /// Resolves the built-in config-file list environment variable name (such
    /// as `<PREFIX>_CONFIG`, or `<PREFIX>_<CFG>` when `meta(config = "...")`
    /// renames `--config`), returning `None` when automatic env binding or
    /// `--config` is disabled.
    pub fn config_env_var(&self) -> Option<String> {
        if self.root_no_env() {
            return None;
        }
        let cfg_flag = self.meta.config?;
        let prefix = self.resolve_active_env_prefix()?;
        let suffix: String = cfg_flag
            .chars()
            .map(|c| match c {
                '-' => '_',
                other => other.to_ascii_uppercase(),
            })
            .collect();
        (!suffix.is_empty()).then(|| format!("{prefix}_{suffix}"))
    }
}

/// Whether `field` or any descendant inside its type accepts config file values
/// under `scope_no_config`.
#[doc(hidden)]
pub const fn field_accepts_config(field: &FieldSpec, scope_no_config: bool) -> bool {
    if !field.source.allows(SourceKind::File) {
        return false;
    }
    if field.allows_config_in(scope_no_config) {
        return true;
    }
    type_has_config_opt_in(&field.type_spec)
}

/// Whether any descendant field inside `ty` explicitly opts into config files.
#[doc(hidden)]
pub const fn type_has_config_opt_in(ty: &TypeSpec) -> bool {
    match ty {
        TypeSpec::Optional(inner)
        | TypeSpec::Secret(inner)
        | TypeSpec::List(inner)
        | TypeSpec::Map(inner) => type_has_config_opt_in(inner),
        TypeSpec::Tuple(elems) => {
            let mut i = 0;
            while i < elems.len() {
                if type_has_config_opt_in(&elems[i]) {
                    return true;
                }
                i += 1;
            }
            false
        }
        TypeSpec::Struct(fields) => {
            let mut i = 0;
            while i < fields.len() {
                let f = &fields[i];
                if f.source.allows(SourceKind::File)
                    && (f.opt_in_config || type_has_config_opt_in(&f.type_spec))
                {
                    return true;
                }
                i += 1;
            }
            false
        }
        TypeSpec::Enum(variants) => {
            let mut i = 0;
            while i < variants.len() {
                if let Some(payload) = variants[i].payload
                    && type_has_config_opt_in(payload)
                {
                    return true;
                }
                i += 1;
            }
            false
        }
        _ => false,
    }
}

/// Whether any descendant field inside `ty` explicitly opts into CLI exposure.
pub(crate) const fn type_has_cli_opt_in(ty: &TypeSpec) -> bool {
    match ty {
        TypeSpec::Optional(inner)
        | TypeSpec::Secret(inner)
        | TypeSpec::List(inner)
        | TypeSpec::Map(inner) => type_has_cli_opt_in(inner),
        TypeSpec::Tuple(elems) => {
            let mut i = 0;
            while i < elems.len() {
                if type_has_cli_opt_in(&elems[i]) {
                    return true;
                }
                i += 1;
            }
            false
        }
        TypeSpec::Struct(fields) => {
            let mut i = 0;
            while i < fields.len() {
                let f = &fields[i];
                if f.source.allows(SourceKind::Cli)
                    && (f.opt_in_cli || type_has_cli_opt_in(&f.type_spec))
                {
                    return true;
                }
                i += 1;
            }
            false
        }
        TypeSpec::Enum(variants) => {
            let mut i = 0;
            while i < variants.len() {
                if let Some(payload) = variants[i].payload
                    && type_has_cli_opt_in(payload)
                {
                    return true;
                }
                i += 1;
            }
            false
        }
        _ => false,
    }
}

const fn type_has_default_env_opt_in(ty: &TypeSpec) -> bool {
    match ty {
        TypeSpec::Optional(inner)
        | TypeSpec::Secret(inner)
        | TypeSpec::List(inner)
        | TypeSpec::Map(inner) => type_has_default_env_opt_in(inner),
        TypeSpec::Tuple(elems) => {
            let mut i = 0;
            while i < elems.len() {
                if type_has_default_env_opt_in(&elems[i]) {
                    return true;
                }
                i += 1;
            }
            false
        }
        TypeSpec::Struct(fields) => {
            let mut i = 0;
            while i < fields.len() {
                let f = &fields[i];
                if matches!(f.env, EnvBinding::Default)
                    && f.source.allows(SourceKind::Env)
                    && (f.opt_in_env || type_has_default_env_opt_in(&f.type_spec))
                {
                    return true;
                }
                i += 1;
            }
            false
        }
        TypeSpec::Enum(variants) => {
            let mut i = 0;
            while i < variants.len() {
                if let Some(payload) = variants[i].payload
                    && type_has_default_env_opt_in(payload)
                {
                    return true;
                }
                i += 1;
            }
            false
        }
        _ => false,
    }
}

const fn scope_has_default_env_opt_in(
    fields: &[FieldSpec],
    subcommands: &[SubcommandSpec],
) -> bool {
    let mut i = 0;
    while i < fields.len() {
        let f = &fields[i];
        if matches!(f.env, EnvBinding::Default)
            && f.source.allows(SourceKind::Env)
            && (f.opt_in_env || type_has_default_env_opt_in(&f.type_spec))
        {
            return true;
        }
        i += 1;
    }
    let mut s = 0;
    while s < subcommands.len() {
        let sub = &subcommands[s];
        if scope_has_default_env_opt_in(sub.fields, sub.subcommands) {
            return true;
        }
        s += 1;
    }
    false
}

const fn scope_accepts_config(
    fields: &[FieldSpec],
    subcommands: &[SubcommandSpec],
    scope_no_config: bool,
) -> bool {
    let mut i = 0;
    while i < fields.len() {
        if field_accepts_config(&fields[i], scope_no_config) {
            return true;
        }
        i += 1;
    }
    let mut s = 0;
    while s < subcommands.len() {
        let sub = &subcommands[s];
        if scope_accepts_config(
            sub.fields,
            sub.subcommands,
            scope_no_config || sub.no_config,
        ) {
            return true;
        }
        s += 1;
    }
    false
}

/// Applies command-level `no_config` meta-flag finalization before validation.
///
/// When `spec.no_config` is `true` and no field in the command tree opts into
/// config files, `-c`/`--config`, `--no-config`, `<PREFIX>_CONFIG`,
/// `--print-config`, `--print-config-diff`, `--print-default-config`, and
/// `--print-schema` are disabled automatically (freeing `-c`/`--config` for
/// user fields).
#[doc(hidden)]
pub const fn finalize_spec(mut spec: CommandSpec) -> CommandSpec {
    if spec.no_config && !spec.accepts_config() {
        spec.meta.config = None;
        spec.meta.no_config = None;
        spec.meta.print_config = None;
        spec.meta.print_config_diff = None;
        spec.meta.print_default_config = None;
        spec.meta.print_schema = None;
    }
    spec
}

/// Specification of a subcommand in a command tree.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SubcommandSpec {
    /// Kebab-case name used on the CLI (such as `"db-migrate"`); empty for
    /// catch-all external subcommands (`is_external == true`).
    pub name: &'static str,
    /// Visible CLI aliases advertised in `--help` and shell completions.
    pub aliases: &'static [&'static str],
    /// Hidden CLI aliases accepted on the CLI but omitted from `--help`,
    /// completions, and typo suggestions.
    pub hidden_aliases: &'static [&'static str],
    /// Snake_case section name used in config files and env vars (such as `"db_migrate"`).
    pub config_key: &'static str,
    pub about: &'static str,
    /// Optional text displayed before the subcommand header in `--help`.
    pub before_help: &'static str,
    /// Optional text displayed after built-in options in `--help`.
    pub after_help: &'static str,
    /// When `true`, the subcommand is accepted on the CLI but omitted from
    /// `--help`, shell completions, and typo suggestions.
    pub hidden: bool,
    pub deprecated: Option<&'static str>,
    /// Whether omitting the subcommand on CLI selects this variant by default.
    pub is_default: bool,
    /// Whether unrecognized subcommand tokens and all remaining CLI arguments
    /// are captured verbatim into this variant's `"args"` field.
    pub is_external: bool,
    pub no_cli: bool,
    pub no_config: bool,
    pub no_env: bool,
    pub remaps: &'static [RemapSpec],
    pub fields: &'static [FieldSpec],
    pub subcommands: &'static [SubcommandSpec],
    pub subcommand_required: bool,
}

impl SubcommandSpec {
    /// Whether `token` matches this subcommand's canonical CLI name or any
    /// visible/hidden alias.
    pub fn matches_cli(&self, token: &str) -> bool {
        if self.is_external {
            return false;
        }
        self.name == token || self.aliases.contains(&token) || self.hidden_aliases.contains(&token)
    }
}

/// How a field binds to environment variables.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnvBinding {
    /// Derived automatically from `<PREFIX>_<PATH>`.
    Default,
    /// Explicit environment variable name.
    Custom(&'static str),
    /// Ordered fallback list of explicit environment variable names (first set wins).
    CustomList(&'static [&'static str]),
    /// Never populated from environment variables.
    Disabled,
}

impl EnvBinding {
    /// Returns all explicit environment variable names bound to this field in
    /// priority order (empty for `Default` and `Disabled`).
    pub const fn custom_names(&self) -> &[&'static str] {
        match self {
            Self::Custom(var) => core::slice::from_ref(var),
            Self::CustomList(vars) => vars,
            Self::Default | Self::Disabled => &[],
        }
    }
}

/// Restricts which input layers may supply a field.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceRule {
    Any,
    CliOnly,
    ConfigOnly,
    EnvOnly,
    NoCli,
    NoEnv,
    NoConfig,
    /// Arbitrary per-layer allow mask for combining multiple restrictions
    /// (such as `no_cli` + `no_config` or `no_cli` + `no_env`).
    Custom {
        cli: bool,
        config: bool,
        env: bool,
        prompt: bool,
    },
}

impl SourceRule {
    /// Builds a [`SourceRule`] from individual layer allow flags, canonicalizing
    /// to named variants when applicable.
    pub const fn from_flags(cli: bool, config: bool, env: bool, prompt: bool) -> Self {
        match (cli, config, env, prompt) {
            (true, true, true, true) => Self::Any,
            (true, false, false, false) => Self::CliOnly,
            (false, true, false, false) => Self::ConfigOnly,
            (false, false, true, false) => Self::EnvOnly,
            (false, true, true, true) => Self::NoCli,
            (true, true, false, true) => Self::NoEnv,
            (true, false, true, true) => Self::NoConfig,
            _ => Self::Custom {
                cli,
                config,
                env,
                prompt,
            },
        }
    }

    /// Returns `(cli, config, env, prompt)` layer allow flags.
    pub const fn flags(self) -> (bool, bool, bool, bool) {
        match self {
            Self::Any => (true, true, true, true),
            Self::CliOnly => (true, false, false, false),
            Self::ConfigOnly => (false, true, false, false),
            Self::EnvOnly => (false, false, true, false),
            Self::NoCli => (false, true, true, true),
            Self::NoEnv => (true, true, false, true),
            Self::NoConfig => (true, false, true, true),
            Self::Custom {
                cli,
                config,
                env,
                prompt,
            } => (cli, config, env, prompt),
        }
    }

    /// Intersects two source rules, keeping only layers allowed by both.
    pub const fn intersect(self, other: Self) -> Self {
        let (c1, f1, e1, p1) = self.flags();
        let (c2, f2, e2, p2) = other.flags();
        Self::from_flags(c1 && c2, f1 && f2, e1 && e2, p1 && p2)
    }

    /// Whether `source` is permitted by this rule.
    pub const fn allows(self, source: SourceKind) -> bool {
        let (cli, config, env, prompt) = self.flags();
        match source {
            SourceKind::Default => true,
            SourceKind::Cli => cli,
            SourceKind::File => config,
            SourceKind::Env => env,
            SourceKind::Prompt => prompt,
        }
    }

    /// Human-readable description of what this rule requires.
    pub const fn requirement(self) -> &'static str {
        match self.flags() {
            (true, true, true, true) => "any source",
            (true, false, false, false) => "a CLI argument only",
            (false, true, false, false) => "a config file only",
            (false, false, true, false) => "an environment variable only",
            (false, false, false, true) => "an interactive prompt only",
            (false, true, true, true) => "a config file or environment variable (not CLI)",
            (true, true, false, true) => "a config file or CLI argument (not environment)",
            (true, false, true, true) => {
                "an environment variable or CLI argument (not config file)"
            }
            (true, true, true, false) => {
                "a config file, environment variable, or CLI argument (not prompt)"
            }
            (true, true, false, false) => "a config file or CLI argument",
            (true, false, true, false) => "an environment variable or CLI argument",
            (true, false, false, true) => "a CLI argument or interactive prompt",
            (false, true, true, false) => "a config file or environment variable",
            (false, true, false, true) => "a config file or interactive prompt",
            (false, false, true, true) => "an environment variable or interactive prompt",
            (false, false, false, false) => {
                "the schema default only (all external sources are disabled)"
            }
        }
    }
}

/// Per-field interactive prompting policy.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptMode {
    /// Follow the command's interactive policy.
    Inherit,
    /// Prompt when missing (even if root `interactive` is off), with an
    /// optional custom prompt label.
    Always(Option<&'static str>),
    /// Never prompt for this field, even under `--interactive`.
    Never,
}

/// Declarative validation constraint attached to a field.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Constraint {
    MinI128(i128),
    MaxI128(i128),
    MinU128(u128),
    MaxU128(u128),
    GtI128(i128),
    LtI128(i128),
    GtU128(u128),
    LtU128(u128),
    MinF64(f64),
    MaxF64(f64),
    GtF64(f64),
    LtF64(f64),
    NonEmpty,
    MinLen(usize),
    MaxLen(usize),
    Unique,
}

/// Description of one enum variant in a value enum.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VariantSpec {
    pub name: &'static str,
    pub doc: &'static str,
    pub payload: Option<&'static TypeSpec>,
    pub deprecated: Option<&'static str>,
}

/// Structural shape of a field's type for help, template, completion, and
/// prompt generation.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TypeSpec {
    Bool,
    Integer(&'static str),
    Float(&'static str),
    Char,
    String,
    Path,
    Written,
    Optional(&'static TypeSpec),
    Secret(&'static TypeSpec),
    List(&'static TypeSpec),
    Map(&'static TypeSpec),
    Tuple(&'static [TypeSpec]),
    Enum(&'static [VariantSpec]),
    Struct(&'static [FieldSpec]),
    Custom(&'static str),
}

impl TypeSpec {
    /// Short type label shown in `--help` and templates.
    pub const fn label(&self) -> &'static str {
        match self {
            Self::Bool => "bool",
            Self::Integer(name) | Self::Float(name) | Self::Custom(name) => name,
            Self::Char => "char",
            Self::String => "string",
            Self::Path | Self::Written => "path",
            Self::Optional(inner) => inner.label(),
            Self::Secret(_) => "secret",
            Self::List(_) => "list",
            Self::Map(_) => "map",
            Self::Tuple(_) => "tuple",
            Self::Enum(_) => "enum",
            Self::Struct(_) => "table",
        }
    }

    /// Strips any outer [`TypeSpec::Secret`] wrappers.
    pub const fn unwrap_secret(&self) -> &Self {
        let mut cur = self;
        while let Self::Secret(inner) = cur {
            cur = inner;
        }
        cur
    }

    /// Strips any outer [`TypeSpec::Optional`] and [`TypeSpec::Secret`] wrappers.
    pub const fn unwrap_wrappers(&self) -> &Self {
        let mut cur = self;
        loop {
            match cur {
                Self::Optional(inner) | Self::Secret(inner) => cur = inner,
                _ => return cur,
            }
        }
    }

    /// Enum variants directly represented by this type or by elements of a
    /// list of enums (`Vec<E>`, `Option<Vec<E>>`, `Secret<E>`, etc.).
    pub const fn enum_variants(&self) -> Option<&'static [VariantSpec]> {
        match self.unwrap_wrappers() {
            Self::Enum(variants) => Some(variants),
            Self::List(elem) => match elem.unwrap_wrappers() {
                Self::Enum(variants) => Some(variants),
                _ => None,
            },
            _ => None,
        }
    }

    /// Whether the outermost type is [`TypeSpec::Optional`].
    pub const fn is_optional(&self) -> bool {
        matches!(self, Self::Optional(_))
    }

    /// Whether this type is a boolean flag (accepts `--flag` / `--no-flag`).
    pub const fn is_bool(&self) -> bool {
        matches!(self.unwrap_wrappers(), Self::Bool)
    }

    /// Whether this type is a list (`Vec<T>` or `Option<Vec<T>>`).
    pub const fn is_list(&self) -> bool {
        matches!(self.unwrap_wrappers(), Self::List(_))
    }

    /// Whether this type is directly wrapped in [`TypeSpec::Secret`] (or
    /// `Option<Secret<T>>`).
    pub const fn is_secret(&self) -> bool {
        match self {
            Self::Secret(_) => true,
            Self::Optional(inner) => inner.is_secret(),
            _ => false,
        }
    }

    /// Whether this type contains a [`TypeSpec::Secret`] anywhere inside it
    /// (including `Vec<Secret<T>>`, tuples, structs, maps, and enum payloads).
    pub const fn contains_secret(&self) -> bool {
        match self {
            Self::Secret(_) => true,
            Self::Optional(inner) | Self::List(inner) | Self::Map(inner) => inner.contains_secret(),
            Self::Tuple(elems) => {
                let mut i = 0;
                while i < elems.len() {
                    if elems[i].contains_secret() {
                        return true;
                    }
                    i += 1;
                }
                false
            }
            Self::Struct(fields) => {
                let mut i = 0;
                while i < fields.len() {
                    if fields[i].secret || fields[i].type_spec.contains_secret() {
                        return true;
                    }
                    i += 1;
                }
                false
            }
            Self::Enum(variants) => {
                let mut i = 0;
                while i < variants.len() {
                    if let Some(payload) = variants[i].payload
                        && payload.contains_secret()
                    {
                        return true;
                    }
                    i += 1;
                }
                false
            }
            _ => false,
        }
    }

    /// Whether inline structured syntax (`{...}` / `[...]`) should be parsed
    /// for CLI and environment values targeting this type.
    pub const fn expects_structured_inline(&self) -> bool {
        match self.unwrap_wrappers() {
            Self::List(_) | Self::Map(_) | Self::Tuple(_) | Self::Struct(_) => true,
            Self::Enum(variants) => {
                let mut i = 0;
                while i < variants.len() {
                    if variants[i].payload.is_some() {
                        return true;
                    }
                    i += 1;
                }
                false
            }
            Self::Custom(name) => str_eq(name, "value"),
            _ => false,
        }
    }
}

/// Full typed parser and validator callback stored on [`FieldSpec::validator`].
pub type FieldValidator = fn(&crate::tree::Entry) -> Result<(), String>;

/// Evaluated default-value producer stored on [`FieldSpec::default_value`].
pub type DefaultValueFn = fn() -> Option<crate::tree::Node>;

/// Predicate deciding whether an unmatched CLI token begins a conditional
/// trailing argument capture (`#[clic(positional, trailing, trigger = ...)]`).
pub type ArgTriggerFn = fn(&std::ffi::OsStr) -> bool;

/// Whether `ch` is a valid single-character short CLI flag (any printable
/// ASCII character except `-` and `=`).
pub const fn is_valid_short_flag(ch: char) -> bool {
    clic_syntax::is_valid_short_flag(ch)
}

/// Semantic shell completion hint attached to a CLI option or positional.
#[non_exhaustive]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum ValueHint {
    /// Infer completion behavior from the field's [`TypeSpec`] (`Path`/`Written`
    /// -> file paths; enums -> variant names).
    #[default]
    None,
    /// Filesystem path (file or directory).
    Path,
    /// Directory path only.
    Dir,
    /// Executable command name on `PATH`.
    Command,
    /// Network hostname.
    Hostname,
}

/// Complete specification of one field on a struct or subcommand.
#[derive(Debug, Clone, Copy)]
pub struct FieldSpec {
    /// Canonical `snake_case` config key name.
    pub name: &'static str,
    /// CLI long flag name without leading `--` (typically `kebab-case`).
    pub long: &'static str,
    /// Visible alternative long CLI flag names (such as `["concatenate"]`).
    pub aliases: &'static [&'static str],
    /// Hidden alternative long CLI flag names accepted on the CLI but omitted
    /// from `--help`, completions, and typo suggestions.
    pub hidden_aliases: &'static [&'static str],
    /// Optional single-character CLI short flag.
    pub short: Option<char>,
    /// Additional single-character CLI short flag aliases.
    pub short_aliases: &'static [char],
    /// Optional short flag explicitly setting a boolean field to `false`.
    pub negate_short: Option<char>,
    /// Optional custom long flag explicitly setting a boolean field to `false`
    /// (replaces automatic `--no-<long>`).
    pub negate_long: Option<&'static str>,
    /// Whether this option applies only in its own scope (before entering a
    /// child subcommand), allowing subcommands to reuse its short/long flags.
    pub local: bool,
    /// Number of separate CLI value tokens consumed per flag occurrence (`1`
    /// by default; `2` for `KEY VALUE` maps or 2-tuples; `3` for 3-tuples).
    pub num_args: u8,
    pub doc: &'static str,
    /// Optional custom option group heading in `--help`.
    pub help_heading: Option<&'static str>,
    /// Optional placeholder name overriding `<type>` / `<NAME>` in `--help`.
    pub value_name: Option<&'static str>,
    /// Semantic shell completion hint for this field.
    pub value_hint: ValueHint,
    pub type_spec: TypeSpec,
    pub required: bool,
    pub default_display: Option<&'static str>,
    /// Optional lazy evaluator producing the typed default value as a [`Node`](crate::tree::Node).
    pub default_value: Option<DefaultValueFn>,
    /// Optional RFC 8259 JSON encoding of a structured default value supplied
    /// by dynamic FFI schemas when [`Self::default_value`] is `None`.
    pub default_json: Option<&'static str>,
    pub positional: bool,
    pub variadic: bool,
    /// Final variadic positional that stops flag parsing once the first token
    /// is captured into it (`#[clic(positional, trailing)]`).
    pub trailing: bool,
    /// Optional predicate triggering conditional handoff of remaining CLI
    /// tokens into this `trailing` positional field.
    pub trigger: Option<ArgTriggerFn>,
    /// Whether this `trailing` positional uses a custom `#[clic(parse_args)]`
    /// token-slice parser instead of requiring a `Vec<T>` field type.
    pub custom_args: bool,
    /// Final positional populated strictly from arguments after `--`
    /// (`#[clic(positional, last)]`).
    pub last: bool,
    pub countable: bool,
    /// Fallback value string used when a value-taking option is passed without
    /// `=value` (`#[clic(default_missing_value = "...")]`).
    pub default_missing_value: Option<&'static str>,
    /// Optional separator splitting CLI items and environment values on list,
    /// set, and array fields (`#[clic(delimiter = ',')]`).
    pub delimiter: Option<char>,
    pub env: EnvBinding,
    pub source: SourceRule,
    pub prompt: PromptMode,
    /// Requires double-entry confirmation when prompting interactively.
    pub prompt_confirm: bool,
    pub secret: bool,
    /// Opts into `<VAR>_FILE` environment variable(s) and `--<flag>-file` CLI
    /// file-backed secret loading for this [`crate::Secret`] field.
    pub secret_file: bool,
    pub allow_cli: bool,
    pub hidden: bool,
    /// Optional deprecation notice (`Some("")` for a bare deprecation without
    /// a custom replacement note).
    pub deprecated: Option<&'static str>,
    /// Disables automatic `--no-<flag>` boolean negation for this field.
    pub no_negate: bool,
    pub constraints: &'static [Constraint],
    pub conflicts_with: &'static [&'static str],
    pub requires: &'static [&'static str],
    /// Optional full typed parser + validator callback invoked during
    /// interactive prompting for parity with final materialization.
    pub validator: Option<FieldValidator>,
    /// Explicit per-field opt-in to CLI (`#[clic(cli)]`, `#[clic(cli_only)]`,
    /// `#[clic(allow_cli)]`), overriding an enclosing scope's `no_cli`.
    pub opt_in_cli: bool,
    /// Explicit per-field opt-in to config files (`#[clic(config)]`,
    /// `#[clic(config_only)]`), overriding an enclosing scope's `no_config`.
    pub opt_in_config: bool,
    /// Explicit per-field opt-in to automatic `<PREFIX>_*` env binding
    /// (`#[clic(env)]`, `#[clic(env_only)]`), overriding an enclosing scope's
    /// `no_env`.
    pub opt_in_env: bool,
    /// Whether this field's declaring struct container had `#[clic(no_cli)]`
    /// and the field did not opt back into CLI.
    pub default_no_cli: bool,
    /// Whether this field's declaring struct container had `#[clic(no_config)]`
    /// and the field did not opt back into config files.
    pub default_no_config: bool,
    /// Whether this field's declaring struct container had `#[clic(no_env)]`
    /// and the field did not opt back into automatic env binding.
    pub default_no_env: bool,
}

impl PartialEq for FieldSpec {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
            && self.long == other.long
            && self.aliases == other.aliases
            && self.hidden_aliases == other.hidden_aliases
            && self.short == other.short
            && self.short_aliases == other.short_aliases
            && self.negate_short == other.negate_short
            && self.negate_long == other.negate_long
            && self.local == other.local
            && self.num_args == other.num_args
            && self.doc == other.doc
            && self.help_heading == other.help_heading
            && self.value_name == other.value_name
            && self.value_hint == other.value_hint
            && self.type_spec == other.type_spec
            && self.required == other.required
            && self.default_display == other.default_display
            && self.positional == other.positional
            && self.variadic == other.variadic
            && self.trailing == other.trailing
            && self.trigger.is_some() == other.trigger.is_some()
            && self.custom_args == other.custom_args
            && self.last == other.last
            && self.countable == other.countable
            && self.default_missing_value == other.default_missing_value
            && self.delimiter == other.delimiter
            && self.env == other.env
            && self.source == other.source
            && self.prompt == other.prompt
            && self.prompt_confirm == other.prompt_confirm
            && self.secret == other.secret
            && self.secret_file == other.secret_file
            && self.allow_cli == other.allow_cli
            && self.hidden == other.hidden
            && self.deprecated == other.deprecated
            && self.no_negate == other.no_negate
            && self.constraints == other.constraints
            && self.conflicts_with == other.conflicts_with
            && self.requires == other.requires
            && self.opt_in_cli == other.opt_in_cli
            && self.opt_in_config == other.opt_in_config
            && self.opt_in_env == other.opt_in_env
            && self.default_no_cli == other.default_no_cli
            && self.default_no_config == other.default_no_config
            && self.default_no_env == other.default_no_env
    }
}

impl FieldSpec {
    /// Blank placeholder used by `#[derive(Clic)]` when concatenating flattened
    /// field slices in a `const` array.
    #[doc(hidden)]
    pub const PLACEHOLDER: Self = Self {
        name: "",
        long: "",
        aliases: &[],
        hidden_aliases: &[],
        short: None,
        short_aliases: &[],
        negate_short: None,
        negate_long: None,
        local: false,
        num_args: 1,
        doc: "",
        help_heading: None,
        value_name: None,
        value_hint: ValueHint::None,
        type_spec: TypeSpec::String,
        required: false,
        default_display: None,
        default_value: None,
        default_json: None,
        positional: false,
        variadic: false,
        trailing: false,
        trigger: None,
        custom_args: false,
        last: false,
        countable: false,
        default_missing_value: None,
        delimiter: None,
        env: EnvBinding::Default,
        source: SourceRule::Any,
        prompt: PromptMode::Inherit,
        prompt_confirm: false,
        secret: false,
        secret_file: false,
        allow_cli: false,
        hidden: false,
        deprecated: None,
        no_negate: false,
        constraints: &[],
        conflicts_with: &[],
        requires: &[],
        validator: None,
        opt_in_cli: false,
        opt_in_config: false,
        opt_in_env: false,
        default_no_cli: false,
        default_no_config: false,
        default_no_env: false,
    };

    /// Effective number of CLI arguments consumed per occurrence (defaults to `1`).
    pub const fn effective_num_args(&self) -> u8 {
        if self.num_args == 0 { 1 } else { self.num_args }
    }

    /// Whether `flag` (without leading `--`) matches this field's primary
    /// `long` flag or any visible/hidden long alias.
    pub const fn matches_long(&self, flag: &str) -> bool {
        if !self.long.is_empty() && str_eq(self.long, flag) {
            return true;
        }
        let mut i = 0;
        while i < self.aliases.len() {
            if str_eq(self.aliases[i], flag) {
                return true;
            }
            i += 1;
        }
        let mut j = 0;
        while j < self.hidden_aliases.len() {
            if str_eq(self.hidden_aliases[j], flag) {
                return true;
            }
            j += 1;
        }
        false
    }

    /// Whether `ch` matches this field's primary `short` flag or any `short_alias`.
    pub const fn matches_short(&self, ch: char) -> bool {
        if let Some(s) = self.short
            && s == ch
        {
            return true;
        }
        let mut i = 0;
        while i < self.short_aliases.len() {
            if self.short_aliases[i] == ch {
                return true;
            }
            i += 1;
        }
        false
    }

    /// Whether `flag` (without leading `--`) negates this boolean field (either
    /// matching custom `negate_long`, or `--no-<long|alias>` when `negate_long`
    /// is unset).
    pub const fn matches_negate_long(&self, flag: &str) -> bool {
        if !self.allows_negation() {
            return false;
        }
        if let Some(custom) = self.negate_long {
            return str_eq(flag, custom);
        }
        if !self.long.is_empty() && str_eq_no_prefix(flag, self.long) {
            return true;
        }
        let mut i = 0;
        while i < self.aliases.len() {
            if str_eq_no_prefix(flag, self.aliases[i]) {
                return true;
            }
            i += 1;
        }
        let mut j = 0;
        while j < self.hidden_aliases.len() {
            if str_eq_no_prefix(flag, self.hidden_aliases[j]) {
                return true;
            }
            j += 1;
        }
        false
    }

    /// Whether `ch` explicitly negates this boolean field (`negate_short`).
    pub const fn matches_negate_short(&self, ch: char) -> bool {
        self.allows_negation() && matches!(self.negate_short, Some(s) if s == ch)
    }

    /// Whether `flag` (without leading `--`) matches a `--<flag>-file` flag
    /// for this `secret_file` field (primary `long` or any alias).
    pub const fn matches_secret_file_long(&self, flag: &str) -> bool {
        if !self.secret_file {
            return false;
        }
        if !self.long.is_empty() && str_eq_file_suffix(flag, self.long) {
            return true;
        }
        let mut i = 0;
        while i < self.aliases.len() {
            if str_eq_file_suffix(flag, self.aliases[i]) {
                return true;
            }
            i += 1;
        }
        let mut j = 0;
        while j < self.hidden_aliases.len() {
            if str_eq_file_suffix(flag, self.hidden_aliases[j]) {
                return true;
            }
            j += 1;
        }
        false
    }

    /// Whether this field is exposed on the CLI given whether its enclosing
    /// scope defaults to `no_cli`.
    pub const fn exposes_on_cli_in(&self, scope_no_cli: bool) -> bool {
        if !self.source.allows(SourceKind::Cli) {
            return false;
        }
        if self.opt_in_cli {
            return true;
        }
        !scope_no_cli && !self.default_no_cli
    }

    /// Whether this field accepts values from config files given whether its
    /// enclosing scope defaults to `no_config`.
    pub const fn allows_config_in(&self, scope_no_config: bool) -> bool {
        if !self.source.allows(SourceKind::File) {
            return false;
        }
        if self.opt_in_config {
            return true;
        }
        !scope_no_config && !self.default_no_config
    }

    /// Whether this field binds automatic `<PREFIX>_*` environment variables
    /// given whether its enclosing scope defaults to `no_env`.
    pub const fn binds_default_env_in(&self, scope_no_env: bool) -> bool {
        if !matches!(self.env, EnvBinding::Default) {
            return false;
        }
        if self.opt_in_env {
            return true;
        }
        !scope_no_env && !self.default_no_env
    }

    /// Whether this boolean field accepts automatic `--no-<flag>` negation.
    pub const fn allows_negation(&self) -> bool {
        self.type_spec.is_bool() && !self.no_negate
    }

    /// Whether this field should be advertised as a CLI flag in `--help`,
    /// completions, and typo suggestions (secrets without `allow_cli` are
    /// hidden from CLI advertising).
    pub const fn advertises_on_cli(&self) -> bool {
        self.advertises_on_cli_in(false)
    }

    /// Like [`Self::advertises_on_cli`], accounting for an enclosing scope's
    /// `no_cli` default.
    pub const fn advertises_on_cli_in(&self, scope_no_cli: bool) -> bool {
        !self.hidden
            && self.exposes_on_cli_in(scope_no_cli)
            && (!(self.secret || self.type_spec.is_secret()) || self.allow_cli)
    }
}

#[derive(Clone, Copy)]
enum IntBound {
    Signed(i128),
    Unsigned(u128),
}

impl IntBound {
    const fn cmp(self, other: Self) -> i8 {
        match (self, other) {
            (Self::Signed(a), Self::Signed(b)) => {
                if a < b {
                    -1
                } else if a > b {
                    1
                } else {
                    0
                }
            }
            (Self::Unsigned(a), Self::Unsigned(b)) => {
                if a < b {
                    -1
                } else if a > b {
                    1
                } else {
                    0
                }
            }
            (Self::Signed(a), Self::Unsigned(b)) => {
                if a < 0 {
                    -1
                } else {
                    let au = a as u128;
                    if au < b {
                        -1
                    } else if au > b {
                        1
                    } else {
                        0
                    }
                }
            }
            (Self::Unsigned(a), Self::Signed(b)) => {
                if b < 0 {
                    1
                } else {
                    let bu = b as u128;
                    if a < bu {
                        -1
                    } else if a > bu {
                        1
                    } else {
                        0
                    }
                }
            }
        }
    }
}

/// Validates that every declarative constraint in `constraints` is supported
/// by `ty` and that numeric and length bounds are consistent. Returns a static
/// diagnostic on failure.
pub const fn field_constraint_error(
    ty: &TypeSpec,
    constraints: &[Constraint],
) -> Option<&'static str> {
    if constraints.is_empty() {
        return None;
    }
    let inner = ty.unwrap_wrappers();
    let (is_int, is_u128) = match inner {
        TypeSpec::Integer(name) => (true, str_eq(name, "u128")),
        _ => (false, false),
    };
    let is_float = matches!(inner, TypeSpec::Float(_));
    let is_len_target = matches!(
        inner,
        TypeSpec::String
            | TypeSpec::Path
            | TypeSpec::Written
            | TypeSpec::List(_)
            | TypeSpec::Map(_)
    );
    let is_list = matches!(inner, TypeSpec::List(_));

    let mut min_i: Option<IntBound> = None;
    let mut max_i: Option<IntBound> = None;
    let mut gt_i: Option<IntBound> = None;
    let mut lt_i: Option<IntBound> = None;
    let mut min_f: Option<f64> = None;
    let mut max_f: Option<f64> = None;
    let mut gt_f: Option<f64> = None;
    let mut lt_f: Option<f64> = None;
    let mut min_len: Option<usize> = None;
    let mut max_len: Option<usize> = None;

    let mut i = 0;
    while i < constraints.len() {
        match constraints[i] {
            Constraint::MinI128(v) => {
                if !is_int && !is_float {
                    return Some("clic: `min` is only valid on integer or float fields");
                }
                min_i = Some(IntBound::Signed(v));
                if is_float {
                    min_f = Some(v as f64);
                }
            }
            Constraint::MaxI128(v) => {
                if !is_int && !is_float {
                    return Some("clic: `max` is only valid on integer or float fields");
                }
                max_i = Some(IntBound::Signed(v));
                if is_float {
                    max_f = Some(v as f64);
                }
            }
            Constraint::MinU128(v) => {
                if !is_int || (v > i128::MAX as u128 && !is_u128) {
                    return Some(
                        "clic: `u128` `min` bound above `i128::MAX` is only valid on `u128` fields",
                    );
                }
                min_i = Some(IntBound::Unsigned(v));
            }
            Constraint::MaxU128(v) => {
                if !is_int || (v > i128::MAX as u128 && !is_u128) {
                    return Some(
                        "clic: `u128` `max` bound above `i128::MAX` is only valid on `u128` fields",
                    );
                }
                max_i = Some(IntBound::Unsigned(v));
            }
            Constraint::GtI128(v) => {
                if !is_int && !is_float {
                    return Some("clic: `gt` is only valid on integer or float fields");
                }
                gt_i = Some(IntBound::Signed(v));
                if is_float {
                    gt_f = Some(v as f64);
                }
            }
            Constraint::LtI128(v) => {
                if !is_int && !is_float {
                    return Some("clic: `lt` is only valid on integer or float fields");
                }
                lt_i = Some(IntBound::Signed(v));
                if is_float {
                    lt_f = Some(v as f64);
                }
            }
            Constraint::GtU128(v) => {
                if !is_int || (v > i128::MAX as u128 && !is_u128) {
                    return Some(
                        "clic: `u128` `gt` bound above `i128::MAX` is only valid on `u128` fields",
                    );
                }
                gt_i = Some(IntBound::Unsigned(v));
            }
            Constraint::LtU128(v) => {
                if !is_int || (v > i128::MAX as u128 && !is_u128) {
                    return Some(
                        "clic: `u128` `lt` bound above `i128::MAX` is only valid on `u128` fields",
                    );
                }
                lt_i = Some(IntBound::Unsigned(v));
            }
            Constraint::MinF64(v) => {
                if !is_float {
                    return Some("clic: floating-point `min` is only valid on float fields");
                }
                if v.is_nan() {
                    return Some("clic: `min` bound must not be NaN");
                }
                min_f = Some(v);
            }
            Constraint::MaxF64(v) => {
                if !is_float {
                    return Some("clic: floating-point `max` is only valid on float fields");
                }
                if v.is_nan() {
                    return Some("clic: `max` bound must not be NaN");
                }
                max_f = Some(v);
            }
            Constraint::GtF64(v) => {
                if !is_float {
                    return Some("clic: floating-point `gt` is only valid on float fields");
                }
                if v.is_nan() {
                    return Some("clic: `gt` bound must not be NaN");
                }
                gt_f = Some(v);
            }
            Constraint::LtF64(v) => {
                if !is_float {
                    return Some("clic: floating-point `lt` is only valid on float fields");
                }
                if v.is_nan() {
                    return Some("clic: `lt` bound must not be NaN");
                }
                lt_f = Some(v);
            }
            Constraint::NonEmpty => {
                if !is_len_target {
                    return Some(
                        "clic: `non_empty` is only valid on string, path, list, or map fields",
                    );
                }
            }
            Constraint::MinLen(n) => {
                if !is_len_target {
                    return Some(
                        "clic: `min_len` is only valid on string, path, list, or map fields",
                    );
                }
                min_len = Some(n);
            }
            Constraint::MaxLen(n) => {
                if !is_len_target {
                    return Some(
                        "clic: `max_len` is only valid on string, path, list, or map fields",
                    );
                }
                max_len = Some(n);
            }
            Constraint::Unique => {
                if !is_list {
                    return Some("clic: `unique` is only valid on list, set, or array fields");
                }
            }
        }
        i += 1;
    }

    if let (Some(lo), Some(hi)) = (min_i, max_i)
        && lo.cmp(hi) > 0
    {
        return Some("clic: `min` must not exceed `max`");
    }
    if let (Some(lo), Some(hi)) = (gt_i, max_i)
        && lo.cmp(hi) >= 0
    {
        return Some("clic: `gt` must be less than `max`");
    }
    if let (Some(lo), Some(hi)) = (min_i, lt_i)
        && lo.cmp(hi) >= 0
    {
        return Some("clic: `min` must be less than `lt`");
    }
    if let (Some(lo), Some(hi)) = (gt_i, lt_i)
        && lo.cmp(hi) >= 0
    {
        return Some("clic: `gt` must be less than `lt`");
    }
    if let (Some(lo), Some(hi)) = (min_f, max_f)
        && lo > hi
    {
        return Some("clic: `min` must not exceed `max`");
    }
    if let (Some(lo), Some(hi)) = (gt_f, max_f)
        && lo >= hi
    {
        return Some("clic: `gt` must be less than `max`");
    }
    if let (Some(lo), Some(hi)) = (min_f, lt_f)
        && lo >= hi
    {
        return Some("clic: `min` must be less than `lt`");
    }
    if let (Some(lo), Some(hi)) = (gt_f, lt_f)
        && lo >= hi
    {
        return Some("clic: `gt` must be less than `lt`");
    }
    if let (Some(lo), Some(hi)) = (min_len, max_len)
        && lo > hi
    {
        return Some("clic: `min_len` must not exceed `max_len`");
    }
    None
}

/// Compile-time assertion checking that `constraints` fit `ty`.
#[doc(hidden)]
pub const fn assert_valid_field_constraints(ty: &TypeSpec, constraints: &[Constraint]) {
    if let Some(msg) = field_constraint_error(ty, constraints) {
        panic!("{}", msg);
    }
}

/// Compile-time guard rejecting `#[clic(remap(...))]` declared on structs
/// embedded as nested or flattened fields (remaps are only active on root
/// commands and subcommand scopes).
#[doc(hidden)]
pub const fn assert_no_nested_remaps(remaps: &[RemapSpec]) {
    if !remaps.is_empty() {
        panic!(
            "clic: `#[clic(remap(...))]` is only allowed on root commands and subcommand structs, \
             not nested or flattened field structs"
        );
    }
}

/// Validates per-field grammar attributes (`no_negate`, `negate_short`,
/// `negate_long`, `aliases`, `local`, `num_args`, `trailing`, `trigger`,
/// `last`, `default_missing_value`, `delimiter`) in both `const` and runtime
/// paths.
const fn field_grammar_error(field: &FieldSpec) -> Option<&'static str> {
    if let Some(ch) = field.short
        && !is_valid_short_flag(ch)
    {
        return Some(
            "clic: `short` flag must be a printable ASCII character other than `-` or `=`",
        );
    }
    if field.no_negate && !field.type_spec.is_bool() {
        return Some("clic: `#[clic(no_negate)]` is only valid on boolean fields");
    }
    if field.negate_short.is_some() || field.negate_long.is_some() {
        if !field.type_spec.is_bool() || field.positional || field.countable {
            return Some(
                "clic: `negate_short` and `negate_long` are only valid on boolean option fields",
            );
        }
        if field.no_negate {
            return Some(
                "clic: `negate_short` / `negate_long` cannot be combined with `#[clic(no_negate)]`",
            );
        }
    }
    if let Some(ch) = field.negate_short {
        if !is_valid_short_flag(ch) {
            return Some(
                "clic: `negate_short` must be a printable ASCII character other than `-` or `=`",
            );
        }
        if field.matches_short(ch) {
            return Some("clic: `negate_short` cannot equal the field's own short flag or alias");
        }
    }
    if let Some(neg) = field.negate_long {
        if !valid_subcommand_alias(neg) {
            return Some(
                "clic: `negate_long` must be non-empty without leading `-`, `=`, or whitespace",
            );
        }
        if field.matches_long(neg) {
            return Some("clic: `negate_long` cannot equal the field's own long flag or alias");
        }
    }
    if !field.aliases.is_empty()
        || !field.hidden_aliases.is_empty()
        || !field.short_aliases.is_empty()
    {
        if field.positional {
            return Some("clic: field flag aliases are not valid on positional arguments");
        }
        let mut i = 0;
        while i < field.aliases.len() {
            let a = field.aliases[i];
            if !valid_subcommand_alias(a) {
                return Some(
                    "clic: field `alias` must be non-empty without leading `-`, `=`, or whitespace",
                );
            }
            if str_eq(a, field.long) {
                return Some("clic: field `alias` duplicates the field's own long flag");
            }
            let mut j = 0;
            while j < i {
                if str_eq(field.aliases[j], a) {
                    return Some("clic: duplicate field `alias`");
                }
                j += 1;
            }
            i += 1;
        }
        let mut i = 0;
        while i < field.hidden_aliases.len() {
            let a = field.hidden_aliases[i];
            if !valid_subcommand_alias(a) {
                return Some(
                    "clic: field `hidden_alias` must be non-empty without leading `-`, `=`, or whitespace",
                );
            }
            if str_eq(a, field.long) {
                return Some("clic: field `hidden_alias` duplicates the field's own long flag");
            }
            let mut j = 0;
            while j < field.aliases.len() {
                if str_eq(field.aliases[j], a) {
                    return Some("clic: duplicate field `alias` / `hidden_alias`");
                }
                j += 1;
            }
            let mut k = 0;
            while k < i {
                if str_eq(field.hidden_aliases[k], a) {
                    return Some("clic: duplicate field `hidden_alias`");
                }
                k += 1;
            }
            i += 1;
        }
        let mut i = 0;
        while i < field.short_aliases.len() {
            let ch = field.short_aliases[i];
            if !is_valid_short_flag(ch) {
                return Some(
                    "clic: `short_alias` must be a printable ASCII character other than `-` or `=`",
                );
            }
            if let Some(s) = field.short
                && s == ch
            {
                return Some("clic: `short_alias` duplicates the field's own `short` flag");
            }
            let mut j = 0;
            while j < i {
                if field.short_aliases[j] == ch {
                    return Some("clic: duplicate `short_alias` on field");
                }
                j += 1;
            }
            i += 1;
        }
    }
    if field.local && field.positional {
        return Some("clic: `#[clic(local)]` is only valid on option flags (not positionals)");
    }
    if field.num_args == 0 {
        return Some("clic: `#[clic(num_args = ...)]` must be at least 1");
    }
    if field.num_args > 1 {
        if field.positional
            || field.countable
            || field.type_spec.is_bool()
            || field.default_missing_value.is_some()
            || field.delimiter.is_some()
            || field.secret_file
        {
            return Some(
                "clic: `#[clic(num_args = N)]` (N > 1) is only valid on map or tuple value options",
            );
        }
        let n = field.num_args as usize;
        let valid_target = match field.type_spec.unwrap_wrappers() {
            TypeSpec::Map(_) => n == 2,
            TypeSpec::Tuple(elems) => elems.len() == n,
            TypeSpec::List(inner) => match inner.unwrap_wrappers() {
                TypeSpec::Tuple(elems) => elems.len() == n,
                _ => false,
            },
            _ => false,
        };
        if !valid_target {
            return Some(
                "clic: `#[clic(num_args = N)]` requires a `BTreeMap`/`HashMap` (N = 2) or a tuple / list-of-tuples with arity N",
            );
        }
    }
    if field.trigger.is_some() && (!field.positional || !field.trailing) {
        return Some("clic: `#[clic(trigger = ...)]` requires `#[clic(positional, trailing)]`");
    }
    if field.custom_args && (!field.positional || !field.trailing) {
        return Some("clic: `#[clic(parse_args = ...)]` requires `#[clic(positional, trailing)]`");
    }
    if field.trailing && (!field.positional || (!field.variadic && !field.custom_args)) {
        return Some(
            "clic: `#[clic(trailing)]` requires a variadic positional field (`Vec<T>`) or `#[clic(parse_args = ...)]`",
        );
    }
    if field.last && !field.positional {
        return Some("clic: `#[clic(last)]` is only valid on positional fields");
    }
    if field.trailing && field.last {
        return Some("clic: `#[clic(trailing)]` and `#[clic(last)]` cannot be combined");
    }
    if field.default_missing_value.is_some()
        && (field.positional || field.countable || field.type_spec.is_bool())
    {
        return Some(
            "clic: `#[clic(default_missing_value = ...)]` is only valid on value-taking options (not booleans, counts, or positionals)",
        );
    }
    if field.delimiter.is_some() && !field.type_spec.is_list() {
        return Some(
            "clic: `#[clic(delimiter = ...)]` is only valid on list, set, or array fields",
        );
    }
    if field.delimiter.is_some() && field.trailing {
        return Some(
            "clic: `#[clic(delimiter = ...)]` cannot be combined with `#[clic(trailing)]`",
        );
    }
    if let Some(heading) = field.help_heading
        && heading.is_empty()
    {
        return Some("clic: `#[clic(help_heading = ...)]` must not be empty");
    }
    if let Some(val_name) = field.value_name
        && val_name.is_empty()
    {
        return Some("clic: `#[clic(value_name = ...)]` must not be empty");
    }
    if !matches!(field.value_hint, ValueHint::None)
        && (field.countable || field.type_spec.is_bool())
    {
        return Some(
            "clic: `#[clic(value_hint = ...)]` is only valid on value-taking options and positionals (not booleans or counts)",
        );
    }
    if field.secret_file {
        if !(field.secret || field.type_spec.is_secret()) {
            return Some("clic: `#[clic(secret_file)]` is only valid on `Secret<T>` fields");
        }
        if field.positional {
            return Some("clic: `#[clic(secret_file)]` is not valid on positional arguments");
        }
        if field.countable || field.type_spec.is_bool() {
            return Some(
                "clic: `#[clic(secret_file)]` is not valid on boolean or countable fields",
            );
        }
    }
    if field.prompt_confirm {
        if matches!(field.prompt, PromptMode::Never) {
            return Some(
                "clic: `#[clic(prompt(confirm))]` cannot be combined with `#[clic(no_prompt)]`",
            );
        }
        if matches!(
            field.type_spec.unwrap_wrappers(),
            TypeSpec::Struct(_) | TypeSpec::Map(_) | TypeSpec::Tuple(_)
        ) {
            return Some(
                "clic: `#[clic(prompt(confirm))]` is only valid on scalar, bool, list, or enum fields",
            );
        }
    }
    if let Some(msg) = env_binding_error(field.env) {
        return Some(msg);
    }
    None
}

const fn valid_filename_token(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.is_empty() || str_eq(s, ".") || str_eq(s, "..") {
        return false;
    }
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'/' || bytes[i] == 0 {
            return false;
        }
        i += 1;
    }
    true
}

const fn valid_env_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.is_empty() {
        return false;
    }
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'=' || bytes[i] == 0 {
            return false;
        }
        i += 1;
    }
    true
}

const fn env_binding_error(env: EnvBinding) -> Option<&'static str> {
    match env {
        EnvBinding::Default | EnvBinding::Disabled => None,
        EnvBinding::Custom(var) => {
            if !valid_env_name(var) {
                return Some("clic: `env` variable name must be non-empty without `=` or NUL");
            }
            None
        }
        EnvBinding::CustomList(vars) => {
            if vars.is_empty() {
                return Some("clic: `env` variable list must not be empty");
            }
            let mut i = 0;
            while i < vars.len() {
                if !valid_env_name(vars[i]) {
                    return Some("clic: `env` variable name must be non-empty without `=` or NUL");
                }
                let mut j = 0;
                while j < i {
                    if str_eq(vars[j], vars[i]) {
                        return Some("clic: duplicate environment variable name in `env` list");
                    }
                    j += 1;
                }
                i += 1;
            }
            None
        }
    }
}

const fn discover_error(discover: &Discover) -> Option<&'static str> {
    if !discover.stop_at.is_empty() && !discover.walk_up {
        return Some("clic: `discover` `stop_at` requires `walk_up` to be enabled");
    }
    let mut i = 0;
    while i < discover.stop_at.len() {
        if !valid_filename_token(discover.stop_at[i]) {
            return Some(
                "clic: `discover` `stop_at` marker must be a non-empty name without `/`, `.`, or `..`",
            );
        }
        let mut j = 0;
        while j < i {
            if str_eq(discover.stop_at[j], discover.stop_at[i]) {
                return Some("clic: duplicate `discover` `stop_at` marker");
            }
            j += 1;
        }
        i += 1;
    }
    None
}

const fn config_names_error(names: &[&str]) -> Option<&'static str> {
    let mut i = 0;
    while i < names.len() {
        if !valid_filename_token(names[i]) {
            return Some("clic: `config_name` stem must be non-empty without `/`, `.`, or `..`");
        }
        let mut j = 0;
        while j < i {
            if str_eq(names[j], names[i]) {
                return Some("clic: duplicate `config_name` stem");
            }
            j += 1;
        }
        i += 1;
    }
    None
}

const fn positionals_error(fields: &[FieldSpec]) -> Option<&'static str> {
    let mut normal_variadic_seen = false;
    let mut trailing_seen = false;
    let mut last_seen = false;
    let mut last_variadic_seen = false;
    let mut i = 0;
    while i < fields.len() {
        let field = &fields[i];
        if field.positional {
            if field.last {
                if trailing_seen {
                    return Some(
                        "clic: `#[clic(last)]` positional cannot coexist with a `#[clic(trailing)]` positional",
                    );
                }
                if last_variadic_seen {
                    return Some("clic: a positional argument cannot follow a variadic positional");
                }
                last_seen = true;
                if field.variadic {
                    last_variadic_seen = true;
                }
            } else {
                if last_seen {
                    return Some(
                        "clic: a normal positional argument cannot follow a `#[clic(last)]` positional",
                    );
                }
                if trailing_seen {
                    return Some(
                        "clic: a positional argument cannot follow a `#[clic(trailing)]` positional",
                    );
                }
                let is_triggered_trailing = field.trailing && field.trigger.is_some();
                if normal_variadic_seen && !is_triggered_trailing {
                    return Some("clic: a positional argument cannot follow a variadic positional");
                }
                if field.variadic {
                    normal_variadic_seen = true;
                }
                if field.trailing {
                    trailing_seen = true;
                }
            }
        }
        i += 1;
    }
    None
}

const fn valid_subcommand_alias(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.is_empty() || bytes[0] == b'-' {
        return false;
    }
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'=' || b == b' ' || b == b'\t' || b == b'\n' || b == b'\r' {
            return false;
        }
        i += 1;
    }
    true
}

const fn subcommand_has_trigger(sub: &SubcommandSpec, name: &str) -> bool {
    if sub.is_external {
        return false;
    }
    if str_eq(sub.name, name) {
        return true;
    }
    let mut i = 0;
    while i < sub.aliases.len() {
        if str_eq(sub.aliases[i], name) {
            return true;
        }
        i += 1;
    }
    let mut j = 0;
    while j < sub.hidden_aliases.len() {
        if str_eq(sub.hidden_aliases[j], name) {
            return true;
        }
        j += 1;
    }
    false
}

const fn const_check_type_constraints(ty: &TypeSpec) {
    match ty {
        TypeSpec::Optional(inner)
        | TypeSpec::Secret(inner)
        | TypeSpec::List(inner)
        | TypeSpec::Map(inner) => const_check_type_constraints(inner),
        TypeSpec::Tuple(elems) => {
            let mut i = 0;
            while i < elems.len() {
                const_check_type_constraints(&elems[i]);
                i += 1;
            }
        }
        TypeSpec::Struct(fields) => {
            let mut i = 0;
            while i < fields.len() {
                if let Some(msg) = field_grammar_error(&fields[i]) {
                    panic!("{}", msg);
                }
                assert_valid_field_constraints(&fields[i].type_spec, fields[i].constraints);
                const_check_type_constraints(&fields[i].type_spec);
                i += 1;
            }
        }
        TypeSpec::Enum(variants) => {
            let mut i = 0;
            while i < variants.len() {
                if let Some(payload) = variants[i].payload {
                    const_check_type_constraints(payload);
                }
                i += 1;
            }
        }
        _ => {}
    }
}

/// Compile-time check that positional arguments follow valid ordering and
/// `trailing` / `last` rules within a single struct or enum variant scope.
#[doc(hidden)]
pub const fn assert_valid_positionals(fields: &[FieldSpec]) {
    if let Some(msg) = positionals_error(fields) {
        panic!("{}", msg);
    }
}

/// Compile-time validation invoked by `#[derive(Clic)]` when constructing
/// `<T as Clic>::SPEC`. Panics at compile time on built-in flag collisions,
/// duplicate flags or keys, global/subcommand shadowing, duplicate subcommands,
/// unknown `conflicts_with`/`requires` targets, invalid positional order,
/// invalid `no_config` + `discover(...)` combinations, or colliding remaps.
#[doc(hidden)]
pub const fn assert_valid_spec(spec: &CommandSpec) {
    if spec.redacted.is_empty() {
        panic!("clic: `redacted` marker must not be empty");
    }
    if let Some(msg) = discover_error(&spec.discover) {
        panic!("{}", msg);
    }
    if let Some(msg) = config_names_error(spec.config_names) {
        panic!("{}", msg);
    }
    let has_version = spec.version.is_some();
    let has_discover = spec.discover.any();
    if spec.no_config && !spec.accepts_config() && has_discover {
        panic!(
            "clic: `no_config` cannot be combined with `discover(...)` unless at least one field opts in with `#[clic(config)]`"
        );
    }
    const_check_builtin_uniqueness(&spec.meta, has_version, has_discover);
    let root_ctx = ConstCheckCtx {
        fields: spec.fields,
        subcommands: spec.subcommands,
        remaps: spec.remaps,
        no_cli: spec.no_cli,
        depth: 0,
        scope_canon: CanonPath::EMPTY,
        parents: &ScopeChain::Empty,
        meta: &spec.meta,
        has_version,
        has_discover,
        overrides: spec.overrides,
    };
    let mut cli_longs = FlagHashSet::EMPTY;
    let mut scratch = FlagHashSet::EMPTY;
    const_check_tree(&root_ctx, &mut cli_longs, 0u128, &mut scratch);
    const_check_env_collisions(spec);
}

const fn const_check_builtin_uniqueness(meta: &MetaConfig, has_version: bool, has_discover: bool) {
    if let Some(verb) = meta.help_subcommand
        && !valid_subcommand_alias(verb)
    {
        panic!("clic: `help_subcommand` must be non-empty without leading `-`, `=`, or whitespace");
    }
    let slots: [Option<&str>; 12] = [
        Some(meta.help),
        if has_version {
            Some(meta.version)
        } else {
            None
        },
        meta.config,
        if has_discover { meta.no_config } else { None },
        meta.unset,
        meta.interactive,
        meta.no_interactive,
        meta.print_config,
        meta.print_config_diff,
        meta.print_default_config,
        meta.print_schema,
        meta.completions,
    ];
    let mut i = 0;
    while i < slots.len() {
        if let Some(a) = slots[i] {
            let mut j = i + 1;
            while j < slots.len() {
                if let Some(b) = slots[j]
                    && str_eq(a, b)
                {
                    panic!("clic: duplicate built-in meta-flag name in #[clic(meta(...))]");
                }
                j += 1;
            }
        }
        i += 1;
    }
}

const fn scope_chain_has_remaps(chain: &ScopeChain<'_>, remaps: &[RemapSpec]) -> bool {
    if !remaps.is_empty() {
        return true;
    }
    let mut cur = chain;
    while let ScopeChain::Cons {
        remaps: anc_remaps,
        parent,
        ..
    } = cur
    {
        if !anc_remaps.is_empty() {
            return true;
        }
        cur = parent;
    }
    false
}

const fn field_cli_active_in(ctx: &ConstCheckCtx<'_>, field: &FieldSpec, has_remaps: bool) -> bool {
    if !field.exposes_on_cli_in(ctx.no_cli) {
        return false;
    }
    if !has_remaps {
        return true;
    }
    let canon = ctx.scope_canon.push(field.name);
    !is_canon_excluded(ctx.parents, ctx.remaps, ctx.depth, canon.slice())
}

const FNV_OFFSET_BASIS: u64 = 0xcbf29ce484222325;
const FNV_PRIME: u64 = 0x100000001b3;

const fn fnv1a_extend(mut hash: u64, bytes: &[u8]) -> u64 {
    let mut i = 0;
    while i < bytes.len() {
        hash = (hash ^ (bytes[i] as u64)).wrapping_mul(FNV_PRIME);
        i += 1;
    }
    hash
}

#[derive(Clone, Copy)]
enum FlagKey {
    Exact(&'static str),
    NoPrefix(&'static str),
    FileSuffix(&'static str),
}

impl FlagKey {
    const EMPTY: Self = Self::Exact("");

    const fn len(self) -> usize {
        match self {
            Self::Exact(s) => s.len(),
            Self::NoPrefix(s) => 3 + s.len(),
            Self::FileSuffix(s) => s.len() + 5,
        }
    }

    const fn byte_at(self, idx: usize) -> u8 {
        match self {
            Self::Exact(s) => s.as_bytes()[idx],
            Self::NoPrefix(s) => {
                if idx < 3 {
                    b"no-"[idx]
                } else {
                    s.as_bytes()[idx - 3]
                }
            }
            Self::FileSuffix(s) => {
                let sl = s.len();
                if idx < sl {
                    s.as_bytes()[idx]
                } else {
                    b"-file"[idx - sl]
                }
            }
        }
    }

    const fn hash(self) -> u64 {
        match self {
            Self::Exact(s) => fnv1a_extend(FNV_OFFSET_BASIS, s.as_bytes()),
            Self::NoPrefix(s) => {
                let h = fnv1a_extend(FNV_OFFSET_BASIS, b"no-");
                fnv1a_extend(h, s.as_bytes())
            }
            Self::FileSuffix(s) => {
                let h = fnv1a_extend(FNV_OFFSET_BASIS, s.as_bytes());
                fnv1a_extend(h, b"-file")
            }
        }
    }

    const fn eq(self, other: Self) -> bool {
        let len = self.len();
        if len != other.len() {
            return false;
        }
        let mut i = 0;
        while i < len {
            if self.byte_at(i) != other.byte_at(i) {
                return false;
            }
            i += 1;
        }
        true
    }
}

#[derive(Clone, Copy)]
struct FlagEntry {
    hash: u64,
    key: FlagKey,
    next: u16,
    bucket: u16,
}

impl FlagEntry {
    const EMPTY: Self = Self {
        hash: 0,
        key: FlagKey::EMPTY,
        next: 0,
        bucket: 0,
    };
}

const FLAG_BUCKETS: usize = 1024;
const FLAG_MAX_ENTRIES: usize = 2048;

struct FlagHashSet {
    heads: [u16; FLAG_BUCKETS],
    entries: [FlagEntry; FLAG_MAX_ENTRIES],
    len: usize,
}

impl FlagHashSet {
    const EMPTY: Self = Self {
        heads: [0; FLAG_BUCKETS],
        entries: [FlagEntry::EMPTY; FLAG_MAX_ENTRIES],
        len: 0,
    };

    const fn insert(&mut self, key: FlagKey) -> bool {
        let hash = key.hash();
        let bucket = (hash as usize) & (FLAG_BUCKETS - 1);
        let mut cur = self.heads[bucket];
        while cur != 0 {
            let e = &self.entries[(cur - 1) as usize];
            if e.hash == hash && e.key.eq(key) {
                return false;
            }
            cur = e.next;
        }
        if self.len < FLAG_MAX_ENTRIES {
            let idx = self.len;
            self.entries[idx] = FlagEntry {
                hash,
                key,
                next: self.heads[bucket],
                bucket: bucket as u16,
            };
            self.heads[bucket] = (idx + 1) as u16;
            self.len += 1;
        }
        true
    }

    const fn truncate(&mut self, saved_len: usize) {
        while self.len > saved_len {
            self.len -= 1;
            let e = self.entries[self.len];
            self.heads[e.bucket as usize] = e.next;
        }
    }
}

const fn const_register_long_in_set(
    ctx: &ConstCheckCtx<'_>,
    field: &FieldSpec,
    flag: &'static str,
    accepts_flags: bool,
    cli_longs: &mut FlagHashSet,
) {
    if flag.is_empty() {
        return;
    }
    if accepts_flags {
        if ctx
            .meta
            .has_builtin_long(ctx.has_version, ctx.has_discover, flag)
        {
            panic!(
                "clic: CLI flag collides with a built-in flag; configure #[clic(meta(...))], \
                 rename the flag with #[clic(long = \"...\")], mark #[clic(config_only)], \
                 or use #[clic(overrides = \"bare\")]"
            );
        }
        if field.allows_negation()
            && field.negate_long.is_none()
            && has_builtin_negated(ctx.meta, ctx.has_version, ctx.has_discover, flag)
        {
            panic!(
                "clic: boolean flag's `--no-<flag>` negation collides with a built-in flag; \
                 configure #[clic(meta(...))], rename with #[clic(long = \"...\")], \
                 add #[clic(no_negate)], mark #[clic(config_only)], \
                 or use #[clic(overrides = \"bare\")]"
            );
        }
        if field.secret_file
            && has_builtin_file_suffix(ctx.meta, ctx.has_version, ctx.has_discover, flag)
        {
            panic!(
                "clic: `secret_file` flag `--<flag>-file` collides with a built-in flag; \
                 configure #[clic(meta(...))], rename with #[clic(long = \"...\")], \
                 or mark #[clic(no_cli)]"
            );
        }
    }
    if !cli_longs.insert(FlagKey::Exact(flag)) {
        panic!("clic: duplicate or shadowing CLI long flag in command scope");
    }
    if accepts_flags
        && field.allows_negation()
        && field.negate_long.is_none()
        && !cli_longs.insert(FlagKey::NoPrefix(flag))
    {
        panic!("clic: boolean flag's `--no-<flag>` negation collides with another CLI flag");
    }
    if field.secret_file && !cli_longs.insert(FlagKey::FileSuffix(flag)) {
        panic!("clic: `secret_file` flag `--<flag>-file` collides with another CLI flag");
    }
}

const fn const_register_short_in_mask(ctx: &ConstCheckCtx<'_>, ch: char, shorts_mask: &mut u128) {
    if ctx.meta.has_builtin_short(ctx.has_version, ch) {
        panic!(
            "clic: short flag collides with a built-in short flag (`-h`, `-V`, or `-c`); \
             choose another short flag or disable it in #[clic(meta(...))]"
        );
    }
    let bit = 1u128 << (ch as u32);
    if (*shorts_mask & bit) != 0 {
        panic!("clic: duplicate or shadowing CLI short flag in command scope");
    }
    *shorts_mask |= bit;
}

const fn const_register_field_cli(
    ctx: &ConstCheckCtx<'_>,
    field: &FieldSpec,
    accepts_flags: bool,
    cli_longs: &mut FlagHashSet,
    shorts_mask: &mut u128,
) {
    const_register_long_in_set(ctx, field, field.long, accepts_flags, cli_longs);
    let mut a = 0;
    while a < field.aliases.len() {
        const_register_long_in_set(ctx, field, field.aliases[a], accepts_flags, cli_longs);
        a += 1;
    }
    let mut h = 0;
    while h < field.hidden_aliases.len() {
        const_register_long_in_set(
            ctx,
            field,
            field.hidden_aliases[h],
            accepts_flags,
            cli_longs,
        );
        h += 1;
    }
    if accepts_flags {
        if let Some(neg) = field.negate_long {
            if ctx
                .meta
                .has_builtin_long(ctx.has_version, ctx.has_discover, neg)
            {
                panic!(
                    "clic: `negate_long` flag collides with a built-in flag; \
                     configure #[clic(meta(...))] or choose another `negate_long`"
                );
            }
            if !cli_longs.insert(FlagKey::Exact(neg)) {
                panic!("clic: `negate_long` collides with another CLI flag in command scope");
            }
        }
        if let Some(short) = field.short {
            const_register_short_in_mask(ctx, short, shorts_mask);
        }
        let mut sa = 0;
        while sa < field.short_aliases.len() {
            const_register_short_in_mask(ctx, field.short_aliases[sa], shorts_mask);
            sa += 1;
        }
        if let Some(ns) = field.negate_short {
            const_register_short_in_mask(ctx, ns, shorts_mask);
        }
    }
}

const fn const_check_tree(
    ctx: &ConstCheckCtx<'_>,
    cli_longs: &mut FlagHashSet,
    mut shorts_mask: u128,
    scratch: &mut FlagHashSet,
) {
    let fields = ctx.fields;
    let subcommands = ctx.subcommands;
    assert_valid_positionals(fields);
    let accepts_flags = ctx.overrides.accepts_flags();
    let has_remaps = scope_chain_has_remaps(ctx.parents, ctx.remaps);

    // 1. Validate per-field invariants, relations, and field/subcommand config-key uniqueness (O(F + S)).
    let saved_scratch = scratch.len;
    let mut i = 0;
    while i < fields.len() {
        let field = &fields[i];

        if let Some(msg) = field_grammar_error(field) {
            panic!("{}", msg);
        }
        assert_valid_field_constraints(&field.type_spec, field.constraints);
        const_check_type_constraints(&field.type_spec);

        if !scratch.insert(FlagKey::Exact(field.name)) {
            panic!("clic: duplicate field/config key name in command scope");
        }

        let mut c = 0;
        while c < field.conflicts_with.len() {
            if relation_is_self_ref(field.name, field.conflicts_with[c]) {
                panic!("clic: `conflicts_with` cannot reference the declaring field itself");
            }
            if resolve_relation_target(fields, field.conflicts_with[c]).is_none() {
                panic!("clic: `conflicts_with` references an unknown field in this scope");
            }
            c += 1;
        }
        let mut r = 0;
        while r < field.requires.len() {
            if relation_is_self_ref(field.name, field.requires[r]) {
                panic!("clic: `requires` cannot reference the declaring field itself");
            }
            if resolve_relation_target(fields, field.requires[r]).is_none() {
                panic!("clic: `requires` references an unknown field in this scope");
            }
            r += 1;
        }
        i += 1;
    }

    let mut s = 0;
    while s < subcommands.len() {
        if !scratch.insert(FlagKey::Exact(subcommands[s].config_key)) {
            panic!("clic: duplicate subcommand config key or collision with field name");
        }
        s += 1;
    }
    scratch.truncate(saved_scratch);

    // 2. Register non-local active CLI fields first so they stay live across child subcommands,
    //    then check local fields against both non-local and local siblings and pop them.
    let saved_parent_longs = cli_longs.len;
    let mut i = 0;
    while i < fields.len() {
        let field = &fields[i];
        if !field.positional && !field.local && field_cli_active_in(ctx, field, has_remaps) {
            const_register_field_cli(ctx, field, accepts_flags, cli_longs, &mut shorts_mask);
        }
        i += 1;
    }

    let saved_non_local_longs = cli_longs.len;
    let mut local_shorts_mask = shorts_mask;
    let mut i = 0;
    while i < fields.len() {
        let field = &fields[i];
        if !field.positional && field.local && field_cli_active_in(ctx, field, has_remaps) {
            const_register_field_cli(ctx, field, accepts_flags, cli_longs, &mut local_shorts_mask);
        }
        i += 1;
    }
    cli_longs.truncate(saved_non_local_longs);

    // 3. Validate remaps for this scope.
    if !ctx.remaps.is_empty() {
        const_check_scope_remaps(ctx);
    }

    // 4. Validate sibling subcommands (O(S)) and recurse into each child scope.
    if !subcommands.is_empty() {
        let mut default_seen = false;
        let mut external_seen = false;
        let mut i = 0;
        while i < subcommands.len() {
            let sub = &subcommands[i];
            if !sub.is_external
                && let Some(help_verb) = ctx.meta.help_subcommand
                && subcommand_has_trigger(sub, help_verb)
            {
                panic!(
                    "clic: subcommand name or alias collides with built-in `help` subcommand; \
                     rename the subcommand or disable it with #[clic(meta(help_subcommand = false))]"
                );
            }
            if sub.is_default && sub.is_external {
                panic!("clic: a subcommand cannot be both `default` and `external`");
            }
            if sub.is_default {
                if default_seen {
                    panic!(
                        "clic: at most one subcommand in an enum may be marked `#[clic(default)]`"
                    );
                }
                default_seen = true;
            }
            if sub.is_external {
                if external_seen {
                    panic!(
                        "clic: at most one subcommand in an enum may be marked `#[clic(external)]`"
                    );
                }
                if !sub.aliases.is_empty()
                    || !sub.hidden_aliases.is_empty()
                    || !sub.subcommands.is_empty()
                    || !sub.remaps.is_empty()
                {
                    panic!(
                        "clic: `#[clic(external)]` subcommands cannot declare aliases, remaps, or nested subcommands"
                    );
                }
                external_seen = true;
            } else if !scratch.insert(FlagKey::Exact(sub.name)) {
                panic!("clic: duplicate subcommand name or alias");
            }
            let mut a = 0;
            while a < sub.aliases.len() {
                if !valid_subcommand_alias(sub.aliases[a]) {
                    panic!(
                        "clic: subcommand alias must be non-empty without leading `-`, `=`, or whitespace"
                    );
                }
                if !scratch.insert(FlagKey::Exact(sub.aliases[a])) {
                    panic!("clic: duplicate subcommand name or alias");
                }
                a += 1;
            }
            let mut h = 0;
            while h < sub.hidden_aliases.len() {
                if !valid_subcommand_alias(sub.hidden_aliases[h]) {
                    panic!(
                        "clic: subcommand hidden_alias must be non-empty without leading `-`, `=`, or whitespace"
                    );
                }
                if !scratch.insert(FlagKey::Exact(sub.hidden_aliases[h])) {
                    panic!("clic: duplicate subcommand name or alias");
                }
                h += 1;
            }
            i += 1;
        }
        scratch.truncate(saved_scratch);

        let next_chain = ScopeChain::Cons {
            fields: ctx.fields,
            subcommands: ctx.subcommands,
            remaps: ctx.remaps,
            no_cli: ctx.no_cli,
            depth: ctx.depth,
            parent: ctx.parents,
        };
        let mut i = 0;
        while i < subcommands.len() {
            let sub = &subcommands[i];
            let sub_no_cli = ctx.no_cli || sub.no_cli;
            let sub_canon = ctx.scope_canon.push(sub.config_key);
            let sub_ctx = ConstCheckCtx {
                fields: sub.fields,
                subcommands: sub.subcommands,
                remaps: sub.remaps,
                no_cli: sub_no_cli,
                depth: sub_canon.len,
                scope_canon: sub_canon,
                parents: &next_chain,
                meta: ctx.meta,
                has_version: ctx.has_version,
                has_discover: ctx.has_discover,
                overrides: ctx.overrides,
            };
            const_check_tree(&sub_ctx, cli_longs, shorts_mask, scratch);
            i += 1;
        }
    }

    cli_longs.truncate(saved_parent_longs);
}

const fn scope_has_secrets(fields: &[FieldSpec], subcommands: &[SubcommandSpec]) -> bool {
    let mut i = 0;
    while i < fields.len() {
        if fields[i].secret || fields[i].type_spec.contains_secret() {
            return true;
        }
        i += 1;
    }
    let mut s = 0;
    while s < subcommands.len() {
        if scope_has_secrets(subcommands[s].fields, subcommands[s].subcommands) {
            return true;
        }
        s += 1;
    }
    false
}

/// Whether `field` carries an active non-optional/non-`false` default value
/// (used by direct `.validate()` where explicit-vs-default provenance is absent).
#[doc(hidden)]
pub const fn field_has_active_default(field: &FieldSpec) -> bool {
    if field.required || field.countable {
        return false;
    }
    if field.type_spec.unwrap_secret().is_optional() {
        return match field.default_display {
            None => false,
            Some(d) => !str_eq(d, "default") && !str_eq(d, "None"),
        };
    }
    if field.type_spec.is_bool() {
        return match field.default_display {
            None => false,
            Some(d) => !str_eq(d, "false") && !str_eq(d, "default"),
        };
    }
    true
}

const fn relation_is_self_ref(field_name: &str, target: &str) -> bool {
    if str_eq(field_name, target) {
        return true;
    }
    let fb = field_name.as_bytes();
    let tb = target.as_bytes();
    if tb.len() <= fb.len() || tb[fb.len()] != b'.' {
        return false;
    }
    let mut i = 0;
    while i < fb.len() {
        if tb[i] != fb[i] {
            return false;
        }
        i += 1;
    }
    true
}

/// Resolves a flat (`"port"`) or dotted (`"tls.cert"`) sibling relation target
/// within `fields` by descending through `TypeSpec::Struct` wrappers.
#[doc(hidden)]
pub const fn resolve_relation_target<'a>(
    mut fields: &'a [FieldSpec],
    path: &str,
) -> Option<&'a FieldSpec> {
    let bytes = path.as_bytes();
    if bytes.is_empty() {
        return None;
    }
    let mut start = 0;
    loop {
        let mut end = start;
        while end < bytes.len() && bytes[end] != b'.' {
            end += 1;
        }
        if end == start {
            return None;
        }
        let seg_len = end - start;
        let mut found: Option<&'a FieldSpec> = None;
        let mut i = 0;
        while i < fields.len() {
            let fb = fields[i].name.as_bytes();
            if fb.len() == seg_len {
                let mut eq = true;
                let mut k = 0;
                while k < seg_len {
                    if fb[k] != bytes[start + k] {
                        eq = false;
                        break;
                    }
                    k += 1;
                }
                if eq {
                    found = Some(&fields[i]);
                    break;
                }
            }
            i += 1;
        }
        let Some(field) = found else {
            return None;
        };
        if end == bytes.len() {
            return Some(field);
        }
        match field.type_spec.unwrap_wrappers() {
            TypeSpec::Struct(nested) => {
                fields = nested;
                start = end + 1;
            }
            _ => return None,
        }
    }
}

#[derive(Clone, Copy)]
struct EnvBuf {
    bytes: [u8; 160],
    len: usize,
    hash: u64,
}

impl EnvBuf {
    const FNV_OFFSET: u64 = 0xcbf29ce484222325;
    const FNV_PRIME: u64 = 0x100000001b3;

    const EMPTY: Self = Self {
        bytes: [0; 160],
        len: 0,
        hash: Self::FNV_OFFSET,
    };

    const fn push_byte(mut self, b: u8) -> Self {
        if self.len < self.bytes.len() {
            self.bytes[self.len] = b;
            self.len += 1;
            self.hash = (self.hash ^ (b as u64)).wrapping_mul(Self::FNV_PRIME);
        }
        self
    }

    const fn push_raw(mut self, s: &str) -> Self {
        let raw = s.as_bytes();
        let mut i = 0;
        while i < raw.len() {
            self = self.push_byte(raw[i]);
            i += 1;
        }
        self
    }

    const fn push_prefix_upper(mut self, s: &str) -> Self {
        let raw = s.as_bytes();
        let mut i = 0;
        while i < raw.len() {
            let b = raw[i];
            let out = if b == b'-' {
                b'_'
            } else {
                b.to_ascii_uppercase()
            };
            self = self.push_byte(out);
            i += 1;
        }
        self
    }

    const fn push_ascii_upper(mut self, s: &str) -> Self {
        let raw = s.as_bytes();
        let mut i = 0;
        while i < raw.len() {
            self = self.push_byte(raw[i].to_ascii_uppercase());
            i += 1;
        }
        self
    }

    const fn eq(&self, other: &Self) -> bool {
        if self.hash != other.hash || self.len != other.len {
            return false;
        }
        let mut i = 0;
        while i < self.len {
            if self.bytes[i] != other.bytes[i] {
                return false;
            }
            i += 1;
        }
        true
    }
}

const ENV_BUCKETS: usize = 1024;
const ENV_MAX_ENTRIES: usize = 1024;

struct EnvSet {
    heads: [u16; ENV_BUCKETS],
    items: [EnvBuf; ENV_MAX_ENTRIES],
    next: [u16; ENV_MAX_ENTRIES],
    buckets: [u16; ENV_MAX_ENTRIES],
    len: usize,
}

impl EnvSet {
    const EMPTY: Self = Self {
        heads: [0; ENV_BUCKETS],
        items: [EnvBuf::EMPTY; ENV_MAX_ENTRIES],
        next: [0; ENV_MAX_ENTRIES],
        buckets: [0; ENV_MAX_ENTRIES],
        len: 0,
    };

    const fn insert(&mut self, buf: EnvBuf) -> bool {
        let bucket = (buf.hash as usize) & (ENV_BUCKETS - 1);
        let mut cur = self.heads[bucket];
        while cur != 0 {
            let idx = (cur - 1) as usize;
            if self.items[idx].eq(&buf) {
                return false;
            }
            cur = self.next[idx];
        }
        if self.len < ENV_MAX_ENTRIES {
            let idx = self.len;
            self.items[idx] = buf;
            self.next[idx] = self.heads[bucket];
            self.buckets[idx] = bucket as u16;
            self.heads[bucket] = (idx + 1) as u16;
            self.len += 1;
        }
        true
    }

    const fn truncate(&mut self, saved_len: usize) {
        while self.len > saved_len {
            self.len -= 1;
            let b = self.buckets[self.len] as usize;
            self.heads[b] = self.next[self.len];
        }
    }
}

const fn const_active_env_prefix(spec: &CommandSpec) -> Option<EnvBuf> {
    if spec.root_no_env() && !spec.has_default_env_opt_in() {
        return None;
    }
    match spec.env_prefix {
        EnvPrefix::Custom(p) => {
            let raw = p.as_bytes();
            let mut end = raw.len();
            while end > 0 && raw[end - 1] == b'_' {
                end -= 1;
            }
            if end == 0 {
                return None;
            }
            let mut buf = EnvBuf::EMPTY;
            let mut i = 0;
            while i < end {
                buf = buf.push_byte(raw[i]);
                i += 1;
            }
            Some(buf)
        }
        EnvPrefix::Auto | EnvPrefix::Disabled => {
            if spec.name.is_empty() {
                return None;
            }
            Some(EnvBuf::EMPTY.push_prefix_upper(spec.name))
        }
    }
}

const fn const_config_env_var(spec: &CommandSpec) -> Option<EnvBuf> {
    if spec.root_no_env() {
        return None;
    }
    let Some(cfg_flag) = spec.meta.config else {
        return None;
    };
    let Some(prefix) = const_active_env_prefix(spec) else {
        return None;
    };
    if cfg_flag.is_empty() {
        return None;
    }
    Some(prefix.push_byte(b'_').push_prefix_upper(cfg_flag))
}

const fn const_check_env_collisions(spec: &CommandSpec) {
    let prefix = const_active_env_prefix(spec);
    let mut seen = EnvSet::EMPTY;
    if let Some(cfg_var) = const_config_env_var(spec) {
        let _ = seen.insert(cfg_var);
    }
    let root_no_env = spec.root_no_env();
    let base = match prefix {
        Some(pfx) => Some(pfx.push_byte(b'_')),
        None => None,
    };
    const_collect_scope_envs(spec.fields, base, root_no_env, &mut seen);
    const_check_subcommand_envs(spec.subcommands, base, root_no_env, &mut seen);
}

const fn const_collect_scope_envs(
    fields: &[FieldSpec],
    prefix: Option<EnvBuf>,
    scope_no_env: bool,
    seen: &mut EnvSet,
) {
    let mut i = 0;
    while i < fields.len() {
        let field = &fields[i];
        if field.source.allows(SourceKind::Env) {
            match field.env {
                EnvBinding::Custom(_) | EnvBinding::CustomList(_) => {
                    let vars = field.env.custom_names();
                    let mut v = 0;
                    while v < vars.len() {
                        if !seen.insert(EnvBuf::EMPTY.push_raw(vars[v])) {
                            panic!("clic: duplicate environment variable binding in command scope");
                        }
                        if field.secret_file
                            && !seen.insert(EnvBuf::EMPTY.push_raw(vars[v]).push_raw("_FILE"))
                        {
                            panic!(
                                "clic: `secret_file` environment variable `<VAR>_FILE` collides with another environment variable in command scope"
                            );
                        }
                        v += 1;
                    }
                    if let TypeSpec::Struct(nested) = field.type_spec.unwrap_wrappers() {
                        const_collect_scope_envs(nested, None, true, seen);
                    }
                }
                EnvBinding::Default => {
                    if field.binds_default_env_in(scope_no_env)
                        && let Some(pfx) = prefix
                    {
                        let full = pfx.push_ascii_upper(field.name);
                        if !seen.insert(full) {
                            panic!("clic: duplicate environment variable binding in command scope");
                        }
                        if field.secret_file && !seen.insert(full.push_raw("_FILE")) {
                            panic!(
                                "clic: `secret_file` environment variable `<VAR>_FILE` collides with another environment variable in command scope"
                            );
                        }
                    }
                    if let TypeSpec::Struct(nested) = field.type_spec.unwrap_wrappers() {
                        let child_prefix = match prefix {
                            Some(pfx) => Some(pfx.push_ascii_upper(field.name).push_raw("__")),
                            None => None,
                        };
                        let child_no_env = !field.binds_default_env_in(scope_no_env);
                        const_collect_scope_envs(nested, child_prefix, child_no_env, seen);
                    }
                }
                EnvBinding::Disabled => {
                    if let TypeSpec::Struct(nested) = field.type_spec.unwrap_wrappers() {
                        const_collect_scope_envs(nested, None, true, seen);
                    }
                }
            }
        }
        i += 1;
    }
}

const fn const_check_subcommand_envs(
    subcommands: &[SubcommandSpec],
    prefix: Option<EnvBuf>,
    parent_no_env: bool,
    seen: &mut EnvSet,
) {
    let mut i = 0;
    while i < subcommands.len() {
        let sub = &subcommands[i];
        let saved_len = seen.len;
        let sub_no_env = parent_no_env || sub.no_env;
        let sub_prefix = match prefix {
            Some(pfx) => Some(pfx.push_ascii_upper(sub.config_key).push_raw("__")),
            None => None,
        };
        const_collect_scope_envs(sub.fields, sub_prefix, sub_no_env, seen);
        const_check_subcommand_envs(sub.subcommands, sub_prefix, sub_no_env, seen);
        seen.truncate(saved_len);
        i += 1;
    }
}

pub(crate) const fn has_builtin_negated(
    meta: &MetaConfig,
    has_version: bool,
    has_discover: bool,
    base: &str,
) -> bool {
    let slots: [Option<&str>; 12] = [
        Some(meta.help),
        if has_version {
            Some(meta.version)
        } else {
            None
        },
        meta.config,
        if has_discover { meta.no_config } else { None },
        meta.unset,
        meta.interactive,
        meta.no_interactive,
        meta.print_config,
        meta.print_config_diff,
        meta.print_default_config,
        meta.print_schema,
        meta.completions,
    ];
    let mut i = 0;
    while i < slots.len() {
        if let Some(flag) = slots[i]
            && str_eq_no_prefix(flag, base)
        {
            return true;
        }
        i += 1;
    }
    false
}

pub(crate) const fn has_builtin_file_suffix(
    meta: &MetaConfig,
    has_version: bool,
    has_discover: bool,
    base: &str,
) -> bool {
    let slots: [Option<&str>; 12] = [
        Some(meta.help),
        if has_version {
            Some(meta.version)
        } else {
            None
        },
        meta.config,
        if has_discover { meta.no_config } else { None },
        meta.unset,
        meta.interactive,
        meta.no_interactive,
        meta.print_config,
        meta.print_config_diff,
        meta.print_default_config,
        meta.print_schema,
        meta.completions,
    ];
    let mut i = 0;
    while i < slots.len() {
        if let Some(flag) = slots[i]
            && str_eq_file_suffix(flag, base)
        {
            return true;
        }
        i += 1;
    }
    false
}

pub(crate) const fn str_eq_file_suffix(flag: &str, base: &str) -> bool {
    let f = flag.as_bytes();
    let b = base.as_bytes();
    if f.len() != b.len() + 5 {
        return false;
    }
    let mut i = 0;
    while i < b.len() {
        if f[i] != b[i] {
            return false;
        }
        i += 1;
    }
    f[b.len()] == b'-'
        && f[b.len() + 1] == b'f'
        && f[b.len() + 2] == b'i'
        && f[b.len() + 3] == b'l'
        && f[b.len() + 4] == b'e'
}

pub(crate) const fn str_eq_no_prefix(flag: &str, base: &str) -> bool {
    let f = flag.as_bytes();
    let b = base.as_bytes();
    if f.len() != 3 + b.len() {
        return false;
    }
    if f[0] != b'n' || f[1] != b'o' || f[2] != b'-' {
        return false;
    }
    let mut i = 0;
    while i < b.len() {
        if f[3 + i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

pub(crate) const fn str_eq(a: &str, b: &str) -> bool {
    let a = a.as_bytes();
    let b = b.as_bytes();
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

/// Checks a [`CommandSpec`] for flag collisions, subcommand shadowing,
/// positional invariants, invalid `no_config` + `discover(...)` combinations,
/// and remap collisions. Collects every schema conflict found.
pub fn validate_command_spec(spec: &CommandSpec) -> Result<(), Error> {
    let mut issues = Vec::new();
    if spec.redacted.is_empty() {
        issues.push(Issue::new(
            ErrorKind::Usage,
            format!("`{}`: `redacted` marker must not be empty", spec.name),
        ));
    }
    if let Some(msg) = discover_error(&spec.discover) {
        issues.push(Issue::new(
            ErrorKind::Usage,
            format!("`{}`: {msg}", spec.name),
        ));
    }
    if let Some(msg) = config_names_error(spec.config_names) {
        issues.push(Issue::new(
            ErrorKind::Usage,
            format!("`{}`: {msg}", spec.name),
        ));
    }
    let has_version = spec.version.is_some();
    let has_discover = spec.discover.any();
    if spec.no_config && !spec.accepts_config() && has_discover {
        issues.push(Issue::new(
            ErrorKind::Usage,
            format!(
                "`{}`: `no_config` cannot be combined with `discover(...)` unless at least one field opts into `config`",
                spec.name
            ),
        ));
    }
    if let Some(verb) = spec.meta.help_subcommand
        && !valid_subcommand_alias(verb)
    {
        issues.push(Issue::new(
            ErrorKind::Usage,
            format!(
                "`{}`: invalid `help_subcommand` `{verb}` (must be non-empty without leading `-`, `=`, or whitespace)",
                spec.name
            ),
        ));
    }
    let active_builtins = spec.meta.active_long_flags(has_version, has_discover);
    let mut builtin_longs: BTreeSet<&'static str> = BTreeSet::new();
    for flag in active_builtins {
        if !builtin_longs.insert(flag) {
            issues.push(Issue::new(
                ErrorKind::Usage,
                format!("`{}`: duplicate built-in meta-flag `--{flag}`", spec.name),
            ));
        }
    }
    let builtin_shorts: BTreeSet<char> = spec
        .meta
        .active_short_flags(has_version)
        .into_iter()
        .collect();

    let mut validator = RuntimeSchemaValidator {
        meta: &spec.meta,
        has_version,
        has_discover,
        overrides: spec.overrides,
        builtin_longs,
        builtin_shorts,
        issues,
    };
    let empty_flags = ScopeFlags::default();
    let mut root_global_flags = ScopeFlags::default();
    let root_ctx = ConstCheckCtx {
        fields: spec.fields,
        subcommands: spec.subcommands,
        remaps: spec.remaps,
        no_cli: spec.no_cli,
        depth: 0,
        scope_canon: CanonPath::EMPTY,
        parents: &ScopeChain::Empty,
        meta: &spec.meta,
        has_version,
        has_discover,
        overrides: spec.overrides,
    };
    validator.check_scope(spec.name, &root_ctx, &empty_flags, &mut root_global_flags);
    validate_scope_remaps(spec.name, &root_ctx, &mut validator.issues);
    validate_env_collisions(spec, &mut validator.issues);

    let root_chain = ScopeChain::Cons {
        fields: spec.fields,
        subcommands: spec.subcommands,
        remaps: spec.remaps,
        no_cli: spec.no_cli,
        depth: 0,
        parent: &ScopeChain::Empty,
    };
    validator.check_subcommands(spec.name, &root_ctx, &root_chain, &root_global_flags);

    match Error::from_issues(validator.issues) {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

#[derive(Clone, Default)]
struct ScopeFlags {
    longs: BTreeSet<String>,
    shorts: BTreeSet<char>,
}

struct RuntimeSchemaValidator<'a> {
    meta: &'a MetaConfig,
    has_version: bool,
    has_discover: bool,
    overrides: OverrideSyntax,
    builtin_longs: BTreeSet<&'static str>,
    builtin_shorts: BTreeSet<char>,
    issues: Vec<Issue>,
}

impl RuntimeSchemaValidator<'_> {
    fn check_scope(
        &mut self,
        scope: &str,
        ctx: &ConstCheckCtx<'_>,
        parent_flags: &ScopeFlags,
        propagated_flags: &mut ScopeFlags,
    ) {
        let fields = ctx.fields;
        let subcommands = ctx.subcommands;
        let accepts_flags = ctx.overrides.accepts_flags();
        let has_remaps = scope_chain_has_remaps(ctx.parents, ctx.remaps);

        let mut seen_names = BTreeSet::new();
        let mut seen_flags = ScopeFlags::default();
        let sub_keys: BTreeSet<&str> = subcommands.iter().map(|s| s.config_key).collect();
        let mut all_cli_longs: BTreeSet<&str> = BTreeSet::new();
        for f in fields {
            if f.positional || !field_cli_active_in(ctx, f, has_remaps) {
                continue;
            }
            if !f.long.is_empty() {
                all_cli_longs.insert(f.long);
            }
            for &a in f.aliases.iter().chain(f.hidden_aliases.iter()) {
                all_cli_longs.insert(a);
            }
            if accepts_flags
                && f.allows_negation()
                && let Some(neg) = f.negate_long
            {
                all_cli_longs.insert(neg);
            }
        }

        if let Some(msg) = positionals_error(fields) {
            self.issues
                .push(Issue::new(ErrorKind::Usage, format!("`{scope}`: {msg}")));
        }
        for field in fields {
            if let Some(msg) = field_grammar_error(field) {
                self.issues.push(Issue::new(
                    ErrorKind::Usage,
                    format!("`{scope}`: field `{}`: {msg}", field.name),
                ));
            }
            if let Some(msg) = field_constraint_error(&field.type_spec, field.constraints) {
                self.issues.push(Issue::new(
                    ErrorKind::Usage,
                    format!("`{scope}`: field `{}`: {msg}", field.name),
                ));
            }
            self.check_type_constraints(scope, &field.type_spec);
            if !seen_names.insert(field.name) {
                self.issues.push(Issue::new(
                    ErrorKind::Usage,
                    format!("`{scope}`: duplicate field/config key `{}`", field.name),
                ));
            }
            if sub_keys.contains(field.name) {
                self.issues.push(Issue::new(
                    ErrorKind::Usage,
                    format!(
                        "`{scope}`: field `{}` collides with subcommand config section `{}`",
                        field.name, field.name
                    ),
                ));
            }
            for other in field.conflicts_with {
                if relation_is_self_ref(field.name, other) {
                    self.issues.push(Issue::new(
                        ErrorKind::Usage,
                        format!(
                            "`{scope}`: field `{}` `conflicts_with` cannot reference itself (`{other}`)",
                            field.name
                        ),
                    ));
                } else if resolve_relation_target(fields, other).is_none() {
                    self.issues.push(Issue::new(
                        ErrorKind::Usage,
                        format!(
                            "`{scope}`: field `{}` `conflicts_with` references unknown field `{other}`",
                            field.name
                        ),
                    ));
                }
            }
            for needed in field.requires {
                if relation_is_self_ref(field.name, needed) {
                    self.issues.push(Issue::new(
                        ErrorKind::Usage,
                        format!(
                            "`{scope}`: field `{}` `requires` cannot reference itself (`{needed}`)",
                            field.name
                        ),
                    ));
                } else if resolve_relation_target(fields, needed).is_none() {
                    self.issues.push(Issue::new(
                        ErrorKind::Usage,
                        format!(
                            "`{scope}`: field `{}` `requires` references unknown field `{needed}`",
                            field.name
                        ),
                    ));
                }
            }
            if field.positional || !field_cli_active_in(ctx, field, has_remaps) {
                continue;
            }
            let primary_and_aliases = core::iter::once(field.long)
                .filter(|s| !s.is_empty())
                .chain(field.aliases.iter().copied())
                .chain(field.hidden_aliases.iter().copied());
            for flag in primary_and_aliases {
                if accepts_flags && self.builtin_longs.contains(flag) {
                    self.issues.push(Issue::new(
                        ErrorKind::Usage,
                        format!(
                            "`{scope}`: field `{}` (`--{flag}`) collides with built-in `--{flag}`; \
                             configure `meta(...)`, rename with `long = \"...\"`, mark `config_only`, \
                             or use `overrides = \"bare\"`",
                            field.name
                        ),
                    ));
                } else if parent_flags.longs.contains(flag) {
                    self.issues.push(Issue::new(
                        ErrorKind::Usage,
                        format!("`{scope}`: option `--{flag}` shadows a global option"),
                    ));
                } else if !seen_flags.longs.insert(flag.to_owned()) {
                    self.issues.push(Issue::new(
                        ErrorKind::Usage,
                        format!("`{scope}`: duplicate option `--{flag}`"),
                    ));
                } else if !field.local {
                    propagated_flags.longs.insert(flag.to_owned());
                }
                if accepts_flags && field.allows_negation() && field.negate_long.is_none() {
                    let negated = format!("no-{flag}");
                    if self.builtin_longs.contains(negated.as_str()) {
                        self.issues.push(Issue::new(
                            ErrorKind::Usage,
                            format!(
                                "`{scope}`: boolean field `{}` (`--{negated}`) collides with built-in `--{negated}`",
                                field.name
                            ),
                        ));
                    } else if all_cli_longs.contains(negated.as_str()) {
                        self.issues.push(Issue::new(
                            ErrorKind::Usage,
                            format!(
                                "`{scope}`: boolean field `{}` (`--{negated}`) collides with option `--{negated}`",
                                field.name
                            ),
                        ));
                    }
                }
                if field.secret_file {
                    let file_flag = format!("{flag}-file");
                    if accepts_flags && self.builtin_longs.contains(file_flag.as_str()) {
                        self.issues.push(Issue::new(
                            ErrorKind::Usage,
                            format!(
                                "`{scope}`: `secret_file` flag `--{file_flag}` on `{}` collides with built-in `--{file_flag}`",
                                field.name
                            ),
                        ));
                    } else if parent_flags.longs.contains(file_flag.as_str()) {
                        self.issues.push(Issue::new(
                            ErrorKind::Usage,
                            format!(
                                "`{scope}`: `secret_file` flag `--{file_flag}` shadows a global option"
                            ),
                        ));
                    } else if all_cli_longs.contains(file_flag.as_str()) {
                        self.issues.push(Issue::new(
                            ErrorKind::Usage,
                            format!(
                                "`{scope}`: `secret_file` flag `--{file_flag}` on `{}` collides with option `--{file_flag}`",
                                field.name
                            ),
                        ));
                    } else if !seen_flags.longs.insert(file_flag.clone()) {
                        self.issues.push(Issue::new(
                            ErrorKind::Usage,
                            format!("`{scope}`: duplicate option `--{file_flag}`"),
                        ));
                    } else if !field.local {
                        propagated_flags.longs.insert(file_flag.clone());
                    }
                    if accepts_flags
                        && fields.iter().any(|other| {
                            other.name != field.name
                                && !other.positional
                                && field_cli_active_in(ctx, other, has_remaps)
                                && other.matches_negate_long(&file_flag)
                        })
                    {
                        self.issues.push(Issue::new(
                            ErrorKind::Usage,
                            format!(
                                "`{scope}`: `secret_file` flag `--{file_flag}` on `{}` collides with a boolean negation",
                                field.name
                            ),
                        ));
                    }
                }
            }
            if accepts_flags
                && field.allows_negation()
                && let Some(neg) = field.negate_long
            {
                if self.builtin_longs.contains(neg) {
                    self.issues.push(Issue::new(
                        ErrorKind::Usage,
                        format!(
                            "`{scope}`: `negate_long` flag `--{neg}` on `{}` collides with built-in `--{neg}`",
                            field.name
                        ),
                    ));
                } else if parent_flags.longs.contains(neg) {
                    self.issues.push(Issue::new(
                        ErrorKind::Usage,
                        format!("`{scope}`: `negate_long` `--{neg}` shadows a global option"),
                    ));
                } else if !seen_flags.longs.insert(neg.to_owned()) {
                    self.issues.push(Issue::new(
                        ErrorKind::Usage,
                        format!("`{scope}`: duplicate option `--{neg}`"),
                    ));
                } else if !field.local {
                    propagated_flags.longs.insert(neg.to_owned());
                }
            }
            if accepts_flags {
                let all_shorts = field
                    .short
                    .into_iter()
                    .chain(field.short_aliases.iter().copied())
                    .chain(field.negate_short.filter(|_| field.allows_negation()));
                for short in all_shorts {
                    if self.builtin_shorts.contains(&short) {
                        self.issues.push(Issue::new(
                            ErrorKind::Usage,
                            format!(
                                "`{scope}`: short flag `-{short}` on `{}` collides with built-in `-{short}`",
                                field.name
                            ),
                        ));
                    } else if parent_flags.shorts.contains(&short) {
                        self.issues.push(Issue::new(
                            ErrorKind::Usage,
                            format!("`{scope}`: short flag `-{short}` shadows a global short flag"),
                        ));
                    } else if !seen_flags.shorts.insert(short) {
                        self.issues.push(Issue::new(
                            ErrorKind::Usage,
                            format!("`{scope}`: duplicate short flag `-{short}`"),
                        ));
                    } else if !field.local {
                        propagated_flags.shorts.insert(short);
                    }
                }
            }
        }
    }

    fn check_type_constraints(&mut self, scope: &str, ty: &TypeSpec) {
        match ty {
            TypeSpec::Optional(inner)
            | TypeSpec::Secret(inner)
            | TypeSpec::List(inner)
            | TypeSpec::Map(inner) => self.check_type_constraints(scope, inner),
            TypeSpec::Tuple(elems) => {
                for elem in *elems {
                    self.check_type_constraints(scope, elem);
                }
            }
            TypeSpec::Struct(fields) => {
                for field in *fields {
                    if let Some(msg) = field_grammar_error(field) {
                        self.issues.push(Issue::new(
                            ErrorKind::Usage,
                            format!("`{scope}`: field `{}`: {msg}", field.name),
                        ));
                    }
                    if let Some(msg) = field_constraint_error(&field.type_spec, field.constraints) {
                        self.issues.push(Issue::new(
                            ErrorKind::Usage,
                            format!("`{scope}`: field `{}`: {msg}", field.name),
                        ));
                    }
                    self.check_type_constraints(scope, &field.type_spec);
                }
            }
            TypeSpec::Enum(variants) => {
                for var in *variants {
                    if let Some(payload) = var.payload {
                        self.check_type_constraints(scope, payload);
                    }
                }
            }
            _ => {}
        }
    }

    fn check_subcommands(
        &mut self,
        parent_scope: &str,
        parent: &ConstCheckCtx<'_>,
        next_chain: &ScopeChain<'_>,
        parent_flags: &ScopeFlags,
    ) {
        let mut triggers = BTreeSet::new();
        let mut keys = BTreeSet::new();
        let mut default_seen = false;
        let mut external_seen = false;
        for sub in parent.subcommands {
            if !sub.is_external
                && let Some(help_verb) = self.meta.help_subcommand
                && subcommand_has_trigger(sub, help_verb)
            {
                self.issues.push(Issue::new(
                    ErrorKind::Usage,
                    format!(
                        "`{parent_scope}`: subcommand `{}` collides with built-in `{help_verb}` subcommand; \
                         rename it or set `meta(help_subcommand = false)`",
                        sub.name
                    ),
                ));
            }
            if sub.is_default && sub.is_external {
                self.issues.push(Issue::new(
                    ErrorKind::Usage,
                    format!(
                        "`{parent_scope}`: subcommand `{}` cannot be both `default` and `external`",
                        sub.config_key
                    ),
                ));
            }
            if sub.is_default {
                if default_seen {
                    self.issues.push(Issue::new(
                        ErrorKind::Usage,
                        format!("`{parent_scope}`: at most one subcommand may be marked `default`"),
                    ));
                }
                default_seen = true;
            }
            if sub.is_external {
                if external_seen {
                    self.issues.push(Issue::new(
                        ErrorKind::Usage,
                        format!(
                            "`{parent_scope}`: at most one subcommand may be marked `external`"
                        ),
                    ));
                }
                if !sub.aliases.is_empty()
                    || !sub.hidden_aliases.is_empty()
                    || !sub.subcommands.is_empty()
                    || !sub.remaps.is_empty()
                {
                    self.issues.push(Issue::new(
                        ErrorKind::Usage,
                        format!(
                            "`{parent_scope}`: `external` subcommand `{}` cannot declare aliases, remaps, or nested subcommands",
                            sub.config_key
                        ),
                    ));
                }
                external_seen = true;
            }
            if !keys.insert(sub.config_key) {
                self.issues.push(Issue::new(
                    ErrorKind::Usage,
                    format!(
                        "`{parent_scope}`: duplicate subcommand config key `{}`",
                        sub.config_key
                    ),
                ));
            }
            if !sub.is_external && !triggers.insert(sub.name) {
                self.issues.push(Issue::new(
                    ErrorKind::Usage,
                    format!("`{parent_scope}`: duplicate subcommand name `{}`", sub.name),
                ));
            }
            for &alias in sub.aliases.iter().chain(sub.hidden_aliases.iter()) {
                if !valid_subcommand_alias(alias) {
                    self.issues.push(Issue::new(
                        ErrorKind::Usage,
                        format!(
                            "`{parent_scope}`: invalid subcommand alias `{alias}` (must be non-empty without leading `-`, `=`, or whitespace)"
                        ),
                    ));
                } else if !triggers.insert(alias) {
                    self.issues.push(Issue::new(
                        ErrorKind::Usage,
                        format!("`{parent_scope}`: duplicate subcommand name or alias `{alias}`"),
                    ));
                }
            }
            let scope = if sub.is_external {
                format!("{parent_scope} <{}>", sub.config_key)
            } else {
                format!("{parent_scope} {}", sub.name)
            };
            let sub_no_cli = parent.no_cli || sub.no_cli;
            let sub_canon = parent.scope_canon.push(sub.config_key);
            let sub_ctx = ConstCheckCtx {
                fields: sub.fields,
                subcommands: sub.subcommands,
                remaps: sub.remaps,
                no_cli: sub_no_cli,
                depth: sub_canon.len,
                scope_canon: sub_canon,
                parents: next_chain,
                meta: self.meta,
                has_version: self.has_version,
                has_discover: self.has_discover,
                overrides: self.overrides,
            };
            let mut sub_flags = ScopeFlags::default();
            self.check_scope(&scope, &sub_ctx, parent_flags, &mut sub_flags);
            validate_scope_remaps(&scope, &sub_ctx, &mut self.issues);
            let mut combined_flags = parent_flags.clone();
            combined_flags.longs.extend(sub_flags.longs);
            combined_flags.shorts.extend(sub_flags.shorts);
            let child_chain = ScopeChain::Cons {
                fields: sub.fields,
                subcommands: sub.subcommands,
                remaps: sub.remaps,
                no_cli: sub_no_cli,
                depth: sub_canon.len,
                parent: next_chain,
            };
            self.check_subcommands(&scope, &sub_ctx, &child_chain, &combined_flags);
        }
    }
}

fn validate_env_collisions(spec: &CommandSpec, issues: &mut Vec<Issue>) {
    let prefix = spec.resolve_active_env_prefix();
    let mut seen = BTreeSet::new();
    if let Some(cfg_var) = spec.config_env_var() {
        seen.insert(cfg_var);
    }
    let root_no_env = spec.root_no_env();
    let base = prefix.map(|pfx| format!("{pfx}_"));
    collect_runtime_scope_envs(
        spec.name,
        spec.fields,
        base.as_deref(),
        root_no_env,
        &mut seen,
        issues,
    );
    validate_runtime_subcommand_envs(
        spec.name,
        spec.subcommands,
        base.as_deref(),
        root_no_env,
        &seen,
        issues,
    );
}

fn collect_runtime_scope_envs(
    scope: &str,
    fields: &[FieldSpec],
    prefix: Option<&str>,
    scope_no_env: bool,
    seen: &mut BTreeSet<String>,
    issues: &mut Vec<Issue>,
) {
    for field in fields {
        if !field.source.allows(SourceKind::Env) {
            continue;
        }
        match field.env {
            EnvBinding::Custom(_) | EnvBinding::CustomList(_) => {
                for &var in field.env.custom_names() {
                    if !seen.insert(var.to_owned()) {
                        issues.push(Issue::new(
                            ErrorKind::Usage,
                            format!(
                                "`{scope}`: duplicate environment variable binding `{var}` on field `{}`",
                                field.name
                            ),
                        ));
                    }
                    if field.secret_file {
                        let file_var = format!("{var}_FILE");
                        if !seen.insert(file_var.clone()) {
                            issues.push(Issue::new(
                                ErrorKind::Usage,
                                format!(
                                    "`{scope}`: `secret_file` environment variable `{file_var}` on field `{}` collides with another environment variable",
                                    field.name
                                ),
                            ));
                        }
                    }
                }
                if let TypeSpec::Struct(nested) = field.type_spec.unwrap_wrappers() {
                    collect_runtime_scope_envs(scope, nested, None, true, seen, issues);
                }
            }
            EnvBinding::Default => {
                if field.binds_default_env_in(scope_no_env)
                    && let Some(pfx) = prefix
                {
                    let var = format!("{pfx}{}", field.name.to_ascii_uppercase());
                    if !seen.insert(var.clone()) {
                        issues.push(Issue::new(
                            ErrorKind::Usage,
                            format!(
                                "`{scope}`: duplicate environment variable binding `{var}` on field `{}`",
                                field.name
                            ),
                        ));
                    }
                    if field.secret_file {
                        let file_var = format!("{var}_FILE");
                        if !seen.insert(file_var.clone()) {
                            issues.push(Issue::new(
                                ErrorKind::Usage,
                                format!(
                                    "`{scope}`: `secret_file` environment variable `{file_var}` on field `{}` collides with another environment variable",
                                    field.name
                                ),
                            ));
                        }
                    }
                }
                if let TypeSpec::Struct(nested) = field.type_spec.unwrap_wrappers() {
                    let child_prefix =
                        prefix.map(|pfx| format!("{pfx}{}__", field.name.to_ascii_uppercase()));
                    let child_no_env = !field.binds_default_env_in(scope_no_env);
                    collect_runtime_scope_envs(
                        scope,
                        nested,
                        child_prefix.as_deref(),
                        child_no_env,
                        seen,
                        issues,
                    );
                }
            }
            EnvBinding::Disabled => {
                if let TypeSpec::Struct(nested) = field.type_spec.unwrap_wrappers() {
                    collect_runtime_scope_envs(scope, nested, None, true, seen, issues);
                }
            }
        }
    }
}

fn validate_runtime_subcommand_envs(
    parent_scope: &str,
    subcommands: &[SubcommandSpec],
    prefix: Option<&str>,
    parent_no_env: bool,
    parent_seen: &BTreeSet<String>,
    issues: &mut Vec<Issue>,
) {
    for sub in subcommands {
        let scope = format!("{parent_scope} {}", sub.name);
        let mut branch_seen = parent_seen.clone();
        let sub_no_env = parent_no_env || sub.no_env;
        let sub_prefix =
            prefix.map(|pfx| format!("{pfx}{}__", sub.config_key.to_ascii_uppercase()));
        collect_runtime_scope_envs(
            &scope,
            sub.fields,
            sub_prefix.as_deref(),
            sub_no_env,
            &mut branch_seen,
            issues,
        );
        validate_runtime_subcommand_envs(
            &scope,
            sub.subcommands,
            sub_prefix.as_deref(),
            sub_no_env,
            &branch_seen,
            issues,
        );
    }
}
