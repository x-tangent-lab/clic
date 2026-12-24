//! Errors, warnings, nearest-match suggestions, and standardized exit codes.
//!
//! Every [`Error`] collects one or more [`Issue`]s (each carrying an
//! [`ErrorKind`], optional origin such as `file.toml:4` or `env APP_PORT`, and
//! dotted key path) so users see every invalid or missing setting in a single
//! run. Non-fatal diagnostics (such as unknown `<PREFIX>_*` environment
//! variables) are reported as [`Warning`]s.
//!
//! # Example CLI diagnostics and exit codes
//!
//! ```text
//! # Usage typo -> exit 2 (`exit::USAGE`)
//! $ demo serve --prot 80
//! error: `--prot`: unknown option `--prot`; did you mean `--port`?
//!
//! # Multi-error collection -> exit 1 (`exit::ERROR`)
//! $ CI=true demo --no-config serve --port 0
//! error: `token`: missing field `token`
//! `--port 0`: `serve.port`: value 0 must be at least 1
//!
//! # Pressing Ctrl-D (EOF) at an interactive terminal prompt -> exit 130 (`exit::signaled(2)`)
//! $ demo
//! API access token: ^D
//! error: interactive prompt cancelled
//! ```
//!
//! ```rust
//! use clic::{Error, ErrorKind, exit, suggest};
//!
//! // Nearest-match suggestion for typos in flags, config keys, env vars, and enums.
//! assert_eq!(suggest("litsen", ["listen", "port"]), Some("listen"));
//!
//! // Standardized exit codes.
//! assert_eq!(Error::new(ErrorKind::Usage, "bad flag").exit_code(), exit::USAGE);
//! assert_eq!(Error::new(ErrorKind::Cancelled, "eof").exit_code(), exit::signaled(2));
//! assert_eq!(exit::signaled(9), 137);
//! ```

use std::fmt;
use std::sync::Arc;

use crate::tree::format_path;

/// The category of a [`clic::Error`](Error) or [`Issue`].
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ErrorKind {
    /// Missing or unknown command verb, subcommand, or CLI usage error.
    Usage,
    /// Could not read a file or inspect the filesystem.
    Io,
    /// Invalid config or inline value syntax.
    Syntax,
    /// Invalid operation against the merged tree (such as `--unset` on a
    /// missing path, descending into a non-table, or passing a secret on CLI).
    Operation,
    /// Disallowed tree shape (such as a list of tables) or type mismatch.
    Deserialize,
    /// Constraint, custom validator, or cross-field validation failure.
    Validation,
    /// Invalid explicit ordering in [`crate::ordered`].
    Order,
    /// Interactive prompting was cancelled (EOF or interrupt).
    Cancelled,
}

impl ErrorKind {
    /// Stable lowercase identifier for this error category.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Usage => "usage",
            Self::Io => "io",
            Self::Syntax => "syntax",
            Self::Operation => "operation",
            Self::Deserialize => "deserialize",
            Self::Validation => "validation",
            Self::Order => "order",
            Self::Cancelled => "cancelled",
        }
    }
}

/// One diagnostic item inside a [`Error`], carrying exact provenance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    kind: ErrorKind,
    origin: Option<String>,
    path: Vec<String>,
    message: String,
    line: Option<String>,
}

