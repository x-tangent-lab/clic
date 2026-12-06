//! What a chain of arguments says: each argument is a TOML file or an
//! operation on one key, and they are applied in order to one tree.

use std::collections::BTreeMap;
use std::collections::btree_map::Entry as Slot;
use std::ffi::OsStr;
use std::fmt::{Display, Write as _};
use std::path::{self, Path, PathBuf};
use std::rc::Rc;
use std::{env, fs};

use toml::Spanned;
use toml::de::{DeArray, DeTable, DeValue};

/// The keys of a table, each with what it holds.
pub(crate) type Table = BTreeMap<String, Entry>;

/// What a key holds, and where that was written.
pub(crate) struct Entry {
    pub node: Node,
    pub from: Rc<Origin>,
    /// Where the key is in the text of its file.
    pub at: Option<usize>,
}

pub(crate) enum Node {
    Table(Table),
    /// The values of a list, each with where it was written, as a value
    /// that is not in a list has it.
    List(Vec<Entry>),
    /// A value that is written in TOML, which is not a table or a list:
    /// one of a file, or one of an operation that is a quoted string.
    Toml(String),
    /// The value of an operation as it was typed, which is read as what
    /// its key takes.
    Typed(String),
}

/// Where a part of the tree was written: a file, or an argument.
pub(crate) struct Origin {
    /// How an error names it: the path of the file, or the argument.
    pub name: String,
    /// Where a path that it gives without a root starts: the folder of the
    /// file, or the folder that the command works in.
    pub folder: PathBuf,
    /// The text of the file, for an error to show a line of it.
    pub text: Option<String>,
}

impl Origin {
    /// The line of the file that holds this place of its text, after its
    /// number, as an error shows it.
    pub(crate) fn line(&self, at: usize) -> Option<String> {
        let text = self.text.as_deref()?;
        let before = text.get(..at)?;
        let number = before.matches('\n').count() + 1;
        let start = before.rfind('\n').map_or(0, |end| end + 1);
        let line = text[start..].lines().next().unwrap_or_default();
        Some(format!("{number} | {line}"))
    }
}

/// What an operation does at its path.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Change {
    /// Puts a value there, whether something is there or not.
    Set,
    /// Puts a value there, where nothing may be yet.
    Create,
    /// Puts a value there, where something must be already.
    Update,
    /// Removes what is there.
    Delete,
}

/// Applies each argument of a chain in order, and returns the tree that
/// they leave.
pub(crate) fn tree(
    arguments: impl IntoIterator<Item = impl AsRef<OsStr>>,
) -> Result<Table, String> {
    let mut root = Table::new();
    for argument in arguments {
        let argument = argument.as_ref();
        match argument.to_str().and_then(operation) {
            Some((change, keys, value)) => {
                let typed = argument.to_string_lossy();
                let wrong = |why: String| format!("`{typed}`: {why}");
                let folder = env::current_dir().map_err(|error| wrong(error.to_string()))?;
                let from = Rc::new(Origin {
                    name: format!("`{typed}`"),
                    folder,
                    text: None,
                });
                let node = value.map(|value| given(value, &keys, &from)).transpose();
                apply(&mut root, change, &keys, node.map_err(wrong)?, &from).map_err(wrong)?;
            }
            None => lay(&mut root, file(Path::new(argument))?),
        }
    }
    Ok(root)
}

/// Whether an argument of a chain is a file, and not an operation.
pub(crate) fn is_file(argument: &OsStr) -> bool {
    argument.to_str().and_then(operation).is_none()
}

