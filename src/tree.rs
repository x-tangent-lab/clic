//! Format-agnostic origin-tracked tree for merging config files, environment
//! variables, CLI arguments, and interactive prompts.

use std::cell::RefCell;
use std::collections::btree_map::Entry as MapEntry;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::error::{Error, ErrorKind, Issue, Warning, WarningKind};
use crate::schema::{CommandSpec, FieldSpec, SubcommandSpec, TypeSpec};

/// Keys and entries of a merged table.
pub type Table = BTreeMap<String, Entry>;

/// Which input layer wrote a tree entry.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SourceKind {
    /// Schema default value.
    Default,
    /// Config file (TOML, JSON, YAML, or custom format).
    File,
    /// Environment variable.
    Env,
    /// Command-line argument.
    Cli,
    /// Interactive terminal prompt.
    Prompt,
}

/// Where an entry in the merged tree came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Origin {
    kind: SourceKind,
    name: String,
    folder: Option<PathBuf>,
    text: Option<String>,
    /// Whether this entry was loaded from a file-backed secret (`*_FILE` /
    /// `--*-file`), allowing CLI path specification without exposing plaintext
    /// secret bytes on the command line.
    from_secret_file: bool,
    /// Precomputed byte offsets of each 1-based line start in `text`.
    line_starts: Vec<usize>,
    /// 1-based line numbers containing at least one secret value whose raw
    /// source line must not be echoed in diagnostics.
    secret_lines: RefCell<BTreeSet<usize>>,
}

impl Origin {
    /// Origin representing a config file.
    pub fn file(name: impl Into<String>, folder: PathBuf, text: String) -> Rc<Self> {
        let mut line_starts = vec![0usize];
        for (idx, b) in text.bytes().enumerate() {
            if b == b'\n' {
                line_starts.push(idx + 1);
            }
        }
        Rc::new(Self {
            kind: SourceKind::File,
            name: name.into(),
            folder: Some(folder),
            text: Some(text),
            from_secret_file: false,
            line_starts,
            secret_lines: RefCell::new(BTreeSet::new()),
        })
    }

    /// Origin representing an environment variable.
    pub fn env(var: impl AsRef<str>, cwd: PathBuf) -> Rc<Self> {
        Rc::new(Self {
            kind: SourceKind::Env,
            name: format!("env {}", var.as_ref()),
            folder: Some(cwd),
            text: None,
            from_secret_file: false,
            line_starts: Vec::new(),
            secret_lines: RefCell::new(BTreeSet::new()),
        })
    }

    /// Origin representing an environment variable pointing to a secret file (`*_FILE`).
    pub(crate) fn env_secret_file(var: impl AsRef<str>, cwd: PathBuf) -> Rc<Self> {
        Rc::new(Self {
            kind: SourceKind::Env,
            name: format!("env {}", var.as_ref()),
            folder: Some(cwd),
            text: None,
            from_secret_file: true,
            line_starts: Vec::new(),
            secret_lines: RefCell::new(BTreeSet::new()),
        })
    }

    /// Origin representing a command-line argument.
    pub fn cli(arg: impl AsRef<str>, cwd: PathBuf) -> Rc<Self> {
        Rc::new(Self {
            kind: SourceKind::Cli,
            name: format!("`{}`", arg.as_ref()),
            folder: Some(cwd),
            text: None,
            from_secret_file: false,
            line_starts: Vec::new(),
            secret_lines: RefCell::new(BTreeSet::new()),
        })
    }

    /// Origin representing a CLI secret-file flag (`--<flag>-file <path>`).
    pub(crate) fn cli_secret_file(arg: impl AsRef<str>, cwd: PathBuf) -> Rc<Self> {
        Rc::new(Self {
            kind: SourceKind::Cli,
            name: format!("`{}`", arg.as_ref()),
            folder: Some(cwd),
            text: None,
            from_secret_file: true,
            line_starts: Vec::new(),
            secret_lines: RefCell::new(BTreeSet::new()),
        })
    }

