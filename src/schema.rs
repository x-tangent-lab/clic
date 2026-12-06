//! Runtime CLI and configuration schema descriptors shared by the CLI parser,
//! environment mapper, discovery engine, interactive prompter, help/template
//! renderer, and shell completion generator.

use std::collections::BTreeSet;

use crate::error::{Error, ErrorKind, Issue};
use crate::tree::SourceKind;

/// Environment variable prefix configuration for a root command.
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
            Self::Custom(prefix) => (!prefix.is_empty()).then(|| prefix.to_owned()),
            Self::Disabled => None,
        }
    }
}

/// Opt-in config file auto-discovery layers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Discover {
    /// `/etc/<name>/config.<ext>`
    pub system: bool,
    /// `$XDG_CONFIG_HOME/<name>/config.<ext>` (fallback `~/.config/<name>/config.<ext>`)
    pub user: bool,
    /// Ancestor directories from filesystem/repo root down to cwd.
    pub walk_up: bool,
    /// `./<config_name>.<ext>` in the working directory.
    pub local: bool,
}

impl Discover {
    /// Disables all implicit discovery (explicit `--config` only).
    pub const NONE: Self = Self {
        system: false,
        user: false,
        walk_up: false,
        local: false,
    };

    /// Whether any discovery layer is enabled.
    pub const fn any(&self) -> bool {
        self.system || self.user || self.walk_up || self.local
    }
}

/// Configuration for `clic`'s built-in CLI meta-flags and optional namespacing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MetaConfig {
    /// Optional prefix for `clic`-specific meta-flags (`None` -> `--interactive`,
    /// `Some("clic")` -> `--clic-interactive`, `Some("app")` -> `--app-interactive`).
    pub prefix: Option<&'static str>,
    /// Long flag name for explicit config files (`Some("config")` by default,
    /// `None` if disabled).
    pub config_flag: Option<&'static str>,
    /// Whether `-c` is bound alongside `config_flag`.
    pub short_config: bool,
    /// Whether `-V` is bound alongside `--version`.
    pub short_version: bool,
    /// Whether `--print-config` and `--print-default-config` are enabled.
    pub print_config: bool,
    /// Whether `--completions` is enabled.
    pub completions: bool,
    /// Whether `--interactive` and `--no-interactive` are enabled.
    pub interactive: bool,
}

impl MetaConfig {
    /// Standard default built-in flags (all enabled, unprefixed).
    pub const DEFAULT: Self = Self {
        prefix: None,
        config_flag: Some("config"),
        short_config: true,
        short_version: true,
        print_config: true,
        completions: true,
        interactive: true,
    };

    /// Returns the effective CLI long flag name (without leading `--`) for a
    /// `clic`-specific meta-flag such as `"interactive"`, `"unset"`, or
    /// `"print-config"`.
    pub fn meta_flag(&self, base: &str) -> String {
        match self.prefix {
            Some(prefix) if !prefix.is_empty() => format!("{prefix}-{base}"),
            _ => base.to_owned(),
        }
    }

    /// `const`-compatible check for whether `flag` (without leading `--`)
    /// matches any active built-in long flag.
    pub const fn has_builtin_long(&self, has_version: bool, flag: &str) -> bool {
        if str_eq(flag, "help") {
            return true;
        }
        if has_version && str_eq(flag, "version") {
            return true;
        }
        if let Some(cfg) = self.config_flag
            && str_eq(flag, cfg)
        {
            return true;
        }
        if str_eq_meta(flag, self.prefix, "no-config") || str_eq_meta(flag, self.prefix, "unset") {
            return true;
        }
        if self.interactive
            && (str_eq_meta(flag, self.prefix, "interactive")
                || str_eq_meta(flag, self.prefix, "no-interactive"))
        {
            return true;
        }
        if self.print_config
            && (str_eq_meta(flag, self.prefix, "print-config")
                || str_eq_meta(flag, self.prefix, "print-default-config"))
        {
            return true;
        }
        if self.completions && str_eq_meta(flag, self.prefix, "completions") {
            return true;
        }
        false
    }

    /// `const`-compatible check for whether `short` matches any active built-in
    /// short flag.
    pub const fn has_builtin_short(&self, has_version: bool, short: char) -> bool {
        if short == 'h' {
            return true;
        }
        if has_version && self.short_version && short == 'V' {
            return true;
        }
        if self.config_flag.is_some() && self.short_config && short == 'c' {
            return true;
        }
        false
    }

