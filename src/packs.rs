//! Opt-in standard CLI option packs: [`Verbosity`] / [`LogLevel`], [`Color`],
//! and [`Format`].
//!
//! Embed any pack in a `#[derive(Clic)]` struct either via `#[clic(flatten)]`
//! (lifting its flags directly into the command) or as a regular field:
//!
//! - [`Verbosity`] adds `-v`/`--verbose` (repeatable: `-v` = `Info`, `-vv` =
//!   `Debug`, `-vvv` = `Trace`), `-q`/`--quiet` (`Quiet`), and
//!   `verbosity = "quiet"|"error"|"warn"|"info"|"debug"|"trace"` (default
//!   `Warn`), resolving to [`LogLevel`].
//! - [`Color`] adds `--color auto|always|never` (default `auto`) and computes
//!   terminal color enablement while honoring `NO_COLOR`, `CLICOLOR_FORCE`,
//!   `CLICOLOR=0`, and `TERM=dumb`.
//! - [`Format`] adds `--format text|json` (default `text`).
//!
//! ```rust
//! use std::ffi::OsString;
//! use clic::Color;
//!
//! // `Color::Auto` enables colors on a TTY unless `NO_COLOR` is set.
//! assert!(Color::Auto.use_color_with(true, |_| None));
//! assert!(!Color::Auto.use_color_with(true, |k| (k == "NO_COLOR").then(|| OsString::from("1"))));
//! assert!(Color::Auto.use_color_with(false, |k| (k == "CLICOLOR_FORCE").then(|| OsString::from("1"))));
//! ```

use std::env;
use std::ffi::OsString;

use crate::error::ErrorKind;
use crate::schema::{EnvBinding, FieldSpec, PromptMode, SourceRule, TypeSpec, VariantSpec};
use crate::tree::{Entry, Node, Scalar, SourceKind, Table};
use crate::value::{Flatten, ReadCtx, Value, check_unknown_keys, read_unit_enum};

/// Standard verbosity / log level ordered from silent (`Quiet`) to most
/// detailed (`Trace`).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LogLevel {
    /// Suppress all log output.
    Quiet,
    /// Only errors.
    Error,
    /// Warnings and errors (default).
    #[default]
    Warn,
    /// Informational messages.
    Info,
    /// Debug diagnostics.
    Debug,
    /// Verbose trace output.
    Trace,
}

impl LogLevel {
    /// Static variant descriptors for schema rendering and completions.
    #[doc(hidden)]
    pub const VARIANTS: &'static [VariantSpec] = &[
        VariantSpec {
            name: "quiet",
            doc: "Suppress all log output",
            payload: None,
            deprecated: None,
        },
        VariantSpec {
            name: "error",
            doc: "Only errors",
            payload: None,
            deprecated: None,
        },
        VariantSpec {
            name: "warn",
            doc: "Warnings and errors",
            payload: None,
            deprecated: None,
        },
        VariantSpec {
            name: "info",
            doc: "Informational messages",
            payload: None,
            deprecated: None,
        },
        VariantSpec {
            name: "debug",
            doc: "Debug diagnostics",
            payload: None,
            deprecated: None,
        },
        VariantSpec {
            name: "trace",
            doc: "Verbose trace output",
            payload: None,
            deprecated: None,
        },
    ];

    /// Canonical kebab-case string name.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Quiet => "quiet",
            Self::Error => "error",
            Self::Warn => "warn",
            Self::Info => "info",
            Self::Debug => "debug",
            Self::Trace => "trace",
        }
    }

    fn parse_name(raw: &str) -> Option<Self> {
        match raw.to_ascii_lowercase().as_str() {
            "quiet" => Some(Self::Quiet),
            "error" => Some(Self::Error),
            "warn" | "warning" => Some(Self::Warn),
            "info" => Some(Self::Info),
            "debug" => Some(Self::Debug),
            "trace" => Some(Self::Trace),
            _ => None,
        }
    }
}

impl Value for LogLevel {
    const TYPE_SPEC: TypeSpec = TypeSpec::Enum(Self::VARIANTS);

    fn to_node(&self) -> Option<Node> {
        Some(Node::Scalar(Scalar::String(self.as_str().to_owned())))
    }

    fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
        read_unit_enum(entry, "log level", Self::VARIANTS, Self::parse_name, ctx)
    }
}