    /// Origin representing an interactive prompt answer.
    pub fn prompt(cwd: PathBuf) -> Rc<Self> {
        Rc::new(Self {
            kind: SourceKind::Prompt,
            name: "prompt".to_owned(),
            folder: Some(cwd),
            text: None,
            from_secret_file: false,
            line_starts: Vec::new(),
            secret_lines: RefCell::new(BTreeSet::new()),
        })
    }

    /// Origin representing a schema default value (used for validating default
    /// values against declarative constraints and rendering evaluated defaults).
    #[doc(hidden)]
    pub fn default_origin() -> Rc<Self> {
        Rc::new(Self {
            kind: SourceKind::Default,
            name: "default".to_owned(),
            folder: None,
            text: None,
            from_secret_file: false,
            line_starts: Vec::new(),
            secret_lines: RefCell::new(BTreeSet::new()),
        })
    }

    /// Untracked origin used when validating directly constructed Rust values
    /// without an external config, env, or CLI source.
    pub(crate) fn untracked() -> Rc<Self> {
        Rc::new(Self {
            kind: SourceKind::Default,
            name: String::new(),
            folder: None,
            text: None,
            from_secret_file: false,
            line_starts: Vec::new(),
            secret_lines: RefCell::new(BTreeSet::new()),
        })
    }

    pub(crate) fn is_secret_file(&self) -> bool {
        self.from_secret_file
    }

    pub(crate) fn mark_secret_line(&self, line: usize) {
        self.secret_lines.borrow_mut().insert(line);
    }

    pub(crate) fn is_secret_line(&self, line: usize) -> bool {
        self.secret_lines.borrow().contains(&line)
    }

    /// Input layer kind that produced this origin.
    pub fn kind(&self) -> SourceKind {
        self.kind
    }

    /// Display name for diagnostics and provenance comments.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Base directory for relative path resolution (the file's absolute parent
    /// directory for files, or the working directory for env, CLI, and prompts).
    pub fn folder(&self) -> Option<&Path> {
        self.folder.as_deref()
    }

    /// Source text of a config file for formatting `line_number | line`, if known.
    pub fn text(&self) -> Option<&str> {
        self.text.as_deref()
    }

    /// Byte offset of the start of a 1-based line number inside [`Self::text`].
    pub fn line_start(&self, line_1based: usize) -> Option<usize> {
        let idx = line_1based.checked_sub(1)?;
        self.line_starts.get(idx).copied()
    }

    /// 1-based line number of byte offset `at` inside [`Self::text`].
    pub fn line_number(&self, at: usize) -> Option<usize> {
        let text = self.text.as_deref()?;
        if at > text.len() || !text.is_char_boundary(at) {
            return None;
        }
        let line = self.line_starts.partition_point(|&start| start <= at);
        Some(line.max(1))
    }

    /// Formatted source line (`"<number> | <line>"`) for byte offset `at`.
    pub fn line(&self, at: usize) -> Option<String> {
        let text = self.text.as_deref()?;
        let number = self.line_number(at)?;
        let start = self.line_starts[number - 1];
        let line = text[start..].lines().next().unwrap_or_default();
        Some(format!("{number} | {line}"))
    }

    /// Short provenance tag for `--print-config` comments (such as
    /// `from base.toml:4`, `from env APP_PORT`, `from cli --port`, `from prompt`,
    /// or `default`). When `is_secret` is true, CLI argument values are omitted.
    pub fn provenance(&self, at: Option<usize>, is_secret: bool) -> String {
        let clean_name = sanitize_comment(&self.name);
        match self.kind {
            SourceKind::Default => "default".to_owned(),
            SourceKind::File => match at.and_then(|offset| self.line_number(offset)) {
                Some(number) => format!("from {clean_name}:{number}"),
                None => format!("from {clean_name}"),
            },
            SourceKind::Env => format!("from {clean_name}"),
            SourceKind::Cli => {
                if is_secret && !self.from_secret_file {
                    "from cli".to_owned()
                } else {
                    let raw = clean_name
                        .strip_prefix('`')
                        .and_then(|s| s.strip_suffix('`'))
                        .unwrap_or(&clean_name);
                    format!("from cli {raw}")
                }
            }
            SourceKind::Prompt => "from prompt".to_owned(),
        }
    }
}

