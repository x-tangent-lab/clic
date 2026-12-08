//! CLI argument remap pattern parsing, compile-time and runtime static capture
//! expansion, trie collision checking, CLI matching, and exclusive-path
//! enforcement.
//!
//! All remap validation and matching lives in this module so compile-time
//! `assert_valid_spec`, runtime `validate_command_spec`, the CLI parser, and
//! the help/completion renderers enforce the exact same rules.

use std::fmt::Write as _;

use crate::error::{Error, ErrorKind, Issue};
use crate::schema::{
    CommandSpec, FieldSpec, MAX_REMAP_CAPTURES, MAX_REMAP_SEGS, MetaConfig, OverrideSyntax,
    RemapSegment, RemapSpec, SubcommandSpec, TypeSpec, has_builtin_negated, str_eq,
    str_eq_no_prefix,
};
use crate::tree::{SourceKind, format_path, parse_key_path};

/// One segment of a statically expanded remap alias or canonical path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExpandedSeg {
    /// Fixed static segment (CLI flag/key name).
    Literal(&'static str),
    /// Dynamic `BTreeMap` key placeholder (`1`-based capture index plus the
    /// enclosing map field name for `--help` placeholders).
    Dynamic { capture: u8, hint: &'static str },
}

/// Schema node reached at the end of a remap's canonical `from` path.
#[derive(Debug, Clone, Copy)]
pub enum TargetCursor {
    Scope {
        fields: &'static [FieldSpec],
        subcommands: &'static [SubcommandSpec],
    },
    Type(&'static TypeSpec),
}

impl TargetCursor {
    /// Whether this target is a boolean leaf (`bool` / `Option<bool>` / `Secret<bool>`).
    pub const fn is_bool(&self) -> bool {
        match self {
            Self::Type(ty) => ty.is_bool(),
            Self::Scope { .. } => false,
        }
    }

    /// Whether this target is a container that accepts additional dotted child
    /// segments (`Struct`, `Map`, `Subcommand` scope, or payload `Enum`).
    pub const fn is_container(&self) -> bool {
        match self {
            Self::Scope { .. } => true,
            Self::Type(ty) => match ty.unwrap_wrappers() {
                TypeSpec::Struct(_) | TypeSpec::Map(_) => true,
                TypeSpec::Enum(variants) => {
                    let mut i = 0;
                    while i < variants.len() {
                        if variants[i].payload.is_some() {
                            return true;
                        }
                        i += 1;
                    }
                    false
                }
                _ => false,
            },
        }
    }

    /// Returns the target [`TypeSpec`] when pointing at a typed field or value.
    pub const fn type_spec(&self) -> Option<&'static TypeSpec> {
        match self {
            Self::Type(ty) => Some(ty),
            Self::Scope { .. } => None,
        }
    }
}

/// Fixed-capacity expanded remap rule usable in `const fn` compile-time checks
/// and converted into runtime [`ExpandedRemap`] descriptors without duplicating
/// expansion logic.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ConstExpanded {
    pub alias: [ExpandedSeg; MAX_REMAP_SEGS],
    pub alias_len: usize,
    pub canonical: [ExpandedSeg; MAX_REMAP_SEGS],
    pub canonical_len: usize,
    pub cursor: TargetCursor,
    pub leaf_field: Option<&'static FieldSpec>,
    pub short: Option<char>,
    pub exclusive: bool,
    pub is_secret: bool,
    pub allow_cli: bool,
}

impl ConstExpanded {
    const DUMMY_SEG: ExpandedSeg = ExpandedSeg::Literal("");

    pub const fn alias_slice(&self) -> &[ExpandedSeg] {
        self.alias.split_at(self.alias_len).0
    }

    pub const fn canonical_slice(&self) -> &[ExpandedSeg] {
        self.canonical.split_at(self.canonical_len).0
    }
}

/// Runtime expanded remap rule shared by schema validation, CLI parsing,
/// `--help`, and shell completions.
#[derive(Debug, Clone)]
pub struct ExpandedRemap {
    pub alias: Vec<ExpandedSeg>,
    pub canonical: Vec<ExpandedSeg>,
    pub cursor: TargetCursor,
    pub leaf_field: Option<&'static FieldSpec>,
    pub short: Option<char>,
    pub exclusive: bool,
    pub is_secret: bool,
    pub allow_cli: bool,
}

impl ExpandedRemap {
    fn from_const(c: &ConstExpanded) -> Self {
        Self {
            alias: c.alias_slice().to_vec(),
            canonical: c.canonical_slice().to_vec(),
            cursor: c.cursor,
            leaf_field: c.leaf_field,
            short: c.short,
            exclusive: c.exclusive,
            is_secret: c.is_secret,
            allow_cli: c.allow_cli,
        }
    }

    /// Formats `self.alias` for user-facing diagnostics and `--help` (such as
    /// `"to"`, `"web.to"`, `"f.<forwards>"`, `"other.to.<forwards>"`).
    pub fn format_alias(&self) -> String {
        format_expanded_segs(&self.alias)
    }

    /// Formats `self.canonical` for diagnostics and `--help`.
    pub fn format_canonical(&self) -> String {
        format_expanded_segs(&self.canonical)
    }

    /// Whether this remap is a concrete single-segment flag (such as `--to`).
    pub fn single_literal(&self) -> Option<&'static str> {
        if self.alias.len() == 1
            && let ExpandedSeg::Literal(lit) = self.alias[0]
        {
            Some(lit)
        } else {
            None
        }
    }
}

/// Formats a slice of [`ExpandedSeg`] as a readable dotted pattern.
pub fn format_expanded_segs(segs: &[ExpandedSeg]) -> String {
    let mut out = String::new();
    for (i, seg) in segs.iter().enumerate() {
        if i > 0 {
            out.push('.');
        }
        match seg {
            ExpandedSeg::Literal(s) => out.push_str(&format_path([*s])),
            ExpandedSeg::Dynamic { hint, .. } => {
                let _ = write!(out, "<{hint}>");
            }
        }
    }
    out
}

/// Parses a remap pattern string (such as `"forwards.{1}.{2}"`, `"f.*"`, or
/// `"serve.forwards.web.to"`) into owned segments for `clic-ffi`.
///
/// Validates syntax, capture indices (`1..=8`), and prevents mixing `*` with
/// numbered `{n}` captures inside a single pattern.
pub fn parse_remap_pattern_owned(
    raw: &str,
    label: &str,
) -> Result<(Vec<OwnedRemapSeg>, bool), Error> {
    if raw.is_empty() {
        return Err(Error::from_issue(Issue::new(
            ErrorKind::Usage,
            format!("remap `{label}` must not be empty"),
        )));
    }
    let mut segs = Vec::new();
    let mut used_star = false;
    let mut used_numbered = false;
    let mut star_idx: u8 = 0;

    let mut rest = raw;
    loop {
        if rest.is_empty() {
            return Err(Error::from_issue(Issue::new(
                ErrorKind::Usage,
                format!("remap `{label}` contains an empty path segment in `{raw}`"),
            )));
        }
        let (seg_str, quoted, after) = if rest.starts_with('"') || rest.starts_with('\'') {
            let end_idx = find_quoted_end(rest).ok_or_else(|| {
                Error::from_issue(Issue::new(
                    ErrorKind::Usage,
                    format!("unterminated quote in remap `{label}`: `{raw}`"),
                ))
            })?;
            let Some((mut parsed, trailing)) = parse_key_path(&rest[..end_idx]) else {
                return Err(Error::from_issue(Issue::new(
                    ErrorKind::Usage,
                    format!("invalid quoted segment in remap `{label}`: `{raw}`"),
                )));
            };
            if parsed.len() != 1 || !trailing.is_empty() {
                return Err(Error::from_issue(Issue::new(
                    ErrorKind::Usage,
                    format!("invalid quoted segment in remap `{label}`: `{raw}`"),
                )));
            }
            (parsed.remove(0), true, &rest[end_idx..])
        } else {
            let end = rest.find('.').unwrap_or(rest.len());
            (rest[..end].to_owned(), false, &rest[end..])
        };

        if seg_str.is_empty() {
            return Err(Error::from_issue(Issue::new(
                ErrorKind::Usage,
                format!("remap `{label}` contains an empty path segment in `{raw}`"),
            )));
        }

        if !quoted {
            if seg_str == "*" {
                if used_numbered {
                    return Err(Error::from_issue(Issue::new(
                        ErrorKind::Usage,
                        format!("remap `{label}` cannot mix `*` and `{{n}}` captures"),
                    )));
                }
                used_star = true;
                star_idx = star_idx.saturating_add(1);
                if usize::from(star_idx) > MAX_REMAP_CAPTURES {
                    return Err(Error::from_issue(Issue::new(
                        ErrorKind::Usage,
                        format!("remap `{label}` supports at most {MAX_REMAP_CAPTURES} captures"),
                    )));
                }
                segs.push(OwnedRemapSeg::Capture(star_idx));
            } else if seg_str.starts_with('{') && seg_str.ends_with('}') {
                if used_star {
                    return Err(Error::from_issue(Issue::new(
                        ErrorKind::Usage,
                        format!("remap `{label}` cannot mix `*` and `{{n}}` captures"),
                    )));
                }
                let inner = &seg_str[1..seg_str.len() - 1];
                let idx: u8 = inner.parse().map_err(|_| {
                    Error::from_issue(Issue::new(
                        ErrorKind::Usage,
                        format!(
                            "invalid capture `{seg_str}` in remap `{label}` (expected `{{1}}`..=`{{{MAX_REMAP_CAPTURES}}}`)"
                        ),
                    ))
                })?;
                if idx == 0 || usize::from(idx) > MAX_REMAP_CAPTURES {
                    return Err(Error::from_issue(Issue::new(
                        ErrorKind::Usage,
                        format!(
                            "capture `{{{idx}}}` in remap `{label}` out of range (expected `1..={MAX_REMAP_CAPTURES}`)"
                        ),
                    )));
                }
                used_numbered = true;
                segs.push(OwnedRemapSeg::Capture(idx));
            } else {
                if seg_str.contains('{') || seg_str.contains('}') || seg_str.contains('*') {
                    return Err(Error::from_issue(Issue::new(
                        ErrorKind::Usage,
                        format!(
                            "capture placeholders in remap `{label}` must occupy a whole segment (`*` or `{{1}}`), found `{seg_str}`"
                        ),
                    )));
                }
                if seg_str.starts_with('-')
                    || seg_str.contains('=')
                    || seg_str.chars().any(char::is_whitespace)
                {
                    return Err(Error::from_issue(Issue::new(
                        ErrorKind::Usage,
                        format!(
                            "remap `{label}` segment `{seg_str}` must not start with `-` or contain `=` or whitespace"
                        ),
                    )));
                }
                segs.push(OwnedRemapSeg::Literal(seg_str));
            }
        } else {
            if seg_str.starts_with('-')
                || seg_str.contains('=')
                || seg_str.chars().any(char::is_whitespace)
            {
                return Err(Error::from_issue(Issue::new(
                    ErrorKind::Usage,
                    format!(
                        "remap `{label}` segment `{seg_str}` must not start with `-` or contain `=` or whitespace"
                    ),
                )));
            }
            segs.push(OwnedRemapSeg::Literal(seg_str));
        }

        if segs.len() > MAX_REMAP_SEGS {
            return Err(Error::from_issue(Issue::new(
                ErrorKind::Usage,
                format!("remap `{label}` exceeds maximum depth of {MAX_REMAP_SEGS} segments"),
            )));
        }

        match after.strip_prefix('.') {
            Some(more) => rest = more,
            None if after.is_empty() => break,
            None => {
                return Err(Error::from_issue(Issue::new(
                    ErrorKind::Usage,
                    format!("unexpected characters `{after}` in remap `{label}`: `{raw}`"),
                )));
            }
        }
    }

    Ok((segs, used_star))
}

