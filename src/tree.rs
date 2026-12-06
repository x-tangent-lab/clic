//! Format-agnostic origin-tracked tree for merging config files, environment
//! variables, CLI arguments, and interactive prompts.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::rc::Rc;

use crate::error::{Error, ErrorKind, Issue};

/// Keys and entries of a merged table.
pub type Table = BTreeMap<String, Entry>;

/// Which input layer wrote a tree entry.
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
    /// Input layer kind.
    pub kind: SourceKind,
    /// Display name for errors and provenance comments.
    pub name: String,
    /// Base directory for relative path resolution (the file's absolute parent
    /// directory for files, or the working directory for env, CLI, and prompts).
    pub folder: Option<PathBuf>,
    /// Source text of a config file for formatting `line_number | line`.
    pub text: Option<String>,
}

impl Origin {
    /// Origin representing a config file.
    pub fn file(name: impl Into<String>, folder: PathBuf, text: String) -> Rc<Self> {
        Rc::new(Self {
            kind: SourceKind::File,
            name: name.into(),
            folder: Some(folder),
            text: Some(text),
        })
    }

    /// Origin representing an environment variable.
    pub fn env(var: impl AsRef<str>, cwd: PathBuf) -> Rc<Self> {
        Rc::new(Self {
            kind: SourceKind::Env,
            name: format!("env {}", var.as_ref()),
            folder: Some(cwd),
            text: None,
        })
    }

    /// Origin representing a command-line argument.
    pub fn cli(arg: impl AsRef<str>, cwd: PathBuf) -> Rc<Self> {
        Rc::new(Self {
            kind: SourceKind::Cli,
            name: format!("`{}`", arg.as_ref()),
            folder: Some(cwd),
            text: None,
        })
    }

    /// Origin representing an interactive prompt answer.
    pub fn prompt(cwd: PathBuf) -> Rc<Self> {
        Rc::new(Self {
            kind: SourceKind::Prompt,
            name: "prompt".to_owned(),
            folder: Some(cwd),
            text: None,
        })
    }

    /// Origin representing a schema default.
    pub fn default_origin() -> Rc<Self> {
        Rc::new(Self {
            kind: SourceKind::Default,
            name: "default".to_owned(),
            folder: None,
            text: None,
        })
    }

    /// 1-based line number of byte offset `at` inside [`Self::text`].
    pub fn line_number(&self, at: usize) -> Option<usize> {
        let before = self.text.as_deref()?.get(..at)?;
        Some(before.matches('\n').count() + 1)
    }

    /// Formatted source line (`"<number> | <line>"`) for byte offset `at`.
    pub fn line(&self, at: usize) -> Option<String> {
        let text = self.text.as_deref()?;
        let before = text.get(..at)?;
        let number = before.matches('\n').count() + 1;
        let start = before.rfind('\n').map_or(0, |end| end + 1);
        let line = text[start..].lines().next().unwrap_or_default();
        Some(format!("{number} | {line}"))
    }

    /// Short provenance tag for `--print-config` comments (such as
    /// `from base.toml:4`, `from env APP_PORT`, `from cli --port`, `from prompt`,
    /// or `default`).
    pub fn provenance(&self, at: Option<usize>) -> String {
        match self.kind {
            SourceKind::Default => "default".to_owned(),
            SourceKind::File => match at.and_then(|offset| self.line_number(offset)) {
                Some(number) => format!("from {}:{number}", self.name),
                None => format!("from {}", self.name),
            },
            SourceKind::Env => format!("from {}", self.name),
            SourceKind::Cli => {
                let raw = self.name.trim_matches('`');
                format!("from cli {raw}")
            }
            SourceKind::Prompt => "from prompt".to_owned(),
        }
    }
}

/// One value in the merged tree together with its origin and optional byte offset.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub node: Node,
    pub from: Rc<Origin>,
    /// Byte offset inside `from.text` for file entries.
    pub at: Option<usize>,
}

impl Entry {
    /// Creates a tree entry.
    pub fn new(node: Node, from: Rc<Origin>, at: Option<usize>) -> Self {
        Self { node, from, at }
    }