/// Replaces control characters forbidden in TOML comments (`U+0000..=U+0008`,
/// `U+000A..=U+001F`, `U+007F`) so rendered comment lines stay valid single-line
/// TOML comments.
pub(crate) fn sanitize_comment(raw: &str) -> String {
    let is_forbidden =
        |c: char| matches!(c, '\u{0000}'..='\u{0008}' | '\u{000A}'..='\u{001F}' | '\u{007F}');
    if !raw.chars().any(is_forbidden) {
        return raw.to_owned();
    }
    let mut out = String::with_capacity(raw.len());
    for c in raw.chars() {
        match c {
            '\n' | '\r' => out.push(' '),
            c if is_forbidden(c) => {
                let _ = write!(out, "\\u{:04X}", c as u32);
            }
            other => out.push(other),
        }
    }
    out
}

/// One value in the merged tree together with its origin and optional byte offset.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// Parsed tree node value.
    pub node: Node,
    /// Origin describing where this entry came from.
    pub from: Rc<Origin>,
    /// Byte offset inside [`Origin::text`] for file entries.
    pub at: Option<usize>,
}

impl Entry {
    /// Creates a tree entry.
    pub fn new(node: Node, from: Rc<Origin>, at: Option<usize>) -> Self {
        Self { node, from, at }
    }

    /// Builds an [`Issue`] located at this entry and `path`.
    pub fn issue(&self, kind: ErrorKind, path: Vec<String>, message: impl Into<String>) -> Issue {
        self.issue_maybe_secret(kind, path, message, false)
    }

    fn provenance_parts(&self, is_secret: bool) -> (Option<String>, Option<String>) {
        let mut origin =
            if is_secret && self.from.kind == SourceKind::Cli && !self.from.from_secret_file {
                Some("cli".to_owned())
            } else if !self.from.name.is_empty() {
                Some(self.from.name.clone())
            } else {
                None
            };
        let line_num = self.at.and_then(|at| self.from.line_number(at));
        let suppress_snippet =
            is_secret || line_num.is_some_and(|num| self.from.is_secret_line(num));
        let line = if !suppress_snippet {
            self.at.and_then(|at| self.from.line(at))
        } else {
            if self.from.kind == SourceKind::File
                && let Some(num) = line_num
            {
                origin = Some(format!("{}:{num}", self.from.name));
            }
            None
        };
        (origin, line)
    }

    /// Builds an [`Issue`] located at this entry and `path`, suppressing
    /// cleartext CLI values and source snippets when `is_secret` is true.
    pub fn issue_maybe_secret(
        &self,
        kind: ErrorKind,
        path: Vec<String>,
        message: impl Into<String>,
        is_secret: bool,
    ) -> Issue {
        let (origin, line) = self.provenance_parts(is_secret);
        let mut issue = Issue::new(kind, message).with_path(path);
        if let Some(origin) = origin {
            issue = issue.with_origin(origin);
        }
        if let Some(line) = line {
            issue = issue.with_line(line);
        }
        issue
    }

    /// Builds a [`Warning`] located at this entry and `path`, suppressing
    /// cleartext CLI values and source snippets when `is_secret` is true.
    pub(crate) fn warning_maybe_secret(
        &self,
        kind: WarningKind,
        path: Vec<String>,
        message: impl Into<String>,
        is_secret: bool,
    ) -> Warning {
        let (origin, line) = self.provenance_parts(is_secret);
        let mut warning = Warning::typed(kind, message).with_path(path);
        if let Some(origin) = origin {
            warning = warning.with_origin(origin);
        }
        if let Some(line) = line {
            warning = warning.with_line(line);
        }
        warning
    }
}