/// Owned counterpart of [`RemapSegment`] produced by [`parse_remap_pattern_owned`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OwnedRemapSeg {
    Literal(String),
    Capture(u8),
}

fn find_quoted_end(input: &str) -> Option<usize> {
    let mut chars = input.char_indices();
    let (_, quote) = chars.next()?;
    let mut escaped = false;
    for (idx, ch) in chars {
        if quote == '"' && escaped {
            escaped = false;
            continue;
        }
        if quote == '"' && ch == '\\' {
            escaped = true;
            continue;
        }
        if ch == quote {
            return Some(idx + ch.len_utf8());
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Scope chain types for compile-time & runtime validation
// ---------------------------------------------------------------------------

/// Linked list of enclosing command/subcommand scopes (root outermost), usable
/// in `const fn` without allocation.
pub(crate) enum ScopeChain<'a> {
    Empty,
    Cons {
        fields: &'static [FieldSpec],
        subcommands: &'static [SubcommandSpec],
        remaps: &'static [RemapSpec],
        no_cli: bool,
        /// Depth from root (`0` for root, `1` for top-level subcommand, etc.).
        depth: usize,
        parent: &'a ScopeChain<'a>,
    },
}

/// Fixed-capacity canonical path from root (`["serve", "forwards", "web", "to"]`).
#[derive(Clone, Copy)]
pub(crate) struct CanonPath {
    pub(crate) segs: [&'static str; MAX_REMAP_SEGS],
    pub(crate) len: usize,
}

impl CanonPath {
    pub(crate) const EMPTY: Self = Self {
        segs: [""; MAX_REMAP_SEGS],
        len: 0,
    };

    pub(crate) const fn push(&self, seg: &'static str) -> Self {
        let mut next = *self;
        if next.len < MAX_REMAP_SEGS {
            next.segs[next.len] = seg;
            next.len += 1;
        }
        next
    }

    pub(crate) const fn slice(&self) -> &[&'static str] {
        self.segs.split_at(self.len).0
    }
}

/// Capture binding recorded while walking `remap.from` against the schema.
#[derive(Clone, Copy)]
enum CaptureBind {
    Unset,
    Static { cli: &'static str },
    Dynamic { hint: &'static str },
}

#[derive(Clone, Copy)]
struct CaptureTable {
    slots: [CaptureBind; MAX_REMAP_CAPTURES],
}

impl CaptureTable {
    const EMPTY: Self = Self {
        slots: [CaptureBind::Unset; MAX_REMAP_CAPTURES],
    };

    const fn get(&self, idx_1based: u8) -> CaptureBind {
        self.slots[(idx_1based as usize) - 1]
    }

    const fn set(&self, idx_1based: u8, bind: CaptureBind) -> Self {
        let mut next = *self;
        next.slots[(idx_1based as usize) - 1] = bind;
        next
    }
}

// ---------------------------------------------------------------------------
// Shared `const` string / segment helpers
// ---------------------------------------------------------------------------

/// Case-exact equality treating `_` and `-` as interchangeable so schema keys
/// (`read_timeout`) and CLI segments (`read-timeout`) never silently collide.
pub(crate) const fn cli_seg_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    let mut i = 0;
    while i < ab.len() {
        let x = ab[i];
        let y = bb[i];
        let same = x == y || (x == b'_' && y == b'-') || (x == b'-' && y == b'_');
        if !same {
            return false;
        }
        i += 1;
    }
    true
}

/// Checks whether canonical path `canon` (relative to root) is covered by any
/// `exclusive` remap in `remaps` declared at depth `scope_depth` from root.
pub(crate) const fn remaps_exclude_canon(
    remaps: &[RemapSpec],
    scope_depth: usize,
    canon: &[&str],
) -> bool {
    if canon.len() <= scope_depth {
        return false;
    }
    let rel = canon.split_at(scope_depth).1;
    let mut i = 0;
    while i < remaps.len() {
        let r = &remaps[i];
        if r.exclusive && remap_from_matches_canon(r.from, rel) {
            return true;
        }
        i += 1;
    }
    false
}

/// Whether `from` pattern matches `rel` exactly or as a prefix.
const fn remap_from_matches_canon(from: &[RemapSegment], rel: &[&str]) -> bool {
    if from.is_empty() || rel.len() < from.len() {
        return false;
    }
    let mut i = 0;
    while i < from.len() {
        match from[i] {
            RemapSegment::Literal(lit) => {
                if !cli_seg_eq(lit, rel[i]) {
                    return false;
                }
            }
            RemapSegment::Capture(_) => {}
        }
        i += 1;
    }
    true
}

/// Checks whether canonical path `canon` (rooted at root) is excluded by any
/// `exclusive` remap in the active `ScopeChain` or in `current_remaps` at
/// `current_depth`.
pub(crate) const fn is_canon_excluded(
    chain: &ScopeChain<'_>,
    current_remaps: &[RemapSpec],
    current_depth: usize,
    canon: &[&str],
) -> bool {
    if remaps_exclude_canon(current_remaps, current_depth, canon) {
        return true;
    }
    let mut cur = chain;
    while let ScopeChain::Cons {
        remaps,
        depth,
        parent,
        ..
    } = cur
    {
        if remaps_exclude_canon(remaps, *depth, canon) {
            return true;
        }
        cur = parent;
    }
    false
}

// ---------------------------------------------------------------------------
// Unified `const fn` remap syntax, expansion steps, and trie collision engine
// ---------------------------------------------------------------------------

/// Context passed through remap validation checks at both compile time and
/// runtime.
#[derive(Clone, Copy)]
pub(crate) struct ConstCheckCtx<'a> {
    pub fields: &'static [FieldSpec],
    pub subcommands: &'static [SubcommandSpec],
    pub remaps: &'static [RemapSpec],
    pub no_cli: bool,
    pub depth: usize,
    pub scope_canon: CanonPath,
    pub parents: &'a ScopeChain<'a>,
    pub meta: &'a MetaConfig,
    pub has_version: bool,
    pub has_discover: bool,
    pub overrides: OverrideSyntax,
}

/// Result of advancing one segment along `remap.from`.
#[derive(Clone, Copy)]
struct StepOut {
    next_cursor: TargetCursor,
    canon_seg: ExpandedSeg,
    leaf_field: Option<&'static FieldSpec>,
    replace_leaf_field: bool,
    is_secret: bool,
    allow_cli: bool,
}

/// Validates remap syntax, capture bijection (`1..=N`), `short` legality, and
/// non-identity. Shared by compile-time and runtime validation.
const fn check_remap_syntax(remap: &RemapSpec) -> Result<(), &'static str> {
    if remap.from.is_empty() || remap.to.is_empty() {
        return Err("clic: remap `from` and `to` paths must not be empty");
    }
    if remap.from.len() > MAX_REMAP_SEGS || remap.to.len() > MAX_REMAP_SEGS {
        return Err("clic: remap path exceeds maximum supported depth");
    }
    let mut from_counts = [0u8; MAX_REMAP_CAPTURES];
    let mut to_counts = [0u8; MAX_REMAP_CAPTURES];
    let mut max_cap = 0usize;

    if let Err(err) = count_pattern_captures(
        remap.from,
        &mut from_counts,
        &mut max_cap,
        "clic: remap `from` segment must not be empty",
    ) {
        return Err(err);
    }
    if let Err(err) = count_pattern_captures(
        remap.to,
        &mut to_counts,
        &mut max_cap,
        "clic: remap `to` segment must not be empty",
    ) {
        return Err(err);
    }

    let mut c = 0;
    while c < max_cap {
        if from_counts[c] != 1 || to_counts[c] != 1 {
            return Err(
                "clic: remap captures must be a 1-to-1 bijection between `from` and `to` (contiguous 1..=N)",
            );
        }
        c += 1;
    }

    if remap.short.is_some() {
        if max_cap != 0 || remap.to.len() != 1 {
            return Err(
                "clic: remap `short` flag is only supported on concrete single-segment remaps",
            );
        }
        if !matches!(remap.to[0], RemapSegment::Literal(_)) {
            return Err("clic: remap `short` flag requires a literal single-segment alias");
        }
    }

    // Reject identity remaps (`a.b => a.b`).
    if remap.from.len() == remap.to.len() {
        let mut all_same = true;
        let mut k = 0;
        while k < remap.from.len() {
            let same = match (remap.from[k], remap.to[k]) {
                (RemapSegment::Literal(a), RemapSegment::Literal(b)) => cli_seg_eq(a, b),
                (RemapSegment::Capture(a), RemapSegment::Capture(b)) => a == b,
                _ => false,
            };
            if !same {
                all_same = false;
                break;
            }
            k += 1;
        }
        if all_same {
            return Err("clic: remap `from` and `to` must not be identical");
        }
    }

    Ok(())
}

const fn count_pattern_captures(
    segs: &[RemapSegment],
    counts: &mut [u8; MAX_REMAP_CAPTURES],
    max_cap: &mut usize,
    empty_err: &'static str,
) -> Result<(), &'static str> {
    let mut i = 0;
    while i < segs.len() {
        match segs[i] {
            RemapSegment::Literal(s) => {
                if s.is_empty() {
                    return Err(empty_err);
                }
            }
            RemapSegment::Capture(n) => {
                if n == 0 || (n as usize) > MAX_REMAP_CAPTURES {
                    return Err("clic: remap capture index out of range (expected 1..=8)");
                }
                counts[(n as usize) - 1] += 1;
                if (n as usize) > *max_cap {
                    *max_cap = n as usize;
                }
            }
        }
        i += 1;
    }
    Ok(())
}

/// Validates and advances one literal segment along `remap.from`.
const fn step_literal(
    cursor: TargetCursor,
    seg: &'static str,
    is_last: bool,
) -> Result<StepOut, &'static str> {
    match cursor {
        TargetCursor::Scope {
            fields,
            subcommands,
        } => {
            if let Some(f) = const_find_field(fields, seg) {
                return step_field_literal(f);
            }
            if let Some(sub) = const_find_subcommand(subcommands, seg) {
                return Ok(StepOut {
                    next_cursor: TargetCursor::Scope {
                        fields: sub.fields,
                        subcommands: sub.subcommands,
                    },
                    canon_seg: ExpandedSeg::Literal(sub.config_key),
                    leaf_field: None,
                    replace_leaf_field: true,
                    is_secret: false,
                    allow_cli: false,
                });
            }
            Err("clic: remap `from` references an unknown field or subcommand")
        }
        TargetCursor::Type(ty) => match ty.unwrap_wrappers() {
            TypeSpec::Struct(fields) => match const_find_field(fields, seg) {
                Some(f) => step_field_literal(f),
                None => Err("clic: remap `from` references an unknown nested struct field"),
            },
            TypeSpec::Map(inner) => Ok(StepOut {
                next_cursor: TargetCursor::Type(inner),
                canon_seg: ExpandedSeg::Literal(seg),
                leaf_field: None,
                replace_leaf_field: false,
                is_secret: inner.is_secret(),
                allow_cli: false,
            }),
            TypeSpec::Enum(variants) => {
                let Some(v) = const_find_variant(variants, seg) else {
                    return Err("clic: remap `from` references an unknown enum variant");
                };
                match v.payload {
                    Some(payload) => Ok(StepOut {
                        next_cursor: TargetCursor::Type(payload),
                        canon_seg: ExpandedSeg::Literal(v.name),
                        leaf_field: None,
                        replace_leaf_field: false,
                        is_secret: payload.is_secret(),
                        allow_cli: false,
                    }),
                    None if is_last => Ok(StepOut {
                        next_cursor: TargetCursor::Type(ty),
                        canon_seg: ExpandedSeg::Literal(v.name),
                        leaf_field: None,
                        replace_leaf_field: false,
                        is_secret: false,
                        allow_cli: false,
                    }),
                    None => Err("clic: remap `from` cannot descend into a unit enum variant"),
                }
            }
            _ => Err("clic: remap `from` cannot descend into a scalar or list field"),
        },
    }
}

