//! Direct typed readers from `clic`'s merged tree, multi-error collection,
//! built-in path/secret wrappers, and field constraint checks.
//!
//! # Supported types
//!
//! - **Primitives:** `bool`, `i8`..`i128`, `isize`, `u8`..`u128`, `usize`,
//!   `f32`, `f64`, `char`, `String`.
//! - **Standard library:** `Option<T>`, `Box<T>`, `Arc<T>`, `Cow<'static, str>`,
//!   `Vec<T>`, `BTreeSet<T>`, `HashSet<T>`, `[T; N]`, `BTreeMap<K, V>`,
//!   `HashMap<K, V>` (for any `K: MapKey`), tuples `(A, B)` and `(A, B, C)`,
//!   `PathBuf`, `OsString`, `IpAddr`, `Ipv4Addr`, `Ipv6Addr`, `SocketAddr`, and
//!   all `NonZero*` integers.
//! - **`clic` wrappers:** [`Path`] (resolves relative paths against the file or
//!   working directory where the value was written), [`Written`] (retains the
//!   raw text plus origin folder), and [`Secret<T>`] (redacts `Debug` and
//!   `--print-config`, refuses CLI arguments unless `#[clic(allow_cli)]`).
//! - **Custom leaves:** implement [`Value`] directly, use `#[clic(from_str)]`
//!   or `#[clic(parse = path::to::fn)]` on fields, or use
//!   [`crate::impl_value_from_str!`] / [`crate::impl_map_key_from_str!`].
//!
//! ```rust
//! use std::path::PathBuf;
//! use std::str::FromStr;
//! use clic::tree::{Entry, Node, Origin};
//! use clic::value::{ReadCtx, Value};
//!
//! #[derive(Debug, PartialEq)]
//! struct Port(u16);
//!
//! impl FromStr for Port {
//!     type Err = std::num::ParseIntError;
//!     fn from_str(s: &str) -> Result<Self, Self::Err> {
//!         s.parse::<u16>().map(Self)
//!     }
//! }
//!
//! clic::impl_value_from_str!(Port, "port");
//!
//! let entry = Entry::new(Node::typed("8080"), Origin::cli("--port 8080", PathBuf::from(".")), None);
//! let mut ctx = ReadCtx::new();
//! assert_eq!(Port::read(&entry, &mut ctx), Some(Port(8080)));
//! assert!(ctx.finish().is_ok());
//! ```

use std::borrow::{Borrow, Cow};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fmt::{self, Display};
use std::hash::{BuildHasher, Hash};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::num::{
    NonZeroI8, NonZeroI16, NonZeroI32, NonZeroI64, NonZeroI128, NonZeroIsize, NonZeroU8,
    NonZeroU16, NonZeroU32, NonZeroU64, NonZeroU128, NonZeroUsize,
};
use std::ops::Deref;
use std::path::{self, PathBuf};
use std::str::FromStr;
use std::sync::Arc;

use crate::error::{Error, ErrorKind, Issue, suggest};
use crate::schema::{
    Constraint, DEFAULT_REDACTED, FieldSpec, RemapSpec, SourceRule, SubcommandSpec, TypeSpec,
    VariantSpec,
};
use crate::tree::{Entry, Node, Scalar, SourceKind, Table};

/// Multi-error context threaded through tree-to-struct materialization.
#[derive(Debug)]
pub struct ReadCtx {
    path: Vec<String>,
    issues: Vec<Issue>,
    allow_cli_secret: bool,
    in_secret: bool,
    source_rules: Vec<SourceRule>,
    scope_no_config: bool,
    printing_config: bool,
    redacted: &'static str,
}

impl Default for ReadCtx {
    fn default() -> Self {
        Self {
            path: Vec::new(),
            issues: Vec::new(),
            allow_cli_secret: false,
            in_secret: false,
            source_rules: Vec::new(),
            scope_no_config: false,
            printing_config: false,
            redacted: DEFAULT_REDACTED,
        }
    }
}

impl ReadCtx {
    /// Creates an empty read context.
    pub fn new() -> Self {
        Self::default()
    }

    /// Configures the redaction placeholder sentinel rejected when loading
    /// [`Secret`] values (defaults to `"<redacted>"`).
    pub fn with_redacted_marker(mut self, marker: &'static str) -> Self {
        self.redacted = marker;
        self
    }

    /// Marks this read pass as validating for `--print-config` /
    /// `--print-config-diff`, allowing omitted required `cli_only` positional
    /// arguments without error while keeping all other checks intact.
    #[doc(hidden)]
    pub fn with_printing_config(mut self, printing: bool) -> Self {
        self.printing_config = printing;
        self
    }

    /// Whether this read pass is validating for `--print-config` /
    /// `--print-config-diff`.
    #[doc(hidden)]
    pub fn is_printing_config(&self) -> bool {
        self.printing_config
    }