    /// Builds an [`Issue`] located at this entry and `path`.
    pub fn issue(&self, kind: ErrorKind, path: Vec<String>, message: impl Into<String>) -> Issue {
        let mut issue = Issue::new(kind, message)
            .with_origin(self.from.name.clone())
            .with_path(path);
        if let Some(line) = self.at.and_then(|at| self.from.line(at)) {
            issue = issue.with_line(line);
        }
        issue
    }
}

/// Format-agnostic scalar parsed from a config file (TOML, JSON, YAML, or custom).
#[derive(Debug, Clone, PartialEq)]
pub enum Scalar {
    String(String),
    /// Lossless non-UTF-8 operating-system string (from CLI arguments or env vars).
    OsString(OsString),
    Int(i128),
    Uint(u128),
    Float(f64),
    Bool(bool),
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
        value: String,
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
pub fn is_bare(one: char) -> bool {
    one.is_ascii_alphanumeric() || one == '_' || one == '-'
}

/// Formats keys as a dotted path, quoting any segment that is empty or
/// contains non-bare characters (such as `.`, `=`, or spaces).
pub fn format_path<'a>(keys: impl IntoIterator<Item = &'a str>) -> String {
    let mut out = String::new();
    for (index, key) in keys.into_iter().enumerate() {
        if index > 0 {
            out.push('.');
        }
        if !key.is_empty() && key.chars().all(is_bare) {
            out.push_str(key);
        } else {
            let _ = write!(out, "{key:?}");
        }
    }
    out
}

/// Parses a non-empty dotted key path from the start of `input`, returning the
/// segments and whatever text follows them.
pub fn parse_key_path(input: &str) -> Option<(Vec<String>, &str)> {
    let mut keys = Vec::new();
    let mut rest = input;
    loop {
        let (key, after) = match rest.chars().next()? {
            quote @ ('"' | '\'') => {
                let end = rest[1..].find(quote)? + 1;
                (&rest[1..end], &rest[end + 1..])
            }
            _ => {
                let end = rest.find(|one| !is_bare(one)).unwrap_or(rest.len());
                if end == 0 {
                    return None;
                }
                (&rest[..end], &rest[end..])
            }
        };
        keys.push(key.to_owned());
        match after.strip_prefix('.') {
            Some(more) => rest = more,
            None => return Some((keys, after)),
        }
    }
}

/// Merges `over` onto `under`: tables merge recursively key-by-key,
/// `Scalar::Null` removes the key from `under`, and all other nodes replace
/// what was there whole.
pub fn lay(under: &mut Table, over: Table) {
    for (key, entry) in over {
        if matches!(entry.node, Node::Scalar(Scalar::Null)) {
            under.remove(&key);
            continue;
        }
        match (under.get_mut(&key), entry) {
            (
                Some(Entry {
                    node: Node::Table(below),
                    ..
                }),
                Entry {
                    node: Node::Table(above),
                    ..
                },
            ) => lay(below, above),
            (_, entry) => {
                under.insert(key, entry);
            }
        }
    }
}

/// Sets `entry` at `path` inside `root`, creating intermediate tables as needed.
/// If `entry.node` is `Scalar::Null`, removes the leaf if present.
pub fn set_at(root: &mut Table, path: &[String], entry: Entry) -> Result<(), Issue> {
    let Some((last, around)) = path.split_last() else {
        return Ok(());
    };
    let mut inside = root;
    for (depth, key) in around.iter().enumerate() {
        if !inside.contains_key(key) {
            inside.insert(
                key.clone(),
                Entry::new(Node::Table(Table::new()), Rc::clone(&entry.from), None),
            );
        }
        match &mut inside.get_mut(key).unwrap().node {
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
    if matches!(entry.node, Node::Scalar(Scalar::Null)) {
        inside.remove(last);
    } else {
        inside.insert(last.clone(), entry);
    }
    Ok(())
}

/// Removes whatever is at `path` inside `root`, failing with
/// [`ErrorKind::Operation`] if nothing exists there or an intermediate key is
/// not a table.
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
pub fn validate_no_table_in_list(table: &Table) -> Result<(), Error> {
    let mut issues = Vec::new();
    let mut prefix = Vec::new();
    check_table_lists(table, &mut prefix, &mut issues);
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