    /// All active built-in long flag names (without leading `--`).
    pub fn active_long_flags(&self, has_version: bool) -> Vec<String> {
        let mut flags = vec!["help".to_owned()];
        if has_version {
            flags.push("version".to_owned());
        }
        if let Some(config) = self.config_flag {
            flags.push(config.to_owned());
        }
        flags.push(self.meta_flag("no-config"));
        flags.push(self.meta_flag("unset"));
        if self.interactive {
            flags.push(self.meta_flag("interactive"));
            flags.push(self.meta_flag("no-interactive"));
        }
        if self.print_config {
            flags.push(self.meta_flag("print-config"));
            flags.push(self.meta_flag("print-default-config"));
        }
        if self.completions {
            flags.push(self.meta_flag("completions"));
        }
        flags
    }

    /// All active built-in short flag characters.
    pub fn active_short_flags(&self, has_version: bool) -> Vec<char> {
        let mut shorts = vec!['h'];
        if has_version && self.short_version {
            shorts.push('V');
        }
        if self.config_flag.is_some() && self.short_config {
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

/// Complete specification of a root CLI command.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CommandSpec {
    pub name: &'static str,
    pub version: Option<&'static str>,
    pub about: &'static str,
    pub env_prefix: EnvPrefix,
    pub strict_env: bool,
    pub discover: Discover,
    pub config_name: Option<&'static str>,
    pub interactive: bool,
    pub meta: MetaConfig,
    pub fields: &'static [FieldSpec],
    pub subcommands: &'static [SubcommandSpec],
    pub subcommand_required: bool,
}

impl CommandSpec {
    /// Filename stem used when searching for local config files.
    pub const fn config_stem(&self) -> &'static str {
        match self.config_name {
            Some(name) => name,
            None => self.name,
        }
    }
}

/// Specification of a subcommand in a command tree.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SubcommandSpec {
    /// Kebab-case name used on the CLI (such as `"db-migrate"`).
    pub name: &'static str,
    /// Snake_case section name used in config files and env vars (such as `"db_migrate"`).
    pub config_key: &'static str,
    pub about: &'static str,
    pub fields: &'static [FieldSpec],
    pub subcommands: &'static [SubcommandSpec],
    pub subcommand_required: bool,
}

/// How a field binds to environment variables.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnvBinding {
    /// Derived automatically from `<PREFIX>_<PATH>`.
    Default,
    /// Explicit environment variable name.
    Custom(&'static str),
    /// Never populated from environment variables.
    Disabled,
}

/// Restricts which input layers may supply a field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceRule {
    Any,
    CliOnly,
    ConfigOnly,
    EnvOnly,
    NoCli,
    NoEnv,
    NoConfig,
}

impl SourceRule {
    /// Whether `source` is permitted by this rule.
    pub const fn allows(self, source: SourceKind) -> bool {
        match (self, source) {
            (Self::Any, _) | (_, SourceKind::Default) => true,
            (Self::CliOnly, SourceKind::Cli) => true,
            (Self::ConfigOnly, SourceKind::File) => true,
            (Self::EnvOnly, SourceKind::Env) => true,
            (Self::NoCli, src) => !matches!(src, SourceKind::Cli),
            (Self::NoEnv, src) => !matches!(src, SourceKind::Env),
            (Self::NoConfig, src) => !matches!(src, SourceKind::File),
            _ => false,
        }
    }

    /// Whether the field is exposed as a CLI option or positional.
    pub const fn exposes_on_cli(self) -> bool {
        !matches!(self, Self::ConfigOnly | Self::EnvOnly | Self::NoCli)
    }

    /// Human-readable description of what this rule requires.
    pub const fn requirement(self) -> &'static str {
        match self {
            Self::Any => "any source",
            Self::CliOnly => "a CLI argument only",
            Self::ConfigOnly => "a config file only",
            Self::EnvOnly => "an environment variable only",
            Self::NoCli => "a config file or environment variable (not CLI)",
            Self::NoEnv => "a config file or CLI argument (not environment)",
            Self::NoConfig => "an environment variable or CLI argument (not config file)",
        }
    }
}

/// Per-field interactive prompting policy.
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
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Constraint {
    MinI128(i128),
    MaxI128(i128),
    MinF64(f64),
    MaxF64(f64),
    NonEmpty,
}

/// Description of one enum variant in a value enum.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VariantSpec {
    pub name: &'static str,
    pub doc: &'static str,
    pub payload: Option<&'static TypeSpec>,
}

