//! Direct typed readers from `clic`'s merged tree, multi-error collection,
//! built-in path/secret wrappers, and field constraint checks.

use std::borrow::Borrow;
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fmt::{self, Display};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::num::{
    NonZeroI8, NonZeroI16, NonZeroI32, NonZeroI64, NonZeroI128, NonZeroIsize, NonZeroU8,
    NonZeroU16, NonZeroU32, NonZeroU64, NonZeroU128, NonZeroUsize,
};
use std::ops::Deref;
use std::path::{self, PathBuf};
use std::str::FromStr;

use crate::error::{Error, ErrorKind, Issue, suggest};
use crate::schema::{Constraint, SourceRule, TypeSpec};
use crate::tree::{Entry, Node, Scalar, SourceKind, Table};

/// Multi-error context threaded through tree-to-struct materialization.
#[derive(Debug, Default)]
pub struct ReadCtx {
    path: Vec<String>,
    issues: Vec<Issue>,
    allow_cli_secret: bool,
}

impl ReadCtx {
    /// Creates an empty read context.
    pub fn new() -> Self {
        Self::default()
    }

    /// Pushes a key segment onto the active error path.
    pub fn push(&mut self, key: impl Into<String>) {
        self.path.push(key.into());
    }

    /// Pops the innermost key segment from the active error path.
    pub fn pop(&mut self) {
        self.path.pop();
    }

    /// Current dotted key path.
    pub fn path(&self) -> &[String] {
        &self.path
    }

    /// Whether a `Secret<T>` field is currently allowed to originate from CLI.
    pub fn allow_cli_secret(&self) -> bool {
        self.allow_cli_secret
    }

    /// Runs `read` with `allow_cli_secret` temporarily set, restoring the
    /// previous setting afterwards.
    pub fn with_allow_cli_secret<T>(
        &mut self,
        allow: bool,
        read: impl FnOnce(&mut Self) -> T,
    ) -> T {
        let prev = self.allow_cli_secret;
        self.allow_cli_secret = allow;
        let out = read(self);
        self.allow_cli_secret = prev;
        out
    }

    /// Records an issue anchored at `entry` under the current path.
    pub fn error(&mut self, entry: &Entry, kind: ErrorKind, message: impl Into<String>) {
        self.issues
            .push(entry.issue(kind, self.path.clone(), message));
    }

    /// Records a raw [`Issue`].
    pub fn push_issue(&mut self, issue: Issue) {
        self.issues.push(issue);
    }

    /// Records a missing required field, anchored at `container` when inside a
    /// nested table.
    pub fn missing(&mut self, container: Option<&Entry>, field: &str) {
        let message = format!("missing field `{field}`");
        let issue = match container {
            Some(entry) => entry.issue(ErrorKind::Deserialize, self.path.clone(), message),
            None => Issue::new(ErrorKind::Deserialize, message).with_path(self.path.clone()),
        };
        self.issues.push(issue);
    }

    /// Records an unknown key in a table, attaching a nearest-match suggestion
    /// when a candidate is close.
    pub fn unknown_key(&mut self, entry: &Entry, key: &str, allowed: &[&str]) {
        let mut message = format!("unknown field `{key}`");
        if let Some(hint) = suggest(key, allowed.iter().copied()) {
            message.push_str(&format!("; did you mean `{hint}`?"));
        }
        self.issues
            .push(entry.issue(ErrorKind::Deserialize, self.path.clone(), message));
    }

    /// Checks whether `entry`'s source layer is permitted by `rule`.
    pub fn check_source(&mut self, entry: &Entry, rule: SourceRule) -> bool {
        if rule.allows(entry.from.kind) {
            true
        } else {
            self.error(
                entry,
                ErrorKind::Operation,
                format!("must come from {}", rule.requirement()),
            );
            false
        }
    }