const fn step_field_literal(f: &'static FieldSpec) -> Result<StepOut, &'static str> {
    if f.positional {
        return Err("clic: cannot remap a positional argument");
    }
    if !f.source.allows(SourceKind::Cli) {
        return Err(
            "clic: cannot remap a field explicitly disabled on CLI (`no_cli` / `config_only` / `env_only`)",
        );
    }
    Ok(StepOut {
        next_cursor: TargetCursor::Type(&f.type_spec),
        canon_seg: ExpandedSeg::Literal(f.name),
        leaf_field: Some(f),
        replace_leaf_field: true,
        is_secret: f.secret || f.type_spec.is_secret(),
        allow_cli: f.allow_cli,
    })
}

/// Validates that `cursor` supports a capture placeholder and returns the
/// number of candidate branches to inspect via [`step_capture_branch`].
const fn capture_branch_count(cursor: TargetCursor) -> Result<usize, &'static str> {
    match cursor {
        TargetCursor::Scope {
            fields,
            subcommands,
        } => Ok(fields.len() + subcommands.len()),
        TargetCursor::Type(ty) => match ty.unwrap_wrappers() {
            TypeSpec::Map(_) => Ok(1),
            TypeSpec::Struct(fields) => Ok(fields.len()),
            TypeSpec::Enum(variants) => Ok(variants.len()),
            _ => Err(
                "clic: remap capture placeholder can only match a `BTreeMap`, nested struct, subcommand, or enum",
            ),
        },
    }
}

/// Computes branch `idx` (`0..capture_branch_count(cursor)`) of a capture
/// segment, returning `None` when that candidate is skipped (positional,
/// CLI-disabled, or incompatible with `next_seg`).
const fn step_capture_branch(
    cursor: TargetCursor,
    idx: usize,
    cap_idx: u8,
    next_seg: Option<RemapSegment>,
    leaf_field: Option<&'static FieldSpec>,
) -> Option<(StepOut, CaptureBind)> {
    match cursor {
        TargetCursor::Scope {
            fields,
            subcommands,
        } => {
            if idx < fields.len() {
                step_field_capture(&fields[idx], next_seg)
            } else {
                let Some(next) = next_seg else {
                    return None;
                };
                let sub = &subcommands[idx - fields.len()];
                let next_cursor = TargetCursor::Scope {
                    fields: sub.fields,
                    subcommands: sub.subcommands,
                };
                if !const_cursor_accepts_more(next_cursor, next) {
                    return None;
                }
                Some((
                    StepOut {
                        next_cursor,
                        canon_seg: ExpandedSeg::Literal(sub.config_key),
                        leaf_field: None,
                        replace_leaf_field: true,
                        is_secret: false,
                        allow_cli: false,
                    },
                    CaptureBind::Static { cli: sub.name },
                ))
            }
        }
        TargetCursor::Type(ty) => match ty.unwrap_wrappers() {
            TypeSpec::Map(inner) => {
                let hint = match leaf_field {
                    Some(f) => f.name,
                    None => "key",
                };
                Some((
                    StepOut {
                        next_cursor: TargetCursor::Type(inner),
                        canon_seg: ExpandedSeg::Dynamic {
                            capture: cap_idx,
                            hint,
                        },
                        leaf_field: None,
                        replace_leaf_field: false,
                        is_secret: inner.is_secret(),
                        allow_cli: false,
                    },
                    CaptureBind::Dynamic { hint },
                ))
            }
            TypeSpec::Struct(fields) => step_field_capture(&fields[idx], next_seg),
            TypeSpec::Enum(variants) => {
                let v = &variants[idx];
                let bind = CaptureBind::Static { cli: v.name };
                if let Some(payload) = v.payload {
                    if let Some(next) = next_seg
                        && !const_cursor_accepts_more(TargetCursor::Type(payload), next)
                    {
                        return None;
                    }
                    Some((
                        StepOut {
                            next_cursor: TargetCursor::Type(payload),
                            canon_seg: ExpandedSeg::Literal(v.name),
                            leaf_field: None,
                            replace_leaf_field: false,
                            is_secret: payload.is_secret(),
                            allow_cli: false,
                        },
                        bind,
                    ))
                } else if next_seg.is_none() {
                    Some((
                        StepOut {
                            next_cursor: TargetCursor::Type(ty),
                            canon_seg: ExpandedSeg::Literal(v.name),
                            leaf_field: None,
                            replace_leaf_field: false,
                            is_secret: false,
                            allow_cli: false,
                        },
                        bind,
                    ))
                } else {
                    None
                }
            }
            _ => None,
        },
    }
}