    /// Active redaction placeholder sentinel for this command.
    pub fn redacted(&self) -> &'static str {
        self.redacted
    }

    /// Verifies that an incoming `entry` is legal for a [`Secret`] target:
    /// refuses CLI arguments unless `allow_cli_secret()` is active, and
    /// rejects values equal to the command's redaction placeholder sentinel.
    pub fn check_secret_entry(&mut self, entry: &Entry) -> bool {
        if entry.from.kind() == SourceKind::Cli
            && !entry.from.is_secret_file()
            && !self.allow_cli_secret
        {
            self.error(
                entry,
                ErrorKind::Operation,
                "secret value cannot be passed via CLI argument; set it via environment \
                 variable, config file, or interactive prompt",
            );
            return false;
        }
        let marker = self.redacted;
        let is_placeholder = match &entry.node {
            Node::Scalar(Scalar::String(s)) | Node::Typed { value: s, .. } => s == marker,
            Node::Scalar(Scalar::OsString(s)) => s.to_str() == Some(marker),
            _ => false,
        };
        if is_placeholder {
            self.error(
                entry,
                ErrorKind::Validation,
                format!(
                    "secret value is the redaction placeholder `{marker}`; \
                     replace it or supply the secret via environment variable or interactive prompt"
                ),
            );
            return false;
        }
        true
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

    /// Whether the current read path is inside a secret field or [`Secret<T>`].
    pub fn in_secret(&self) -> bool {
        self.in_secret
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

    /// Runs `read` with secret redaction enabled for any diagnostics emitted
    /// inside `read`, restoring the previous setting afterwards.
    pub fn with_secret<T>(&mut self, secret: bool, read: impl FnOnce(&mut Self) -> T) -> T {
        let prev = self.in_secret;
        self.in_secret = prev || secret;
        let out = read(self);
        self.in_secret = prev;
        out
    }

    /// Whether the active command or subcommand scope defaults to `no_config`.
    #[doc(hidden)]
    pub fn scope_no_config(&self) -> bool {
        self.scope_no_config
    }

    /// Runs `read` with `scope_no_config` temporarily set, restoring the
    /// previous setting afterwards.
    #[doc(hidden)]
    pub fn with_scope_no_config<T>(
        &mut self,
        no_config: bool,
        read: impl FnOnce(&mut Self) -> T,
    ) -> T {
        let prev = self.scope_no_config;
        self.scope_no_config = no_config;
        let out = read(self);
        self.scope_no_config = prev;
        out
    }

    /// Runs `read` with `rule` pushed onto the active source-rule stack so
    /// nested structs, maps, lists, and tuples inherit enclosing source
    /// restrictions (`config_only`, `no_cli`, etc.).
    #[doc(hidden)]
    pub fn with_source_rule<T>(
        &mut self,
        rule: SourceRule,
        read: impl FnOnce(&mut Self) -> T,
    ) -> T {
        if rule == SourceRule::Any {
            return read(self);
        }
        self.source_rules.push(rule);
        let out = read(self);
        self.source_rules.pop();
        out
    }

    /// Whether any enclosing field has pushed a non-default [`SourceRule`] or
    /// the enclosing scope defaults to `no_config`.
    pub(crate) fn has_active_source_rules(&self) -> bool {
        !self.source_rules.is_empty() || self.scope_no_config
    }

    /// Recursively verifies every entry inside `entry` satisfies active
    /// enclosing source rules (used by opaque readers such as `Serde<T>`).
    #[cfg(feature = "serde")]
    pub(crate) fn check_tree_sources(&mut self, entry: &Entry) -> bool {
        if !self.has_active_source_rules() {
            return true;
        }
        match &entry.node {
            Node::Table(table) => {
                let mut ok = true;
                for (key, child) in table {
                    self.push(key.clone());
                    if !self.check_tree_sources(child) {
                        ok = false;
                    }
                    self.pop();
                }
                ok
            }
            Node::List(items) => {
                let mut ok = true;
                for item in items {
                    if !self.check_tree_sources(item) {
                        ok = false;
                    }
                }
                ok
            }
            _ => self.check_source(entry, SourceRule::Any),
        }
    }

    /// Records an issue anchored at `entry` under the current path,
    /// suppressing source snippets and CLI values when inside a secret context.
    pub fn error(&mut self, entry: &Entry, kind: ErrorKind, message: impl Into<String>) {
        self.issues.push(entry.issue_maybe_secret(
            kind,
            self.path.clone(),
            message,
            self.in_secret,
        ));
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
            Some(entry) => entry.issue_maybe_secret(
                ErrorKind::Deserialize,
                self.path.clone(),
                message,
                self.in_secret,
            ),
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
        self.issues.push(entry.issue_maybe_secret(
            ErrorKind::Deserialize,
            self.path.clone(),
            message,
            self.in_secret,
        ));
    }

    /// Checks whether `entry`'s source layer is permitted by `rule` and any
    /// active enclosing source rules.
    #[doc(hidden)]
    pub fn check_source(&mut self, entry: &Entry, rule: SourceRule) -> bool {
        self.check_source_inner(entry, rule, false)
    }

    /// Variant of [`Self::check_source`] that allows descending into a table
    /// container under an active `scope_no_config` when a nested field opts
    /// into config files (the inner non-opted-in fields are still rejected).
    #[doc(hidden)]
    pub fn check_source_allow_config_container(&mut self, entry: &Entry, rule: SourceRule) -> bool {
        self.check_source_inner(entry, rule, true)
    }

    fn check_source_inner(
        &mut self,
        entry: &Entry,
        rule: SourceRule,
        allow_config_table: bool,
    ) -> bool {
        if let Some(&violated) = self
            .source_rules
            .iter()
            .find(|active| !active.allows(entry.from.kind()))
        {
            self.error(
                entry,
                ErrorKind::Operation,
                format!("must come from {}", violated.requirement()),
            );
            return false;
        }
        if !rule.allows(entry.from.kind()) {
            self.error(
                entry,
                ErrorKind::Operation,
                format!("must come from {}", rule.requirement()),
            );
            return false;
        }
        if self.scope_no_config && entry.from.kind() == SourceKind::File {
            if allow_config_table && matches!(entry.node, Node::Table(_)) {
                return true;
            }
            self.error(
                entry,
                ErrorKind::Operation,
                format!("must come from {}", SourceRule::NoConfig.requirement()),
            );
            return false;
        }
        true
    }

    /// Validates signed/unsigned integer constraints (`MinI128`, `MaxI128`,
    /// `MinU128`, `MaxU128`, `GtI128`, `LtI128`, `GtU128`, `LtU128`).
    #[doc(hidden)]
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
                    let msg = if self.in_secret {
                        format!("value must be at least {min}")
                    } else {
                        format!("value {value} must be at least {min}")
                    };
                    self.error(entry, ErrorKind::Validation, msg);
                    ok = false;
                }
                Constraint::MaxI128(max) if value > max => {
                    let msg = if self.in_secret {
                        format!("value must be at most {max}")
                    } else {
                        format!("value {value} must be at most {max}")
                    };
                    self.error(entry, ErrorKind::Validation, msg);
                    ok = false;
                }
                Constraint::MinU128(min) if value < 0 || (value as u128) < min => {
                    let msg = if self.in_secret {
                        format!("value must be at least {min}")
                    } else {
                        format!("value {value} must be at least {min}")
                    };
                    self.error(entry, ErrorKind::Validation, msg);
                    ok = false;
                }
                Constraint::MaxU128(max) if value >= 0 && (value as u128) > max => {
                    let msg = if self.in_secret {
                        format!("value must be at most {max}")
                    } else {
                        format!("value {value} must be at most {max}")
                    };
                    self.error(entry, ErrorKind::Validation, msg);
                    ok = false;
                }
                Constraint::GtI128(gt) if value <= gt => {
                    let msg = if self.in_secret {
                        format!("value must be greater than {gt}")
                    } else {
                        format!("value {value} must be greater than {gt}")
                    };
                    self.error(entry, ErrorKind::Validation, msg);
                    ok = false;
                }
                Constraint::LtI128(lt) if value >= lt => {
                    let msg = if self.in_secret {
                        format!("value must be less than {lt}")
                    } else {
                        format!("value {value} must be less than {lt}")
                    };
                    self.error(entry, ErrorKind::Validation, msg);
                    ok = false;
                }
                Constraint::GtU128(gt) if value < 0 || (value as u128) <= gt => {
                    let msg = if self.in_secret {
                        format!("value must be greater than {gt}")
                    } else {
                        format!("value {value} must be greater than {gt}")
                    };
                    self.error(entry, ErrorKind::Validation, msg);
                    ok = false;
                }
                Constraint::LtU128(lt) if value >= 0 && (value as u128) >= lt => {
                    let msg = if self.in_secret {
                        format!("value must be less than {lt}")
                    } else {
                        format!("value {value} must be less than {lt}")
                    };
                    self.error(entry, ErrorKind::Validation, msg);
                    ok = false;
                }
                _ => {}
            }
        }
        ok
    }

    /// Validates floating-point constraints (`MinF64`, `MaxF64`, `GtF64`,
    /// `LtF64`, `MinI128`, `MaxI128`, `GtI128`, `LtI128`). Rejects `NaN`
    /// whenever any bound is present.
    #[doc(hidden)]
    pub fn check_float_constraints(
        &mut self,
        entry: &Entry,
        value: f64,
        constraints: &[Constraint],
    ) -> bool {
        let mut ok = true;
        for constraint in constraints {
            match *constraint {
                Constraint::MinF64(min) if value.is_nan() || value < min => {
                    let msg = if self.in_secret {
                        format!("value must be at least {min}")
                    } else {
                        format!("value {value} must be at least {min}")
                    };
                    self.error(entry, ErrorKind::Validation, msg);
                    ok = false;
                }
                Constraint::MaxF64(max) if value.is_nan() || value > max => {
                    let msg = if self.in_secret {
                        format!("value must be at most {max}")
                    } else {
                        format!("value {value} must be at most {max}")
                    };
                    self.error(entry, ErrorKind::Validation, msg);
                    ok = false;
                }
                Constraint::GtF64(gt) if value.is_nan() || value <= gt => {
                    let msg = if self.in_secret {
                        format!("value must be greater than {gt}")
                    } else {
                        format!("value {value} must be greater than {gt}")
                    };
                    self.error(entry, ErrorKind::Validation, msg);
                    ok = false;
                }
                Constraint::LtF64(lt) if value.is_nan() || value >= lt => {
                    let msg = if self.in_secret {
                        format!("value must be less than {lt}")
                    } else {
                        format!("value {value} must be less than {lt}")
                    };
                    self.error(entry, ErrorKind::Validation, msg);
                    ok = false;
                }
                Constraint::MinI128(min) if value.is_nan() || value < min as f64 => {
                    let msg = if self.in_secret {
                        format!("value must be at least {min}")
                    } else {
                        format!("value {value} must be at least {min}")
                    };
                    self.error(entry, ErrorKind::Validation, msg);
                    ok = false;
                }
                Constraint::MaxI128(max) if value.is_nan() || value > max as f64 => {
                    let msg = if self.in_secret {
                        format!("value must be at most {max}")
                    } else {
                        format!("value {value} must be at most {max}")
                    };
                    self.error(entry, ErrorKind::Validation, msg);
                    ok = false;
                }
                Constraint::GtI128(gt) if value.is_nan() || value <= gt as f64 => {
                    let msg = if self.in_secret {
                        format!("value must be greater than {gt}")
                    } else {
                        format!("value {value} must be greater than {gt}")
                    };
                    self.error(entry, ErrorKind::Validation, msg);
                    ok = false;
                }
                Constraint::LtI128(lt) if value.is_nan() || value >= lt as f64 => {
                    let msg = if self.in_secret {
                        format!("value must be less than {lt}")
                    } else {
                        format!("value {value} must be less than {lt}")
                    };
                    self.error(entry, ErrorKind::Validation, msg);
                    ok = false;
                }
                _ => {}
            }
        }
        ok
    }

    /// Validates `NonEmpty`, `MinLen`, and `MaxLen` on a string or collection length.
    #[doc(hidden)]
    pub fn check_len_constraints(
        &mut self,
        entry: &Entry,
        len: usize,
        constraints: &[Constraint],
    ) -> bool {
        let mut ok = true;
        for constraint in constraints {
            match *constraint {
                Constraint::NonEmpty if len == 0 => {
                    self.error(entry, ErrorKind::Validation, "value must not be empty");
                    ok = false;
                }
                Constraint::MinLen(min) if len < min => {
                    let msg = if self.in_secret {
                        format!("length must be at least {min}")
                    } else {
                        format!("length {len} must be at least {min}")
                    };
                    self.error(entry, ErrorKind::Validation, msg);
                    ok = false;
                }
                Constraint::MaxLen(max) if len > max => {
                    let msg = if self.in_secret {
                        format!("length must be at most {max}")
                    } else {
                        format!("length {len} must be at most {max}")
                    };
                    self.error(entry, ErrorKind::Validation, msg);
                    ok = false;
                }
                _ => {}
            }
        }
        ok
    }

    /// Validates `NonEmpty` on a string or collection length.
    #[doc(hidden)]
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

    /// Validates `Unique` against a parsed entry.
    #[doc(hidden)]
    pub fn check_unique<T: CheckUnique>(&mut self, entry: &Entry, value: &T) -> bool {
        value.check_unique(entry, self)
    }

    /// Validates `Unique` against a schema default value.
    #[doc(hidden)]
    pub fn check_default_unique<T: CheckUnique>(&mut self, value: &T) -> bool {
        let entry = Entry::new(
            Node::Scalar(Scalar::Null),
            crate::tree::Origin::default_origin(),
            None,
        );
        value.check_unique(&entry, self)
    }

    /// Validates `Unique` against a directly constructed Rust value.
    #[doc(hidden)]
    pub fn check_value_unique<T: CheckUnique>(&mut self, value: &T) -> bool {
        let entry = Entry::new(
            Node::Scalar(Scalar::Null),
            crate::tree::Origin::untracked(),
            None,
        );
        value.check_unique(&entry, self)
    }

    /// Validates declarative constraints against a fallback default value.
    #[doc(hidden)]
    pub fn check_default_constraints<T: CheckConstraints>(
        &mut self,
        value: &T,
        constraints: &[Constraint],
    ) -> bool {
        let entry = Entry::new(
            Node::Scalar(Scalar::Null),
            crate::tree::Origin::default_origin(),
            None,
        );
        value.check_constraints(&entry, constraints, self)
    }

    /// Validates declarative constraints against a directly constructed Rust
    /// value without attributing the error to an external source or default.
    #[doc(hidden)]
    pub fn check_value_constraints<T: CheckConstraints>(
        &mut self,
        value: &T,
        constraints: &[Constraint],
    ) -> bool {
        let entry = Entry::new(
            Node::Scalar(Scalar::Null),
            crate::tree::Origin::untracked(),
            None,
        );
        value.check_constraints(&entry, constraints, self)
    }

    /// Checks `conflicts_with` and `requires` against an active-field predicate
    /// when validating a directly constructed Rust value, skipping relation
    /// edges that involve non-optional defaulted fields whose explicit-vs-default
    /// provenance only exists during parsing.
    #[doc(hidden)]
    pub fn check_value_relations_in_scope(
        &mut self,
        fields: &[FieldSpec],
        field: &str,
        conflicts_with: &[&str],
        requires: &[&str],
        is_active: impl Fn(&str) -> bool,
    ) {
        if crate::schema::resolve_relation_target(fields, field)
            .is_some_and(crate::schema::field_has_active_default)
        {
            return;
        }
        if !is_active(field) {
            return;
        }
        for other in conflicts_with {
            if crate::schema::resolve_relation_target(fields, other)
                .is_some_and(crate::schema::field_has_active_default)
            {
                continue;
            }
            if is_active(other) {
                self.push(field);
                self.push_issue(
                    Issue::new(
                        ErrorKind::Validation,
                        format!("`{field}` cannot be used together with `{other}`"),
                    )
                    .with_path(self.path.clone()),
                );
                self.pop();
            }
        }
        for needed in requires {
            if crate::schema::resolve_relation_target(fields, needed)
                .is_some_and(crate::schema::field_has_active_default)
            {
                continue;
            }
            if !is_active(needed) {
                self.push(field);
                self.push_issue(
                    Issue::new(
                        ErrorKind::Validation,
                        format!("`{field}` requires `{needed}` to be set"),
                    )
                    .with_path(self.path.clone()),
                );
                self.pop();
            }
        }
    }

    /// Checks `conflicts_with` and `requires` against an active-field predicate
    /// when validating a directly constructed Rust value.
    #[doc(hidden)]
    pub fn check_value_relations(
        &mut self,
        field: &str,
        conflicts_with: &[&str],
        requires: &[&str],
        is_active: impl Fn(&str) -> bool,
    ) {
        if !is_active(field) {
            return;
        }
        for other in conflicts_with {
            if is_active(other) {
                self.push(field);
                self.push_issue(
                    Issue::new(
                        ErrorKind::Validation,
                        format!("`{field}` cannot be used together with `{other}`"),
                    )
                    .with_path(self.path.clone()),
                );
                self.pop();
            }
        }
        for needed in requires {
            if !is_active(needed) {
                self.push(field);
                self.push_issue(
                    Issue::new(
                        ErrorKind::Validation,
                        format!("`{field}` requires `{needed}` to be set"),
                    )
                    .with_path(self.path.clone()),
                );
                self.pop();
            }
        }
    }

    /// Checks `conflicts_with` and `requires` cross-field constraints on a merged
    /// table, returning `false` if any violation was recorded.
    ///
    /// Explicit `false` booleans (e.g. `quiet = false` or `--no-tls`) and
    /// `null` entries are treated as inactive so template defaults and negated
    /// flags do not trigger spurious conflicts or requirements.
    pub fn check_relations(
        &mut self,
        table: &Table,
        field: &str,
        conflicts_with: &[&str],
        requires: &[&str],
    ) -> bool {
        let Some(entry) = table.get(field) else {
            return true;
        };
        if !entry_is_active(entry) {
            return true;
        }
        let mut ok = true;
        for other in conflicts_with {
            if table.get(*other).is_some_and(entry_is_active) {
                self.push(field);
                self.error(
                    entry,
                    ErrorKind::Validation,
                    format!("`{field}` cannot be used together with `{other}`"),
                );
                self.pop();
                ok = false;
            }
        }
        for needed in requires {
            if !table.get(*needed).is_some_and(entry_is_active) {
                self.push(field);
                self.error(
                    entry,
                    ErrorKind::Validation,
                    format!("`{field}` requires `{needed}` to be set"),
                );
                self.pop();
                ok = false;
            }
        }
        ok
    }

    /// Schema-aware variant of [`Self::check_relations`] used by derived
    /// readers and FFI evaluation so CLI/env `"false"` strings are treated as
    /// inactive only on boolean fields (leaving non-boolean fields set to
    /// `"false"` active), defaulted entries are ignored unless explicitly
    /// provided, and dotted sibling paths (`tls.cert`) are supported.
    #[doc(hidden)]
    pub fn check_relations_in_scope(
        &mut self,
        table: &Table,
        fields: &[FieldSpec],
        field: &str,
        conflicts_with: &[&str],
        requires: &[&str],
    ) -> bool {
        let Some(entry) = table.get(field) else {
            return true;
        };
        if entry.from.kind() == SourceKind::Default
            || !entry_is_active_for(entry, relation_target_is_bool(fields, field))
        {
            return true;
        }
        let mut ok = true;
        for other in conflicts_with {
            let other_is_bool = relation_target_is_bool(fields, other);
            if lookup_table_path(table, other).is_some_and(|e| {
                e.from.kind() != SourceKind::Default && entry_is_active_for(e, other_is_bool)
            }) {
                self.push(field);
                self.error(
                    entry,
                    ErrorKind::Validation,
                    format!("`{field}` cannot be used together with `{other}`"),
                );
                self.pop();
                ok = false;
            }
        }
        for needed in requires {
            let needed_is_bool = relation_target_is_bool(fields, needed);
            if !lookup_table_path(table, needed).is_some_and(|e| {
                e.from.kind() != SourceKind::Default && entry_is_active_for(e, needed_is_bool)
            }) {
                self.push(field);
                self.error(
                    entry,
                    ErrorKind::Validation,
                    format!("`{field}` requires `{needed}` to be set"),
                );
                self.pop();
                ok = false;
            }
        }
        ok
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
    /// Extracts a [`std::path::Path`] slice containing the resolved path.
    pub fn as_path(&self) -> &path::Path {
        &self.0
    }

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
    /// Raw string as written in the config file, environment variable, or CLI argument.
    pub text: String,
    /// Base directory of the source that wrote [`Self::text`], if known.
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
    /// Short human-readable type name shown in `--help` placeholders and
    /// `--print-default-config` templates for custom leaf types.
    const TYPE_NAME: &'static str = "value";

    /// Static schema shape describing this type.
    #[doc(hidden)]
    const TYPE_SPEC: TypeSpec = TypeSpec::Custom(Self::TYPE_NAME);

    /// Whether omitting this field from all sources yields a valid default
    /// value without an explicit `#[clic(default)]` (`Option<T>` -> `None`,
    /// `bool` -> `false`, option packs -> their default).
    const HAS_IMPLICIT_DEFAULT: bool = false;

    /// Optional display string for [`Self::implicit_default`] shown in `--help`
    /// and config templates.
    const IMPLICIT_DEFAULT_DISPLAY: Option<&'static str> = None;

    /// Whether values of this type are sensitive secrets (`Secret<T>`).
    const IS_SECRET: bool = false;

    /// Whether this type is a `#[derive(Clic)]` command/table scope usable as a
    /// subcommand newtype variant payload.
    #[doc(hidden)]
    const IS_SCOPE: bool = false;

    /// Static field descriptors when [`Self::IS_SCOPE`] is true.
    #[doc(hidden)]
    const SCOPE_FIELDS: &'static [FieldSpec] = &[];

    /// Static nested subcommand descriptors when [`Self::IS_SCOPE`] is true.
    #[doc(hidden)]
    const SCOPE_SUBCOMMANDS: &'static [SubcommandSpec] = &[];

    /// Whether a nested subcommand is required when [`Self::IS_SCOPE`] is true.
    #[doc(hidden)]
    const SCOPE_SUBCOMMAND_REQUIRED: bool = false;

    /// Whether this scope defaults to `no_cli` when used as a subcommand newtype.
    #[doc(hidden)]
    const SCOPE_NO_CLI: bool = false;

    /// Whether this scope defaults to `no_config` when used as a subcommand newtype.
    #[doc(hidden)]
    const SCOPE_NO_CONFIG: bool = false;

    /// Whether this scope defaults to `no_env` when used as a subcommand newtype.
    #[doc(hidden)]
    const SCOPE_NO_ENV: bool = false;

    /// Static CLI argument remaps declared on this scope.
    #[doc(hidden)]
    const SCOPE_REMAPS: &'static [RemapSpec] = &[];

    /// Returns the implicit absent value when [`Self::HAS_IMPLICIT_DEFAULT`] is
    /// true.
    fn implicit_default() -> Option<Self> {
        None
    }

    /// Reads a value from `entry`, pushing any diagnostics into `ctx` and
    /// returning `None` on failure.
    fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self>;

    /// Reads a command or subcommand scope directly from a merged `table`.
    #[doc(hidden)]
    fn read_scope(
        table: &Table,
        active_subcommands: &[String],
        container: Option<&Entry>,
        ctx: &mut ReadCtx,
    ) -> Option<Self> {
        let _ = (table, active_subcommands, container, ctx);
        None
    }

    /// Recursively validates `self`'s internal fields, constraints, custom
    /// validators, and cross-field relations, pushing diagnostics into `ctx`.
    #[doc(hidden)]
    fn validate_into(&self, ctx: &mut ReadCtx) {
        let _ = ctx;
    }

    /// Whether `self` counts as active when checking `conflicts_with` and
    /// `requires` on a directly constructed Rust struct (`Option::None` and
    /// `bool == false` are inactive).
    #[doc(hidden)]
    fn is_active(&self) -> bool {
        true
    }

    /// Resolves whether a nested field at dotted `path` inside `self` counts as
    /// active for direct `.validate()` cross-field relation checks.
    #[doc(hidden)]
    fn field_active(&self, path: &str) -> bool {
        let _ = path;
        false
    }

    /// Converts a Rust value back into an intermediate [`Node`] for rendering
    /// evaluated schema defaults in `--print-config`, `--print-default-config`,
    /// `--help`, and interactive prompt hints.
    fn to_node(&self) -> Option<Node> {
        None
    }
}