impl Issue {
    /// Creates an issue with no origin, path, or source line yet.
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            origin: None,
            path: Vec::new(),
            message: message.into(),
            line: None,
        }
    }

    /// Attaches the human-readable origin (file path, `env VAR`, CLI arg, or `prompt`).
    pub fn with_origin(mut self, origin: impl Into<String>) -> Self {
        let origin = origin.into();
        if !origin.is_empty() {
            self.origin = Some(origin);
        }
        self
    }

    /// Attaches the dotted key path leading to this issue.
    pub fn with_path(mut self, path: Vec<String>) -> Self {
        self.path = path;
        self
    }

    /// Attaches the formatted source line (such as `5 | port = "bad"`).
    pub fn with_line(mut self, line: impl Into<String>) -> Self {
        self.line = Some(line.into());
        self
    }

    /// The category of this issue.
    pub fn kind(&self) -> ErrorKind {
        self.kind
    }

    /// Where the offending value came from, if known.
    pub fn origin(&self) -> Option<&str> {
        self.origin.as_deref()
    }

    /// The keys leading to the offending value.
    pub fn path(&self) -> &[String] {
        &self.path
    }

    /// The core error message without origin, path, or line prefix/suffix.
    pub fn message(&self) -> &str {
        &self.message
    }

    /// The formatted source line of a config file, if known.
    pub fn line(&self) -> Option<&str> {
        self.line.as_deref()
    }

    /// Serializes this issue to a compact RFC 8259 JSON object string.
    pub fn to_json(&self) -> String {
        let mut out = String::new();
        self.write_json(&mut out);
        out
    }

    /// Formats this issue with ANSI terminal colors (cyan origin, bold key
    /// path, dimmed source-line snippet).
    pub fn display_colored(&self) -> String {
        let mut out = String::new();
        if let Some(origin) = &self.origin {
            out.push_str("\x1b[36m");
            out.push_str(origin);
            out.push_str("\x1b[0m: ");
        }
        if !self.path.is_empty() {
            out.push_str("\x1b[1m`");
            out.push_str(&format_path(self.path.iter().map(String::as_str)));
            out.push_str("`\x1b[0m: ");
        }
        out.push_str(&self.message);
        if let Some(line) = &self.line {
            out.push_str("\n\x1b[2m");
            out.push_str(line);
            out.push_str("\x1b[0m");
        }
        out
    }

    fn write_json(&self, out: &mut String) {
        out.push_str("{\"kind\":");
        push_json_str(out, self.kind.as_str());
        out.push_str(",\"origin\":");
        push_opt_json_str(out, self.origin.as_deref());
        out.push_str(",\"path\":[");
        for (i, seg) in self.path.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            push_json_str(out, seg);
        }
        out.push_str("],\"line\":");
        push_opt_json_str(out, self.line.as_deref());
        out.push_str(",\"message\":");
        push_json_str(out, &self.message);
        out.push('}');
    }
}

impl fmt::Display for Issue {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let keys = if self.path.is_empty() {
            String::new()
        } else {
            format!("`{}`: ", format_path(self.path.iter().map(String::as_str)))
        };
        match (&self.origin, &self.line) {
            (Some(origin), Some(line)) => {
                write!(formatter, "{origin}: {keys}{}\n{line}", self.message)
            }
            (Some(origin), None) => write!(formatter, "{origin}: {keys}{}", self.message),
            (None, Some(line)) => write!(formatter, "{keys}{}\n{line}", self.message),
            (None, None) => write!(formatter, "{keys}{}", self.message),
        }
    }
}

/// One or more issues encountered while parsing or validating a command's input.
#[derive(Debug, Clone)]
pub struct Error {
    issues: Vec<Issue>,
    help: Option<String>,
    source: Option<Arc<dyn std::error::Error + Send + Sync>>,
}

impl PartialEq for Error {
    fn eq(&self, other: &Self) -> bool {
        self.issues == other.issues
    }
}

impl Eq for Error {}