    /// Validates signed/unsigned integer constraints (`MinI128`, `MaxI128`).
    pub fn check_int_constraints(
        &mut self,
        entry: &Entry,
        value: i128,
        constraints: &[Constraint],
    ) -> bool {
        let mut ok = true;
        for constraint in constraints {
            match *constraint {
                Constraint::MinI128(min) if value < min => {
                    self.error(
                        entry,
                        ErrorKind::Validation,
                        format!("value {value} must be at least {min}"),
                    );
                    ok = false;
                }
                Constraint::MaxI128(max) if value > max => {
                    self.error(
                        entry,
                        ErrorKind::Validation,
                        format!("value {value} must be at most {max}"),
                    );
                    ok = false;
                }
                _ => {}
            }
        }
        ok
    }

    /// Validates floating-point constraints (`MinF64`, `MaxF64`).
    pub fn check_float_constraints(
        &mut self,
        entry: &Entry,
        value: f64,
        constraints: &[Constraint],
    ) -> bool {
        let mut ok = true;
        for constraint in constraints {
            match *constraint {
                Constraint::MinF64(min) if value < min => {
                    self.error(
                        entry,
                        ErrorKind::Validation,
                        format!("value {value} must be at least {min}"),
                    );
                    ok = false;
                }
                Constraint::MaxF64(max) if value > max => {
                    self.error(
                        entry,
                        ErrorKind::Validation,
                        format!("value {value} must be at most {max}"),
                    );
                    ok = false;
                }
                _ => {}
            }
        }
        ok
    }

    /// Validates `NonEmpty` on a string or collection length.
    pub fn check_non_empty(
        &mut self,
        entry: &Entry,
        is_empty: bool,
        constraints: &[Constraint],
    ) -> bool {
        if is_empty && constraints.contains(&Constraint::NonEmpty) {
            self.error(entry, ErrorKind::Validation, "value must not be empty");
            false
        } else {
            true
        }
    }

    /// Checks `conflicts_with` and `requires` cross-field constraints on a merged
    /// table.
    pub fn check_relations(
        &mut self,
        table: &Table,
        field: &str,
        conflicts_with: &[&str],
        requires: &[&str],
    ) {
        let Some(entry) = table.get(field) else {
            return;
        };
        for other in conflicts_with {
            if table.contains_key(*other) {
                self.push(field);
                self.error(
                    entry,
                    ErrorKind::Validation,
                    format!("`{field}` cannot be used together with `{other}`"),
                );
                self.pop();
            }
        }
        for needed in requires {
            if !table.contains_key(*needed) {
                self.push(field);
                self.error(
                    entry,
                    ErrorKind::Validation,
                    format!("`{field}` requires `{needed}` to be set"),
                );
                self.pop();
            }
        }
    }

    /// Whether any issues have been collected so far.
    pub fn has_errors(&self) -> bool {
        !self.issues.is_empty()
    }

