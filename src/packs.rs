//! Opt-in standard CLI option packs: [`Verbosity`] / [`LogLevel`], [`Color`],
//! and [`Format`].
//!
//! Embed any pack in a `#[derive(Clic)]` struct either via `#[clic(flatten)]`
//! (lifting its flags directly into the command) or as a regular field:
//!
//! - [`Verbosity`] adds `-v`/`--verbose` (repeatable), `-q`/`--quiet`, and
//!   `verbosity = "quiet"|"error"|"warn"|"info"|"debug"|"trace"`, resolving to
//!   [`LogLevel`].
//! - [`Color`] adds `--color auto|always|never` (default `auto`) and computes
//!   terminal color enablement while honoring `NO_COLOR` and `CLICOLOR_FORCE`.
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

use crate::error::{ErrorKind, suggest};
use crate::schema::{EnvBinding, FieldSpec, PromptMode, SourceRule, TypeSpec, VariantSpec};
use crate::tree::{Entry, Node, Scalar, Table};
use crate::value::{Flatten, ReadCtx, Value};

/// Standard verbosity / log level ordered from silent (`Quiet`) to most
/// detailed (`Trace`).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LogLevel {
    Quiet,
    Error,
    #[default]
    Warn,
    Info,
    Debug,
    Trace,
}

impl LogLevel {
    /// Static variant descriptors for schema rendering and completions.
    pub const VARIANTS: &'static [VariantSpec] = &[
        VariantSpec {
            name: "quiet",
            doc: "Suppress all log output",
            payload: None,
        },
        VariantSpec {
            name: "error",
            doc: "Only errors",
            payload: None,
        },
        VariantSpec {
            name: "warn",
            doc: "Warnings and errors",
            payload: None,
        },
        VariantSpec {
            name: "info",
            doc: "Informational messages",
            payload: None,
        },
        VariantSpec {
            name: "debug",
            doc: "Debug diagnostics",
            payload: None,
        },
        VariantSpec {
            name: "trace",
            doc: "Verbose trace output",
            payload: None,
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

    fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
        read_unit_enum(entry, "log level", Self::VARIANTS, Self::parse_name, ctx)
    }
}

/// Standard verbosity option pack combining `-v`/`--verbose` (repeatable),
/// `-q`/`--quiet`, and `verbosity = "quiet"|"error"|"warn"|"info"|"debug"|"trace"`.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Verbosity {
    pub level: LogLevel,
}