const fn step_field_capture(
    f: &'static FieldSpec,
    next_seg: Option<RemapSegment>,
) -> Option<(StepOut, CaptureBind)> {
    if f.positional || !f.exposes_on_cli_in(false) {
        return None;
    }
    let next_cursor = TargetCursor::Type(&f.type_spec);
    if let Some(next) = next_seg
        && !const_cursor_accepts_more(next_cursor, next)
    {
        return None;
    }
    Some((
        StepOut {
            next_cursor,
            canon_seg: ExpandedSeg::Literal(f.name),
            leaf_field: Some(f),
            replace_leaf_field: true,
            is_secret: f.secret || f.type_spec.is_secret(),
            allow_cli: f.allow_cli,
        },
        CaptureBind::Static { cli: f.long },
    ))
}

const fn const_cursor_accepts_more(cursor: TargetCursor, next: RemapSegment) -> bool {
    match next {
        RemapSegment::Literal(seg) => match cursor {
            TargetCursor::Scope {
                fields,
                subcommands,
            } => {
                const_find_field(fields, seg).is_some()
                    || const_find_subcommand(subcommands, seg).is_some()
            }
            TargetCursor::Type(ty) => match ty.unwrap_wrappers() {
                TypeSpec::Struct(fields) => const_find_field(fields, seg).is_some(),
                TypeSpec::Map(_) => true,
                TypeSpec::Enum(variants) => const_find_variant(variants, seg).is_some(),
                _ => false,
            },
        },
        RemapSegment::Capture(_) => match cursor {
            TargetCursor::Scope {
                fields,
                subcommands,
            } => !fields.is_empty() || !subcommands.is_empty(),
            TargetCursor::Type(ty) => matches!(
                ty.unwrap_wrappers(),
                TypeSpec::Map(_) | TypeSpec::Struct(_) | TypeSpec::Enum(_)
            ),
        },
    }
}

/// Mutable traversal state carried across depth-first remap expansion steps.
#[derive(Clone, Copy)]
struct WalkState {
    step: usize,
    cursor: TargetCursor,
    captures: CaptureTable,
    canon: [ExpandedSeg; MAX_REMAP_SEGS],
    canon_len: usize,
    leaf_field: Option<&'static FieldSpec>,
    is_secret: bool,
    allow_cli: bool,
}

impl WalkState {
    const fn start(cursor: TargetCursor) -> Self {
        Self {
            step: 0,
            cursor,
            captures: CaptureTable::EMPTY,
            canon: [ConstExpanded::DUMMY_SEG; MAX_REMAP_SEGS],
            canon_len: 0,
            leaf_field: None,
            is_secret: false,
            allow_cli: false,
        }
    }

    const fn advance(self, out: StepOut, capture: Option<(u8, CaptureBind)>) -> Self {
        let mut canon = self.canon;
        canon[self.canon_len] = out.canon_seg;
        let captures = match capture {
            Some((idx, bind)) => self.captures.set(idx, bind),
            None => self.captures,
        };
        Self {
            step: self.step + 1,
            cursor: out.next_cursor,
            captures,
            canon,
            canon_len: self.canon_len + 1,
            leaf_field: if out.replace_leaf_field {
                out.leaf_field
            } else {
                self.leaf_field
            },
            is_secret: self.is_secret || out.is_secret,
            allow_cli: self.allow_cli || out.allow_cli,
        }
    }

    const fn build_expanded(self, remap: &RemapSpec) -> ConstExpanded {
        let mut alias = [ConstExpanded::DUMMY_SEG; MAX_REMAP_SEGS];
        let mut i = 0;
        while i < remap.to.len() {
            alias[i] = match remap.to[i] {
                RemapSegment::Literal(s) => ExpandedSeg::Literal(s),
                RemapSegment::Capture(n) => match self.captures.get(n) {
                    CaptureBind::Static { cli } => ExpandedSeg::Literal(cli),
                    CaptureBind::Dynamic { hint } => ExpandedSeg::Dynamic { capture: n, hint },
                    CaptureBind::Unset => panic!("clic: unbound capture in remap `to`"),
                },
            };
            i += 1;
        }
        ConstExpanded {
            alias,
            alias_len: remap.to.len(),
            canonical: self.canon,
            canonical_len: self.canon_len,
            cursor: self.cursor,
            leaf_field: self.leaf_field,
            short: remap.short,
            exclusive: remap.exclusive,
            is_secret: self.is_secret,
            allow_cli: self.allow_cli,
        }
    }
}

/// Checks leading-literal rule, short-on-container legality, and built-in
/// meta-flag collisions for one expanded remap.
const fn check_expanded_header(
    ctx: &ConstCheckCtx<'_>,
    exp: &ConstExpanded,
) -> Option<&'static str> {
    let alias = exp.alias_slice();
    let root_seg = match alias[0] {
        ExpandedSeg::Literal(s) => s,
        ExpandedSeg::Dynamic { .. } => {
            return Some(
                "clic: remap alias cannot start with a dynamic BTreeMap capture; \
                 use a static prefix (such as `f.*`) or place a static segment first (such as `{2}.{1}`)",
            );
        }
    };

    if exp.short.is_some() && exp.cursor.is_container() {
        return Some("clic: remap `short` flag is only allowed when targeting a leaf value");
    }

    if ctx.overrides.accepts_flags() {
        if ctx
            .meta
            .has_builtin_long(ctx.has_version, ctx.has_discover, root_seg)
        {
            return Some("clic: remap alias collides with a built-in meta-flag");
        }
        if alias.len() == 1
            && exp.cursor.is_bool()
            && has_builtin_negated(ctx.meta, ctx.has_version, ctx.has_discover, root_seg)
        {
            return Some(
                "clic: boolean remap's `--no-<flag>` negation collides with a built-in flag",
            );
        }
        if let Some(ch) = exp.short
            && ctx.meta.has_builtin_short(ctx.has_version, ch)
        {
            return Some("clic: remap short flag collides with a built-in short flag");
        }
    }
    None
}

const fn truncate_canon(canon: CanonPath, len: usize) -> CanonPath {
    let mut out = canon;
    if len < out.len {
        out.len = len;
    }
    out
}

#[allow(clippy::too_many_arguments)]
const fn check_expanded_against_scope(
    exp: &ConstExpanded,
    fields: &'static [FieldSpec],
    subcommands: &'static [SubcommandSpec],
    scope_no_cli: bool,
    scope_canon: CanonPath,
    parents: &ScopeChain<'_>,
    current_remaps: &[RemapSpec],
    current_depth: usize,
    accepts_flags: bool,
) -> Option<&'static str> {
    if let Some(err) = check_expanded_against_fields_only(
        exp,
        fields,
        scope_no_cli,
        scope_canon,
        parents,
        current_remaps,
        current_depth,
        accepts_flags,
    ) {
        return Some(err);
    }
    let alias = exp.alias_slice();
    if let ExpandedSeg::Literal(name) = alias[0] {
        let mut s = 0;
        while s < subcommands.len() {
            let sub = &subcommands[s];
            if cli_seg_eq(sub.name, name) || cli_seg_eq(sub.config_key, name) {
                let next_canon = scope_canon.push(sub.config_key);
                if !is_canon_excluded(parents, current_remaps, current_depth, next_canon.slice()) {
                    if alias.len() == 1 {
                        return Some("clic: remap alias collides with a subcommand name");
                    }
                    if let Some(err) = check_tail_against_cursor(
                        alias.split_at(1).1,
                        TargetCursor::Scope {
                            fields: sub.fields,
                            subcommands: sub.subcommands,
                        },
                        scope_no_cli || sub.no_cli,
                        next_canon,
                        parents,
                        current_remaps,
                        current_depth,
                    ) {
                        return Some(err);
                    }
                }
            }
            s += 1;
        }
    }
    None
}