    /// Converts collected issues into `Err(Error)`, or `Ok(())` if none occurred.
    pub fn finish(self) -> Result<(), Error> {
        match Error::from_issues(self.issues) {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }
}

/// A filesystem path resolved relative to the config file or working directory
/// where it was written.
#[derive(Debug, Default, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Path(pub PathBuf);

impl Path {
    /// Returns the inner [`PathBuf`].
    pub fn into_inner(self) -> PathBuf {
        self.0
    }
}

impl Deref for Path {
    type Target = path::Path;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl AsRef<path::Path> for Path {
    fn as_ref(&self) -> &path::Path {
        &self.0
    }
}

impl AsRef<OsStr> for Path {
    fn as_ref(&self) -> &OsStr {
        self.0.as_os_str()
    }
}

impl Borrow<path::Path> for Path {
    fn borrow(&self) -> &path::Path {
        &self.0
    }
}

impl From<PathBuf> for Path {
    fn from(path: PathBuf) -> Self {
        Self(path)
    }
}

impl From<&path::Path> for Path {
    fn from(path: &path::Path) -> Self {
        Self(path.to_path_buf())
    }
}

impl From<&str> for Path {
    fn from(path: &str) -> Self {
        Self(PathBuf::from(path))
    }
}

impl From<String> for Path {
    fn from(path: String) -> Self {
        Self(PathBuf::from(path))
    }
}

impl From<Path> for PathBuf {
    fn from(path: Path) -> Self {
        path.0
    }
}

impl PartialEq<PathBuf> for Path {
    fn eq(&self, other: &PathBuf) -> bool {
        self.0 == *other
    }
}

impl PartialEq<path::Path> for Path {
    fn eq(&self, other: &path::Path) -> bool {
        self.0 == other
    }
}

impl PartialEq<&path::Path> for Path {
    fn eq(&self, other: &&path::Path) -> bool {
        self.0 == *other
    }
}

/// A raw string together with the base directory where it was written, for
/// fields that may hold either a path or a non-path string.
#[derive(Debug, Default, Clone, PartialEq, Eq, Hash)]
pub struct Written {
    pub text: String,
    pub folder: Option<PathBuf>,
}

impl Written {
    /// Resolves `self.text` against `self.folder` if known.
    pub fn resolve(&self) -> PathBuf {
        match &self.folder {
            Some(folder) => folder.join(&self.text),
            None => PathBuf::from(&self.text),
        }
    }
}

/// Sensitive value wrapper that redacts itself in `Debug` and `--print-config`,
/// does not implement `Display`, and refuses CLI arguments by default unless
/// the field sets `#[clic(allow_cli)]`.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret<T>(T);

impl<T> Secret<T> {
    /// Wraps a sensitive value.
    pub fn new(value: T) -> Self {
        Self(value)
    }

    /// Explicitly accesses a shared reference to the inner secret.
    pub fn expose(&self) -> &T {
        &self.0
    }

    /// Consumes the wrapper and returns the inner secret.
    pub fn into_inner(self) -> T {
        self.0
    }
}

impl<T> fmt::Debug for Secret<T> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("\"<redacted>\"")
    }
}

impl<T> From<T> for Secret<T> {
    fn from(value: T) -> Self {
        Self(value)
    }
}

/// A type that can be materialized directly from an entry in `clic`'s merged
/// tree while recording diagnostics in [`ReadCtx`].
pub trait Value: Sized {
    /// Reads a value from `entry`, pushing any diagnostics into `ctx` and
    /// returning `None` on failure.
    fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self>;

    /// Static schema shape describing this type.
    fn type_spec() -> TypeSpec;
}

/// Helper for implementing [`Value`] on any `FromStr` leaf type.
pub fn from_str_value<T>(entry: &Entry, expected: &str, ctx: &mut ReadCtx) -> Option<T>
where
    T: FromStr,
    T::Err: Display,
{
    let raw = read_string_ref(entry, expected, ctx)?;
    match raw.parse::<T>() {
        Ok(value) => Some(value),
        Err(error) => {
            ctx.error(
                entry,
                ErrorKind::Deserialize,
                format!("invalid {expected} {raw:?}: {error}"),
            );
            None
        }
    }
}

/// Implements [`Value`] for a custom type implementing [`FromStr`].
#[macro_export]
macro_rules! impl_value_from_str {
    ($ty:ty, $label:expr) => {
        impl $crate::value::Value for $ty {
            fn read(entry: &$crate::tree::Entry, ctx: &mut $crate::value::ReadCtx) -> Option<Self> {
                $crate::value::from_str_value(entry, $label, ctx)
            }

            fn type_spec() -> $crate::schema::TypeSpec {
                $crate::schema::TypeSpec::Custom($label)
            }
        }
    };
}