impl Verbosity {
    /// Flattened schema fields contributed when embedded via `#[clic(flatten)]`.
    pub const FIELDS: &'static [FieldSpec] = &[
        FieldSpec {
            name: "verbose",
            long: "verbose",
            short: Some('v'),
            doc: "Increase output verbosity (repeatable: -v, -vv, -vvv)",
            type_spec: TypeSpec::Integer("u8"),
            required: false,
            default_display: Some("0"),
            positional: false,
            variadic: false,
            countable: true,
            env: EnvBinding::Disabled,
            source: SourceRule::CliOnly,
            prompt: PromptMode::Never,
            secret: false,
            allow_cli: false,
            hidden: false,
            constraints: &[],
            conflicts_with: &["quiet"],
            requires: &[],
        },
        FieldSpec {
            name: "quiet",
            long: "quiet",
            short: Some('q'),
            doc: "Suppress normal output",
            type_spec: TypeSpec::Bool,
            required: false,
            default_display: Some("false"),
            positional: false,
            variadic: false,
            countable: false,
            env: EnvBinding::Default,
            source: SourceRule::Any,
            prompt: PromptMode::Never,
            secret: false,
            allow_cli: false,
            hidden: false,
            constraints: &[],
            conflicts_with: &["verbose"],
            requires: &[],
        },
        FieldSpec {
            name: "verbosity",
            long: "verbosity",
            short: None,
            doc: "Explicit log level (quiet, error, warn, info, debug, trace)",
            type_spec: TypeSpec::Enum(LogLevel::VARIANTS),
            required: false,
            default_display: Some("warn"),
            positional: false,
            variadic: false,
            countable: false,
            env: EnvBinding::Default,
            source: SourceRule::Any,
            prompt: PromptMode::Never,
            secret: false,
            allow_cli: false,
            hidden: false,
            constraints: &[],
            conflicts_with: &[],
            requires: &[],
        },
    ];

    /// Effective log level.
    pub const fn level(self) -> LogLevel {
        self.level
    }

    /// Reads flattened `verbose`, `quiet`, and `verbosity` fields from `table`.
    pub fn read_flattened(table: &Table, ctx: &mut ReadCtx) -> Option<Self> {
        ctx.check_relations(table, "verbose", &["quiet"], &[]);
        let mut ok = true;

        let explicit = if let Some(entry) = table.get("verbosity") {
            ctx.push("verbosity");
            let val = LogLevel::read(entry, ctx);
            ctx.pop();
            if val.is_none() {
                ok = false;
            }
            val
        } else {
            None
        };

        let quiet = if let Some(entry) = table.get("quiet") {
            ctx.push("quiet");
            let val = bool::read(entry, ctx);
            ctx.pop();
            if val.is_none() {
                ok = false;
            }
            val.unwrap_or(false)
        } else {
            false
        };

        let verbose = if let Some(entry) = table.get("verbose") {
            ctx.push("verbose");
            let val = u8::read(entry, ctx);
            ctx.pop();
            if val.is_none() {
                ok = false;
            }
            val.unwrap_or(0)
        } else {
            0
        };

        if !ok {
            return None;
        }

        let level = if quiet {
            LogLevel::Quiet
        } else if verbose > 0 {
            match verbose {
                1 => LogLevel::Info,
                2 => LogLevel::Debug,
                _ => LogLevel::Trace,
            }
        } else {
            explicit.unwrap_or(LogLevel::Warn)
        };
        Some(Self { level })
    }
}

impl Value for Verbosity {
    const TYPE_SPEC: TypeSpec = TypeSpec::Enum(LogLevel::VARIANTS);
    const HAS_IMPLICIT_DEFAULT: bool = true;
    const IMPLICIT_DEFAULT_DISPLAY: Option<&'static str> = Some("warn");

    fn implicit_default() -> Option<Self> {
        Some(Self::default())
    }

    fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
        match &entry.node {
            Node::Table(table) => Self::read_flattened(table, ctx),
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
}

/// Standard terminal color preference (`auto`, `always`, `never`) honoring
/// `NO_COLOR` and `CLICOLOR_FORCE`.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Color {
    #[default]
    Auto,
    Always,
    Never,
}

impl Color {
    /// Static variant descriptors for schema rendering and completions.
    pub const VARIANTS: &'static [VariantSpec] = &[
        VariantSpec {
            name: "auto",
            doc: "Colorize when writing to a terminal (honors NO_COLOR / CLICOLOR_FORCE)",
            payload: None,
        },
        VariantSpec {
            name: "always",
            doc: "Always emit ANSI colors",
            payload: None,
        },
        VariantSpec {
            name: "never",
            doc: "Never emit ANSI colors",
            payload: None,
        },
    ];

    /// Flattened schema field contributed when embedded via `#[clic(flatten)]`.
    pub const FIELDS: &'static [FieldSpec] = &[FieldSpec {
        name: "color",
        long: "color",
        short: None,
        doc: "When to colorize output (auto, always, never)",
        type_spec: TypeSpec::Enum(Self::VARIANTS),
        required: false,
        default_display: Some("auto"),
        positional: false,
        variadic: false,
        countable: false,
        env: EnvBinding::Default,
        source: SourceRule::Any,
        prompt: PromptMode::Never,
        secret: false,
        allow_cli: false,
        hidden: false,
        constraints: &[],
        conflicts_with: &[],
        requires: &[],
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
    /// process environment for `NO_COLOR` and `CLICOLOR_FORCE`.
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
                let out = Self::read(entry, ctx);
                ctx.pop();
                out
            }
            None => Some(Self::Auto),
        }
    }
}