/// Marks every source line in `table` that belongs to a secret field in `spec`
/// so sibling errors on the same line never echo secret values in snippets.
pub(crate) fn mark_secret_lines(table: &Table, spec: &CommandSpec) {
    mark_scope_secret_lines(table, spec.fields, spec.subcommands);
}

fn mark_scope_secret_lines(table: &Table, fields: &[FieldSpec], subcommands: &[SubcommandSpec]) {
    for field in fields {
        if let Some(entry) = table.get(field.name) {
            if field.secret || field.type_spec.is_secret() {
                mark_entry_secret_lines(entry);
            } else {
                mark_type_secret_lines(entry, &field.type_spec);
            }
        }
    }
    for sub in subcommands {
        if let Some(entry) = table.get(sub.config_key)
            && let Node::Table(sub_table) = &entry.node
        {
            mark_scope_secret_lines(sub_table, sub.fields, sub.subcommands);
        }
    }
}

fn mark_type_secret_lines(entry: &Entry, ty: &TypeSpec) {
    match ty {
        TypeSpec::Secret(_) => mark_entry_secret_lines(entry),
        TypeSpec::Optional(inner) => mark_type_secret_lines(entry, inner),
        TypeSpec::Struct(fields) => {
            if let Node::Table(map) = &entry.node {
                mark_scope_secret_lines(map, fields, &[]);
            }
        }
        TypeSpec::Map(val_ty) => {
            if let Node::Table(map) = &entry.node {
                for item in map.values() {
                    mark_type_secret_lines(item, val_ty);
                }
            }
        }
        TypeSpec::List(elem_ty) => {
            if let Node::List(items) = &entry.node {
                for item in items {
                    mark_type_secret_lines(item, elem_ty);
                }
            }
        }
        TypeSpec::Tuple(elems) => {
            if let Node::List(items) = &entry.node {
                for (item, elem_ty) in items.iter().zip(elems.iter()) {
                    mark_type_secret_lines(item, elem_ty);
                }
            }
        }
        TypeSpec::Enum(variants) => {
            if let Node::Table(map) = &entry.node {
                for (k, v) in map {
                    if let Some(var) = variants.iter().find(|var| var.name == k)
                        && let Some(payload) = var.payload
                    {
                        mark_type_secret_lines(v, payload);
                    }
                }
            }
        }
        _ => {}
    }
}

fn mark_entry_secret_lines(entry: &Entry) {
    if let Some(num) = entry.at.and_then(|at| entry.from.line_number(at)) {
        entry.from.mark_secret_line(num);
        if let Node::Scalar(Scalar::String(s)) = &entry.node {
            let newlines = s.bytes().filter(|&b| b == b'\n').count();
            if newlines > 0 {
                for l in num..=num.saturating_add(newlines + 2) {
                    entry.from.mark_secret_line(l);
                }
            }
        }
    }
    match &entry.node {
        Node::Table(map) => {
            for child in map.values() {
                mark_entry_secret_lines(child);
            }
        }
        Node::List(items) => {
            for child in items {
                mark_entry_secret_lines(child);
            }
        }
        _ => {}
    }
}

/// Format-agnostic scalar parsed from a config file (TOML, JSON, YAML, or custom).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum Scalar {
    /// UTF-8 string value.
    String(String),
    /// Lossless non-UTF-8 operating-system string (from CLI arguments or env vars).
    OsString(OsString),
    /// Signed 128-bit integer value.
    Int(i128),
    /// Unsigned 128-bit integer value.
    Uint(u128),
    /// IEEE-754 double-precision floating-point value.
    Float(f64),
    /// Boolean value.
    Bool(bool),
    /// Explicit null (unsets inherited values or materializes `Option::None`).
    Null,
}