/// A struct or option pack whose fields can be flattened into an enclosing
/// `#[derive(Clic)]` struct via `#[clic(flatten)]`.
///
/// Sealed so only `#[derive(Clic)]` and built-in option packs implement it.
pub trait Flatten: Sized + crate::__private::Sealed {
    /// Static field descriptors contributed to the enclosing scope.
    #[doc(hidden)]
    const FIELDS: &'static [FieldSpec];

    /// Reads this type's fields directly from `table` without checking unknown
    /// keys (the enclosing struct runs the unified unknown-key check).
    #[doc(hidden)]
    fn read_flattened(table: &Table, container: Option<&Entry>, ctx: &mut ReadCtx) -> Option<Self>;

    /// Validates this flattened struct's fields directly in the enclosing
    /// scope's path context.
    #[doc(hidden)]
    fn validate_flattened(&self, ctx: &mut ReadCtx) {
        let _ = ctx;
    }

    /// Looks up whether a flattened field named `name` is active for
    /// cross-field `conflicts_with` / `requires` checks.
    #[doc(hidden)]
    fn flattened_field_active(&self, name: &str) -> Option<bool> {
        let _ = name;
        None
    }
}

/// An enum whose variants act as CLI subcommands (`#[clic(subcommand)]`).
///
/// Sealed so only `#[derive(Clic)]` enums implement it.
pub trait Subcommand: Sized + crate::__private::Sealed {
    /// Static subcommand descriptors for CLI parsing, env mapping, help, and
    /// completions.
    #[doc(hidden)]
    const SUBCOMMANDS: &'static [SubcommandSpec];

    /// Compile-time invariant confirming every newtype variant wraps a
    /// `#[derive(Clic)]` struct rather than a primitive leaf.
    #[doc(hidden)]
    const ALL_VALID_SCOPES: bool = true;

    /// Materializes the selected subcommand variant from `active_subcommands`
    /// and the parent scope's merged `table`.
    #[doc(hidden)]
    fn read_subcommand(
        active_subcommands: &[String],
        table: &Table,
        ctx: &mut ReadCtx,
    ) -> Option<Self>;

    /// Recursively validates the selected subcommand variant, pushing
    /// diagnostics into `ctx`.
    #[doc(hidden)]
    fn validate_subcommand(&self, ctx: &mut ReadCtx) {
        let _ = ctx;
    }
}

/// Wrapper trait allowing a `#[clic(subcommand)]` field to have type either `T`
/// (required) or `Option<T>` (optional).
#[doc(hidden)]
pub trait SubcommandField: Sized {
    /// Static subcommand descriptors exposed by this field.
    const SUBCOMMANDS: &'static [SubcommandSpec];

    /// Whether a subcommand must be selected on the CLI.
    const REQUIRED: bool;

    /// Compile-time invariant forwarded from [`Subcommand::ALL_VALID_SCOPES`].
    const ALL_VALID_SCOPES: bool;

    /// Reads the active subcommand (or `None` when optional and absent).
    fn read_subcommand_field(
        active_subcommands: &[String],
        table: &Table,
        container: Option<&Entry>,
        ctx: &mut ReadCtx,
    ) -> Option<Self>;

    /// Recursively validates the selected subcommand (no-op when `None`).
    fn validate_subcommand_field(&self, ctx: &mut ReadCtx) {
        let _ = ctx;
    }
}

impl<T: Subcommand> SubcommandField for T {
    const SUBCOMMANDS: &'static [SubcommandSpec] = T::SUBCOMMANDS;
    const REQUIRED: bool = true;
    const ALL_VALID_SCOPES: bool = T::ALL_VALID_SCOPES;

    fn read_subcommand_field(
        active_subcommands: &[String],
        table: &Table,
        container: Option<&Entry>,
        ctx: &mut ReadCtx,
    ) -> Option<Self> {
        if active_subcommands.is_empty() {
            let names: Vec<&str> = T::SUBCOMMANDS.iter().map(|s| s.name).collect();
            let message = if names.is_empty() {
                "missing required subcommand".to_owned()
            } else {
                format!(
                    "missing required subcommand (expected one of: {})",
                    names.join(", ")
                )
            };
            match container {
                Some(entry) => ctx.error(entry, ErrorKind::Usage, message),
                None => ctx.push_issue(
                    Issue::new(ErrorKind::Usage, message).with_path(ctx.path().to_vec()),
                ),
            }
            return None;
        }
        T::read_subcommand(active_subcommands, table, ctx)
    }

    fn validate_subcommand_field(&self, ctx: &mut ReadCtx) {
        self.validate_subcommand(ctx);
    }
}

impl<T: Subcommand> SubcommandField for Option<T> {
    const SUBCOMMANDS: &'static [SubcommandSpec] = T::SUBCOMMANDS;
    const REQUIRED: bool = false;
    const ALL_VALID_SCOPES: bool = T::ALL_VALID_SCOPES;

    fn read_subcommand_field(
        active_subcommands: &[String],
        table: &Table,
        _container: Option<&Entry>,
        ctx: &mut ReadCtx,
    ) -> Option<Self> {
        if active_subcommands.is_empty() {
            Some(None)
        } else {
            T::read_subcommand(active_subcommands, table, ctx).map(Some)
        }
    }

    fn validate_subcommand_field(&self, ctx: &mut ReadCtx) {
        if let Some(sub) = self {
            sub.validate_subcommand(ctx);
        }
    }
}

/// Validates declarative `#[clic(min = ..., max = ..., non_empty)]` constraints
/// against typed field values.
#[doc(hidden)]
pub trait CheckConstraints {
    /// Checks `constraints` against `self`, recording any violations into `ctx`.
    fn check_constraints(
        &self,
        entry: &Entry,
        constraints: &[Constraint],
        ctx: &mut ReadCtx,
    ) -> bool;
}

/// Validates `#[clic(unique)]` on list and array fields without adding a
/// `PartialEq` bound to fields that do not opt into `unique`.
#[doc(hidden)]
pub trait CheckUnique {
    /// Checks that all elements in `self` are distinct, recording a
    /// [`ErrorKind::Validation`] issue into `ctx` on the first duplicate pair.
    fn check_unique(&self, entry: &Entry, ctx: &mut ReadCtx) -> bool;
}