fn read_string_ref<'a>(entry: &'a Entry, expected: &str, ctx: &mut ReadCtx) -> Option<&'a str> {
    match &entry.node {
        Node::Scalar(Scalar::String(text)) | Node::Typed { value: text, .. } => Some(text.as_str()),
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

impl Value for bool {
    fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
        match &entry.node {
            Node::Scalar(Scalar::Bool(value)) => Some(*value),
            Node::Typed { value, .. } => match value.parse::<bool>() {
                Ok(parsed) => Some(parsed),
                Err(_) => {
                    ctx.error(
                        entry,
                        ErrorKind::Deserialize,
                        format!("invalid value: string {value:?}, expected bool"),
                    );
                    None
                }
            },
            other => {
                ctx.error(
                    entry,
                    ErrorKind::Deserialize,
                    format!("invalid type: {}, expected bool", other.type_name()),
                );
                None
            }
        }
    }

    fn type_spec() -> TypeSpec {
        TypeSpec::Bool
    }
}

macro_rules! impl_int_value {
    ($($ty:ty => $label:expr,)*) => {$(
        impl Value for $ty {
            fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
                match &entry.node {
                    Node::Scalar(Scalar::Int(v)) => match <$ty>::try_from(*v) {
                        Ok(n) => Some(n),
                        Err(_) => {
                            ctx.error(
                                entry,
                                ErrorKind::Deserialize,
                                format!("integer {v} is out of range for {}", $label),
                            );
                            None
                        }
                    },
                    Node::Scalar(Scalar::Uint(v)) => match <$ty>::try_from(*v) {
                        Ok(n) => Some(n),
                        Err(_) => {
                            ctx.error(
                                entry,
                                ErrorKind::Deserialize,
                                format!("integer {v} is out of range for {}", $label),
                            );
                            None
                        }
                    },
                    Node::Typed { value, .. } => match value.parse::<$ty>() {
                        Ok(n) => Some(n),
                        Err(_) => {
                            ctx.error(
                                entry,
                                ErrorKind::Deserialize,
                                format!("invalid value: string {value:?}, expected {}", $label),
                            );
                            None
                        }
                    },
                    other => {
                        ctx.error(
                            entry,
                            ErrorKind::Deserialize,
                            format!("invalid type: {}, expected {}", other.type_name(), $label),
                        );
                        None
                    }
                }
            }

            fn type_spec() -> TypeSpec {
                TypeSpec::Integer($label)
            }
        }
    )*};
}

impl_int_value! {
    i8 => "i8",
    i16 => "i16",
    i32 => "i32",
    i64 => "i64",
    i128 => "i128",
    isize => "isize",
    u8 => "u8",
    u16 => "u16",
    u32 => "u32",
    u64 => "u64",
    u128 => "u128",
    usize => "usize",
}

macro_rules! impl_nonzero_value {
    ($($nz:ty => $base:ty => $label:expr,)*) => {$(
        impl Value for $nz {
            fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
                let raw = <$base>::read(entry, ctx)?;
                match <$nz>::new(raw) {
                    Some(nz) => Some(nz),
                    None => {
                        ctx.error(
                            entry,
                            ErrorKind::Validation,
                            format!("value must be non-zero for {}", $label),
                        );
                        None
                    }
                }
            }

            fn type_spec() -> TypeSpec {
                TypeSpec::Integer($label)
            }
        }
    )*};
}

impl_nonzero_value! {
    NonZeroI8 => i8 => "non-zero i8",
    NonZeroI16 => i16 => "non-zero i16",
    NonZeroI32 => i32 => "non-zero i32",
    NonZeroI64 => i64 => "non-zero i64",
    NonZeroI128 => i128 => "non-zero i128",
    NonZeroIsize => isize => "non-zero isize",
    NonZeroU8 => u8 => "non-zero u8",
    NonZeroU16 => u16 => "non-zero u16",
    NonZeroU32 => u32 => "non-zero u32",
    NonZeroU64 => u64 => "non-zero u64",
    NonZeroU128 => u128 => "non-zero u128",
    NonZeroUsize => usize => "non-zero usize",
}