#[allow(clippy::too_many_arguments)]
const fn check_expanded_against_fields_only(
    exp: &ConstExpanded,
    fields: &'static [FieldSpec],
    scope_no_cli: bool,
    scope_canon: CanonPath,
    parents: &ScopeChain<'_>,
    current_remaps: &[RemapSpec],
    current_depth: usize,
    accepts_flags: bool,
) -> Option<&'static str> {
    let alias = exp.alias_slice();
    let root_seg = match alias[0] {
        ExpandedSeg::Literal(s) => s,
        ExpandedSeg::Dynamic { .. } => return None,
    };

    let mut i = 0;
    while i < fields.len() {
        let f = &fields[i];
        if !f.positional && f.exposes_on_cli_in(scope_no_cli) {
            let next_canon = scope_canon.push(f.name);
            let excluded =
                is_canon_excluded(parents, current_remaps, current_depth, next_canon.slice());
            if !excluded {
                if accepts_flags
                    && let Some(ch) = exp.short
                    && let Some(fch) = f.short
                    && ch == fch
                {
                    return Some("clic: remap short flag collides with a CLI short flag");
                }
                if accepts_flags && alias.len() == 1 {
                    if exp.cursor.is_bool() && str_eq_no_prefix(f.long, root_seg) {
                        return Some(
                            "clic: boolean remap's `--no-<flag>` negation collides with a CLI option",
                        );
                    }
                    if f.type_spec.is_bool() && str_eq_no_prefix(root_seg, f.long) {
                        return Some(
                            "clic: remap alias collides with a boolean option's `--no-<flag>` negation",
                        );
                    }
                }
                if cli_seg_eq(f.long, root_seg) || cli_seg_eq(f.name, root_seg) {
                    if alias.len() == 1 {
                        return Some("clic: remap alias collides with an existing CLI option");
                    }
                    if let Some(err) = check_tail_against_cursor(
                        alias.split_at(1).1,
                        TargetCursor::Type(&f.type_spec),
                        false,
                        next_canon,
                        parents,
                        current_remaps,
                        current_depth,
                    ) {
                        return Some(err);
                    }
                }
            }
        }
        i += 1;
    }
    None
}

const fn check_expanded_against_ancestors(
    ctx: &ConstCheckCtx<'_>,
    exp: &ConstExpanded,
) -> Option<&'static str> {
    let accepts_flags = ctx.overrides.accepts_flags();
    let mut anc = ctx.parents;
    while let ScopeChain::Cons {
        fields,
        subcommands,
        remaps,
        no_cli,
        depth,
        parent,
    } = anc
    {
        let anc_canon = truncate_canon(ctx.scope_canon, *depth);
        if let Some(err) = check_expanded_against_fields_only(
            exp,
            fields,
            *no_cli,
            anc_canon,
            parent,
            remaps,
            *depth,
            accepts_flags,
        ) {
            return Some(err);
        }
        let mut r = 0;
        while r < remaps.len() {
            if let Some(err) = check_pair_against_remap(
                exp,
                &remaps[r],
                TargetCursor::Scope {
                    fields,
                    subcommands,
                },
                accepts_flags,
                None,
            ) {
                return Some(err);
            }
            r += 1;
        }
        anc = parent;
    }
    None
}

#[allow(clippy::too_many_arguments)]
const fn check_expanded_against_descendants(
    exp: &ConstExpanded,
    subcommands: &'static [SubcommandSpec],
    parent_no_cli: bool,
    parent_canon: CanonPath,
    parents: &ScopeChain<'_>,
    current_remaps: &'static [RemapSpec],
    current_depth: usize,
    accepts_flags: bool,
) -> Option<&'static str> {
    let mut s = 0;
    while s < subcommands.len() {
        let sub = &subcommands[s];
        let sub_no_cli = parent_no_cli || sub.no_cli;
        let sub_canon = parent_canon.push(sub.config_key);
        let next_parents = ScopeChain::Cons {
            fields: &[],
            subcommands: &[],
            remaps: current_remaps,
            no_cli: parent_no_cli,
            depth: current_depth,
            parent: parents,
        };
        if let Some(err) = check_expanded_against_scope(
            exp,
            sub.fields,
            sub.subcommands,
            sub_no_cli,
            sub_canon,
            &next_parents,
            sub.remaps,
            sub_canon.len,
            accepts_flags,
        ) {
            return Some(err);
        }
        if let Some(err) = check_expanded_against_descendants(
            exp,
            sub.subcommands,
            sub_no_cli,
            sub_canon,
            &next_parents,
            sub.remaps,
            sub_canon.len,
            accepts_flags,
        ) {
            return Some(err);
        }
        s += 1;
    }
    None
}

/// Core recursive trie collision check: verifies whether `tail` (non-empty)
/// collides with any active CLI-exposed path reachable from `cursor`.
#[allow(clippy::too_many_arguments)]
const fn check_tail_against_cursor(
    tail: &[ExpandedSeg],
    cursor: TargetCursor,
    scope_no_cli: bool,
    canon: CanonPath,
    parents: &ScopeChain<'_>,
    current_remaps: &[RemapSpec],
    current_depth: usize,
) -> Option<&'static str> {
    match tail[0] {
        ExpandedSeg::Dynamic { .. } => match cursor {
            TargetCursor::Scope {
                fields,
                subcommands,
            } => {
                if scope_has_active_cli(
                    fields,
                    subcommands,
                    scope_no_cli,
                    canon,
                    parents,
                    current_remaps,
                    current_depth,
                ) {
                    return Some(
                        "clic: dynamic BTreeMap remap segment cannot share a parent namespace with static siblings",
                    );
                }
            }
            TargetCursor::Type(ty) => match ty.unwrap_wrappers() {
                TypeSpec::Struct(fields) => {
                    if scope_has_active_cli(
                        fields,
                        &[],
                        false,
                        canon,
                        parents,
                        current_remaps,
                        current_depth,
                    ) {
                        return Some(
                            "clic: dynamic BTreeMap remap segment cannot share a parent namespace with struct fields",
                        );
                    }
                }
                TypeSpec::Map(_) => {
                    return Some("clic: dynamic BTreeMap remap collides with an existing BTreeMap");
                }
                TypeSpec::Enum(variants) if !variants.is_empty() => {
                    return Some(
                        "clic: dynamic BTreeMap remap segment cannot share a parent namespace with enum variants",
                    );
                }
                _ => {
                    return Some("clic: remap descends under an existing leaf option");
                }
            },
        },
        ExpandedSeg::Literal(name) => match cursor {
            TargetCursor::Scope {
                fields,
                subcommands,
            } => {
                if let Some(err) = check_literal_tail_in_fields(
                    tail,
                    name,
                    fields,
                    scope_no_cli,
                    canon,
                    parents,
                    current_remaps,
                    current_depth,
                    "clic: remap alias collides with an existing CLI path",
                ) {
                    return Some(err);
                }
                let mut s = 0;
                while s < subcommands.len() {
                    let sub = &subcommands[s];
                    if cli_seg_eq(sub.name, name) || cli_seg_eq(sub.config_key, name) {
                        let next_canon = canon.push(sub.config_key);
                        if !is_canon_excluded(
                            parents,
                            current_remaps,
                            current_depth,
                            next_canon.slice(),
                        ) {
                            if tail.len() == 1 {
                                return Some("clic: remap alias collides with a subcommand");
                            }
                            if let Some(err) = check_tail_against_cursor(
                                tail.split_at(1).1,
                                TargetCursor::Scope {
                                    fields: sub.fields,
                                    subcommands: sub.subcommands,
                                },
                                scope_no_cli || sub.no_cli,
                                next_canon,
                                parents,
                                current_remaps,
                                current_depth,
                            ) {
                                return Some(err);
                            }
                        }
                    }
                    s += 1;
                }
            }
            TargetCursor::Type(ty) => match ty.unwrap_wrappers() {
                TypeSpec::Struct(fields) => {
                    if let Some(err) = check_literal_tail_in_fields(
                        tail,
                        name,
                        fields,
                        false,
                        canon,
                        parents,
                        current_remaps,
                        current_depth,
                        "clic: remap alias collides with an existing struct field",
                    ) {
                        return Some(err);
                    }
                }
                TypeSpec::Map(_) => {
                    return Some(
                        "clic: remap alias descends into an active BTreeMap namespace (any key is valid there)",
                    );
                }
                TypeSpec::Enum(variants) => {
                    let mut has_payload = false;
                    let mut i = 0;
                    while i < variants.len() {
                        if let Some(payload) = variants[i].payload {
                            has_payload = true;
                            if cli_seg_eq(variants[i].name, name) {
                                let next_canon = canon.push(variants[i].name);
                                if !is_canon_excluded(
                                    parents,
                                    current_remaps,
                                    current_depth,
                                    next_canon.slice(),
                                ) {
                                    if tail.len() == 1 {
                                        return Some(
                                            "clic: remap alias collides with an enum variant",
                                        );
                                    }
                                    if let Some(err) = check_tail_against_cursor(
                                        tail.split_at(1).1,
                                        TargetCursor::Type(payload),
                                        false,
                                        next_canon,
                                        parents,
                                        current_remaps,
                                        current_depth,
                                    ) {
                                        return Some(err);
                                    }
                                }
                            }
                        }
                        i += 1;
                    }
                    if !has_payload {
                        return Some("clic: remap descends under an existing leaf enum option");
                    }
                }
                _ => {
                    return Some("clic: remap descends under an existing leaf option");
                }
            },
        },
    }
    None
}