/// Validates that a slice contains no duplicate items (used by [`CheckUnique`]
/// and generated custom-leaf adapters).
#[doc(hidden)]
pub fn check_slice_unique<T: PartialEq>(items: &[T], entry: &Entry, ctx: &mut ReadCtx) -> bool {
    for i in 1..items.len() {
        for j in 0..i {
            if items[i] == items[j] {
                ctx.error(
                    entry,
                    ErrorKind::Validation,
                    format!("duplicate item in list at index {i} (matches index {j})"),
                );
                return false;
            }
        }
    }
    true
}

fn relation_target_is_bool(fields: &[FieldSpec], path: &str) -> bool {
    crate::schema::resolve_relation_target(fields, path).is_some_and(|f| f.type_spec.is_bool())
}

fn lookup_table_path<'a>(mut table: &'a Table, path: &str) -> Option<&'a Entry> {
    let mut iter = path.split('.');
    let first = iter.next()?;
    let mut entry = table.get(first)?;
    for seg in iter {
        match &entry.node {
            Node::Table(next) => {
                table = next;
                entry = table.get(seg)?;
            }
            _ => return None,
        }
    }
    Some(entry)
}

fn entry_is_active(entry: &Entry) -> bool {
    entry_is_active_for(entry, true)
}

fn entry_is_active_for(entry: &Entry, is_bool: bool) -> bool {
    match &entry.node {
        Node::Scalar(Scalar::Bool(false)) | Node::Scalar(Scalar::Null) => false,
        Node::Typed { value, .. } if is_bool && value == "false" => false,
        _ => true,
    }
}

/// Extracts a [`Table`] from `entry`, reporting `Syntax` for malformed inline
/// `{...}` values and `Deserialize` for other non-table nodes.
#[doc(hidden)]
pub fn expect_table<'a>(entry: &'a Entry, ctx: &mut ReadCtx) -> Option<&'a Table> {
    match &entry.node {
        Node::Table(table) => Some(table),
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

/// Verifies every key in `table` belongs to `fields` or `subcommands`,
/// silently ignoring sibling subcommand sections and recording unknown keys
/// with nearest-match suggestions.
#[doc(hidden)]
pub fn check_unknown_keys(
    table: &Table,
    fields: &[FieldSpec],
    subcommands: &[SubcommandSpec],
    ctx: &mut ReadCtx,
) {
    let mut allowed: Option<Vec<&str>> = None;
    for (key, entry) in table {
        let is_known =
            fields.iter().any(|f| f.name == key) || subcommands.iter().any(|s| s.config_key == key);
        if !is_known {
            let allowed_slice = allowed.get_or_insert_with(|| {
                let mut list = Vec::with_capacity(fields.len() + subcommands.len());
                for field in fields {
                    list.push(field.name);
                }
                for sub in subcommands {
                    list.push(sub.config_key);
                }
                list
            });
            ctx.push(key.clone());
            ctx.unknown_key(entry, key, allowed_slice);
            ctx.pop();
        }
    }
}

/// Extracts the variant name and optional payload entry for a `#[derive(Clic)]`
/// value enum (accepting either `"variant"` or `{ variant = payload }`).
#[doc(hidden)]
pub fn extract_enum_variant<'a>(
    entry: &'a Entry,
    expected: &str,
    variants: &[VariantSpec],
    ctx: &mut ReadCtx,
) -> Option<(&'a str, Option<&'a Entry>)> {
    match &entry.node {
        Node::Scalar(Scalar::String(name)) | Node::Typed { value: name, .. } => {
            if let Node::Typed {
                value,
                parse_error: Some(err),
            } = &entry.node
                && value.starts_with('{')
            {
                ctx.error(entry, ErrorKind::Syntax, err.clone());
                return None;
            }
            if variants.iter().any(|v| v.name == name) {
                Some((name.as_str(), None))
            } else {
                unknown_variant_error(entry, name, expected, variants, ctx);
                None
            }
        }
        Node::Table(table) => {
            if table.len() != 1 {
                ctx.error(
                    entry,
                    ErrorKind::Deserialize,
                    format!(
                        "expected a single variant key for {expected}, found {} keys",
                        table.len()
                    ),
                );
                return None;
            }
            let (name, payload) = table.iter().next()?;
            if variants.iter().any(|v| v.name == name) {
                Some((name.as_str(), Some(payload)))
            } else {
                unknown_variant_error(payload, name, expected, variants, ctx);
                None
            }
        }
        other => {
            ctx.error(
                entry,
                ErrorKind::Deserialize,
                format!(
                    "invalid type: {}, expected {expected} (string or single-key table)",
                    other.type_name()
                ),
            );
            None
        }
    }
}

/// Shared unit-enum reader accepting a string or a single-key empty table,
/// propagating inline `{...}` syntax errors and attaching nearest-match
/// suggestions on unknown variants.
pub(crate) fn read_unit_enum<T>(
    entry: &Entry,
    expected: &str,
    variants: &[VariantSpec],
    parse: impl Fn(&str) -> Option<T>,
    ctx: &mut ReadCtx,
) -> Option<T> {
    match &entry.node {
        Node::Scalar(Scalar::String(raw)) | Node::Typed { value: raw, .. } => {
            if let Node::Typed {
                value,
                parse_error: Some(err),
            } = &entry.node
                && value.starts_with('{')
            {
                ctx.error(entry, ErrorKind::Syntax, err.clone());
                return None;
            }
            match parse(raw) {
                Some(v) => Some(v),
                None => {
                    unknown_variant_error(entry, raw, expected, variants, ctx);
                    None
                }
            }
        }
        Node::Table(table) => {
            if table.len() != 1 {
                ctx.error(
                    entry,
                    ErrorKind::Deserialize,
                    format!(
                        "expected a single variant key for {expected}, found {} keys",
                        table.len()
                    ),
                );
                return None;
            }
            let (variant, payload) = table.iter().next()?;
            let Some(val) = parse(variant) else {
                unknown_variant_error(payload, variant, expected, variants, ctx);
                return None;
            };
            check_unit_variant_payload(entry, Some(payload), variant, ctx).then_some(val)
        }
        other => {
            ctx.error(
                entry,
                ErrorKind::Deserialize,
                format!(
                    "invalid type: {}, expected {expected} (string or single-key table)",
                    other.type_name()
                ),
            );
            None
        }
    }
}

fn unknown_variant_error(
    entry: &Entry,
    raw: &str,
    expected: &str,
    variants: &[VariantSpec],
    ctx: &mut ReadCtx,
) {
    let names: Vec<&str> = variants.iter().map(|v| v.name).collect();
    let message = if ctx.in_secret() {
        format!("unknown {expected} (expected one of: {})", names.join(", "))
    } else {
        let mut msg = format!(
            "unknown {expected} `{raw}` (expected one of: {})",
            names.join(", ")
        );
        if let Some(hint) = suggest(raw, names.iter().copied()) {
            msg.push_str(&format!("; did you mean `{hint}`?"));
        }
        msg
    };
    ctx.error(entry, ErrorKind::Deserialize, message);
}

/// Validates that a unit enum variant carries either no payload or an empty
/// table (`{ variant = {} }`).
#[doc(hidden)]
pub fn check_unit_variant_payload(
    entry: &Entry,
    payload: Option<&Entry>,
    variant: &str,
    ctx: &mut ReadCtx,
) -> bool {
    let Some(payload) = payload else {
        return true;
    };
    match &payload.node {
        Node::Table(table) if table.is_empty() => true,
        _ => {
            ctx.error(
                payload,
                ErrorKind::Deserialize,
                format!("unit variant `{variant}` does not take a value"),
            );
            let _ = entry;
            false
        }
    }
}

/// A map key type that can be parsed from string table keys in configuration
/// files, environment variables, and dotted CLI overrides (used by
/// `BTreeMap<K, V>` and `HashMap<K, V>`).
pub trait MapKey: Sized {
    /// Short human-readable key type label used in parse diagnostics.
    const KEY_NAME: &'static str = "key";

    /// Parses a single string table key segment into `Self`.
    fn parse_key(raw: &str) -> Result<Self, String>;

    /// Formats `self` back into its canonical string table key for
    /// `--print-default-config`, `--help`, and validation diagnostics.
    fn format_key(&self) -> String;
}

/// Helper used by `#[derive(Clic)]` to parse a pure unit enum as a [`MapKey`]
/// with nearest-match typo suggestions.
#[doc(hidden)]
pub fn parse_unit_enum_key<T>(
    raw: &str,
    expected: &str,
    variants: &[VariantSpec],
    parse: impl Fn(&str) -> Option<T>,
) -> Result<T, String> {
    if let Some(value) = parse(raw) {
        return Ok(value);
    }
    let names: Vec<&str> = variants.iter().map(|v| v.name).collect();
    let mut msg = format!(
        "unknown {expected} `{raw}` (expected one of: {})",
        names.join(", ")
    );
    if let Some(hint) = suggest(raw, names.iter().copied()) {
        msg.push_str(&format!("; did you mean `{hint}`?"));
    }
    Err(msg)
}

/// Implements [`MapKey`] for a custom type implementing [`FromStr`] and
/// [`Display`].
#[macro_export]
macro_rules! impl_map_key_from_str {
    ($ty:ty, $label:expr) => {
        impl $crate::value::MapKey for $ty {
            const KEY_NAME: &'static str = $label;

            fn parse_key(raw: &str) -> ::core::result::Result<Self, ::std::string::String> {
                raw.parse::<Self>()
                    .map_err(|err| ::std::format!("invalid {}: {err}", $label))
            }

            fn format_key(&self) -> ::std::string::String {
                ::std::string::ToString::to_string(self)
            }
        }
    };
}

impl MapKey for String {
    const KEY_NAME: &'static str = "string";

    fn parse_key(raw: &str) -> Result<Self, String> {
        Ok(raw.to_owned())
    }

    fn format_key(&self) -> String {
        self.clone()
    }
}

impl MapKey for Cow<'static, str> {
    const KEY_NAME: &'static str = "string";

    fn parse_key(raw: &str) -> Result<Self, String> {
        Ok(Cow::Owned(raw.to_owned()))
    }

    fn format_key(&self) -> String {
        self.as_ref().to_owned()
    }
}

impl MapKey for PathBuf {
    const KEY_NAME: &'static str = "path";

    fn parse_key(raw: &str) -> Result<Self, String> {
        Ok(PathBuf::from(raw))
    }

    fn format_key(&self) -> String {
        self.to_string_lossy().into_owned()
    }
}

impl MapKey for OsString {
    const KEY_NAME: &'static str = "string";

    fn parse_key(raw: &str) -> Result<Self, String> {
        Ok(OsString::from(raw))
    }

    fn format_key(&self) -> String {
        self.to_string_lossy().into_owned()
    }
}

macro_rules! impl_builtin_map_keys {
    ($($ty:ty => $label:expr,)*) => {$(
        impl MapKey for $ty {
            const KEY_NAME: &'static str = $label;

            fn parse_key(raw: &str) -> Result<Self, String> {
                raw.parse::<Self>()
                    .map_err(|err| format!("invalid {}: {err}", $label))
            }

            fn format_key(&self) -> String {
                self.to_string()
            }
        }
    )*};
}

impl_builtin_map_keys! {
    char => "character",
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
    NonZeroI8 => "non-zero i8",
    NonZeroI16 => "non-zero i16",
    NonZeroI32 => "non-zero i32",
    NonZeroI64 => "non-zero i64",
    NonZeroI128 => "non-zero i128",
    NonZeroIsize => "non-zero isize",
    NonZeroU8 => "non-zero u8",
    NonZeroU16 => "non-zero u16",
    NonZeroU32 => "non-zero u32",
    NonZeroU64 => "non-zero u64",
    NonZeroU128 => "non-zero u128",
    NonZeroUsize => "non-zero usize",
    IpAddr => "IP address",
    Ipv4Addr => "IPv4 address",
    Ipv6Addr => "IPv6 address",
    SocketAddr => "socket address",
}