/// Reads an argument as an operation: what it does, the keys of its path,
/// and its value if it has one. It is `None` for an argument that is not
/// written as one, which is then the path of a file.
fn operation(argument: &str) -> Option<(Change, Vec<String>, Option<&str>)> {
    if let Some(path) = argument.strip_prefix('-') {
        return Some((Change::Delete, keys(path)?, None));
    }
    let (change, assigned) = match argument.split_at_checked(1) {
        Some(("+", assigned)) => (Change::Create, assigned),
        Some(("~", assigned)) => (Change::Update, assigned),
        _ => (Change::Set, argument),
    };
    let (path, value) = assigned.split_once('=')?;
    Some((change, keys(path)?, Some(value)))
}

/// The keys of a path, which are joined by dots as in TOML: each is made of
/// letters, digits, `_` and `-`, or stands between quotes. It is `None` for
/// a text that is not a path.
fn keys(path: &str) -> Option<Vec<String>> {
    let mut keys = Vec::new();
    let mut rest = path;
    loop {
        let (key, after) = match rest.chars().next()? {
            quote @ ('"' | '\'') => {
                let end = rest[1..].find(quote)? + 1;
                (&rest[1..end], &rest[end + 1..])
            }
            _ => {
                let end = rest.find(|one| !is_bare(one)).unwrap_or(rest.len());
                (&rest[..end], &rest[end..])
            }
        };
        if key.is_empty() && !rest.starts_with(['"', '\'']) {
            return None;
        }
        keys.push(key.to_owned());
        match after.strip_prefix('.') {
            Some(more) => rest = more,
            None if after.is_empty() => return Some(keys),
            None => return None,
        }
    }
}

/// Whether a character is allowed in an unquoted TOML bare key.
fn is_bare(one: char) -> bool {
    one.is_ascii_alphanumeric() || one == '_' || one == '-'
}