/// Standard verbosity option pack combining `-v`/`--verbose` (repeatable:
/// `-v` -> [`LogLevel::Info`], `-vv` -> [`LogLevel::Debug`], `-vvv`+ ->
/// [`LogLevel::Trace`]), `-q`/`--quiet` ([`LogLevel::Quiet`]), and
/// `verbosity = "quiet"|"error"|"warn"|"info"|"debug"|"trace"` (default
/// [`LogLevel::Warn`]).
#[non_exhaustive]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Verbosity {
    /// Resolved effective log level.
    pub level: LogLevel,
}

impl crate::__private::Sealed for Verbosity {}

impl Verbosity {
    /// Flattened schema fields contributed when embedded via `#[clic(flatten)]`.
    #[doc(hidden)]
    pub const FIELDS: &'static [FieldSpec] = &[
        FieldSpec {
            name: "verbose",
            long: "verbose",
            short: Some('v'),
            doc: "Increase output verbosity (repeatable: -v info, -vv debug, -vvv trace)",
            type_spec: TypeSpec::Integer("u8"),
            required: false,
            default_display: Some("0"),
            default_value: None,
            default_json: None,
            positional: false,
            variadic: false,
            trailing: false,
            last: false,
            countable: true,
            default_missing_value: None,
            delimiter: None,
            env: EnvBinding::Disabled,
            source: SourceRule::CliOnly,
            prompt: PromptMode::Never,
            secret: false,
            allow_cli: false,
            hidden: false,
            deprecated: None,
            no_negate: false,
            constraints: &[],
            conflicts_with: &["quiet"],
            requires: &[],
            validator: None,
            opt_in_cli: false,
            opt_in_config: false,
            opt_in_env: false,
            default_no_cli: false,
            default_no_config: false,
            default_no_env: false,
        },
        FieldSpec {
            name: "quiet",
            long: "quiet",
            short: Some('q'),
            doc: "Suppress normal output",
            type_spec: TypeSpec::Bool,
            required: false,
            default_display: Some("false"),
            default_value: None,
            default_json: None,
            positional: false,
            variadic: false,
            trailing: false,
            last: false,
            countable: false,
            default_missing_value: None,
            delimiter: None,
            env: EnvBinding::Default,
            source: SourceRule::Any,
            prompt: PromptMode::Never,
            secret: false,
            allow_cli: false,
            hidden: false,
            deprecated: None,
            no_negate: false,
            constraints: &[],
            conflicts_with: &["verbose"],
            requires: &[],
            validator: None,
            opt_in_cli: false,
            opt_in_config: false,
            opt_in_env: false,
            default_no_cli: false,
            default_no_config: false,
            default_no_env: false,
        },
        FieldSpec {
            name: "verbosity",
            long: "verbosity",
            short: None,
            doc: "Explicit log level (quiet, error, warn, info, debug, trace)",
            type_spec: TypeSpec::Enum(LogLevel::VARIANTS),
            required: false,
            default_display: Some("warn"),
            default_value: None,
            default_json: None,
            positional: false,
            variadic: false,
            trailing: false,
            last: false,
            countable: false,
            default_missing_value: None,
            delimiter: None,
            env: EnvBinding::Default,
            source: SourceRule::Any,
            prompt: PromptMode::Never,
            secret: false,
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
        },
    ];

    /// Constructs a [`Verbosity`] pack with an explicit [`LogLevel`].
    pub const fn new(level: LogLevel) -> Self {
        Self { level }
    }

    /// Effective log level.
    pub const fn level(self) -> LogLevel {
        self.level
    }

    /// Reads flattened `verbose`, `quiet`, and `verbosity` fields from `table`.
    pub fn read_flattened(table: &Table, ctx: &mut ReadCtx) -> Option<Self> {
        let mut ok = true;

        let verbosity_entry = table.get("verbosity");
        let explicit = if let Some(entry) = verbosity_entry {
            ctx.push("verbosity");
            let src_ok = ctx.check_source(entry, SourceRule::Any);
            let val = if src_ok {
                LogLevel::read(entry, ctx)
            } else {
                None
            };
            ctx.pop();
            if !src_ok || val.is_none() {
                ok = false;
            }
            val
        } else {
            None
        };

        let quiet_entry = table.get("quiet");
        let quiet = if let Some(entry) = quiet_entry {
            ctx.push("quiet");
            let src_ok = ctx.check_source(entry, SourceRule::Any);
            let val = if src_ok { bool::read(entry, ctx) } else { None };
            ctx.pop();
            if !src_ok || val.is_none() {
                ok = false;
            }
            val.unwrap_or(false)
        } else {
            false
        };

        let verbose_entry = table.get("verbose");
        let verbose = if let Some(entry) = verbose_entry {
            ctx.push("verbose");
            let src_ok = ctx.check_source(entry, SourceRule::CliOnly);
            let val = if src_ok { u8::read(entry, ctx) } else { None };
            ctx.pop();
            if !src_ok || val.is_none() {
                ok = false;
            }
            val.unwrap_or(0)
        } else {
            0
        };

        if verbose > 0
            && quiet
            && let (Some(v_entry), Some(q_entry)) = (verbose_entry, quiet_entry)
            && v_entry.from.kind() == q_entry.from.kind()
        {
            ctx.push("verbose");
            ctx.error(
                v_entry,
                ErrorKind::Validation,
                "`verbose` cannot be used together with `quiet`",
            );
            ctx.pop();
            ok = false;
        }

        if !ok {
            return None;
        }

        let (level, _) = resolve_verbosity_winner(
            explicit,
            verbosity_entry,
            verbose,
            verbose_entry,
            quiet,
            quiet_entry,
        );

        Some(Self { level })
    }
}