impl Scalar {
    /// Human-readable kind name for error messages.
    pub fn type_name(&self) -> &'static str {
        match self {
            Self::String(_) => "string",
            Self::OsString(_) => "non-UTF-8 string",
            Self::Int(_) | Self::Uint(_) => "integer",
            Self::Float(_) => "float",
            Self::Bool(_) => "boolean",
            Self::Null => "null",
        }
    }
}

/// A node in the merged configuration tree.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    /// Key-value table (merged recursively across layers).
    Table(Table),
    /// Ordered sequence of plain values or nested lists (replaces whole).
    List(Vec<Entry>),
    /// Typed scalar parsed from a structured config file.
    Scalar(Scalar),
    /// Raw string value from CLI, environment, or interactive prompt, converted
    /// according to the target field's expected type. When the text began like
    /// inline TOML (`{`, `[`, `"`, `'`) and failed to parse, `parse_error`
    /// keeps the syntax error so table/list/enum targets can surface it.
    Typed {
        /// Raw UTF-8 text received from CLI, environment, or prompt.
        value: String,
        /// Optional inline syntax error preserved for structured target types.
        parse_error: Option<String>,
    },
}

impl Node {
    /// Convenience constructor for a plain typed string with no syntax error.
    pub fn typed(value: impl Into<String>) -> Self {
        Self::Typed {
            value: value.into(),
            parse_error: None,
        }
    }

    /// Human-readable kind name for error messages.
    pub fn type_name(&self) -> &'static str {
        match self {
            Self::Table(_) => "table",
            Self::List(_) => "list",
            Self::Scalar(scalar) => scalar.type_name(),
            Self::Typed { .. } => "string",
        }
    }
}

/// Whether `one` is allowed in an unquoted dotted key segment.
#[doc(hidden)]
pub fn is_bare(one: char) -> bool {
    one.is_ascii_alphanumeric() || one == '_' || one == '-'
}

/// Formats keys as a dotted path, quoting any segment that is empty or
/// contains non-bare characters using valid TOML/JSON basic-string escaping.
#[doc(hidden)]
pub fn format_path<'a>(keys: impl IntoIterator<Item = &'a str>) -> String {
    let mut out = String::new();
    for (index, key) in keys.into_iter().enumerate() {
        if index > 0 {
            out.push('.');
        }
        if !key.is_empty() && key.chars().all(is_bare) {
            out.push_str(key);
        } else {
            push_quoted_string(&mut out, key);
        }
    }
    out
}

/// Appends `text` as a double-quoted TOML/JSON basic string (`"..."`) with
/// valid RFC 8259 and TOML escapes.
#[doc(hidden)]
pub fn push_quoted_string(out: &mut String, text: &str) {
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0C}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || c == '\u{7F}' => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Maximum nesting depth permitted in configuration trees and dotted key paths,
/// guarding against stack overflow on deeply nested inputs.
pub(crate) const MAX_TREE_DEPTH: usize = 128;

/// Parses a non-empty dotted key path from the start of `input`, returning the
/// segments and whatever text follows them. Double-quoted segments unescape
/// `\"`, `\\`, `\n`, `\r`, `\t`, `\b`, `\f`, and `\uXXXX`.
#[doc(hidden)]
pub fn parse_key_path(input: &str) -> Option<(Vec<String>, &str)> {
    let mut keys = Vec::new();
    let mut rest = input;
    loop {
        let (key, after) = match rest.chars().next()? {
            '"' => parse_double_quoted_segment(rest)?,
            '\'' => {
                let end = rest[1..].find('\'')? + 1;
                (rest[1..end].to_owned(), &rest[end + 1..])
            }
            _ => {
                let end = rest.find(|one| !is_bare(one)).unwrap_or(rest.len());
                if end == 0 {
                    return None;
                }
                (rest[..end].to_owned(), &rest[end..])
            }
        };
        keys.push(key);
        if keys.len() > MAX_TREE_DEPTH {
            return None;
        }
        match after.strip_prefix('.') {
            Some(more) => rest = more,
            None => return Some((keys, after)),
        }
    }
}

