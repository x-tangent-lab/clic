//! What a chain of arguments says: each argument is a TOML file or an
//! operation on one key, and they are applied in order to one tree.

#[cfg(feature = "chain")]
use std::collections::BTreeMap;
#[cfg(feature = "chain")]
use std::collections::btree_map::Entry as Slot;
use std::ffi::OsStr;
#[cfg(feature = "chain")]
use std::fmt::{Display, Write as _};
#[cfg(feature = "chain")]
use std::ops::Range;
#[cfg(feature = "chain")]
use std::path::{self, Path, PathBuf};
#[cfg(feature = "chain")]
use std::rc::Rc;
#[cfg(feature = "chain")]
use std::{env, fs};

#[cfg(feature = "chain")]
use toml::Spanned;
#[cfg(feature = "chain")]
use toml::de::{DeArray, DeTable, DeValue};

#[cfg(feature = "chain")]
use crate::{Error, ErrorKind};

/// The keys of a table, each with what it holds.
#[cfg(feature = "chain")]
pub(crate) type Table = BTreeMap<String, Entry>;

/// What a key holds, and where that was written.
#[cfg(feature = "chain")]
pub(crate) struct Entry {
    pub node: Node,
    pub from: Rc<Origin>,
    /// Where the key is in the text of its file.
    pub at: Option<usize>,
}

#[cfg(feature = "chain")]
impl Entry {
    /// The raw TOML slice for a scalar node belonging to this entry.
    pub(crate) fn raw<'a>(&'a self, raw: &'a Raw) -> &'a str {
        match raw {
            Raw::Slice(span) => &self.from.text.as_deref().unwrap_or_default()[span.clone()],
            Raw::Owned(text) => text,
        }
    }
}

/// Raw TOML text for a scalar value: borrowed from `Origin::text` for file
/// entries, or owned for values parsed from an operation argument.
#[cfg(feature = "chain")]
pub(crate) enum Raw {
    Slice(Range<usize>),
    Owned(String),
}

#[cfg(feature = "chain")]
pub(crate) enum Node {
    Table(Table),
    /// The values of a list, each with where it was written, as a value
    /// that is not in a list has it.
    List(Vec<Entry>),
    /// A value that is written in TOML, which is not a table or a list:
    /// one of a file, or one of an operation that is a quoted string.
    Toml(Raw),
    /// The value of an operation as it was typed, which is read as what
    /// its key takes. When it began like a TOML value (`{`, `[`, `"`, `'`)
    /// and failed to parse, `toml_error` keeps the syntax error so maps,
    /// structs, lists, and table-form enums can report why parsing failed.
    Typed {
        value: String,
        toml_error: Option<String>,
    },
}

/// Where a part of the tree was written: a file, or an argument.
#[cfg(feature = "chain")]
pub(crate) struct Origin {
    /// How an error names it: the path of the file, or the argument.
    pub name: String,
    /// Where a path that it gives without a root starts: the folder of the
    /// file, or the folder that the command works in.
    pub folder: PathBuf,
    /// The text of the file, for an error to show a line of it.
    pub text: Option<String>,
}

#[cfg(feature = "chain")]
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

/// Non-empty dotted key path of an operation.
#[cfg(feature = "chain")]
struct KeyPath {
    around: Vec<String>,
    last: String,
}

#[cfg(feature = "chain")]
impl KeyPath {
    fn display(&self) -> String {
        format_path(
            self.around
                .iter()
                .chain(std::iter::once(&self.last))
                .map(String::as_str),
        )
    }

    fn to_vec(&self) -> Vec<String> {
        let mut keys = Vec::with_capacity(self.around.len() + 1);
        keys.extend(self.around.iter().cloned());
        keys.push(self.last.clone());
        keys
    }
}

/// Which kind of assignment an operation performs.
#[cfg(feature = "chain")]
#[derive(Clone, Copy)]
enum Assign {
    /// Puts a value there, whether something is there or not.
    Set,
    /// Puts a value there, where nothing may be yet.
    Create,
    /// Puts a value there, where something must be already.
    Update,
}

/// Parsed operation before turning its value into a tree node.
#[cfg(feature = "chain")]
enum RawAction<'a> {
    Assign(Assign, &'a str),
    Delete,
}