/// Resolves the effective [`LogLevel`] and its winning tree [`Entry`] from a
/// merged scope table for `--print-config` rendering, sharing exact precedence
/// rules with [`Verbosity::read_flattened`].
pub(crate) fn resolve_verbosity_for_render(table: &Table) -> Option<(LogLevel, &Entry)> {
    let mut ctx = ReadCtx::new();
    let verbosity_entry = table.get("verbosity");
    let explicit = verbosity_entry.and_then(|e| LogLevel::read(e, &mut ctx));
    let quiet_entry = table.get("quiet");
    let quiet = quiet_entry
        .and_then(|e| bool::read(e, &mut ctx))
        .unwrap_or(false);
    let verbose_entry = table.get("verbose");
    let verbose = verbose_entry
        .and_then(|e| u8::read(e, &mut ctx))
        .unwrap_or(0);
    let (level, winner) = resolve_verbosity_winner(
        explicit,
        verbosity_entry,
        verbose,
        verbose_entry,
        quiet,
        quiet_entry,
    );
    winner.map(|entry| (level, entry))
}

fn resolve_verbosity_winner<'a>(
    explicit: Option<LogLevel>,
    verbosity_entry: Option<&'a Entry>,
    verbose: u8,
    verbose_entry: Option<&'a Entry>,
    quiet: bool,
    quiet_entry: Option<&'a Entry>,
) -> (LogLevel, Option<&'a Entry>) {
    // Resolve precedence across layers (Prompt > Cli > Env > File > Default),
    // breaking ties within the same layer by quiet > verbose > verbosity.
    let mut best: Option<((u8, u8), LogLevel, &'a Entry)> = None;
    if let (Some(level), Some(entry)) = (explicit, verbosity_entry) {
        let key = (source_rank(entry.from.kind()), 0);
        if best.is_none_or(|(k, _, _)| key > k) {
            best = Some((key, level, entry));
        }
    }
    if verbose > 0
        && let Some(entry) = verbose_entry
    {
        let level = match verbose {
            1 => LogLevel::Info,
            2 => LogLevel::Debug,
            _ => LogLevel::Trace,
        };
        let key = (source_rank(entry.from.kind()), 1);
        if best.is_none_or(|(k, _, _)| key > k) {
            best = Some((key, level, entry));
        }
    }
    if quiet && let Some(entry) = quiet_entry {
        let key = (source_rank(entry.from.kind()), 2);
        if best.is_none_or(|(k, _, _)| key > k) {
            best = Some((key, LogLevel::Quiet, entry));
        }
    }

    match best {
        Some((_, level, entry)) => (level, Some(entry)),
        None => (LogLevel::Warn, None),
    }
}

fn source_rank(kind: SourceKind) -> u8 {
    match kind {
        SourceKind::Default => 0,
        SourceKind::File => 1,
        SourceKind::Env => 2,
        SourceKind::Cli => 3,
        SourceKind::Prompt => 4,
    }
}

impl Value for Verbosity {
    const TYPE_SPEC: TypeSpec = TypeSpec::Enum(LogLevel::VARIANTS);
    const HAS_IMPLICIT_DEFAULT: bool = true;
    const IMPLICIT_DEFAULT_DISPLAY: Option<&'static str> = Some("warn");

    fn implicit_default() -> Option<Self> {
        Some(Self::default())
    }

    fn to_node(&self) -> Option<Node> {
        self.level.to_node()
    }

    fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
        match &entry.node {
            Node::Table(table) => {
                check_unknown_keys(table, Self::FIELDS, &[], ctx);
                Self::read_flattened(table, ctx)
            }
            _ => LogLevel::read(entry, ctx).map(|level| Self { level }),
        }
    }
}