/// Helper used by `#[clic(parse = ...)]` to parse a string leaf while
/// preserving secret redaction on error diagnostics.
#[doc(hidden)]
pub fn read_parsed_leaf<T, E: Display>(
    entry: &Entry,
    ctx: &mut ReadCtx,
    parse: impl FnOnce(&str) -> Result<T, E>,
) -> Option<T> {
    let raw = read_string_ref(entry, "a string", ctx)?;
    match parse(raw) {
        Ok(value) => Some(value),
        Err(error) => {
            let msg = if ctx.in_secret() {
                "invalid value".to_owned()
            } else {
                format!("invalid value {raw:?}: {error}")
            };
            ctx.error(entry, ErrorKind::Deserialize, msg);
            None
        }
    }
}

/// Helper used by `#[clic(parse_args = ...)]` to parse a captured sequence of
/// raw CLI or config tokens (`&[OsString]`) into a custom type `T`.
#[doc(hidden)]
pub fn read_parsed_args<T, E: Display>(
    entry: &Entry,
    ctx: &mut ReadCtx,
    parse: impl FnOnce(&[OsString]) -> Result<T, E>,
) -> Option<T> {
    let Node::List(items) = &entry.node else {
        ctx.error(
            entry,
            ErrorKind::Deserialize,
            format!(
                "invalid type: {}, expected a list of arguments",
                entry.node.type_name()
            ),
        );
        return None;
    };
    let mut tokens = Vec::with_capacity(items.len());
    for item in items {
        match &item.node {
            Node::Scalar(Scalar::String(s)) | Node::Typed { value: s, .. } => {
                tokens.push(OsString::from(s));
            }
            Node::Scalar(Scalar::OsString(os)) => tokens.push(os.clone()),
            other => {
                ctx.error(
                    item,
                    ErrorKind::Deserialize,
                    format!(
                        "invalid type: {}, expected an argument string",
                        other.type_name()
                    ),
                );
                return None;
            }
        }
    }
    match parse(&tokens) {
        Ok(value) => Some(value),
        Err(error) => {
            let msg = if ctx.in_secret() {
                "invalid arguments".to_owned()
            } else {
                error.to_string()
            };
            ctx.error(entry, ErrorKind::Deserialize, msg);
            None
        }
    }
}

/// Helper used by `#[clic(from_str)]` to parse a `FromStr` leaf while
/// preserving secret redaction on error diagnostics.
#[doc(hidden)]
pub fn read_from_str_leaf<T>(entry: &Entry, ctx: &mut ReadCtx) -> Option<T>
where
    T: FromStr,
    T::Err: Display,
{
    read_parsed_leaf(entry, ctx, str::parse::<T>)
}

/// Helper for implementing [`Value`] on any `FromStr` leaf type.
#[doc(hidden)]
pub fn from_str_value<T>(entry: &Entry, expected: &str, ctx: &mut ReadCtx) -> Option<T>
where
    T: FromStr,
    T::Err: Display,
{
    let raw = read_string_ref(entry, expected, ctx)?;
    match raw.parse::<T>() {
        Ok(value) => Some(value),
        Err(error) => {
            let msg = if ctx.in_secret() {
                format!("invalid {expected}")
            } else {
                format!("invalid {expected} {raw:?}: {error}")
            };
            ctx.error(entry, ErrorKind::Deserialize, msg);
            None
        }
    }
}

/// Implements [`Value`] for a custom type implementing [`FromStr`].
#[macro_export]
macro_rules! impl_value_from_str {
    ($ty:ty, $label:expr) => {
        impl $crate::value::Value for $ty {
            const TYPE_NAME: &'static str = $label;

            fn read(entry: &$crate::tree::Entry, ctx: &mut $crate::value::ReadCtx) -> Option<Self> {
                $crate::value::from_str_value(entry, $label, ctx)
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
    const TYPE_SPEC: TypeSpec = TypeSpec::Bool;
    const HAS_IMPLICIT_DEFAULT: bool = true;
    const IMPLICIT_DEFAULT_DISPLAY: Option<&'static str> = Some("false");

    fn implicit_default() -> Option<Self> {
        Some(false)
    }

    fn is_active(&self) -> bool {
        *self
    }

    fn to_node(&self) -> Option<Node> {
        Some(Node::Scalar(Scalar::Bool(*self)))
    }

    fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
        match &entry.node {
            Node::Scalar(Scalar::Bool(value)) => Some(*value),
            Node::Typed { value, .. } => match value.parse::<bool>() {
                Ok(parsed) => Some(parsed),
                Err(_) => {
                    let msg = if ctx.in_secret() {
                        "invalid value, expected bool".to_owned()
                    } else {
                        format!("invalid value: string {value:?}, expected bool")
                    };
                    ctx.error(entry, ErrorKind::Deserialize, msg);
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
}

macro_rules! impl_int_value {
    ($($ty:ty => $label:expr => $scalar:ident => $cast:ty,)*) => {$(
        impl Value for $ty {
            const TYPE_SPEC: TypeSpec = TypeSpec::Integer($label);

            fn to_node(&self) -> Option<Node> {
                Some(Node::Scalar(Scalar::$scalar(*self as $cast)))
            }

            fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
                match &entry.node {
                    Node::Scalar(Scalar::Int(v)) => match <$ty>::try_from(*v) {
                        Ok(n) => Some(n),
                        Err(_) => {
                            let msg = if ctx.in_secret() {
                                format!("integer is out of range for {}", $label)
                            } else {
                                format!("integer {v} is out of range for {}", $label)
                            };
                            ctx.error(entry, ErrorKind::Deserialize, msg);
                            None
                        }
                    },
                    Node::Scalar(Scalar::Uint(v)) => match <$ty>::try_from(*v) {
                        Ok(n) => Some(n),
                        Err(_) => {
                            let msg = if ctx.in_secret() {
                                format!("integer is out of range for {}", $label)
                            } else {
                                format!("integer {v} is out of range for {}", $label)
                            };
                            ctx.error(entry, ErrorKind::Deserialize, msg);
                            None
                        }
                    },
                    Node::Typed { value, .. } => match value.parse::<$ty>() {
                        Ok(n) => Some(n),
                        Err(_) => {
                            let msg = if ctx.in_secret() {
                                format!("invalid value, expected {}", $label)
                            } else {
                                format!("invalid value: string {value:?}, expected {}", $label)
                            };
                            ctx.error(entry, ErrorKind::Deserialize, msg);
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
        }
    )*};
}

impl_int_value! {
    i8 => "i8" => Int => i128,
    i16 => "i16" => Int => i128,
    i32 => "i32" => Int => i128,
    i64 => "i64" => Int => i128,
    i128 => "i128" => Int => i128,
    isize => "isize" => Int => i128,
    u8 => "u8" => Uint => u128,
    u16 => "u16" => Uint => u128,
    u32 => "u32" => Uint => u128,
    u64 => "u64" => Uint => u128,
    u128 => "u128" => Uint => u128,
    usize => "usize" => Uint => u128,
}

macro_rules! impl_nonzero_value {
    ($($nz:ty => $base:ty => $label:expr,)*) => {$(
        impl Value for $nz {
            const TYPE_SPEC: TypeSpec = TypeSpec::Integer($label);

            fn to_node(&self) -> Option<Node> {
                self.get().to_node()
            }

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
            const TYPE_SPEC: TypeSpec = TypeSpec::Float($label);

            fn to_node(&self) -> Option<Node> {
                Some(Node::Scalar(Scalar::Float(f64::from(*self))))
            }

            fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
                match &entry.node {
                    Node::Scalar(Scalar::Float(v)) => {
                        let n = *v as $ty;
                        if v.is_finite() && !n.is_finite() {
                            let msg = if ctx.in_secret() {
                                format!("float is out of range for {}", $label)
                            } else {
                                format!("float {v} is out of range for {}", $label)
                            };
                            ctx.error(entry, ErrorKind::Deserialize, msg);
                            None
                        } else {
                            Some(n)
                        }
                    }
                    Node::Scalar(Scalar::Int(v)) => {
                        let n = *v as $ty;
                        if n.is_finite() {
                            Some(n)
                        } else {
                            let msg = if ctx.in_secret() {
                                format!("integer is out of range for {}", $label)
                            } else {
                                format!("integer {v} is out of range for {}", $label)
                            };
                            ctx.error(entry, ErrorKind::Deserialize, msg);
                            None
                        }
                    }
                    Node::Scalar(Scalar::Uint(v)) => {
                        let n = *v as $ty;
                        if n.is_finite() {
                            Some(n)
                        } else {
                            let msg = if ctx.in_secret() {
                                format!("integer is out of range for {}", $label)
                            } else {
                                format!("integer {v} is out of range for {}", $label)
                            };
                            ctx.error(entry, ErrorKind::Deserialize, msg);
                            None
                        }
                    }
                    Node::Typed { value, .. } => match value.parse::<$ty>() {
                        Ok(n) if n.is_finite() || is_explicit_non_finite(value) => Some(n),
                        Ok(_) => {
                            let msg = if ctx.in_secret() {
                                format!("float is out of range for {}", $label)
                            } else {
                                format!("float {value:?} is out of range for {}", $label)
                            };
                            ctx.error(entry, ErrorKind::Deserialize, msg);
                            None
                        }
                        Err(_) => {
                            let msg = if ctx.in_secret() {
                                format!("invalid value, expected {}", $label)
                            } else {
                                format!("invalid value: string {value:?}, expected {}", $label)
                            };
                            ctx.error(entry, ErrorKind::Deserialize, msg);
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
        }
    )*};
}

pub(crate) fn is_explicit_non_finite(raw: &str) -> bool {
    let trimmed = raw.trim().trim_start_matches(['+', '-']);
    trimmed.eq_ignore_ascii_case("inf")
        || trimmed.eq_ignore_ascii_case("infinity")
        || trimmed.eq_ignore_ascii_case("nan")
}

impl_float_value! {
    f32 => "f32",
    f64 => "f64",
}

impl Value for char {
    const TYPE_SPEC: TypeSpec = TypeSpec::Char;

    fn to_node(&self) -> Option<Node> {
        Some(Node::Scalar(Scalar::String(self.to_string())))
    }

    fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
        let raw = read_string_ref(entry, "a character", ctx)?;
        match raw.parse::<char>() {
            Ok(ch) => Some(ch),
            Err(_) => {
                let msg = if ctx.in_secret() {
                    "invalid value, expected a single character".to_owned()
                } else {
                    format!("invalid value: string {raw:?}, expected a single character")
                };
                ctx.error(entry, ErrorKind::Deserialize, msg);
                None
            }
        }
    }
}

impl Value for String {
    const TYPE_SPEC: TypeSpec = TypeSpec::String;

    fn to_node(&self) -> Option<Node> {
        Some(Node::Scalar(Scalar::String(self.clone())))
    }

    fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
        read_string_ref(entry, "a string", ctx).map(str::to_owned)
    }
}

impl Value for Cow<'static, str> {
    const TYPE_SPEC: TypeSpec = TypeSpec::String;

    fn to_node(&self) -> Option<Node> {
        Some(Node::Scalar(Scalar::String(self.as_ref().to_owned())))
    }

    fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
        read_string_ref(entry, "a string", ctx).map(|s| Cow::Owned(s.to_owned()))
    }
}

impl Value for OsString {
    const TYPE_SPEC: TypeSpec = TypeSpec::String;

    fn to_node(&self) -> Option<Node> {
        Some(Node::Scalar(Scalar::OsString(self.clone())))
    }

    fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
        match &entry.node {
            Node::Scalar(Scalar::OsString(raw)) => Some(raw.clone()),
            _ => read_string_ref(entry, "a string", ctx).map(OsString::from),
        }
    }
}

impl Value for PathBuf {
    const TYPE_SPEC: TypeSpec = TypeSpec::Path;

    fn to_node(&self) -> Option<Node> {
        Some(Node::Scalar(Scalar::OsString(self.as_os_str().to_owned())))
    }

    fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
        match &entry.node {
            Node::Scalar(Scalar::OsString(raw)) => Some(PathBuf::from(raw)),
            _ => read_string_ref(entry, "a path", ctx).map(PathBuf::from),
        }
    }
}

impl Value for Path {
    const TYPE_SPEC: TypeSpec = TypeSpec::Path;

    fn to_node(&self) -> Option<Node> {
        Some(Node::Scalar(Scalar::OsString(
            self.0.as_os_str().to_owned(),
        )))
    }

    fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
        let resolved = match &entry.node {
            Node::Scalar(Scalar::OsString(raw)) => {
                if raw.is_empty() {
                    PathBuf::new()
                } else {
                    match entry.from.folder() {
                        Some(folder) => folder.join(raw),
                        None => PathBuf::from(raw),
                    }
                }
            }
            _ => {
                let raw = read_string_ref(entry, "a path", ctx)?;
                if raw.is_empty() {
                    PathBuf::new()
                } else {
                    match entry.from.folder() {
                        Some(folder) => folder.join(raw),
                        None => PathBuf::from(raw),
                    }
                }
            }
        };
        Some(Path(resolved))
    }
}

impl Value for Written {
    const TYPE_SPEC: TypeSpec = TypeSpec::Written;

    fn to_node(&self) -> Option<Node> {
        Some(Node::Scalar(Scalar::String(self.text.clone())))
    }

    fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
        let raw = read_string_ref(entry, "a string", ctx)?;
        Some(Written {
            text: raw.to_owned(),
            folder: entry.from.folder().map(path::Path::to_path_buf),
        })
    }
}

impl<T: Value> Value for Secret<T> {
    const TYPE_SPEC: TypeSpec = TypeSpec::Secret(&T::TYPE_SPEC);
    const IS_SECRET: bool = true;
    const SCOPE_REMAPS: &'static [RemapSpec] = T::SCOPE_REMAPS;

    fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
        ctx.with_secret(true, |ctx| {
            if !ctx.check_secret_entry(entry) {
                return None;
            }
            T::read(entry, ctx).map(Secret)
        })
    }

    fn validate_into(&self, ctx: &mut ReadCtx) {
        ctx.with_secret(true, |ctx| self.expose().validate_into(ctx));
    }

    fn is_active(&self) -> bool {
        self.expose().is_active()
    }

    fn field_active(&self, path: &str) -> bool {
        self.expose().field_active(path)
    }
}

impl Value for IpAddr {
    const TYPE_SPEC: TypeSpec = TypeSpec::Custom("ip");

    fn to_node(&self) -> Option<Node> {
        Some(Node::Scalar(Scalar::String(self.to_string())))
    }

    fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
        from_str_value(entry, "IP address", ctx)
    }
}

impl Value for Ipv4Addr {
    const TYPE_SPEC: TypeSpec = TypeSpec::Custom("ipv4");

    fn to_node(&self) -> Option<Node> {
        Some(Node::Scalar(Scalar::String(self.to_string())))
    }

    fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
        from_str_value(entry, "IPv4 address", ctx)
    }
}

impl Value for Ipv6Addr {
    const TYPE_SPEC: TypeSpec = TypeSpec::Custom("ipv6");

    fn to_node(&self) -> Option<Node> {
        Some(Node::Scalar(Scalar::String(self.to_string())))
    }

    fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
        from_str_value(entry, "IPv6 address", ctx)
    }
}