#[allow(clippy::too_many_arguments)]
const fn check_literal_tail_in_fields(
    tail: &[ExpandedSeg],
    name: &'static str,
    fields: &'static [FieldSpec],
    scope_no_cli: bool,
    canon: CanonPath,
    parents: &ScopeChain<'_>,
    current_remaps: &[RemapSpec],
    current_depth: usize,
    leaf_collision_msg: &'static str,
) -> Option<&'static str> {
    let mut i = 0;
    while i < fields.len() {
        let f = &fields[i];
        if !f.positional
            && f.exposes_on_cli_in(scope_no_cli)
            && (cli_seg_eq(f.long, name) || cli_seg_eq(f.name, name))
        {
            let next_canon = canon.push(f.name);
            if !is_canon_excluded(parents, current_remaps, current_depth, next_canon.slice()) {
                if tail.len() == 1 {
                    return Some(leaf_collision_msg);
                }
                if let Some(err) = check_tail_against_cursor(
                    tail.split_at(1).1,
                    TargetCursor::Type(&f.type_spec),
                    false,
                    next_canon,
                    parents,
                    current_remaps,
                    current_depth,
                ) {
                    return Some(err);
                }
            }
        }
        i += 1;
    }
    None
}

#[allow(clippy::too_many_arguments)]
const fn scope_has_active_cli(
    fields: &[FieldSpec],
    subcommands: &[SubcommandSpec],
    scope_no_cli: bool,
    canon: CanonPath,
    parents: &ScopeChain<'_>,
    current_remaps: &[RemapSpec],
    current_depth: usize,
) -> bool {
    let mut i = 0;
    while i < fields.len() {
        let f = &fields[i];
        if !f.positional && f.exposes_on_cli_in(scope_no_cli) {
            let next_canon = canon.push(f.name);
            if !is_canon_excluded(parents, current_remaps, current_depth, next_canon.slice()) {
                return true;
            }
        }
        i += 1;
    }
    let mut s = 0;
    while s < subcommands.len() {
        let next_canon = canon.push(subcommands[s].config_key);
        if !is_canon_excluded(parents, current_remaps, current_depth, next_canon.slice()) {
            return true;
        }
        s += 1;
    }
    false
}

/// Checks whether two expanded remaps collide in the CLI trie, returning a
/// static error message if so. Shared by compile-time and runtime validation.
pub(crate) const fn const_pair_collision_reason(
    a: &ConstExpanded,
    b: &ConstExpanded,
    accepts_flags: bool,
) -> Option<&'static str> {
    if accepts_flags
        && let (Some(sa), Some(sb)) = (a.short, b.short)
        && sa == sb
    {
        return Some("clic: duplicate short flag across remaps");
    }

    let a_alias = a.alias_slice();
    let b_alias = b.alias_slice();
    if accepts_flags
        && a_alias.len() == 1
        && b_alias.len() == 1
        && let (ExpandedSeg::Literal(la), ExpandedSeg::Literal(lb)) = (a_alias[0], b_alias[0])
        && ((a.cursor.is_bool() && str_eq_no_prefix(lb, la))
            || (b.cursor.is_bool() && str_eq_no_prefix(la, lb)))
    {
        return Some("clic: boolean remap's `--no-<flag>` negation collides with another remap");
    }

    let min_len = if a_alias.len() < b_alias.len() {
        a_alias.len()
    } else {
        b_alias.len()
    };

    let mut i = 0;
    while i < min_len {
        match (a_alias[i], b_alias[i]) {
            (ExpandedSeg::Literal(sa), ExpandedSeg::Literal(sb)) => {
                if !cli_seg_eq(sa, sb) {
                    return None;
                }
            }
            (ExpandedSeg::Dynamic { .. }, ExpandedSeg::Dynamic { .. }) => {}
            (ExpandedSeg::Dynamic { .. }, ExpandedSeg::Literal(_))
            | (ExpandedSeg::Literal(_), ExpandedSeg::Dynamic { .. }) => {
                return Some(
                    "clic: dynamic BTreeMap remap segment cannot share a parent namespace with a static remap sibling",
                );
            }
        }
        i += 1;
    }

    if a_alias.len() == b_alias.len() {
        return Some("clic: duplicate or overlapping CLI remap alias");
    }

    let (shorter_cursor, longer_tail) = if a_alias.len() < b_alias.len() {
        (a.cursor, b_alias.split_at(a_alias.len()).1)
    } else {
        (b.cursor, a_alias.split_at(b_alias.len()).1)
    };

    if check_tail_against_cursor(
        longer_tail,
        shorter_cursor,
        false,
        CanonPath::EMPTY,
        &ScopeChain::Empty,
        &[],
        0,
    )
    .is_some()
    {
        Some("clic: overlapping CLI remap prefixes")
    } else {
        None
    }
}

const fn const_find_field(fields: &'static [FieldSpec], seg: &str) -> Option<&'static FieldSpec> {
    let mut i = 0;
    while i < fields.len() {
        let f = &fields[i];
        if str_eq(f.long, seg) || cli_seg_eq(f.name, seg) {
            return Some(f);
        }
        i += 1;
    }
    None
}

const fn const_find_subcommand(
    subcommands: &'static [SubcommandSpec],
    seg: &str,
) -> Option<&'static SubcommandSpec> {
    let mut i = 0;
    while i < subcommands.len() {
        let s = &subcommands[i];
        if str_eq(s.name, seg) || cli_seg_eq(s.config_key, seg) {
            return Some(s);
        }
        i += 1;
    }
    None
}

const fn const_find_variant(
    variants: &'static [crate::schema::VariantSpec],
    seg: &str,
) -> Option<&'static crate::schema::VariantSpec> {
    let mut i = 0;
    while i < variants.len() {
        if cli_seg_eq(variants[i].name, seg) {
            return Some(&variants[i]);
        }
        i += 1;
    }
    None
}

// ---------------------------------------------------------------------------
// Compile-time (`const fn`) entry point & unified `const` schema walker
// ---------------------------------------------------------------------------

enum WalkSink<'a> {
    Verify {
        ctx: &'a ConstCheckCtx<'a>,
        remap_idx: usize,
        branch_counter: usize,
    },
    CheckPair {
        target: &'a ConstExpanded,
        accepts_flags: bool,
        same_remap_skip: Option<(usize, usize)>,
    },
}

/// Validates every remap in `ctx.remaps` at compile time: syntax/bijection,
/// target resolution, leading-literal rule, short-flag legality, and full trie
/// collision checking against built-ins, fields, subcommands, ancestors,
/// descendants, and all other remaps.
pub(crate) const fn const_check_scope_remaps(ctx: &ConstCheckCtx<'_>) {
    let root_cursor = TargetCursor::Scope {
        fields: ctx.fields,
        subcommands: ctx.subcommands,
    };
    let mut i = 0;
    while i < ctx.remaps.len() {
        if let Err(msg) = check_remap_syntax(&ctx.remaps[i]) {
            panic!("{}", msg);
        }
        let mut sink = WalkSink::Verify {
            ctx,
            remap_idx: i,
            branch_counter: 0,
        };
        match const_walk_remap(&ctx.remaps[i], WalkState::start(root_cursor), &mut sink) {
            Ok(0) => panic!("clic: remap target capture matched no CLI-usable fields or variants"),
            Ok(_) => {}
            Err(msg) => panic!("{}", msg),
        }
        i += 1;
    }
}

/// Expands `other_remap` and checks each expansion against `exp`.
/// When `same_remap_skip` is `Some(my_branch)`, only compares branches strictly
/// after `my_branch` so each pair is checked once.
const fn check_pair_against_remap(
    exp: &ConstExpanded,
    other_remap: &RemapSpec,
    root_cursor: TargetCursor,
    accepts_flags: bool,
    same_remap_skip: Option<usize>,
) -> Option<&'static str> {
    if check_remap_syntax(other_remap).is_err() {
        return None;
    }
    let mut sink = WalkSink::CheckPair {
        target: exp,
        accepts_flags,
        same_remap_skip: match same_remap_skip {
            Some(my_branch) => Some((my_branch, 0)),
            None => None,
        },
    };
    match const_walk_remap(other_remap, WalkState::start(root_cursor), &mut sink) {
        Ok(_) => None,
        Err(msg) => Some(msg),
    }
}

/// Single `const fn` depth-first walker over `remap.from`, driving both
/// compile-time remap verification (`WalkSink::Verify`) and pair collision
/// checks (`WalkSink::CheckPair`).
const fn const_walk_remap(
    remap: &RemapSpec,
    state: WalkState,
    sink: &mut WalkSink<'_>,
) -> Result<usize, &'static str> {
    if state.step == remap.from.len() {
        let exp = state.build_expanded(remap);
        match sink {
            WalkSink::Verify {
                ctx,
                remap_idx,
                branch_counter,
            } => {
                let my_branch = *branch_counter;
                *branch_counter += 1;
                if let Some(err) = check_expanded_all(ctx, *remap_idx, my_branch, &exp) {
                    return Err(err);
                }
            }
            WalkSink::CheckPair {
                target,
                accepts_flags,
                same_remap_skip,
            } => {
                let should_check = match same_remap_skip {
                    Some((my_branch, counter)) => {
                        let idx = *counter;
                        *counter += 1;
                        idx > *my_branch
                    }
                    None => true,
                };
                if should_check
                    && let Some(err) = const_pair_collision_reason(target, &exp, *accepts_flags)
                {
                    return Err(err);
                }
            }
        }
        return Ok(1);
    }

    let is_last = state.step + 1 == remap.from.len();
    let ignore_step_errors = matches!(sink, WalkSink::CheckPair { .. });

    match remap.from[state.step] {
        RemapSegment::Literal(seg) => match step_literal(state.cursor, seg, is_last) {
            Ok(out) => const_walk_remap(remap, state.advance(out, None), sink),
            Err(_) if ignore_step_errors => Ok(0),
            Err(err) => Err(err),
        },
        RemapSegment::Capture(cap_idx) => {
            let count = match capture_branch_count(state.cursor) {
                Ok(n) => n,
                Err(_) if ignore_step_errors => return Ok(0),
                Err(err) => return Err(err),
            };
            let next_seg = if is_last {
                None
            } else {
                Some(remap.from[state.step + 1])
            };
            let mut total = 0usize;
            let mut idx = 0;
            while idx < count {
                if let Some((out, bind)) =
                    step_capture_branch(state.cursor, idx, cap_idx, next_seg, state.leaf_field)
                {
                    match const_walk_remap(remap, state.advance(out, Some((cap_idx, bind))), sink) {
                        Ok(n) => total += n,
                        Err(err) => return Err(err),
                    }
                }
                idx += 1;
            }
            Ok(total)
        }
    }
}