impl Flatten for Verbosity {
    const FIELDS: &'static [FieldSpec] = Self::FIELDS;

    fn read_flattened(
        table: &Table,
        _container: Option<&Entry>,
        ctx: &mut ReadCtx,
    ) -> Option<Self> {
        Self::read_flattened(table, ctx)
    }

    fn flattened_field_active(&self, name: &str) -> Option<bool> {
        match name {
            "quiet" => Some(self.level == LogLevel::Quiet),
            "verbose" => Some(self.level > LogLevel::Warn),
            "verbosity" => Some(true),
            _ => None,
        }
    }
}

/// Standard terminal color preference (`auto`, `always`, `never`) honoring
/// `NO_COLOR` and `CLICOLOR_FORCE`.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Color {
    /// Emit ANSI colors when connected to a terminal (honoring `NO_COLOR` / `CLICOLOR_FORCE`).
    #[default]
    Auto,
    /// Always emit ANSI colors.
    Always,
    /// Never emit ANSI colors.
    Never,
}

impl crate::__private::Sealed for Color {}

impl Color {
    /// Static variant descriptors for schema rendering and completions.
    #[doc(hidden)]
    pub const VARIANTS: &'static [VariantSpec] = &[
        VariantSpec {
            name: "auto",
            doc: "Colorize when writing to a terminal (honors NO_COLOR / CLICOLOR_FORCE)",
            payload: None,
            deprecated: None,
        },
        VariantSpec {
            name: "always",
            doc: "Always emit ANSI colors",
            payload: None,
            deprecated: None,
        },
        VariantSpec {
            name: "never",
            doc: "Never emit ANSI colors",
            payload: None,
            deprecated: None,
        },
    ];

    /// Flattened schema field contributed when embedded via `#[clic(flatten)]`.
    #[doc(hidden)]
    pub const FIELDS: &'static [FieldSpec] = &[FieldSpec {
        name: "color",
        long: "color",
        short: None,
        doc: "When to colorize output (auto, always, never)",
        type_spec: TypeSpec::Enum(Self::VARIANTS),
        required: false,
        default_display: Some("auto"),
        default_value: None,
        default_json: None,
        positional: false,
        variadic: false,
        trailing: false,
        last: false,
        countable: false,
        default_missing_value: None,
        delimiter: None,
        env: EnvBinding::Default,
        source: SourceRule::Any,
        prompt: PromptMode::Never,
        secret: false,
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
    }];

    /// Canonical string name.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Always => "always",
            Self::Never => "never",
        }
    }

    /// Whether ANSI colors should be emitted given `is_terminal`, checking the
    /// process environment for `NO_COLOR`, `CLICOLOR_FORCE`, `CLICOLOR=0`, and
    /// `TERM=dumb`.
    pub fn use_color(self, is_terminal: bool) -> bool {
        self.use_color_with(is_terminal, |k| env::var_os(k))
    }

    /// Pure, testable variant of [`Self::use_color`].
    pub fn use_color_with(
        self,
        is_terminal: bool,
        env_lookup: impl Fn(&str) -> Option<OsString>,
    ) -> bool {
        match self {
            Self::Always => true,
            Self::Never => false,
            Self::Auto => {
                if env_lookup("NO_COLOR").is_some_and(|v| !v.is_empty()) {
                    return false;
                }
                if env_lookup("CLICOLOR_FORCE").is_some_and(|v| !v.is_empty() && v != "0") {
                    return true;
                }
                if env_lookup("CLICOLOR").is_some_and(|v| v == "0") {
                    return false;
                }
                if env_lookup("TERM").is_some_and(|v| v == "dumb") {
                    return false;
                }
                is_terminal
            }
        }
    }

    fn parse_name(raw: &str) -> Option<Self> {
        match raw.to_ascii_lowercase().as_str() {
            "auto" => Some(Self::Auto),
            "always" => Some(Self::Always),
            "never" => Some(Self::Never),
            _ => None,
        }
    }
}