impl Value for SocketAddr {
    const TYPE_SPEC: TypeSpec = TypeSpec::Custom("socket-addr");

    fn to_node(&self) -> Option<Node> {
        Some(Node::Scalar(Scalar::String(self.to_string())))
    }

    fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
        from_str_value(entry, "socket address", ctx)
    }
}

impl<T: Value> Value for Option<T> {
    const TYPE_SPEC: TypeSpec = TypeSpec::Optional(&T::TYPE_SPEC);
    const HAS_IMPLICIT_DEFAULT: bool = true;
    const IS_SECRET: bool = T::IS_SECRET;
    const SCOPE_REMAPS: &'static [RemapSpec] = T::SCOPE_REMAPS;

    fn implicit_default() -> Option<Self> {
        Some(None)
    }

    fn to_node(&self) -> Option<Node> {
        self.as_ref().and_then(Value::to_node)
    }

    fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
        if matches!(entry.node, Node::Scalar(Scalar::Null)) {
            return Some(None);
        }
        T::read(entry, ctx).map(Some)
    }

    fn validate_into(&self, ctx: &mut ReadCtx) {
        if let Some(inner) = self {
            inner.validate_into(ctx);
        }
    }

    fn is_active(&self) -> bool {
        self.as_ref().is_some_and(Value::is_active)
    }

    fn field_active(&self, path: &str) -> bool {
        self.as_ref().is_some_and(|inner| inner.field_active(path))
    }
}

impl<T: Value> Value for Box<T> {
    const TYPE_SPEC: TypeSpec = T::TYPE_SPEC;
    const HAS_IMPLICIT_DEFAULT: bool = T::HAS_IMPLICIT_DEFAULT;
    const IMPLICIT_DEFAULT_DISPLAY: Option<&'static str> = T::IMPLICIT_DEFAULT_DISPLAY;
    const IS_SECRET: bool = T::IS_SECRET;
    const IS_SCOPE: bool = T::IS_SCOPE;
    const SCOPE_FIELDS: &'static [FieldSpec] = T::SCOPE_FIELDS;
    const SCOPE_SUBCOMMANDS: &'static [SubcommandSpec] = T::SCOPE_SUBCOMMANDS;
    const SCOPE_SUBCOMMAND_REQUIRED: bool = T::SCOPE_SUBCOMMAND_REQUIRED;
    const SCOPE_NO_CLI: bool = T::SCOPE_NO_CLI;
    const SCOPE_NO_CONFIG: bool = T::SCOPE_NO_CONFIG;
    const SCOPE_NO_ENV: bool = T::SCOPE_NO_ENV;
    const SCOPE_REMAPS: &'static [RemapSpec] = T::SCOPE_REMAPS;

    fn implicit_default() -> Option<Self> {
        T::implicit_default().map(Box::new)
    }

    fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
        T::read(entry, ctx).map(Box::new)
    }

    fn read_scope(
        table: &Table,
        active_subcommands: &[String],
        container: Option<&Entry>,
        ctx: &mut ReadCtx,
    ) -> Option<Self> {
        T::read_scope(table, active_subcommands, container, ctx).map(Box::new)
    }

    fn validate_into(&self, ctx: &mut ReadCtx) {
        (**self).validate_into(ctx);
    }

    fn is_active(&self) -> bool {
        (**self).is_active()
    }

    fn field_active(&self, path: &str) -> bool {
        (**self).field_active(path)
    }

    fn to_node(&self) -> Option<Node> {
        (**self).to_node()
    }
}

impl<T: Value> Value for Arc<T> {
    const TYPE_SPEC: TypeSpec = T::TYPE_SPEC;
    const HAS_IMPLICIT_DEFAULT: bool = T::HAS_IMPLICIT_DEFAULT;
    const IMPLICIT_DEFAULT_DISPLAY: Option<&'static str> = T::IMPLICIT_DEFAULT_DISPLAY;
    const IS_SECRET: bool = T::IS_SECRET;
    const IS_SCOPE: bool = T::IS_SCOPE;
    const SCOPE_FIELDS: &'static [FieldSpec] = T::SCOPE_FIELDS;
    const SCOPE_SUBCOMMANDS: &'static [SubcommandSpec] = T::SCOPE_SUBCOMMANDS;
    const SCOPE_SUBCOMMAND_REQUIRED: bool = T::SCOPE_SUBCOMMAND_REQUIRED;
    const SCOPE_NO_CLI: bool = T::SCOPE_NO_CLI;
    const SCOPE_NO_CONFIG: bool = T::SCOPE_NO_CONFIG;
    const SCOPE_NO_ENV: bool = T::SCOPE_NO_ENV;
    const SCOPE_REMAPS: &'static [RemapSpec] = T::SCOPE_REMAPS;

    fn implicit_default() -> Option<Self> {
        T::implicit_default().map(Arc::new)
    }

    fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
        T::read(entry, ctx).map(Arc::new)
    }

    fn read_scope(
        table: &Table,
        active_subcommands: &[String],
        container: Option<&Entry>,
        ctx: &mut ReadCtx,
    ) -> Option<Self> {
        T::read_scope(table, active_subcommands, container, ctx).map(Arc::new)
    }

    fn validate_into(&self, ctx: &mut ReadCtx) {
        (**self).validate_into(ctx);
    }

    fn is_active(&self) -> bool {
        (**self).is_active()
    }

    fn field_active(&self, path: &str) -> bool {
        (**self).field_active(path)
    }

    fn to_node(&self) -> Option<Node> {
        (**self).to_node()
    }
}

/// Helper shared by list-like [`Value`] readers and `#[clic(from_str)]` /
/// `#[clic(parse = ...)]` adapters.
#[doc(hidden)]
pub fn read_list_with<T>(
    entry: &Entry,
    ctx: &mut ReadCtx,
    mut read_elem: impl FnMut(&Entry, &mut ReadCtx) -> Option<T>,
) -> Option<Vec<T>> {
    match &entry.node {
        Node::List(items) => {
            let mut out = Vec::with_capacity(items.len());
            let mut ok = true;
            for item in items {
                if ctx.has_active_source_rules() && !ctx.check_source(item, SourceRule::Any) {
                    ok = false;
                    continue;
                }
                match read_elem(item, ctx) {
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

/// Helper shared by fixed-size array [`Value`] readers and `#[clic(from_str)]`
/// / `#[clic(parse = ...)]` adapters.
#[doc(hidden)]
pub fn read_array_with<T, const N: usize>(
    entry: &Entry,
    ctx: &mut ReadCtx,
    mut read_elem: impl FnMut(&Entry, &mut ReadCtx) -> Option<T>,
) -> Option<[T; N]> {
    match &entry.node {
        Node::List(items) if items.len() == N => {
            let mut out = Vec::with_capacity(N);
            let mut ok = true;
            for item in items {
                if ctx.has_active_source_rules() && !ctx.check_source(item, SourceRule::Any) {
                    ok = false;
                    continue;
                }
                match read_elem(item, ctx) {
                    Some(value) => out.push(value),
                    None => ok = false,
                }
            }
            if ok { out.try_into().ok() } else { None }
        }
        Node::List(items) => {
            ctx.error(
                entry,
                ErrorKind::Deserialize,
                format!("expected list of length {N}, found {}", items.len()),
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
                    "invalid type: {}, expected list of length {N}",
                    other.type_name()
                ),
            );
            None
        }
    }
}

impl<T: Value> Value for Vec<T> {
    const TYPE_SPEC: TypeSpec = TypeSpec::List(&T::TYPE_SPEC);
    const SCOPE_REMAPS: &'static [RemapSpec] = T::SCOPE_REMAPS;

    fn to_node(&self) -> Option<Node> {
        let origin = crate::tree::Origin::default_origin();
        let mut out = Vec::with_capacity(self.len());
        for item in self {
            out.push(Entry::new(item.to_node()?, origin.clone(), None));
        }
        Some(Node::List(out))
    }

    fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
        read_list_with(entry, ctx, T::read)
    }

    fn validate_into(&self, ctx: &mut ReadCtx) {
        for (i, item) in self.iter().enumerate() {
            ctx.push(i.to_string());
            item.validate_into(ctx);
            ctx.pop();
        }
    }
}

impl<T: Value + Ord> Value for BTreeSet<T> {
    const TYPE_SPEC: TypeSpec = TypeSpec::List(&T::TYPE_SPEC);
    const SCOPE_REMAPS: &'static [RemapSpec] = T::SCOPE_REMAPS;

    fn to_node(&self) -> Option<Node> {
        let origin = crate::tree::Origin::default_origin();
        let mut out = Vec::with_capacity(self.len());
        for item in self {
            out.push(Entry::new(item.to_node()?, origin.clone(), None));
        }
        Some(Node::List(out))
    }

    fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
        read_list_with(entry, ctx, T::read).map(|items| items.into_iter().collect())
    }

    fn validate_into(&self, ctx: &mut ReadCtx) {
        for (i, item) in self.iter().enumerate() {
            ctx.push(i.to_string());
            item.validate_into(ctx);
            ctx.pop();
        }
    }
}

impl<T: Value + Eq + Hash, S: BuildHasher + Default> Value for HashSet<T, S> {
    const TYPE_SPEC: TypeSpec = TypeSpec::List(&T::TYPE_SPEC);
    const SCOPE_REMAPS: &'static [RemapSpec] = T::SCOPE_REMAPS;

    fn to_node(&self) -> Option<Node> {
        let origin = crate::tree::Origin::default_origin();
        let mut out = Vec::with_capacity(self.len());
        for item in self {
            out.push(Entry::new(item.to_node()?, origin.clone(), None));
        }
        Some(Node::List(out))
    }

    fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
        read_list_with(entry, ctx, T::read).map(|items| items.into_iter().collect())
    }

    fn validate_into(&self, ctx: &mut ReadCtx) {
        for (i, item) in self.iter().enumerate() {
            ctx.push(i.to_string());
            item.validate_into(ctx);
            ctx.pop();
        }
    }
}

impl<T: Value, const N: usize> Value for [T; N] {
    const TYPE_SPEC: TypeSpec = TypeSpec::List(&T::TYPE_SPEC);
    const SCOPE_REMAPS: &'static [RemapSpec] = T::SCOPE_REMAPS;

    fn to_node(&self) -> Option<Node> {
        let origin = crate::tree::Origin::default_origin();
        let mut out = Vec::with_capacity(N);
        for item in self {
            out.push(Entry::new(item.to_node()?, origin.clone(), None));
        }
        Some(Node::List(out))
    }

    fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
        read_array_with(entry, ctx, T::read)
    }

    fn validate_into(&self, ctx: &mut ReadCtx) {
        for (i, item) in self.iter().enumerate() {
            ctx.push(i.to_string());
            item.validate_into(ctx);
            ctx.pop();
        }
    }
}