macro_rules! impl_float_value {
    ($($ty:ty => $label:expr,)*) => {$(
        impl Value for $ty {
            fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
                match &entry.node {
                    Node::Scalar(Scalar::Float(v)) => Some(*v as $ty),
                    Node::Scalar(Scalar::Int(v)) => Some(*v as $ty),
                    Node::Scalar(Scalar::Uint(v)) => Some(*v as $ty),
                    Node::Typed { value, .. } => match value.parse::<$ty>() {
                        Ok(n) => Some(n),
                        Err(_) => {
                            ctx.error(
                                entry,
                                ErrorKind::Deserialize,
                                format!("invalid value: string {value:?}, expected {}", $label),
                            );
                            None
                        }
                    },
                    other => {
                        ctx.error(
                            entry,
                            ErrorKind::Deserialize,
                            format!("invalid type: {}, expected {}", other.type_name(), $label),
                        );
                        None
                    }
                }
            }

            fn type_spec() -> TypeSpec {
                TypeSpec::Float($label)
            }
        }
    )*};
}

impl_float_value! {
    f32 => "f32",
    f64 => "f64",
}

impl Value for char {
    fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
        let raw = read_string_ref(entry, "a character", ctx)?;
        match raw.parse::<char>() {
            Ok(ch) => Some(ch),
            Err(_) => {
                ctx.error(
                    entry,
                    ErrorKind::Deserialize,
                    format!("invalid value: string {raw:?}, expected a single character"),
                );
                None
            }
        }
    }

    fn type_spec() -> TypeSpec {
        TypeSpec::Char
    }
}

impl Value for String {
    fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
        read_string_ref(entry, "a string", ctx).map(str::to_owned)
    }

    fn type_spec() -> TypeSpec {
        TypeSpec::String
    }
}

impl Value for PathBuf {
    fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
        match &entry.node {
            Node::Scalar(Scalar::OsString(raw)) => Some(PathBuf::from(raw)),
            _ => read_string_ref(entry, "a path", ctx).map(PathBuf::from),
        }
    }

    fn type_spec() -> TypeSpec {
        TypeSpec::Path
    }
}

impl Value for Path {
    fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
        let resolved = match &entry.node {
            Node::Scalar(Scalar::OsString(raw)) => match &entry.from.folder {
                Some(folder) => folder.join(raw),
                None => PathBuf::from(raw),
            },
            _ => {
                let raw = read_string_ref(entry, "a path", ctx)?;
                match &entry.from.folder {
                    Some(folder) => folder.join(raw),
                    None => PathBuf::from(raw),
                }
            }
        };
        Some(Path(resolved))
    }

    fn type_spec() -> TypeSpec {
        TypeSpec::Path
    }
}

impl Value for Written {
    fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
        let raw = read_string_ref(entry, "a string", ctx)?;
        Some(Written {
            text: raw.to_owned(),
            folder: entry.from.folder.clone(),
        })
    }

    fn type_spec() -> TypeSpec {
        TypeSpec::Written
    }
}

impl<T: Value> Value for Secret<T> {
    fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
        if entry.from.kind == SourceKind::Cli && !ctx.allow_cli_secret() {
            ctx.error(
                entry,
                ErrorKind::Operation,
                "secret value cannot be passed via CLI argument; set it via environment \
                 variable, config file, or interactive prompt",
            );
            return None;
        }
        T::read(entry, ctx).map(Secret)
    }

    fn type_spec() -> TypeSpec {
        TypeSpec::Custom("secret")
    }
}

impl Value for IpAddr {
    fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
        from_str_value(entry, "IP address", ctx)
    }

    fn type_spec() -> TypeSpec {
        TypeSpec::Custom("ip")
    }
}

impl Value for Ipv4Addr {
    fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
        from_str_value(entry, "IPv4 address", ctx)
    }

    fn type_spec() -> TypeSpec {
        TypeSpec::Custom("ipv4")
    }
}

impl Value for Ipv6Addr {
    fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
        from_str_value(entry, "IPv6 address", ctx)
    }

    fn type_spec() -> TypeSpec {
        TypeSpec::Custom("ipv6")
    }
}