/// Structural shape of a field's type for help, template, completion, and
/// prompt generation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TypeSpec {
    Bool,
    Integer(&'static str),
    Float(&'static str),
    Char,
    String,
    Path,
    Written,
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
            Self::Secret(_) => "secret",
            Self::List(_) => "list",
            Self::Map(_) => "map",
            Self::Tuple(_) => "tuple",
            Self::Enum(_) => "enum",
            Self::Struct(_) => "table",
        }
    }

    /// Whether this type is a boolean flag (accepts `--flag` / `--no-flag`).
    pub const fn is_bool(&self) -> bool {
        matches!(self, Self::Bool)
    }

    /// Whether this type is a secret wrapper.
    pub const fn is_secret(&self) -> bool {
        matches!(self, Self::Secret(_))
    }
}

/// Complete specification of one field on a struct or subcommand.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FieldSpec {
    /// Canonical `snake_case` config key name.
    pub name: &'static str,
    /// CLI long flag name without leading `--` (typically `kebab-case`).
    pub long: &'static str,
    /// Optional single-character CLI short flag.
    pub short: Option<char>,
    pub doc: &'static str,
    pub type_spec: TypeSpec,
    pub required: bool,
    pub default_display: Option<&'static str>,
    pub positional: bool,
    pub variadic: bool,
    pub countable: bool,
    pub env: EnvBinding,
    pub source: SourceRule,
    pub prompt: PromptMode,
    pub secret: bool,
    pub allow_cli: bool,
    pub hidden: bool,
    pub constraints: &'static [Constraint],
    pub conflicts_with: &'static [&'static str],
    pub requires: &'static [&'static str],
}

impl FieldSpec {
    /// Blank placeholder used by `#[derive(Clic)]` when concatenating flattened
    /// field slices in a `const` array.
    pub const PLACEHOLDER: Self = Self {
        name: "",
        long: "",
        short: None,
        doc: "",
        type_spec: TypeSpec::String,
        required: false,
        default_display: None,
        positional: false,
        variadic: false,
        countable: false,
        env: EnvBinding::Default,
        source: SourceRule::Any,
        prompt: PromptMode::Inherit,
        secret: false,
        allow_cli: false,
        hidden: false,
        constraints: &[],
        conflicts_with: &[],
        requires: &[],
    };
}

/// Compile-time validation invoked by `#[derive(Clic)]` when constructing
/// `<T as Clic>::SPEC`. Panics at compile time on built-in flag collisions,
/// duplicate flags, global/subcommand shadowing, duplicate subcommands, or
/// invalid positional order.
pub const fn assert_valid_spec(spec: &CommandSpec) {
    let has_version = spec.version.is_some();
    const_check_scope(spec.fields, &spec.meta, has_version, &ScopeChain::Empty);
    let root_chain = ScopeChain::Cons(spec.fields, &ScopeChain::Empty);
    const_check_subcommands(spec.subcommands, &spec.meta, has_version, &root_chain);
}

enum ScopeChain<'a> {
    Empty,
    Cons(&'a [FieldSpec], &'a ScopeChain<'a>),
}

impl<'a> ScopeChain<'a> {
    const fn contains_long(&self, long: &str) -> bool {
        let mut cur = self;
        while let ScopeChain::Cons(fields, next) = cur {
            let mut i = 0;
            while i < fields.len() {
                let f = &fields[i];
                if !f.positional && f.source.exposes_on_cli() && str_eq(f.long, long) {
                    return true;
                }
                i += 1;
            }
            cur = next;
        }
        false
    }

    const fn contains_short(&self, short: char) -> bool {
        let mut cur = self;
        while let ScopeChain::Cons(fields, next) = cur {
            let mut i = 0;
            while i < fields.len() {
                let f = &fields[i];
                if !f.positional
                    && f.source.exposes_on_cli()
                    && let Some(ch) = f.short
                    && ch == short
                {
                    return true;
                }
                i += 1;
            }
            cur = next;
        }
        false
    }
}