fn parse_double_quoted_segment(input: &str) -> Option<(String, &str)> {
    let mut out = String::new();
    let mut chars = input[1..].char_indices();
    while let Some((idx, ch)) = chars.next() {
        match ch {
            '"' => return Some((out, &input[idx + 2..])),
            '\\' => {
                let (_, esc) = chars.next()?;
                match esc {
                    '"' => out.push('"'),
                    '\\' => out.push('\\'),
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    'b' => out.push('\u{08}'),
                    'f' => out.push('\u{0C}'),
                    'u' => {
                        let mut hex = String::with_capacity(4);
                        for _ in 0..4 {
                            hex.push(chars.next()?.1);
                        }
                        if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                            return None;
                        }
                        let code = u32::from_str_radix(&hex, 16).ok()?;
                        out.push(char::from_u32(code)?);
                    }
                    _ => return None,
                }
            }
            other => out.push(other),
        }
    }
    None
}

/// Recursively strips `Scalar::Null` entries from a freshly inserted table so
/// JSON/YAML `null` behaves identically whether or not a lower layer existed.
fn strip_nulls(table: Table) -> Table {
    let mut out = Table::new();
    for (key, mut entry) in table {
        match entry.node {
            Node::Scalar(Scalar::Null) => continue,
            Node::Table(inner) => {
                entry.node = Node::Table(strip_nulls(inner));
                out.insert(key, entry);
            }
            _ => {
                out.insert(key, entry);
            }
        }
    }
    out
}

/// Merges `over` onto `under`: tables merge recursively key-by-key,
/// `Scalar::Null` removes the key from `under`, and all other nodes replace
/// what was there whole.
#[doc(hidden)]
pub fn lay(under: &mut Table, over: Table) {
    for (key, mut entry) in over {
        if matches!(entry.node, Node::Scalar(Scalar::Null)) {
            under.remove(&key);
            continue;
        }
        match (under.get_mut(&key), entry.node) {
            (
                Some(Entry {
                    node: Node::Table(below),
                    ..
                }),
                Node::Table(above),
            ) => lay(below, above),
            (_, Node::Table(above)) => {
                entry.node = Node::Table(strip_nulls(above));
                under.insert(key, entry);
            }
            (_, node) => {
                entry.node = node;
                under.insert(key, entry);
            }
        }
    }
}

/// Sets `entry` at `path` inside `root`, creating intermediate tables as needed.
/// If `entry.node` is `Scalar::Null`, removes the leaf if present without
/// creating missing intermediate tables.
#[doc(hidden)]
pub fn set_at(root: &mut Table, path: &[String], mut entry: Entry) -> Result<(), Issue> {
    if path.len() > MAX_TREE_DEPTH {
        return Err(entry.issue(
            ErrorKind::Operation,
            Vec::new(),
            format!("key path exceeds maximum nesting depth of {MAX_TREE_DEPTH}"),
        ));
    }
    let Some((last, around)) = path.split_last() else {
        return Ok(());
    };
    let is_null = matches!(entry.node, Node::Scalar(Scalar::Null));
    let mut inside = root;
    for (depth, key) in around.iter().enumerate() {
        let slot = match inside.entry(key.clone()) {
            MapEntry::Occupied(occ) => occ.into_mut(),
            MapEntry::Vacant(_) if is_null => return Ok(()),
            MapEntry::Vacant(vac) => vac.insert(Entry::new(
                Node::Table(Table::new()),
                Rc::clone(&entry.from),
                None,
            )),
        };
        match &mut slot.node {
            Node::Table(next) => inside = next,
            _ => {
                let prefix = format_path(around[..=depth].iter().map(String::as_str));
                let full = format_path(path.iter().map(String::as_str));
                return Err(entry.issue(
                    ErrorKind::Operation,
                    Vec::new(),
                    format!("`{prefix}` is a value, and `{full}` cannot be in it"),
                ));
            }
        }
    }
    if is_null {
        inside.remove(last);
    } else {
        match (inside.get_mut(last), entry.node) {
            (
                Some(Entry {
                    node: Node::Table(below),
                    ..
                }),
                Node::Table(above),
            ) => lay(below, above),
            (_, Node::Table(above)) => {
                entry.node = Node::Table(strip_nulls(above));
                inside.insert(last.clone(), entry);
            }
            (_, node) => {
                entry.node = node;
                inside.insert(last.clone(), entry);
            }
        }
    }
    Ok(())
}