/// Formats keys as a dotted TOML path for errors, quoting non-bare keys.
pub(crate) fn format_path<'a>(keys: impl IntoIterator<Item = &'a str>) -> String {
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

/// The path that these keys make, as an error says it.
fn path(keys: &[String]) -> String {
    format_path(keys.iter().map(String::as_str))
}

/// What the value of an operation is in the tree. One that is written as
/// TOML is that: a table between braces, a list between brackets, or a
/// string between quotes. Anything else is kept as it was typed.
fn given(value: &str, keys: &[String], from: &Rc<Origin>) -> Result<Node, String> {
    let as_toml = value.starts_with(['{', '[', '"', '\'']);
    let Some(parsed) = as_toml.then(|| DeValue::parse(value).ok()).flatten() else {
        return Ok(Node::Typed(value.to_owned()));
    };
    match parsed.get_ref() {
        DeValue::Table(inside) => {
            let mut prefix = keys.to_vec();
            Ok(Node::Table(table(inside, value, from, false, &mut prefix)?))
        }
        DeValue::Array(list) if holds_table(list) => Err(named()),
        _ => Ok(plain(&parsed, value, from, false)),
    }
}

/// Does what an operation does at the place that its keys lead to.
fn apply(
    root: &mut Table,
    change: Change,
    keys: &[String],
    node: Option<Node>,
    from: &Rc<Origin>,
) -> Result<(), String> {
    let Some((last, around)) = keys.split_last() else {
        return Ok(());
    };
    let makes = matches!(change, Change::Set | Change::Create);
    let nothing = || format!("nothing is at `{}`", path(keys));
    let mut inside = root;
    for (depth, key) in around.iter().enumerate() {
        if !makes && !inside.contains_key(key) {
            return Err(nothing());
        }
        let made = Entry {
            node: Node::Table(Table::new()),
            from: Rc::clone(from),
            at: None,
        };
        match &mut inside.entry(key.clone()).or_insert(made).node {
            Node::Table(next) => inside = next,
            _ => {
                let value = path(&keys[..=depth]);
                let within = path(keys);
                return Err(format!(
                    "`{value}` is a value, and `{within}` cannot be in it"
                ));
            }
        }
    }
    let entry = |node| Entry {
        node,
        from: Rc::clone(from),
        at: None,
    };
    match (inside.entry(last.clone()), change, node) {
        (Slot::Occupied(_), Change::Create, _) => {
            Err(format!("something is at `{}` already", path(keys)))
        }
        (Slot::Vacant(_), Change::Update | Change::Delete, _) => Err(nothing()),
        (Slot::Occupied(there), Change::Delete, _) => {
            there.remove();
            Ok(())
        }
        (Slot::Occupied(mut there), _, Some(node)) => {
            there.insert(entry(node));
            Ok(())
        }
        (Slot::Vacant(free), _, Some(node)) => {
            free.insert(entry(node));
            Ok(())
        }
        (_, _, None) => Ok(()),
    }
}

/// Reads a TOML file into a tree.
fn file(path: &Path) -> Result<Table, String> {
    let wrong = |why: &dyn Display| format!("{}: {}", path.display(), why.to_string().trim_end());
    let text = fs::read_to_string(path).map_err(|error| wrong(&error))?;
    let whole = path::absolute(path).map_err(|error| wrong(&error))?;
    let parsed = DeTable::parse(&text).map_err(|error| wrong(&error))?;
    let from = Rc::new(Origin {
        name: path.display().to_string(),
        folder: whole.parent().unwrap_or(&whole).into(),
        text: Some(text.clone()),
    });
    let mut prefix = Vec::new();
    table(parsed.get_ref(), &text, &from, true, &mut prefix).map_err(|why| wrong(&why))
}

/// The tree of a table that was parsed from `text`. `placed` says whether
/// that text is the one of the origin, where a key can then be shown.
fn table(
    parsed: &DeTable<'_>,
    text: &str,
    from: &Rc<Origin>,
    placed: bool,
    prefix: &mut Vec<String>,
) -> Result<Table, String> {
    let mut held = Table::new();
    for (key, value) in parsed {
        let at = key.span().start;
        prefix.push(key.get_ref().to_string());
        let shown = |why: String, prefix: &[String]| {
            let full = path(prefix);
            match from.line(at).filter(|_| placed) {
                Some(line) => format!("`{full}`: {why}\n{line}"),
                None => format!("`{full}`: {why}"),
            }
        };
        let node = match value.get_ref() {
            DeValue::Table(inside) => Node::Table(table(inside, text, from, placed, prefix)?),
            DeValue::Array(list) if holds_table(list) => return Err(shown(named(), prefix)),
            _ => plain(value, text, from, placed),
        };
        let key = prefix.pop().unwrap();
        let entry = Entry {
            node,
            from: Rc::clone(from),
            at: placed.then_some(at),
        };
        held.insert(key, entry);
    }
    Ok(held)
}

/// The tree of a value that is not a table, parsed from `text`: a list
/// gives each of its values, with where it was written.
fn plain(value: &Spanned<DeValue<'_>>, text: &str, from: &Rc<Origin>, placed: bool) -> Node {
    let DeValue::Array(list) = value.get_ref() else {
        return Node::Toml(text[value.span()].to_owned());
    };
    let item = |item: &Spanned<DeValue<'_>>| Entry {
        node: plain(item, text, from, placed),
        from: Rc::clone(from),
        at: placed.then_some(item.span().start),
    };
    Node::List(list.iter().map(item).collect())
}

/// Whether a list holds a table, itself or in a list that it holds.
fn holds_table(list: &DeArray<'_>) -> bool {
    list.iter().any(|item| match item.get_ref() {
        DeValue::Table(_) => true,
        DeValue::Array(inner) => holds_table(inner),
        _ => false,
    })
}

/// What is said of a list of tables, which a chain could not merge.
fn named() -> String {
    "a list holds plain values. Things that have keys are each written as a table with a name, \
     such as `[forwards.web]`"
        .to_owned()
}

/// Lays a tree over another: a table is merged with the table that has its
/// key, and anything else takes the place of what was there.
fn lay(under: &mut Table, over: Table) {
    for (key, entry) in over {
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