const fn const_check_scope(
    fields: &[FieldSpec],
    meta: &MetaConfig,
    has_version: bool,
    parents: &ScopeChain<'_>,
) {
    let mut variadic_seen = false;
    let mut i = 0;
    while i < fields.len() {
        let field = &fields[i];
        if field.positional {
            if variadic_seen {
                panic!("clic: a positional argument cannot follow a variadic positional");
            }
            if field.variadic {
                variadic_seen = true;
            }
        }
        if field.source.exposes_on_cli() {
            if !field.positional && !field.long.is_empty() {
                if meta.has_builtin_long(has_version, field.long) {
                    panic!(
                        "clic: CLI flag collides with a built-in flag; enable #[clic(meta_prefix)], \
                         rename the flag with #[clic(long = \"...\")], mark #[clic(config_only)], \
                         or disable that built-in"
                    );
                }
                if field.type_spec.is_bool() && has_builtin_negated(meta, field.long) {
                    panic!(
                        "clic: boolean flag's `--no-<flag>` negation collides with a built-in flag; \
                         enable #[clic(meta_prefix)], rename with #[clic(long = \"...\")], \
                         mark #[clic(config_only)], or disable that built-in"
                    );
                }
                if parents.contains_long(field.long) {
                    panic!("clic: subcommand option shadows a global option");
                }
                let mut j = 0;
                while j < i {
                    let prev = &fields[j];
                    if !prev.positional
                        && prev.source.exposes_on_cli()
                        && str_eq(prev.long, field.long)
                    {
                        panic!("clic: duplicate CLI long flag in command scope");
                    }
                    j += 1;
                }
            }
            if let Some(short) = field.short {
                if meta.has_builtin_short(has_version, short) {
                    panic!(
                        "clic: short flag collides with a built-in short flag (`-h`, `-V`, or `-c`); \
                         choose another short flag or disable the built-in short flag"
                    );
                }
                if parents.contains_short(short) {
                    panic!("clic: subcommand short flag shadows a global short flag");
                }
                let mut j = 0;
                while j < i {
                    let prev = &fields[j];
                    if !prev.positional
                        && prev.source.exposes_on_cli()
                        && let Some(prev_ch) = prev.short
                        && prev_ch == short
                    {
                        panic!("clic: duplicate CLI short flag in command scope");
                    }
                    j += 1;
                }
            }
        }
        i += 1;
    }
}

const fn const_check_subcommands(
    subcommands: &[SubcommandSpec],
    meta: &MetaConfig,
    has_version: bool,
    parents: &ScopeChain<'_>,
) {
    let mut i = 0;
    while i < subcommands.len() {
        let sub = &subcommands[i];
        let mut j = 0;
        while j < i {
            if str_eq(subcommands[j].name, sub.name)
                || str_eq(subcommands[j].config_key, sub.config_key)
            {
                panic!("clic: duplicate subcommand name");
            }
            j += 1;
        }
        const_check_scope(sub.fields, meta, has_version, parents);
        let next_chain = ScopeChain::Cons(sub.fields, parents);
        const_check_subcommands(sub.subcommands, meta, has_version, &next_chain);
        i += 1;
    }
}

const fn has_builtin_negated(meta: &MetaConfig, base: &str) -> bool {
    if meta.prefix.is_some() {
        return false;
    }
    if str_eq(base, "config") {
        return true;
    }
    meta.interactive && str_eq(base, "interactive")
}