/// Operation ready to be applied to the tree.
#[cfg(feature = "chain")]
enum Target<'a> {
    Set(Node, &'a Rc<Origin>),
    Create(Node, &'a Rc<Origin>),
    Update(Node, &'a Rc<Origin>),
    Delete,
}

/// Applies each argument of a chain in order, and returns the tree that
/// they leave.
#[cfg(feature = "chain")]
pub(crate) fn tree(arguments: impl IntoIterator<Item = impl AsRef<OsStr>>) -> Result<Table, Error> {
    let mut root = Table::new();
    let mut cwd: Option<PathBuf> = None;
    for argument in arguments {
        let argument = argument.as_ref();
        match argument.to_str().and_then(operation) {
            Some((keys, RawAction::Delete)) => {
                let typed = argument.to_string_lossy();
                apply(&mut root, &keys, Target::Delete)
                    .map_err(|why| Error::new(ErrorKind::Operation, format!("`{typed}`: {why}")))?;
            }
            Some((keys, RawAction::Assign(kind, value))) => {
                let typed = argument.to_string_lossy();
                let wrong = |kind, why: String| Error::new(kind, format!("`{typed}`: {why}"));
                let folder = match &cwd {
                    Some(folder) => folder.clone(),
                    None => {
                        let dir = env::current_dir()
                            .map_err(|error| wrong(ErrorKind::Io, error.to_string()))?;
                        cwd = Some(dir.clone());
                        dir
                    }
                };
                let from = Rc::new(Origin {
                    name: format!("`{typed}`"),
                    folder,
                    text: None,
                });
                let node =
                    given(value, &keys, &from).map_err(|why| wrong(ErrorKind::Deserialize, why))?;
                let target = match kind {
                    Assign::Set => Target::Set(node, &from),
                    Assign::Create => Target::Create(node, &from),
                    Assign::Update => Target::Update(node, &from),
                };
                apply(&mut root, &keys, target).map_err(|why| wrong(ErrorKind::Operation, why))?;
            }
            None => lay(&mut root, file(Path::new(argument))?),
        }
    }
    Ok(root)
}

/// Whether an argument of a chain is a file, and not an operation.
pub(crate) fn is_file(argument: &OsStr) -> bool {
    argument
        .to_str()
        .and_then(|text| scan_operation(text, |_| {}, |_| (), |_| (), |_| (), || ()))
        .is_none()
}

/// Reads an argument as an operation: the keys of its path and what it does.
/// It is `None` for an argument that is not written as one, which is then the
/// path of a file.
#[cfg(feature = "chain")]
fn operation(argument: &str) -> Option<(KeyPath, RawAction<'_>)> {
    let mut keys = Vec::new();
    let action = scan_operation(
        argument,
        |key| keys.push(key.to_owned()),
        |value| RawAction::Assign(Assign::Set, value),
        |value| RawAction::Assign(Assign::Create, value),
        |value| RawAction::Assign(Assign::Update, value),
        || RawAction::Delete,
    )?;
    let last = keys.pop()?;
    Some((KeyPath { around: keys, last }, action))
}

/// Parses an argument as an operation without allocating: returns `None` for a
/// file, otherwise passes each key in the path to `push` and invokes the
/// matching handler.
fn scan_operation<'a, T>(
    argument: &'a str,
    push: impl FnMut(&'a str),
    on_set: impl FnOnce(&'a str) -> T,
    on_create: impl FnOnce(&'a str) -> T,
    on_update: impl FnOnce(&'a str) -> T,
    on_delete: impl FnOnce() -> T,
) -> Option<T> {
    if let Some(rest) = argument.strip_prefix('-') {
        return scan_keys(rest, push)?.is_empty().then(on_delete);
    }
    if let Some(rest) = argument.strip_prefix('+') {
        return Some(on_create(scan_keys(rest, push)?.strip_prefix('=')?));
    }
    if let Some(rest) = argument.strip_prefix('~') {
        return Some(on_update(scan_keys(rest, push)?.strip_prefix('=')?));
    }
    Some(on_set(scan_keys(argument, push)?.strip_prefix('=')?))
}

/// Scans a non-empty path of dotted keys from the start of `input`, invoking
/// `push` for each key and returning whatever follows the path.
fn scan_keys<'a>(input: &'a str, mut push: impl FnMut(&'a str)) -> Option<&'a str> {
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
        push(key);
        match after.strip_prefix('.') {
            Some(more) => rest = more,
            None => return Some(after),
        }
    }
}

/// Whether a character is allowed in an unquoted TOML bare key.
fn is_bare(one: char) -> bool {
    one.is_ascii_alphanumeric() || one == '_' || one == '-'
}

/// Formats keys as a dotted TOML path for errors, quoting non-bare keys.
#[cfg(feature = "chain")]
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
#[cfg(feature = "chain")]
fn path(keys: &[String]) -> String {
    format_path(keys.iter().map(String::as_str))
}

/// What the value of an operation is in the tree. One that is written as
/// TOML is that: a table between braces, a list between brackets, or a
/// string between quotes. Anything else is kept as it was typed.
#[cfg(feature = "chain")]
fn given(value: &str, keys: &KeyPath, from: &Rc<Origin>) -> Result<Node, String> {
    if !value.starts_with(['{', '[', '"', '\'']) {
        return Ok(Node::Typed {
            value: value.to_owned(),
            toml_error: None,
        });
    }
    let parsed = match DeValue::parse(value) {
        Ok(parsed) => parsed,
        Err(error) => {
            return Ok(Node::Typed {
                value: value.to_owned(),
                toml_error: Some(error.message().to_owned()),
            });
        }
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
#[cfg(feature = "chain")]
fn apply(root: &mut Table, keys: &KeyPath, target: Target<'_>) -> Result<(), String> {
    let create_origin = match &target {
        Target::Set(_, from) | Target::Create(_, from) => Some(*from),
        Target::Update(..) | Target::Delete => None,
    };
    let nothing = || format!("nothing is at `{}`", keys.display());
    let mut inside = root;
    for (depth, key) in keys.around.iter().enumerate() {
        if !inside.contains_key(key) {
            let Some(from) = create_origin else {
                return Err(nothing());
            };
            inside.insert(
                key.clone(),
                Entry {
                    node: Node::Table(Table::new()),
                    from: Rc::clone(from),
                    at: None,
                },
            );
        }
        match &mut inside.get_mut(key).unwrap().node {
            Node::Table(next) => inside = next,
            _ => {
                let value = path(&keys.around[..=depth]);
                let within = keys.display();
                return Err(format!(
                    "`{value}` is a value, and `{within}` cannot be in it"
                ));
            }
        }
    }
    let entry = |node, from| Entry {
        node,
        from: Rc::clone(from),
        at: None,
    };
    match target {
        Target::Delete => match inside.remove(&keys.last) {
            Some(_) => Ok(()),
            None => Err(nothing()),
        },
        Target::Update(node, from) => match inside.get_mut(&keys.last) {
            Some(slot) => {
                *slot = entry(node, from);
                Ok(())
            }
            None => Err(nothing()),
        },
        Target::Create(node, from) => match inside.entry(keys.last.clone()) {
            Slot::Occupied(_) => Err(format!("something is at `{}` already", keys.display())),
            Slot::Vacant(free) => {
                free.insert(entry(node, from));
                Ok(())
            }
        },
        Target::Set(node, from) => {
            inside.insert(keys.last.clone(), entry(node, from));
            Ok(())
        }
    }
}

/// Reads a TOML file into a tree.
#[cfg(feature = "chain")]
fn file(path: &Path) -> Result<Table, Error> {
    let wrong = |kind, why: &dyn Display| {
        Error::new(
            kind,
            format!("{}: {}", path.display(), why.to_string().trim_end()),
        )
    };
    let text = fs::read_to_string(path).map_err(|error| wrong(ErrorKind::Io, &error))?;
    let whole = path::absolute(path).map_err(|error| wrong(ErrorKind::Io, &error))?;
    let from = Rc::new(Origin {
        name: path.display().to_string(),
        folder: whole.parent().unwrap_or(&whole).into(),
        text: Some(text),
    });
    let text = from.text.as_deref().unwrap();
    let parsed = DeTable::parse(text).map_err(|error| wrong(ErrorKind::Syntax, &error))?;
    let mut prefix = Vec::new();
    table(parsed.get_ref(), text, &from, true, &mut prefix)
        .map_err(|why| wrong(ErrorKind::Deserialize, &why))
}

/// The tree of a table that was parsed from `text`. `placed` says whether
/// that text is the one of the origin, where a key can then be shown.
#[cfg(feature = "chain")]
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
#[cfg(feature = "chain")]
fn plain(value: &Spanned<DeValue<'_>>, text: &str, from: &Rc<Origin>, placed: bool) -> Node {
    let DeValue::Array(list) = value.get_ref() else {
        let raw = if placed {
            Raw::Slice(value.span())
        } else {
            Raw::Owned(text[value.span()].to_owned())
        };
        return Node::Toml(raw);
    };
    let item = |item: &Spanned<DeValue<'_>>| Entry {
        node: plain(item, text, from, placed),
        from: Rc::clone(from),
        at: placed.then_some(item.span().start),
    };
    Node::List(list.iter().map(item).collect())
}

/// Whether a list holds a table, itself or in a list that it holds.
#[cfg(feature = "chain")]
fn holds_table(list: &DeArray<'_>) -> bool {
    list.iter().any(|item| match item.get_ref() {
        DeValue::Table(_) => true,
        DeValue::Array(inner) => holds_table(inner),
        _ => false,
    })
}

/// What is said of a list of tables, which a chain could not merge.
#[cfg(feature = "chain")]
fn named() -> String {
    "a list holds plain values. Things that have keys are each written as a table with a name, \
     such as `[forwards.web]`"
        .to_owned()
}

/// Lays a tree over another: a table is merged with the table that has its
/// key, and anything else takes the place of what was there.
#[cfg(feature = "chain")]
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