fn read_map_entries_with<K, V>(
    entry: &Entry,
    ctx: &mut ReadCtx,
    value_spec: &TypeSpec,
    mut read_val: impl FnMut(&Entry, &mut ReadCtx) -> Option<V>,
    mut insert: impl FnMut(K, V) -> bool,
) -> bool
where
    K: MapKey,
{
    match &entry.node {
        Node::Table(table) => {
            let mut ok = true;
            for (raw_key, item) in table {
                let path_seg = if ctx.in_secret() {
                    ctx.redacted().to_owned()
                } else {
                    raw_key.clone()
                };
                ctx.push(path_seg);
                let src_ok = if !ctx.has_active_source_rules() {
                    true
                } else if crate::schema::type_has_config_opt_in(value_spec) {
                    ctx.check_source_allow_config_container(item, SourceRule::Any)
                } else {
                    ctx.check_source(item, SourceRule::Any)
                };
                if !src_ok {
                    ok = false;
                    ctx.pop();
                    continue;
                }
                let parsed_key = match K::parse_key(raw_key) {
                    Ok(k) => Some(k),
                    Err(err) => {
                        let msg = if ctx.in_secret() {
                            format!("invalid map key, expected {}", K::KEY_NAME)
                        } else {
                            format!("invalid map key {raw_key:?}: {err}")
                        };
                        ctx.error(item, ErrorKind::Deserialize, msg);
                        ok = false;
                        None
                    }
                };
                let parsed_val = read_val(item, ctx);
                if parsed_val.is_none() {
                    ok = false;
                }
                if let (Some(k), Some(v)) = (parsed_key, parsed_val)
                    && !insert(k, v)
                {
                    let msg = if ctx.in_secret() {
                        "duplicate map key after parsing".to_owned()
                    } else {
                        format!("duplicate map key `{raw_key}` after parsing")
                    };
                    ctx.error(item, ErrorKind::Deserialize, msg);
                    ok = false;
                }
                ctx.pop();
            }
            ok
        }
        Node::Typed {
            value,
            parse_error: Some(err),
        } if value.starts_with('{') => {
            ctx.error(entry, ErrorKind::Syntax, err.clone());
            false
        }
        other => {
            ctx.error(
                entry,
                ErrorKind::Deserialize,
                format!("invalid type: {}, expected table", other.type_name()),
            );
            false
        }
    }
}

/// Helper shared by [`BTreeMap`] [`Value`] readers and `#[clic(from_str)]` /
/// `#[clic(parse = ...)]` adapters.
#[doc(hidden)]
pub fn read_btreemap_with<K: MapKey + Ord, V>(
    entry: &Entry,
    ctx: &mut ReadCtx,
    value_spec: &TypeSpec,
    read_val: impl FnMut(&Entry, &mut ReadCtx) -> Option<V>,
) -> Option<BTreeMap<K, V>> {
    let mut out = BTreeMap::new();
    let ok = read_map_entries_with(entry, ctx, value_spec, read_val, |k, v| {
        out.insert(k, v).is_none()
    });
    ok.then_some(out)
}

/// Helper shared by [`HashMap`] [`Value`] readers and `#[clic(from_str)]` /
/// `#[clic(parse = ...)]` adapters.
#[doc(hidden)]
pub fn read_hashmap_with<K: MapKey + Eq + Hash, V, S: BuildHasher + Default>(
    entry: &Entry,
    ctx: &mut ReadCtx,
    value_spec: &TypeSpec,
    read_val: impl FnMut(&Entry, &mut ReadCtx) -> Option<V>,
) -> Option<HashMap<K, V, S>> {
    let mut out = HashMap::default();
    let ok = read_map_entries_with(entry, ctx, value_spec, read_val, |k, v| {
        out.insert(k, v).is_none()
    });
    ok.then_some(out)
}

impl<K: MapKey + Ord, T: Value> Value for BTreeMap<K, T> {
    const TYPE_SPEC: TypeSpec = TypeSpec::Map(&T::TYPE_SPEC);
    const SCOPE_REMAPS: &'static [RemapSpec] = T::SCOPE_REMAPS;

    fn to_node(&self) -> Option<Node> {
        let origin = crate::tree::Origin::default_origin();
        let mut out = Table::new();
        for (k, v) in self {
            out.insert(
                k.format_key(),
                Entry::new(v.to_node()?, origin.clone(), None),
            );
        }
        Some(Node::Table(out))
    }

    fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
        read_btreemap_with(entry, ctx, &T::TYPE_SPEC, T::read)
    }

    fn validate_into(&self, ctx: &mut ReadCtx) {
        for (key, value) in self {
            let seg = if ctx.in_secret() {
                ctx.redacted().to_owned()
            } else {
                key.format_key()
            };
            ctx.push(seg);
            value.validate_into(ctx);
            ctx.pop();
        }
    }
}

impl<K: MapKey + Eq + Hash, T: Value, S: BuildHasher + Default> Value for HashMap<K, T, S> {
    const TYPE_SPEC: TypeSpec = TypeSpec::Map(&T::TYPE_SPEC);
    const SCOPE_REMAPS: &'static [RemapSpec] = T::SCOPE_REMAPS;

    fn to_node(&self) -> Option<Node> {
        let origin = crate::tree::Origin::default_origin();
        let mut out = Table::new();
        for (k, v) in self {
            out.insert(
                k.format_key(),
                Entry::new(v.to_node()?, origin.clone(), None),
            );
        }
        Some(Node::Table(out))
    }

    fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
        read_hashmap_with(entry, ctx, &T::TYPE_SPEC, T::read)
    }

    fn validate_into(&self, ctx: &mut ReadCtx) {
        let mut entries: Vec<(String, &T)> =
            self.iter().map(|(k, v)| (k.format_key(), v)).collect();
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        for (key, value) in entries {
            let seg = if ctx.in_secret() {
                ctx.redacted().to_owned()
            } else {
                key
            };
            ctx.push(seg);
            value.validate_into(ctx);
            ctx.pop();
        }
    }
}

impl<A: Value, B: Value> Value for (A, B) {
    const TYPE_SPEC: TypeSpec = TypeSpec::Tuple(&[A::TYPE_SPEC, B::TYPE_SPEC]);
    const SCOPE_REMAPS: &'static [RemapSpec] = if !A::SCOPE_REMAPS.is_empty() {
        A::SCOPE_REMAPS
    } else {
        B::SCOPE_REMAPS
    };

    fn to_node(&self) -> Option<Node> {
        let origin = crate::tree::Origin::default_origin();
        Some(Node::List(vec![
            Entry::new(self.0.to_node()?, origin.clone(), None),
            Entry::new(self.1.to_node()?, origin, None),
        ]))
    }

    fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
        let items = read_tuple_items(entry, 2, ctx)?;
        let a = if ctx.has_active_source_rules() && !ctx.check_source(&items[0], SourceRule::Any) {
            None
        } else {
            A::read(&items[0], ctx)
        };
        let b = if ctx.has_active_source_rules() && !ctx.check_source(&items[1], SourceRule::Any) {
            None
        } else {
            B::read(&items[1], ctx)
        };
        Some((a?, b?))
    }

    fn validate_into(&self, ctx: &mut ReadCtx) {
        ctx.push("0");
        self.0.validate_into(ctx);
        ctx.pop();
        ctx.push("1");
        self.1.validate_into(ctx);
        ctx.pop();
    }
}

impl<A: Value, B: Value, C: Value> Value for (A, B, C) {
    const TYPE_SPEC: TypeSpec = TypeSpec::Tuple(&[A::TYPE_SPEC, B::TYPE_SPEC, C::TYPE_SPEC]);
    const SCOPE_REMAPS: &'static [RemapSpec] = if !A::SCOPE_REMAPS.is_empty() {
        A::SCOPE_REMAPS
    } else if !B::SCOPE_REMAPS.is_empty() {
        B::SCOPE_REMAPS
    } else {
        C::SCOPE_REMAPS
    };

    fn to_node(&self) -> Option<Node> {
        let origin = crate::tree::Origin::default_origin();
        Some(Node::List(vec![
            Entry::new(self.0.to_node()?, origin.clone(), None),
            Entry::new(self.1.to_node()?, origin.clone(), None),
            Entry::new(self.2.to_node()?, origin, None),
        ]))
    }

    fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
        let items = read_tuple_items(entry, 3, ctx)?;
        let a = if ctx.has_active_source_rules() && !ctx.check_source(&items[0], SourceRule::Any) {
            None
        } else {
            A::read(&items[0], ctx)
        };
        let b = if ctx.has_active_source_rules() && !ctx.check_source(&items[1], SourceRule::Any) {
            None
        } else {
            B::read(&items[1], ctx)
        };
        let c = if ctx.has_active_source_rules() && !ctx.check_source(&items[2], SourceRule::Any) {
            None
        } else {
            C::read(&items[2], ctx)
        };
        Some((a?, b?, c?))
    }

    fn validate_into(&self, ctx: &mut ReadCtx) {
        ctx.push("0");
        self.0.validate_into(ctx);
        ctx.pop();
        ctx.push("1");
        self.1.validate_into(ctx);
        ctx.pop();
        ctx.push("2");
        self.2.validate_into(ctx);
        ctx.pop();
    }
}