const fn str_eq(a: &str, b: &str) -> bool {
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

const fn str_eq_meta(flag: &str, prefix: Option<&str>, base: &str) -> bool {
    match prefix {
        Some(p) if !p.is_empty() => {
            let f = flag.as_bytes();
            let pb = p.as_bytes();
            let bb = base.as_bytes();
            if f.len() != pb.len() + 1 + bb.len() {
                return false;
            }
            let mut i = 0;
            while i < pb.len() {
                if f[i] != pb[i] {
                    return false;
                }
                i += 1;
            }
            if f[pb.len()] != b'-' {
                return false;
            }
            let mut j = 0;
            while j < bb.len() {
                if f[pb.len() + 1 + j] != bb[j] {
                    return false;
                }
                j += 1;
            }
            true
        }
        _ => str_eq(flag, base),
    }
}

/// Checks a [`CommandSpec`] for flag collisions, subcommand shadowing, and
/// positional invariants. Collects every schema conflict found.
pub fn validate_command_spec(spec: &CommandSpec) -> Result<(), Error> {
    let mut issues = Vec::new();
    let has_version = spec.version.is_some();
    let builtin_longs: BTreeSet<String> = spec
        .meta
        .active_long_flags(has_version)
        .into_iter()
        .collect();
    let builtin_shorts: BTreeSet<char> = spec
        .meta
        .active_short_flags(has_version)
        .into_iter()
        .collect();

    let mut root_longs = BTreeSet::new();
    let mut root_shorts = BTreeSet::new();
    check_scope(
        spec.name,
        spec.fields,
        &builtin_longs,
        &builtin_shorts,
        &BTreeSet::new(),
        &BTreeSet::new(),
        &mut root_longs,
        &mut root_shorts,
        &mut issues,
    );

    check_subcommands(
        spec.name,
        spec.subcommands,
        &builtin_longs,
        &builtin_shorts,
        &root_longs,
        &root_shorts,
        &mut issues,
    );

    match Error::from_issues(issues) {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

#[allow(clippy::too_many_arguments)]
fn check_scope(
    scope: &str,
    fields: &[FieldSpec],
    builtin_longs: &BTreeSet<String>,
    builtin_shorts: &BTreeSet<char>,
    parent_longs: &BTreeSet<String>,
    parent_shorts: &BTreeSet<char>,
    seen_longs: &mut BTreeSet<String>,
    seen_shorts: &mut BTreeSet<char>,
    issues: &mut Vec<Issue>,
) {
    let mut variadic_seen = false;
    for field in fields {
        if field.positional {
            if variadic_seen {
                issues.push(Issue::new(
                    ErrorKind::Usage,
                    format!(
                        "`{scope}`: positional `{}` cannot follow a variadic positional",
                        field.name
                    ),
                ));
            }
            if field.variadic {
                variadic_seen = true;
            }
        }
        if !field.source.exposes_on_cli() {
            continue;
        }
        if !field.positional && !field.long.is_empty() {
            if builtin_longs.contains(field.long) {
                issues.push(Issue::new(
                    ErrorKind::Usage,
                    format!(
                        "`{scope}`: field `{}` (`--{}`) collides with built-in `--{}`; \
                         enable `meta_prefix`, rename with `long = \"...\"`, mark `config_only`, \
                         or disable the built-in",
                        field.name, field.long, field.long
                    ),
                ));
            } else if parent_longs.contains(field.long) {
                issues.push(Issue::new(
                    ErrorKind::Usage,
                    format!(
                        "`{scope}`: option `--{}` shadows a global option",
                        field.long
                    ),
                ));
            } else if !seen_longs.insert(field.long.to_owned()) {
                issues.push(Issue::new(
                    ErrorKind::Usage,
                    format!("`{scope}`: duplicate option `--{}`", field.long),
                ));
            }
            if field.type_spec.is_bool() {
                let negated = format!("no-{}", field.long);
                if builtin_longs.contains(&negated) {
                    issues.push(Issue::new(
                        ErrorKind::Usage,
                        format!(
                            "`{scope}`: boolean field `{}` (`--{negated}`) collides with built-in `--{negated}`",
                            field.name
                        ),
                    ));
                }
            }
        }
        if let Some(short) = field.short {
            if builtin_shorts.contains(&short) {
                issues.push(Issue::new(
                    ErrorKind::Usage,
                    format!(
                        "`{scope}`: short flag `-{short}` on `{}` collides with built-in `-{short}`",
                        field.name
                    ),
                ));
            } else if parent_shorts.contains(&short) {
                issues.push(Issue::new(
                    ErrorKind::Usage,
                    format!("`{scope}`: short flag `-{short}` shadows a global short flag"),
                ));
            } else if !seen_shorts.insert(short) {
                issues.push(Issue::new(
                    ErrorKind::Usage,
                    format!("`{scope}`: duplicate short flag `-{short}`"),
                ));
            }
        }
    }
}

fn check_subcommands(
    parent_scope: &str,
    subcommands: &[SubcommandSpec],
    builtin_longs: &BTreeSet<String>,
    builtin_shorts: &BTreeSet<char>,
    parent_longs: &BTreeSet<String>,
    parent_shorts: &BTreeSet<char>,
    issues: &mut Vec<Issue>,
) {
    let mut names = BTreeSet::new();
    for sub in subcommands {
        if !names.insert(sub.name) {
            issues.push(Issue::new(
                ErrorKind::Usage,
                format!("`{parent_scope}`: duplicate subcommand `{}`", sub.name),
            ));
        }
        let scope = format!("{parent_scope} {}", sub.name);
        let mut sub_longs = BTreeSet::new();
        let mut sub_shorts = BTreeSet::new();
        check_scope(
            &scope,
            sub.fields,
            builtin_longs,
            builtin_shorts,
            parent_longs,
            parent_shorts,
            &mut sub_longs,
            &mut sub_shorts,
            issues,
        );
        let mut combined_longs = parent_longs.clone();
        combined_longs.extend(sub_longs);
        let mut combined_shorts = parent_shorts.clone();
        combined_shorts.extend(sub_shorts);
        check_subcommands(
            &scope,
            sub.subcommands,
            builtin_longs,
            builtin_shorts,
            &combined_longs,
            &combined_shorts,
            issues,
        );
    }
}