impl Value for Color {
    const TYPE_SPEC: TypeSpec = TypeSpec::Enum(Self::VARIANTS);
    const HAS_IMPLICIT_DEFAULT: bool = true;
    const IMPLICIT_DEFAULT_DISPLAY: Option<&'static str> = Some("auto");

    fn implicit_default() -> Option<Self> {
        Some(Self::Auto)
    }

    fn to_node(&self) -> Option<Node> {
        Some(Node::Scalar(Scalar::String(self.as_str().to_owned())))
    }

    fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
        read_unit_enum(entry, "color choice", Self::VARIANTS, Self::parse_name, ctx)
    }
}

impl Flatten for Color {
    const FIELDS: &'static [FieldSpec] = Self::FIELDS;

    fn read_flattened(
        table: &Table,
        _container: Option<&Entry>,
        ctx: &mut ReadCtx,
    ) -> Option<Self> {
        match table.get("color") {
            Some(entry) => {
                ctx.push("color");
                let out = if ctx.check_source(entry, SourceRule::Any) {
                    Self::read(entry, ctx)
                } else {
                    None
                };
                ctx.pop();
                out
            }
            None => Some(Self::Auto),
        }
    }

    fn flattened_field_active(&self, name: &str) -> Option<bool> {
        (name == "color").then_some(true)
    }
}

/// Standard output format preference (`text`, `json`).
#[non_exhaustive]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Format {
    /// Human-readable plain text (default).
    #[default]
    Text,
    /// Machine-readable JSON.
    Json,
}

impl crate::__private::Sealed for Format {}

impl Format {
    /// Static variant descriptors for schema rendering and completions.
    #[doc(hidden)]
    pub const VARIANTS: &'static [VariantSpec] = &[
        VariantSpec {
            name: "text",
            doc: "Human-readable plain text",
            payload: None,
            deprecated: None,
        },
        VariantSpec {
            name: "json",
            doc: "Machine-readable JSON",
            payload: None,
            deprecated: None,
        },
    ];

    /// Flattened schema field contributed when embedded via `#[clic(flatten)]`.
    #[doc(hidden)]
    pub const FIELDS: &'static [FieldSpec] = &[FieldSpec {
        name: "format",
        long: "format",
        short: None,
        doc: "Output format (text, json)",
        type_spec: TypeSpec::Enum(Self::VARIANTS),
        required: false,
        default_display: Some("text"),
        default_value: None,
        default_json: None,
        positional: false,
        variadic: false,
        trailing: false,
        last: false,
        countable: false,
        default_missing_value: None,
        delimiter: None,
        env: EnvBinding::Default,
        source: SourceRule::Any,
        prompt: PromptMode::Never,
        secret: false,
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
    }];

    /// Canonical string name.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Json => "json",
        }
    }

    fn parse_name(raw: &str) -> Option<Self> {
        match raw.to_ascii_lowercase().as_str() {
            "text" => Some(Self::Text),
            "json" => Some(Self::Json),
            _ => None,
        }
    }
}

impl Value for Format {
    const TYPE_SPEC: TypeSpec = TypeSpec::Enum(Self::VARIANTS);
    const HAS_IMPLICIT_DEFAULT: bool = true;
    const IMPLICIT_DEFAULT_DISPLAY: Option<&'static str> = Some("text");

    fn implicit_default() -> Option<Self> {
        Some(Self::Text)
    }

    fn to_node(&self) -> Option<Node> {
        Some(Node::Scalar(Scalar::String(self.as_str().to_owned())))
    }

    fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
        read_unit_enum(
            entry,
            "output format",
            Self::VARIANTS,
            Self::parse_name,
            ctx,
        )
    }
}

impl Flatten for Format {
    const FIELDS: &'static [FieldSpec] = Self::FIELDS;

    fn read_flattened(
        table: &Table,
        _container: Option<&Entry>,
        ctx: &mut ReadCtx,
    ) -> Option<Self> {
        match table.get("format") {
            Some(entry) => {
                ctx.push("format");
                let out = if ctx.check_source(entry, SourceRule::Any) {
                    Self::read(entry, ctx)
                } else {
                    None
                };
                ctx.pop();
                out
            }
            None => Some(Self::Text),
        }
    }

    fn flattened_field_active(&self, name: &str) -> Option<bool> {
        (name == "format").then_some(true)
    }
}