macro_rules! impl_int_constraints {
    ($($ty:ty),* $(,)?) => {$(
        impl CheckConstraints for $ty {
            fn check_constraints(
                &self,
                entry: &Entry,
                constraints: &[Constraint],
                ctx: &mut ReadCtx,
            ) -> bool {
                ctx.check_int_constraints(entry, i128::from(*self), constraints)
            }
        }
    )*};
}

impl_int_constraints!(i8, i16, i32, i64, i128, u8, u16, u32, u64);

impl CheckConstraints for isize {
    fn check_constraints(
        &self,
        entry: &Entry,
        constraints: &[Constraint],
        ctx: &mut ReadCtx,
    ) -> bool {
        ctx.check_int_constraints(entry, *self as i128, constraints)
    }
}

impl CheckConstraints for usize {
    fn check_constraints(
        &self,
        entry: &Entry,
        constraints: &[Constraint],
        ctx: &mut ReadCtx,
    ) -> bool {
        ctx.check_int_constraints(entry, *self as i128, constraints)
    }
}

impl CheckConstraints for u128 {
    fn check_constraints(
        &self,
        entry: &Entry,
        constraints: &[Constraint],
        ctx: &mut ReadCtx,
    ) -> bool {
        let mut ok = true;
        for constraint in constraints {
            match *constraint {
                Constraint::MinI128(min) if min > 0 && *self < min as u128 => {
                    let msg = if ctx.in_secret() {
                        format!("value must be at least {min}")
                    } else {
                        format!("value {self} must be at least {min}")
                    };
                    ctx.error(entry, ErrorKind::Validation, msg);
                    ok = false;
                }
                Constraint::MaxI128(max) if max < 0 || *self > max as u128 => {
                    let msg = if ctx.in_secret() {
                        format!("value must be at most {max}")
                    } else {
                        format!("value {self} must be at most {max}")
                    };
                    ctx.error(entry, ErrorKind::Validation, msg);
                    ok = false;
                }
                Constraint::MinU128(min) if *self < min => {
                    let msg = if ctx.in_secret() {
                        format!("value must be at least {min}")
                    } else {
                        format!("value {self} must be at least {min}")
                    };
                    ctx.error(entry, ErrorKind::Validation, msg);
                    ok = false;
                }
                Constraint::MaxU128(max) if *self > max => {
                    let msg = if ctx.in_secret() {
                        format!("value must be at most {max}")
                    } else {
                        format!("value {self} must be at most {max}")
                    };
                    ctx.error(entry, ErrorKind::Validation, msg);
                    ok = false;
                }
                Constraint::GtI128(gt) if gt >= 0 && *self <= gt as u128 => {
                    let msg = if ctx.in_secret() {
                        format!("value must be greater than {gt}")
                    } else {
                        format!("value {self} must be greater than {gt}")
                    };
                    ctx.error(entry, ErrorKind::Validation, msg);
                    ok = false;
                }
                Constraint::LtI128(lt) if lt <= 0 || *self >= lt as u128 => {
                    let msg = if ctx.in_secret() {
                        format!("value must be less than {lt}")
                    } else {
                        format!("value {self} must be less than {lt}")
                    };
                    ctx.error(entry, ErrorKind::Validation, msg);
                    ok = false;
                }
                Constraint::GtU128(gt) if *self <= gt => {
                    let msg = if ctx.in_secret() {
                        format!("value must be greater than {gt}")
                    } else {
                        format!("value {self} must be greater than {gt}")
                    };
                    ctx.error(entry, ErrorKind::Validation, msg);
                    ok = false;
                }
                Constraint::LtU128(lt) if *self >= lt => {
                    let msg = if ctx.in_secret() {
                        format!("value must be less than {lt}")
                    } else {
                        format!("value {self} must be less than {lt}")
                    };
                    ctx.error(entry, ErrorKind::Validation, msg);
                    ok = false;
                }
                _ => {}
            }
        }
        ok
    }
}

macro_rules! impl_nonzero_constraints {
    ($($nz:ty),* $(,)?) => {$(
        impl CheckConstraints for $nz {
            fn check_constraints(
                &self,
                entry: &Entry,
                constraints: &[Constraint],
                ctx: &mut ReadCtx,
            ) -> bool {
                self.get().check_constraints(entry, constraints, ctx)
            }
        }
    )*};
}

impl_nonzero_constraints!(
    NonZeroI8,
    NonZeroI16,
    NonZeroI32,
    NonZeroI64,
    NonZeroI128,
    NonZeroIsize,
    NonZeroU8,
    NonZeroU16,
    NonZeroU32,
    NonZeroU64,
    NonZeroU128,
    NonZeroUsize,
);

impl CheckConstraints for f32 {
    fn check_constraints(
        &self,
        entry: &Entry,
        constraints: &[Constraint],
        ctx: &mut ReadCtx,
    ) -> bool {
        ctx.check_float_constraints(entry, f64::from(*self), constraints)
    }
}

impl CheckConstraints for f64 {
    fn check_constraints(
        &self,
        entry: &Entry,
        constraints: &[Constraint],
        ctx: &mut ReadCtx,
    ) -> bool {
        ctx.check_float_constraints(entry, *self, constraints)
    }
}

impl CheckConstraints for String {
    fn check_constraints(
        &self,
        entry: &Entry,
        constraints: &[Constraint],
        ctx: &mut ReadCtx,
    ) -> bool {
        ctx.check_len_constraints(entry, self.chars().count(), constraints)
    }
}

impl CheckConstraints for Cow<'static, str> {
    fn check_constraints(
        &self,
        entry: &Entry,
        constraints: &[Constraint],
        ctx: &mut ReadCtx,
    ) -> bool {
        ctx.check_len_constraints(entry, self.chars().count(), constraints)
    }
}

impl CheckConstraints for OsString {
    fn check_constraints(
        &self,
        entry: &Entry,
        constraints: &[Constraint],
        ctx: &mut ReadCtx,
    ) -> bool {
        let len = self.to_str().map_or(self.len(), |s| s.chars().count());
        ctx.check_len_constraints(entry, len, constraints)
    }
}

impl CheckConstraints for PathBuf {
    fn check_constraints(
        &self,
        entry: &Entry,
        constraints: &[Constraint],
        ctx: &mut ReadCtx,
    ) -> bool {
        ctx.check_len_constraints(entry, self.as_os_str().len(), constraints)
    }
}

impl CheckConstraints for Path {
    fn check_constraints(
        &self,
        entry: &Entry,
        constraints: &[Constraint],
        ctx: &mut ReadCtx,
    ) -> bool {
        ctx.check_len_constraints(entry, self.0.as_os_str().len(), constraints)
    }
}

impl CheckConstraints for Written {
    fn check_constraints(
        &self,
        entry: &Entry,
        constraints: &[Constraint],
        ctx: &mut ReadCtx,
    ) -> bool {
        ctx.check_len_constraints(entry, self.text.chars().count(), constraints)
    }
}

impl<T> CheckConstraints for Vec<T> {
    fn check_constraints(
        &self,
        entry: &Entry,
        constraints: &[Constraint],
        ctx: &mut ReadCtx,
    ) -> bool {
        ctx.check_len_constraints(entry, self.len(), constraints)
    }
}

impl<T> CheckConstraints for BTreeSet<T> {
    fn check_constraints(
        &self,
        entry: &Entry,
        constraints: &[Constraint],
        ctx: &mut ReadCtx,
    ) -> bool {
        ctx.check_len_constraints(entry, self.len(), constraints)
    }
}

impl<T, S> CheckConstraints for HashSet<T, S> {
    fn check_constraints(
        &self,
        entry: &Entry,
        constraints: &[Constraint],
        ctx: &mut ReadCtx,
    ) -> bool {
        ctx.check_len_constraints(entry, self.len(), constraints)
    }
}

impl<T, const N: usize> CheckConstraints for [T; N] {
    fn check_constraints(
        &self,
        entry: &Entry,
        constraints: &[Constraint],
        ctx: &mut ReadCtx,
    ) -> bool {
        ctx.check_len_constraints(entry, self.len(), constraints)
    }
}

impl<K, T> CheckConstraints for BTreeMap<K, T> {
    fn check_constraints(
        &self,
        entry: &Entry,
        constraints: &[Constraint],
        ctx: &mut ReadCtx,
    ) -> bool {
        ctx.check_len_constraints(entry, self.len(), constraints)
    }
}

impl<K, T, S> CheckConstraints for HashMap<K, T, S> {
    fn check_constraints(
        &self,
        entry: &Entry,
        constraints: &[Constraint],
        ctx: &mut ReadCtx,
    ) -> bool {
        ctx.check_len_constraints(entry, self.len(), constraints)
    }
}

impl<T: PartialEq> CheckUnique for Vec<T> {
    fn check_unique(&self, entry: &Entry, ctx: &mut ReadCtx) -> bool {
        check_slice_unique(self, entry, ctx)
    }
}

impl<T: PartialEq, const N: usize> CheckUnique for [T; N] {
    fn check_unique(&self, entry: &Entry, ctx: &mut ReadCtx) -> bool {
        check_slice_unique(self, entry, ctx)
    }
}

impl<T> CheckUnique for BTreeSet<T> {
    fn check_unique(&self, _entry: &Entry, _ctx: &mut ReadCtx) -> bool {
        true
    }
}

impl<T, S> CheckUnique for HashSet<T, S> {
    fn check_unique(&self, _entry: &Entry, _ctx: &mut ReadCtx) -> bool {
        true
    }
}

impl<T: CheckUnique> CheckUnique for Option<T> {
    fn check_unique(&self, entry: &Entry, ctx: &mut ReadCtx) -> bool {
        match self {
            Some(inner) => inner.check_unique(entry, ctx),
            None => true,
        }
    }
}

impl<T: CheckUnique> CheckUnique for Secret<T> {
    fn check_unique(&self, entry: &Entry, ctx: &mut ReadCtx) -> bool {
        ctx.with_secret(true, |c| self.expose().check_unique(entry, c))
    }
}

impl<T: CheckUnique> CheckUnique for Box<T> {
    fn check_unique(&self, entry: &Entry, ctx: &mut ReadCtx) -> bool {
        (**self).check_unique(entry, ctx)
    }
}

impl<T: CheckUnique> CheckUnique for Arc<T> {
    fn check_unique(&self, entry: &Entry, ctx: &mut ReadCtx) -> bool {
        (**self).check_unique(entry, ctx)
    }
}

impl<T: CheckConstraints> CheckConstraints for Option<T> {
    fn check_constraints(
        &self,
        entry: &Entry,
        constraints: &[Constraint],
        ctx: &mut ReadCtx,
    ) -> bool {
        match self {
            Some(inner) => inner.check_constraints(entry, constraints, ctx),
            None => true,
        }
    }
}

impl<T: CheckConstraints> CheckConstraints for Secret<T> {
    fn check_constraints(
        &self,
        entry: &Entry,
        constraints: &[Constraint],
        ctx: &mut ReadCtx,
    ) -> bool {
        self.expose().check_constraints(entry, constraints, ctx)
    }
}

impl<T: CheckConstraints> CheckConstraints for Box<T> {
    fn check_constraints(
        &self,
        entry: &Entry,
        constraints: &[Constraint],
        ctx: &mut ReadCtx,
    ) -> bool {
        (**self).check_constraints(entry, constraints, ctx)
    }
}

impl<T: CheckConstraints> CheckConstraints for Arc<T> {
    fn check_constraints(
        &self,
        entry: &Entry,
        constraints: &[Constraint],
        ctx: &mut ReadCtx,
    ) -> bool {
        (**self).check_constraints(entry, constraints, ctx)
    }
}

/// Validates that `entry` is a list of exact length `len` and returns its items.
#[doc(hidden)]
pub fn read_tuple_items<'a>(
    entry: &'a Entry,
    len: usize,
    ctx: &mut ReadCtx,
) -> Option<&'a [Entry]> {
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