impl Error {
    /// Creates a single-issue error.
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            issues: vec![Issue::new(kind, message)],
            help: None,
            source: None,
        }
    }

    /// Wraps one [`Issue`] into an [`Error`].
    pub fn from_issue(issue: Issue) -> Self {
        Self {
            issues: vec![issue],
            help: None,
            source: None,
        }
    }

    /// Wraps a non-empty list of [`Issue`]s into an [`Error`], returning `None`
    /// if the list is empty.
    pub fn from_issues(issues: Vec<Issue>) -> Option<Self> {
        (!issues.is_empty()).then_some(Self {
            issues,
            help: None,
            source: None,
        })
    }

    /// Attaches an underlying error cause returned by [`std::error::Error::source`].
    pub fn with_source(mut self, source: impl std::error::Error + Send + Sync + 'static) -> Self {
        self.source = Some(Arc::new(source));
        self
    }

    /// The category of the primary (first) issue.
    pub fn kind(&self) -> ErrorKind {
        self.issues[0].kind
    }

    /// All collected issues in order.
    pub fn issues(&self) -> &[Issue] {
        &self.issues
    }

    /// Optional help or usage text for the active command level on CLI usage
    /// errors.
    ///
    /// Process entrypoints ([`crate::Clic::parse`], [`crate::Clic::parse_details`])
    /// print this text to `stderr` after the error message, while [`fmt::Display`]
    /// stays concise and unchanged.
    pub fn help(&self) -> Option<&str> {
        self.help.as_deref()
    }

    /// Attaches help or usage text for the active command level.
    pub(crate) fn with_help(mut self, help: impl Into<String>) -> Self {
        let help = help.into();
        if !help.is_empty() {
            self.help = Some(help);
        }
        self
    }

    /// Removes raw source-line snippets from all issues while preserving
    /// `file:line` provenance in each issue's origin.
    pub(crate) fn strip_line_snippets(mut self) -> Self {
        for issue in &mut self.issues {
            if let Some(line) = issue.line.take()
                && let Some((num_str, _)) = line.split_once(" | ")
                && let Ok(num) = num_str.trim().parse::<usize>()
                && let Some(origin) = &mut issue.origin
                && !origin.ends_with(&format!(":{num}"))
            {
                origin.push(':');
                origin.push_str(&num.to_string());
            }
        }
        self
    }

    /// Standardized process exit code for this error, computed deterministically
    /// across all collected issues (`Cancelled` = `130`, any `Usage` = `2`,
    /// otherwise `ERROR` = `1`).
    pub fn exit_code(&self) -> u8 {
        if self.issues.iter().any(|i| i.kind == ErrorKind::Cancelled) {
            exit::signaled(2)
        } else if self.issues.iter().any(|i| i.kind == ErrorKind::Usage) {
            exit::USAGE
        } else {
            exit::ERROR
        }
    }

    /// Serializes this error (category, exit code, formatted message, all
    /// collected issues, and optional usage help) to a compact RFC 8259 JSON
    /// object string.
    pub fn to_json(&self) -> String {
        let mut out = String::new();
        out.push_str("{\"kind\":");
        push_json_str(&mut out, self.kind().as_str());
        out.push_str(",\"exit_code\":");
        out.push_str(&self.exit_code().to_string());
        out.push_str(",\"message\":");
        push_json_str(&mut out, &self.to_string());
        out.push_str(",\"issues\":[");
        for (i, issue) in self.issues.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            issue.write_json(&mut out);
        }
        out.push_str("],\"help\":");
        push_opt_json_str(&mut out, self.help.as_deref());
        out.push('}');
        out
    }

    /// Formats this error with an ANSI bold-red `error:` prefix and colored
    /// issue provenance/lines.
    pub fn display_colored(&self) -> String {
        let mut out = String::from("\x1b[1;31merror:\x1b[0m ");
        for (index, issue) in self.issues.iter().enumerate() {
            if index > 0 {
                out.push('\n');
            }
            out.push_str(&issue.display_colored());
        }
        out
    }
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, issue) in self.issues.iter().enumerate() {
            if index > 0 {
                formatter.write_str("\n")?;
            }
            fmt::Display::fmt(issue, formatter)?;
        }
        Ok(())
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.source
            .as_deref()
            .map(|err| err as &(dyn std::error::Error + 'static))
    }
}

impl From<Error> for String {
    fn from(error: Error) -> Self {
        error.to_string()
    }
}

/// The category of a non-fatal [`Warning`].
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WarningKind {
    /// An unrecognized `<PREFIX>_*` environment variable was ignored.
    UnknownEnv,
    /// A deprecated flag, config key, environment variable, or subcommand was used.
    Deprecated,
    /// Any other non-fatal diagnostic warning.
    Other,
}

impl WarningKind {
    /// Stable lowercase identifier for this warning category.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::UnknownEnv => "unknown_env",
            Self::Deprecated => "deprecated",
            Self::Other => "other",
        }
    }
}

/// A non-fatal diagnostic emitted during parsing (such as an unknown prefixed
/// environment variable).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Warning {
    kind: WarningKind,
    origin: Option<String>,
    path: Vec<String>,
    line: Option<String>,
    message: String,
}

impl Warning {
    /// Creates a warning with category [`WarningKind::Other`].
    pub fn new(message: impl Into<String>) -> Self {
        Self::typed(WarningKind::Other, message)
    }