const fn check_expanded_all(
    ctx: &ConstCheckCtx<'_>,
    remap_idx: usize,
    my_branch: usize,
    exp: &ConstExpanded,
) -> Option<&'static str> {
    if let Some(err) = check_expanded_header(ctx, exp) {
        return Some(err);
    }
    let accepts_flags = ctx.overrides.accepts_flags();
    if let Some(err) = check_expanded_against_scope(
        exp,
        ctx.fields,
        ctx.subcommands,
        ctx.no_cli,
        ctx.scope_canon,
        ctx.parents,
        ctx.remaps,
        ctx.depth,
        accepts_flags,
    ) {
        return Some(err);
    }
    if let Some(err) = check_expanded_against_ancestors(ctx, exp) {
        return Some(err);
    }
    if let Some(err) = check_expanded_against_descendants(
        exp,
        ctx.subcommands,
        ctx.no_cli,
        ctx.scope_canon,
        ctx.parents,
        ctx.remaps,
        ctx.depth,
        accepts_flags,
    ) {
        return Some(err);
    }
    let root_cursor = TargetCursor::Scope {
        fields: ctx.fields,
        subcommands: ctx.subcommands,
    };
    if let Some(err) = check_pair_against_remap(
        exp,
        &ctx.remaps[remap_idx],
        root_cursor,
        accepts_flags,
        Some(my_branch),
    ) {
        return Some(err);
    }
    let mut r = remap_idx + 1;
    while r < ctx.remaps.len() {
        if let Some(err) =
            check_pair_against_remap(exp, &ctx.remaps[r], root_cursor, accepts_flags, None)
        {
            return Some(err);
        }
        r += 1;
    }
    None
}

// ---------------------------------------------------------------------------
// Runtime remap expansion & validation (delegating to the unified `const` core)
// ---------------------------------------------------------------------------