/// Standard output format preference (`text`, `json`).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Format {
    #[default]
    Text,
    Json,
}

impl Format {
    /// Static variant descriptors for schema rendering and completions.
    pub const VARIANTS: &'static [VariantSpec] = &[
        VariantSpec {
            name: "text",
            doc: "Human-readable plain text",
            payload: None,
        },
        VariantSpec {
            name: "json",
            doc: "Machine-readable JSON",
            payload: None,
        },
    ];

    /// Flattened schema field contributed when embedded via `#[clic(flatten)]`.
    pub const FIELDS: &'static [FieldSpec] = &[FieldSpec {
        name: "format",
        long: "format",
        short: None,
        doc: "Output format (text, json)",
        type_spec: TypeSpec::Enum(Self::VARIANTS),
        required: false,
        default_display: Some("text"),
        positional: false,
        variadic: false,
        countable: false,
        env: EnvBinding::Default,
        source: SourceRule::Any,
        prompt: PromptMode::Never,
        secret: false,
        allow_cli: false,
        hidden: false,
        constraints: &[],
        conflicts_with: &[],
        requires: &[],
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
                let out = Self::read(entry, ctx);
                ctx.pop();
                out
            }
            None => Some(Self::Text),
        }
    }
}

/// Shared unit-enum reader accepting a kebab-case string or a single-key empty
/// table, attaching nearest-match suggestions on unknown variants.
pub(crate) fn read_unit_enum<T>(
    entry: &Entry,
    expected: &str,
    variants: &[VariantSpec],
    parse: impl Fn(&str) -> Option<T>,
    ctx: &mut ReadCtx,
) -> Option<T> {
    let names: Vec<&str> = variants.iter().map(|v| v.name).collect();
    let unknown = |raw: &str, target: &Entry, ctx: &mut ReadCtx| {
        let mut msg = format!(
            "unknown {expected} `{raw}`, expected one of {}",
            quoted_list(&names)
        );
        if let Some(hint) = suggest(raw, names.iter().copied()) {
            msg.push_str(&format!("; did you mean `{hint}`?"));
        }
        ctx.error(target, ErrorKind::Deserialize, msg);
    };

    match &entry.node {
        Node::Scalar(Scalar::String(raw)) | Node::Typed { value: raw, .. } => match parse(raw) {
            Some(v) => Some(v),
            None => {
                unknown(raw, entry, ctx);
                None
            }
        },
        Node::Table(table) if table.len() == 1 => {
            let (variant, payload) = table.iter().next().unwrap();
            let Some(val) = parse(variant) else {
                unknown(variant, payload, ctx);
                return None;
            };
            match &payload.node {
                Node::Table(inner) if inner.is_empty() => Some(val),
                Node::Table(_) => {
                    ctx.push(variant.clone());
                    ctx.error(payload, ErrorKind::Deserialize, "expected empty table");
                    ctx.pop();
                    None
                }
                other => {
                    ctx.push(variant.clone());
                    ctx.error(
                        payload,
                        ErrorKind::Deserialize,
                        format!("invalid type: {}, expected unit variant", other.type_name()),
                    );
                    ctx.pop();
                    None
                }
            }
        }
        Node::Table(_) => {
            ctx.error(
                entry,
                ErrorKind::Deserialize,
                "a table that holds one key was expected",
            );
            None
        }
        other => {
            ctx.error(
                entry,
                ErrorKind::Deserialize,
                format!("invalid type: {}, expected {expected}", other.type_name()),
            );
            None
        }
    }
}

fn quoted_list(items: &[&str]) -> String {
    items
        .iter()
        .map(|s| format!("`{s}`"))
        .collect::<Vec<_>>()
        .join(", ")
}