    /// Creates a warning with an explicit [`WarningKind`].
    pub fn typed(kind: WarningKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            origin: None,
            path: Vec::new(),
            line: None,
            message: message.into(),
        }
    }

    /// Sets the warning's [`WarningKind`].
    pub fn with_kind(mut self, kind: WarningKind) -> Self {
        self.kind = kind;
        self
    }

    /// Attaches the origin of the warning (such as `env APP_LITSEN` or `app.toml:4`).
    pub fn with_origin(mut self, origin: impl Into<String>) -> Self {
        let origin = origin.into();
        if !origin.is_empty() {
            self.origin = Some(origin);
        }
        self
    }

    /// Attaches the dotted key path associated with this warning.
    pub fn with_path(mut self, path: Vec<String>) -> Self {
        self.path = path;
        self
    }

    /// Attaches a formatted source line snippet (such as `4 | old_key = 1`).
    pub fn with_line(mut self, line: impl Into<String>) -> Self {
        let line = line.into();
        if !line.is_empty() {
            self.line = Some(line);
        }
        self
    }

    /// The category of this warning.
    pub fn kind(&self) -> WarningKind {
        self.kind
    }

    /// Where the warning came from, if known.
    pub fn origin(&self) -> Option<&str> {
        self.origin.as_deref()
    }

    /// The dotted key path associated with this warning, if any.
    pub fn path(&self) -> &[String] {
        &self.path
    }

    /// The formatted source line of a config file, if known.
    pub fn line(&self) -> Option<&str> {
        self.line.as_deref()
    }

    /// The warning message without prefix.
    pub fn message(&self) -> &str {
        &self.message
    }

    /// Serializes this warning to a compact RFC 8259 JSON object string.
    pub fn to_json(&self) -> String {
        let mut out = String::new();
        out.push_str("{\"kind\":");
        push_json_str(&mut out, self.kind.as_str());
        out.push_str(",\"origin\":");
        push_opt_json_str(&mut out, self.origin.as_deref());
        out.push_str(",\"path\":[");
        for (i, seg) in self.path.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            push_json_str(&mut out, seg);
        }
        out.push_str("],\"line\":");
        push_opt_json_str(&mut out, self.line.as_deref());
        out.push_str(",\"message\":");
        push_json_str(&mut out, &self.message);
        out.push_str(",\"formatted\":");
        push_json_str(&mut out, &self.to_string());
        out.push('}');
        out
    }

    /// Formats this warning with an ANSI bold-yellow `warning:` prefix and
    /// colored provenance/lines.
    pub fn display_colored(&self) -> String {
        let mut out = String::from("\x1b[1;33mwarning:\x1b[0m ");
        if let Some(origin) = &self.origin {
            out.push_str("\x1b[36m");
            out.push_str(origin);
            out.push_str("\x1b[0m: ");
        }
        if !self.path.is_empty() {
            out.push_str("\x1b[1m`");
            out.push_str(&format_path(self.path.iter().map(String::as_str)));
            out.push_str("`\x1b[0m: ");
        }
        out.push_str(&self.message);
        if let Some(line) = &self.line {
            out.push_str("\n\x1b[2m");
            out.push_str(line);
            out.push_str("\x1b[0m");
        }
        out
    }
}

fn push_opt_json_str(out: &mut String, val: Option<&str>) {
    match val {
        Some(s) => push_json_str(out, s),
        None => out.push_str("null"),
    }
}

fn push_json_str(out: &mut String, s: &str) {
    use std::fmt::Write;
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0C}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

#[cfg(feature = "serde")]
mod serde_impls {
    use serde::ser::{Serialize, SerializeStruct, Serializer};

    use super::{Error, ErrorKind, Issue, Warning, WarningKind};

    impl Serialize for ErrorKind {
        fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            serializer.serialize_str(self.as_str())
        }
    }

    impl Serialize for WarningKind {
        fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            serializer.serialize_str(self.as_str())
        }
    }

    impl Serialize for Issue {
        fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            let mut s = serializer.serialize_struct("Issue", 5)?;
            s.serialize_field("kind", &self.kind)?;
            s.serialize_field("origin", &self.origin)?;
            s.serialize_field("path", &self.path)?;
            s.serialize_field("line", &self.line)?;
            s.serialize_field("message", &self.message)?;
            s.end()
        }
    }

    impl Serialize for Error {
        fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            let mut s = serializer.serialize_struct("Error", 5)?;
            s.serialize_field("kind", &self.kind())?;
            s.serialize_field("exit_code", &self.exit_code())?;
            s.serialize_field("message", &self.to_string())?;
            s.serialize_field("issues", &self.issues)?;
            s.serialize_field("help", &self.help)?;
            s.end()
        }
    }

    impl Serialize for Warning {
        fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            let mut s = serializer.serialize_struct("Warning", 6)?;
            s.serialize_field("kind", &self.kind)?;
            s.serialize_field("origin", &self.origin)?;
            s.serialize_field("path", &self.path)?;
            s.serialize_field("line", &self.line)?;
            s.serialize_field("message", &self.message)?;
            s.serialize_field("formatted", &self.to_string())?;
            s.end()
        }
    }
}

impl fmt::Display for Warning {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let keys = if self.path.is_empty() {
            String::new()
        } else {
            format!("`{}`: ", format_path(self.path.iter().map(String::as_str)))
        };
        match (&self.origin, &self.line) {
            (Some(origin), Some(line)) => {
                write!(
                    formatter,
                    "warning: {origin}: {keys}{}\n{line}",
                    self.message
                )
            }
            (Some(origin), None) => {
                write!(formatter, "warning: {origin}: {keys}{}", self.message)
            }
            (None, Some(line)) => {
                write!(formatter, "warning: {keys}{}\n{line}", self.message)
            }
            (None, None) => write!(formatter, "warning: {keys}{}", self.message),
        }
    }
}