/// Removes whatever is at `path` inside `root`, failing with
/// [`ErrorKind::Operation`] if nothing exists there or an intermediate key is
/// not a table.
#[doc(hidden)]
pub fn unset_at(root: &mut Table, path: &[String], origin: &Rc<Origin>) -> Result<(), Issue> {
    let Some((last, around)) = path.split_last() else {
        return Ok(());
    };
    let full = format_path(path.iter().map(String::as_str));
    let missing = || {
        Issue::new(ErrorKind::Operation, format!("nothing is at `{full}`"))
            .with_origin(origin.name.clone())
    };
    let mut inside = root;
    for (depth, key) in around.iter().enumerate() {
        let Some(slot) = inside.get_mut(key) else {
            return Err(missing());
        };
        match &mut slot.node {
            Node::Table(next) => inside = next,
            _ => {
                let prefix = format_path(around[..=depth].iter().map(String::as_str));
                return Err(Issue::new(
                    ErrorKind::Operation,
                    format!("`{prefix}` is a value, and `{full}` cannot be in it"),
                )
                .with_origin(origin.name.clone()));
            }
        }
    }
    match inside.remove(last) {
        Some(_) => Ok(()),
        None => Err(missing()),
    }
}

/// Verifies that no list in `table` holds a table (directly or inside nested
/// lists), collecting every violation into a single [`Error`].
#[doc(hidden)]
pub fn validate_no_table_in_list(table: &Table) -> Result<(), Error> {
    let mut issues = Vec::new();
    let mut prefix = Vec::new();
    check_table_lists(table, &mut prefix, &mut issues);
    match Error::from_issues(issues) {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

/// Verifies that a standalone [`Node`] (such as an inline CLI/env value) does
/// not contain any list holding a table, without cloning `node`.
pub(crate) fn validate_node_no_table_in_list(
    node: &Node,
    origin: &Rc<Origin>,
) -> Result<(), Error> {
    let mut issues = Vec::new();
    let mut prefix = Vec::new();
    match node {
        Node::Table(table) => check_table_lists(table, &mut prefix, &mut issues),
        Node::List(items) if list_holds_table(items) => {
            issues.push(
                Issue::new(
                    ErrorKind::Deserialize,
                    "a list holds plain values. Things that have keys are each written as a \
                     table with a name, such as `[forwards.web]`",
                )
                .with_origin(origin.name.clone()),
            );
        }
        _ => {}
    }
    match Error::from_issues(issues) {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

fn check_table_lists(table: &Table, prefix: &mut Vec<String>, issues: &mut Vec<Issue>) {
    for (key, entry) in table {
        prefix.push(key.clone());
        match &entry.node {
            Node::Table(inner) => check_table_lists(inner, prefix, issues),
            Node::List(items) if list_holds_table(items) => {
                issues.push(entry.issue(
                    ErrorKind::Deserialize,
                    prefix.clone(),
                    "a list holds plain values. Things that have keys are each written as a \
                     table with a name, such as `[forwards.web]`",
                ));
            }
            _ => {}
        }
        prefix.pop();
    }
}

fn list_holds_table(items: &[Entry]) -> bool {
    items.iter().any(|item| match &item.node {
        Node::Table(_) => true,
        Node::List(inner) => list_holds_table(inner),
        _ => false,
    })
}