fn strip_clic_prefix(msg: &'static str) -> &'static str {
    msg.strip_prefix("clic: ").unwrap_or(msg)
}

/// Expands all [`RemapSpec`]s declared on a scope into concrete
/// [`ExpandedRemap`] rules (collecting diagnostics on invalid rules when
/// `issues` is `Some`).
pub fn expand_scope_remaps(
    scope_name: &str,
    fields: &'static [FieldSpec],
    subcommands: &'static [SubcommandSpec],
    remaps: &'static [RemapSpec],
    mut issues: Option<&mut Vec<Issue>>,
) -> Vec<ExpandedRemap> {
    let mut out = Vec::new();
    for remap in remaps {
        if let Err(msg) = check_remap_syntax(remap) {
            push_issue(
                &mut issues,
                format!("`{scope_name}`: {}", strip_clic_prefix(msg)),
            );
            continue;
        }
        let before = out.len();
        let mut had_err = false;
        let root_cursor = TargetCursor::Scope {
            fields,
            subcommands,
        };
        expand_remap_runtime(
            scope_name,
            remap,
            WalkState::start(root_cursor),
            &mut out,
            &mut had_err,
            &mut issues,
        );
        if out.len() == before && !had_err {
            push_issue(
                &mut issues,
                format!("`{scope_name}`: remap capture matched no CLI-usable fields or variants"),
            );
        }
    }
    out
}

fn expand_remap_runtime(
    scope_name: &str,
    remap: &RemapSpec,
    state: WalkState,
    out: &mut Vec<ExpandedRemap>,
    had_err: &mut bool,
    issues: &mut Option<&mut Vec<Issue>>,
) {
    if state.step == remap.from.len() {
        let built = state.build_expanded(remap);
        out.push(ExpandedRemap::from_const(&built));
        return;
    }

    let is_last = state.step + 1 == remap.from.len();
    match remap.from[state.step] {
        RemapSegment::Literal(seg) => match step_literal(state.cursor, seg, is_last) {
            Ok(step_out) => expand_remap_runtime(
                scope_name,
                remap,
                state.advance(step_out, None),
                out,
                had_err,
                issues,
            ),
            Err(msg) => {
                *had_err = true;
                push_issue(
                    issues,
                    format!("`{scope_name}`: {} (`{seg}`)", strip_clic_prefix(msg)),
                );
            }
        },
        RemapSegment::Capture(cap_idx) => match capture_branch_count(state.cursor) {
            Ok(count) => {
                let next_seg = if is_last {
                    None
                } else {
                    Some(remap.from[state.step + 1])
                };
                for idx in 0..count {
                    if let Some((step_out, bind)) =
                        step_capture_branch(state.cursor, idx, cap_idx, next_seg, state.leaf_field)
                    {
                        expand_remap_runtime(
                            scope_name,
                            remap,
                            state.advance(step_out, Some((cap_idx, bind))),
                            out,
                            had_err,
                            issues,
                        );
                    }
                }
            }
            Err(msg) => {
                *had_err = true;
                push_issue(
                    issues,
                    format!("`{scope_name}`: {}", strip_clic_prefix(msg)),
                );
            }
        },
    }
}

fn push_issue(issues: &mut Option<&mut Vec<Issue>>, msg: String) {
    if let Some(list) = issues.as_deref_mut() {
        list.push(Issue::new(ErrorKind::Usage, msg));
    }
}

/// Validates all remaps in `scope_name` against built-ins, fields, subcommands,
/// ancestor scopes, descendant subcommands, and all other remaps using the
/// exact same `const fn` checks as compile-time validation.
pub(crate) fn validate_scope_remaps(
    scope_name: &str,
    ctx: &ConstCheckCtx<'_>,
    issues: &mut Vec<Issue>,
) {
    let expanded = expand_scope_remaps(
        scope_name,
        ctx.fields,
        ctx.subcommands,
        ctx.remaps,
        Some(issues),
    );
    let accepts_flags = ctx.overrides.accepts_flags();

    for (idx, exp) in expanded.iter().enumerate() {
        let alias_disp = exp.format_alias();
        let exp_const = to_const_expanded(exp);

        if let Some(msg) = check_expanded_header(ctx, &exp_const) {
            issues.push(Issue::new(
                ErrorKind::Usage,
                format!(
                    "`{scope_name}`: remap `{alias_disp}`: {}",
                    strip_clic_prefix(msg)
                ),
            ));
            if !matches!(exp.alias.first(), Some(ExpandedSeg::Literal(_))) {
                continue;
            }
        }
        if let Some(msg) = check_expanded_against_scope(
            &exp_const,
            ctx.fields,
            ctx.subcommands,
            ctx.no_cli,
            ctx.scope_canon,
            ctx.parents,
            ctx.remaps,
            ctx.depth,
            accepts_flags,
        ) {
            issues.push(Issue::new(
                ErrorKind::Usage,
                format!(
                    "`{scope_name}`: remap `{alias_disp}`: {}",
                    strip_clic_prefix(msg)
                ),
            ));
        }
        if let Some(msg) = check_expanded_against_ancestors(ctx, &exp_const) {
            issues.push(Issue::new(
                ErrorKind::Usage,
                format!(
                    "`{scope_name}`: remap `{alias_disp}`: {}",
                    strip_clic_prefix(msg)
                ),
            ));
        }
        if let Some(msg) = check_expanded_against_descendants(
            &exp_const,
            ctx.subcommands,
            ctx.no_cli,
            ctx.scope_canon,
            ctx.parents,
            ctx.remaps,
            ctx.depth,
            accepts_flags,
        ) {
            issues.push(Issue::new(
                ErrorKind::Usage,
                format!(
                    "`{scope_name}`: remap `{alias_disp}`: {}",
                    strip_clic_prefix(msg)
                ),
            ));
        }
        for other in &expanded[idx + 1..] {
            if let Some(msg) =
                const_pair_collision_reason(&exp_const, &to_const_expanded(other), accepts_flags)
            {
                issues.push(Issue::new(
                    ErrorKind::Usage,
                    format!(
                        "`{scope_name}`: remap `{alias_disp}` collides with remap `{}` ({})",
                        other.format_alias(),
                        strip_clic_prefix(msg)
                    ),
                ));
            }
        }
    }
}

fn to_const_expanded(exp: &ExpandedRemap) -> ConstExpanded {
    let mut alias = [ConstExpanded::DUMMY_SEG; MAX_REMAP_SEGS];
    let alias_len = exp.alias.len().min(MAX_REMAP_SEGS);
    alias[..alias_len].copy_from_slice(&exp.alias[..alias_len]);
    let mut canonical = [ConstExpanded::DUMMY_SEG; MAX_REMAP_SEGS];
    let canonical_len = exp.canonical.len().min(MAX_REMAP_SEGS);
    canonical[..canonical_len].copy_from_slice(&exp.canonical[..canonical_len]);
    ConstExpanded {
        alias,
        alias_len,
        canonical,
        canonical_len,
        cursor: exp.cursor,
        leaf_field: exp.leaf_field,
        short: exp.short,
        exclusive: exp.exclusive,
        is_secret: exp.is_secret,
        allow_cli: exp.allow_cli,
    }
}

// ---------------------------------------------------------------------------
// Runtime CLI matching and exclusive-remap checking
// ---------------------------------------------------------------------------

/// Result of matching a CLI flag or dotted path against an active remap.
pub struct RemapMatch {
    /// Canonical config key prefix produced by the remap (including active
    /// subcommand prefix, before any extra trailing segments).
    pub canonical_prefix: Vec<String>,
    /// Any remaining segments past the remap's alias (non-empty only when the
    /// remap targets a container).
    pub extra_tail: Vec<String>,
    pub cursor: TargetCursor,
    pub leaf_field: Option<&'static FieldSpec>,
    pub is_secret: bool,
    pub allow_cli: bool,
}

/// Attempts to match CLI `segments` against expanded remaps across active
/// subcommands (innermost first) outward to root.
pub fn match_cli_remap(
    spec: &CommandSpec,
    active_subs: &[&SubcommandSpec],
    segments: &[String],
) -> Option<RemapMatch> {
    // 1. Innermost active subcommand outward.
    for depth in (0..active_subs.len()).rev() {
        let sub = active_subs[depth];
        if sub.remaps.is_empty() {
            continue;
        }
        let expanded = expand_scope_remaps(sub.name, sub.fields, sub.subcommands, sub.remaps, None);
        if let Some(mut matched) = match_in_expanded(&expanded, segments) {
            let mut full_prefix: Vec<String> = active_subs[..=depth]
                .iter()
                .map(|s| s.config_key.to_owned())
                .collect();
            full_prefix.append(&mut matched.canonical_prefix);
            matched.canonical_prefix = full_prefix;
            return Some(matched);
        }
    }
    // 2. Root remaps.
    if !spec.remaps.is_empty() {
        let expanded =
            expand_scope_remaps(spec.name, spec.fields, spec.subcommands, spec.remaps, None);
        if let Some(matched) = match_in_expanded(&expanded, segments) {
            return Some(matched);
        }
    }
    None
}

/// Attempts to match a CLI short flag `-<ch>` against active remaps (innermost
/// subcommand outward to root).
pub fn match_cli_remap_short(
    spec: &CommandSpec,
    active_subs: &[&SubcommandSpec],
    short: char,
) -> Option<RemapMatch> {
    let build = |prefix: Vec<String>, exp: &ExpandedRemap| -> RemapMatch {
        let mut full_prefix = prefix;
        for seg in &exp.canonical {
            if let ExpandedSeg::Literal(lit) = seg {
                full_prefix.push((*lit).to_owned());
            }
        }
        RemapMatch {
            canonical_prefix: full_prefix,
            extra_tail: Vec::new(),
            cursor: exp.cursor,
            leaf_field: exp.leaf_field,
            is_secret: exp.is_secret,
            allow_cli: exp.allow_cli,
        }
    };
    for depth in (0..active_subs.len()).rev() {
        let sub = active_subs[depth];
        if sub.remaps.is_empty() {
            continue;
        }
        let expanded = expand_scope_remaps(sub.name, sub.fields, sub.subcommands, sub.remaps, None);
        if let Some(exp) = expanded.iter().find(|e| e.short == Some(short)) {
            let prefix = active_subs[..=depth]
                .iter()
                .map(|s| s.config_key.to_owned())
                .collect();
            return Some(build(prefix, exp));
        }
    }
    if !spec.remaps.is_empty() {
        let expanded =
            expand_scope_remaps(spec.name, spec.fields, spec.subcommands, spec.remaps, None);
        if let Some(exp) = expanded.iter().find(|e| e.short == Some(short)) {
            return Some(build(Vec::new(), exp));
        }
    }
    None
}

fn match_in_expanded(expanded: &[ExpandedRemap], segments: &[String]) -> Option<RemapMatch> {
    for exp in expanded {
        if segments.len() < exp.alias.len() {
            continue;
        }
        if segments.len() > exp.alias.len() && !exp.cursor.is_container() {
            continue;
        }
        let mut captured: [Option<&str>; MAX_REMAP_CAPTURES] = [None; MAX_REMAP_CAPTURES];
        let mut matched = true;
        for (pat, actual) in exp.alias.iter().zip(segments.iter()) {
            match *pat {
                ExpandedSeg::Literal(lit) => {
                    if !(actual == lit || cli_seg_eq(lit, actual)) {
                        matched = false;
                        break;
                    }
                }
                ExpandedSeg::Dynamic { capture, .. } => {
                    captured[usize::from(capture) - 1] = Some(actual.as_str());
                }
            }
        }
        if !matched {
            continue;
        }
        let mut canon_prefix = Vec::with_capacity(exp.canonical.len());
        for seg in &exp.canonical {
            match *seg {
                ExpandedSeg::Literal(lit) => canon_prefix.push(lit.to_owned()),
                ExpandedSeg::Dynamic { capture, .. } => {
                    let val = captured[usize::from(capture) - 1]?;
                    canon_prefix.push(val.to_owned());
                }
            }
        }
        return Some(RemapMatch {
            canonical_prefix: canon_prefix,
            extra_tail: segments[exp.alias.len()..].to_vec(),
            cursor: exp.cursor,
            leaf_field: exp.leaf_field,
            is_secret: exp.is_secret,
            allow_cli: exp.allow_cli,
        });
    }
    None
}

/// Checks whether a canonical config path `full_canon` (rooted at root, such as
/// `["serve", "forwards", "web", "to"]`) is blocked by an `exclusive` remap in
/// root or any subcommand traversed along `full_canon`.
///
/// When blocked, returns the suggested remapped CLI path (without leading `--`,
/// such as `"to"` or `"other.to.web"`).
pub fn find_exclusive_remap_hint(spec: &CommandSpec, full_canon: &[String]) -> Option<String> {
    // 1. Check root exclusive remaps against `full_canon`.
    if !spec.remaps.is_empty() {
        let expanded =
            expand_scope_remaps(spec.name, spec.fields, spec.subcommands, spec.remaps, None);
        if let Some(hint) = match_exclusive_in_expanded(&expanded, full_canon) {
            return Some(hint);
        }
    }

    // 2. Walk down any subcommands along `full_canon` and check their exclusive remaps.
    let mut subs = spec.subcommands;
    let mut depth = 0usize;
    while depth < full_canon.len() {
        let seg = &full_canon[depth];
        let Some(sub) = subs.iter().find(|s| s.config_key == seg) else {
            break;
        };
        depth += 1;
        let rel = &full_canon[depth..];
        if !sub.remaps.is_empty() && !rel.is_empty() {
            let expanded =
                expand_scope_remaps(sub.name, sub.fields, sub.subcommands, sub.remaps, None);
            if let Some(hint) = match_exclusive_in_expanded(&expanded, rel) {
                return Some(hint);
            }
        }
        subs = sub.subcommands;
    }

    None
}

fn match_exclusive_in_expanded(expanded: &[ExpandedRemap], rel: &[String]) -> Option<String> {
    for exp in expanded {
        if !exp.exclusive {
            continue;
        }
        if rel.len() < exp.canonical.len() {
            continue;
        }
        if rel.len() > exp.canonical.len() && !exp.cursor.is_container() {
            continue;
        }
        let mut captured: [Option<&str>; MAX_REMAP_CAPTURES] = [None; MAX_REMAP_CAPTURES];
        let mut matched = true;
        for (pat, actual) in exp.canonical.iter().zip(rel.iter()) {
            match *pat {
                ExpandedSeg::Literal(lit) => {
                    if !cli_seg_eq(lit, actual) {
                        matched = false;
                        break;
                    }
                }
                ExpandedSeg::Dynamic { capture, .. } => {
                    captured[usize::from(capture) - 1] = Some(actual.as_str());
                }
            }
        }
        if !matched {
            continue;
        }
        let mut parts: Vec<String> =
            Vec::with_capacity(exp.alias.len() + rel.len() - exp.canonical.len());
        for seg in &exp.alias {
            match *seg {
                ExpandedSeg::Literal(lit) => parts.push(lit.to_owned()),
                ExpandedSeg::Dynamic { capture, .. } => {
                    let val = captured[usize::from(capture) - 1]?;
                    parts.push(val.to_owned());
                }
            }
        }
        for extra in &rel[exp.canonical.len()..] {
            parts.push(extra.replace('_', "-"));
        }
        return Some(format_path(parts.iter().map(String::as_str)));
    }
    None
}