impl Value for SocketAddr {
    fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
        from_str_value(entry, "socket address", ctx)
    }

    fn type_spec() -> TypeSpec {
        TypeSpec::Custom("socket-addr")
    }
}

impl<T: Value> Value for Option<T> {
    fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
        if matches!(entry.node, Node::Scalar(Scalar::Null)) {
            return Some(None);
        }
        T::read(entry, ctx).map(Some)
    }

    fn type_spec() -> TypeSpec {
        T::type_spec()
    }
}

impl<T: Value> Value for Vec<T> {
    fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
        match &entry.node {
            Node::List(items) => {
                let mut out = Vec::with_capacity(items.len());
                let mut ok = true;
                for item in items {
                    match T::read(item, ctx) {
                        Some(value) => out.push(value),
                        None => ok = false,
                    }
                }
                ok.then_some(out)
            }
            Node::Typed {
                value,
                parse_error: Some(err),
            } if value.starts_with('[') => {
                ctx.error(entry, ErrorKind::Syntax, err.clone());
                None
            }
            other => {
                ctx.error(
                    entry,
                    ErrorKind::Deserialize,
                    format!("invalid type: {}, expected list", other.type_name()),
                );
                None
            }
        }
    }

    fn type_spec() -> TypeSpec {
        TypeSpec::Custom("list")
    }
}

impl<T: Value> Value for BTreeMap<String, T> {
    fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
        match &entry.node {
            Node::Table(table) => {
                let mut out = BTreeMap::new();
                let mut ok = true;
                for (key, item) in table {
                    ctx.push(key.clone());
                    match T::read(item, ctx) {
                        Some(value) => {
                            out.insert(key.clone(), value);
                        }
                        None => ok = false,
                    }
                    ctx.pop();
                }
                ok.then_some(out)
            }
            Node::Typed {
                value,
                parse_error: Some(err),
            } if value.starts_with('{') => {
                ctx.error(entry, ErrorKind::Syntax, err.clone());
                None
            }
            other => {
                ctx.error(
                    entry,
                    ErrorKind::Deserialize,
                    format!("invalid type: {}, expected table", other.type_name()),
                );
                None
            }
        }
    }

    fn type_spec() -> TypeSpec {
        TypeSpec::Custom("map")
    }
}

impl<A: Value, B: Value> Value for (A, B) {
    fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
        let items = read_tuple_items(entry, 2, ctx)?;
        let a = A::read(&items[0], ctx);
        let b = B::read(&items[1], ctx);
        Some((a?, b?))
    }

    fn type_spec() -> TypeSpec {
        TypeSpec::Custom("tuple")
    }
}

impl<A: Value, B: Value, C: Value> Value for (A, B, C) {
    fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
        let items = read_tuple_items(entry, 3, ctx)?;
        let a = A::read(&items[0], ctx);
        let b = B::read(&items[1], ctx);
        let c = C::read(&items[2], ctx);
        Some((a?, b?, c?))
    }

    fn type_spec() -> TypeSpec {
        TypeSpec::Custom("tuple")
    }
}

fn read_tuple_items<'a>(entry: &'a Entry, len: usize, ctx: &mut ReadCtx) -> Option<&'a [Entry]> {
    match &entry.node {
        Node::List(items) if items.len() == len => Some(items.as_slice()),
        Node::List(items) => {
            ctx.error(
                entry,
                ErrorKind::Deserialize,
                format!("expected tuple of length {len}, found {}", items.len()),
            );
            None
        }
        Node::Typed {
            value,
            parse_error: Some(err),
        } if value.starts_with('[') => {
            ctx.error(entry, ErrorKind::Syntax, err.clone());
            None
        }
        other => {
            ctx.error(
                entry,
                ErrorKind::Deserialize,
                format!(
                    "invalid type: {}, expected tuple of length {len}",
                    other.type_name()
                ),
            );
            None
        }
    }
}