/// Formats a consistent deprecation warning message for `subject` with an
/// optional user-provided replacement `note`.
pub(crate) fn format_deprecated_message(subject: &str, note: &str) -> String {
    let note = note.trim();
    if note.is_empty() {
        format!("{subject} is deprecated")
    } else {
        format!("{subject} is deprecated: {note}")
    }
}

/// Formats a single-line deprecation tag for `--help` and template comments.
pub(crate) fn format_deprecated_tag(note: &str) -> String {
    let note = crate::tree::sanitize_comment(note.trim());
    if note.is_empty() {
        "deprecated".to_owned()
    } else {
        format!("deprecated: {note}")
    }
}

/// Finds the closest candidate to `input` using optimal string alignment
/// (Damerau-Levenshtein) distance, returning `None` when nothing is close
/// enough to be a plausible typo.
pub fn suggest<'a>(input: &str, candidates: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    const MAX_LEN: usize = 128;
    let needle: Vec<char> = input
        .chars()
        .take(MAX_LEN + 1)
        .map(|c| c.to_ascii_lowercase())
        .collect();
    if needle.len() < 2 || needle.len() > MAX_LEN {
        return None;
    }
    let limit = (needle.len() / 2).clamp(1, 3);
    let mut best: Option<(usize, &'a str)> = None;
    let mut hay = Vec::new();
    let mut prev2 = Vec::new();
    let mut prev1 = Vec::new();
    let mut curr = Vec::new();

    for candidate in candidates {
        hay.clear();
        let mut too_long = false;
        for ch in candidate.chars() {
            if hay.len() >= needle.len() + limit {
                too_long = true;
                break;
            }
            hay.push(ch.to_ascii_lowercase());
        }
        if too_long || needle.len().abs_diff(hay.len()) > limit {
            continue;
        }
        let dist = osa_distance(&needle, &hay, &mut prev2, &mut prev1, &mut curr);
        if dist > 0 && dist <= limit && best.is_none_or(|(best_dist, _)| dist < best_dist) {
            best = Some((dist, candidate));
            if dist == 1 {
                // Can't beat distance 1 without being identical.
                break;
            }
        }
    }
    best.map(|(_, candidate)| candidate)
}

/// Optimal string alignment distance (insertions, deletions, substitutions,
/// and adjacent transpositions), reusing caller-provided row buffers.
fn osa_distance(
    a: &[char],
    b: &[char],
    prev2: &mut Vec<usize>,
    prev1: &mut Vec<usize>,
    curr: &mut Vec<usize>,
) -> usize {
    let (m, n) = (a.len(), b.len());
    if m == 0 {
        return n;
    }
    if n == 0 {
        return m;
    }
    prev2.resize(n + 1, 0);
    prev2.fill(0);
    prev1.clear();
    prev1.extend(0..=n);
    curr.resize(n + 1, 0);
    for i in 1..=m {
        curr[0] = i;
        for j in 1..=n {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut best = (prev1[j] + 1).min(curr[j - 1] + 1).min(prev1[j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(prev2[j - 2] + 1);
            }
            curr[j] = best;
        }
        std::mem::swap(prev2, prev1);
        std::mem::swap(prev1, curr);
    }
    prev1[n]
}

/// Standardized process exit codes and child-process exit status helpers.
pub mod exit {
    /// Success (including meta-actions such as `--help` and `--version`).
    pub const OK: u8 = 0;

    /// General application, I/O, config syntax, deserialization, or validation error.
    pub const ERROR: u8 = 1;

    /// CLI invocation / usage error (such as an unknown option or missing subcommand).
    pub const USAGE: u8 = 2;

    /// A wrapper command could not launch or run the requested program (matching
    /// `timeout` and `env`).
    pub const FAILED: u8 = 125;

    /// Shell-compatible status for a child process that exited with `code`.
    /// Out-of-range codes clamp to `255`.
    pub fn exited(code: i32) -> u8 {
        u8::try_from(code).unwrap_or(u8::MAX)
    }

    /// Shell-compatible status (`128 + signal`) for a child process terminated
    /// by `signal`. Non-positive or overflowing signals clamp to `255`.
    pub fn signaled(signal: i32) -> u8 {
        const SIGNALED: i32 = 128;
        if signal <= 0 {
            return u8::MAX;
        }
        exited(SIGNALED.saturating_add(signal))
    }
}
