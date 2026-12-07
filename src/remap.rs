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
// Compile-time (`const fn`) remap validation & trie collision checking
// ---------------------------------------------------------------------------

/// Context passed through `const fn` remap collision checks.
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

/// Validates every remap in `ctx.remaps` at compile time: syntax/bijection,
/// target resolution, leading-literal rule, short-flag legality, and full trie
/// collision checking against built-ins, fields, subcommands, ancestors,
/// descendants, and all other remaps.
pub(crate) const fn const_check_scope_remaps(ctx: &ConstCheckCtx<'_>) {
    let mut i = 0;
    while i < ctx.remaps.len() {
        const_check_remap_syntax(&ctx.remaps[i]);
        let mut branch_counter = 0usize;
        let count = const_expand_and_check(
            ctx,
            i,
            &ctx.remaps[i],
            0,
            TargetCursor::Scope {
                fields: ctx.fields,
                subcommands: ctx.subcommands,
            },
            CaptureTable::EMPTY,
            [ConstExpanded::DUMMY_SEG; MAX_REMAP_SEGS],
            0,
            None,
            false,
            false,
            &mut branch_counter,
        );
        if count == 0 {
            panic!("clic: remap target capture matched no CLI-usable fields or variants");
        }
        i += 1;
    }
}

const fn const_check_remap_syntax(remap: &RemapSpec) {
    if remap.from.is_empty() || remap.to.is_empty() {
        panic!("clic: remap `from` and `to` paths must not be empty");
    }
    if remap.from.len() > MAX_REMAP_SEGS || remap.to.len() > MAX_REMAP_SEGS {
        panic!("clic: remap path exceeds maximum supported depth");
    }
    // Check capture bijection: every {n} in `from` appears once in `from` and
    // once in `to`, and indices form a contiguous range `1..=max`.
    let mut from_counts = [0u8; MAX_REMAP_CAPTURES];
    let mut to_counts = [0u8; MAX_REMAP_CAPTURES];
    let mut max_cap = 0usize;

    let mut i = 0;
    while i < remap.from.len() {
        match remap.from[i] {
            RemapSegment::Literal(s) => {
                if s.is_empty() {
                    panic!("clic: remap `from` segment must not be empty");
                }
            }
            RemapSegment::Capture(n) => {
                if n == 0 || (n as usize) > MAX_REMAP_CAPTURES {
                    panic!("clic: remap capture index out of range (expected 1..=8)");
                }
                from_counts[(n as usize) - 1] += 1;
                if (n as usize) > max_cap {
                    max_cap = n as usize;
                }
            }
        }
        i += 1;
    }

    let mut j = 0;
    while j < remap.to.len() {
        match remap.to[j] {
            RemapSegment::Literal(s) => {
                if s.is_empty() {
                    panic!("clic: remap `to` segment must not be empty");
                }
            }
            RemapSegment::Capture(n) => {
                if n == 0 || (n as usize) > MAX_REMAP_CAPTURES {
                    panic!("clic: remap capture index out of range (expected 1..=8)");
                }
                to_counts[(n as usize) - 1] += 1;
                if (n as usize) > max_cap {
                    max_cap = n as usize;
                }
            }
        }
        j += 1;
    }

    let mut c = 0;
    while c < max_cap {
        if from_counts[c] != 1 || to_counts[c] != 1 {
            panic!(
                "clic: remap captures must be a 1-to-1 bijection between `from` and `to` (contiguous 1..=N)"
            );
        }
        c += 1;
    }

    if remap.short.is_some() {
        if max_cap != 0 || remap.to.len() != 1 {
            panic!("clic: remap `short` flag is only supported on concrete single-segment remaps");
        }
        if !matches!(remap.to[0], RemapSegment::Literal(_)) {
            panic!("clic: remap `short` flag requires a literal single-segment alias");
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
            panic!("clic: remap `from` and `to` must not be identical");
        }
    }
}

/// Depth-first `const fn` expansion of `remap.from`, invoking full collision
/// checking on every completed expansion.
#[allow(clippy::too_many_arguments)]
const fn const_expand_and_check(
    ctx: &ConstCheckCtx<'_>,
    remap_idx: usize,
    remap: &RemapSpec,
    step: usize,
    cursor: TargetCursor,
    captures: CaptureTable,
    canon: [ExpandedSeg; MAX_REMAP_SEGS],
    canon_len: usize,
    leaf_field: Option<&'static FieldSpec>,
    is_secret: bool,
    allow_cli: bool,
    branch_counter: &mut usize,
) -> usize {
    if step == remap.from.len() {
        let exp = const_build_expanded(
            remap, cursor, captures, canon, canon_len, leaf_field, is_secret, allow_cli,
        );
        let my_branch = *branch_counter;
        *branch_counter += 1;
        const_verify_expanded(ctx, remap_idx, my_branch, &exp);
        return 1;
    }

    let is_last = step + 1 == remap.from.len();
    match remap.from[step] {
        RemapSegment::Literal(seg) => match cursor {
            TargetCursor::Scope {
                fields,
                subcommands,
            } => {
                if let Some(f) = const_find_field(fields, seg) {
                    if f.positional {
                        panic!("clic: cannot remap a positional argument");
                    }
                    if !f.source.allows(SourceKind::Cli) {
                        panic!(
                            "clic: cannot remap a field explicitly disabled on CLI (`no_cli` / `config_only` / `env_only`)"
                        );
                    }
                    let mut next_canon = canon;
                    next_canon[canon_len] = ExpandedSeg::Literal(f.name);
                    return const_expand_and_check(
                        ctx,
                        remap_idx,
                        remap,
                        step + 1,
                        TargetCursor::Type(&f.type_spec),
                        captures,
                        next_canon,
                        canon_len + 1,
                        Some(f),
                        is_secret || f.secret || f.type_spec.is_secret(),
                        allow_cli || f.allow_cli,
                        branch_counter,
                    );
                }
                if let Some(sub) = const_find_subcommand(subcommands, seg) {
                    let mut next_canon = canon;
                    next_canon[canon_len] = ExpandedSeg::Literal(sub.config_key);
                    return const_expand_and_check(
                        ctx,
                        remap_idx,
                        remap,
                        step + 1,
                        TargetCursor::Scope {
                            fields: sub.fields,
                            subcommands: sub.subcommands,
                        },
                        captures,
                        next_canon,
                        canon_len + 1,
                        None,
                        is_secret,
                        allow_cli,
                        branch_counter,
                    );
                }
                panic!("clic: remap `from` references an unknown field or subcommand");
            }
            TargetCursor::Type(ty) => match ty.unwrap_wrappers() {
                TypeSpec::Struct(fields) => {
                    let Some(f) = const_find_field(fields, seg) else {
                        panic!("clic: remap `from` references an unknown nested struct field");
                    };
                    if f.positional {
                        panic!("clic: cannot remap a positional argument");
                    }
                    if !f.source.allows(SourceKind::Cli) {
                        panic!(
                            "clic: cannot remap a field explicitly disabled on CLI (`no_cli` / `config_only` / `env_only`)"
                        );
                    }
                    let mut next_canon = canon;
                    next_canon[canon_len] = ExpandedSeg::Literal(f.name);
                    const_expand_and_check(
                        ctx,
                        remap_idx,
                        remap,
                        step + 1,
                        TargetCursor::Type(&f.type_spec),
                        captures,
                        next_canon,
                        canon_len + 1,
                        Some(f),
                        is_secret || f.secret || f.type_spec.is_secret(),
                        allow_cli || f.allow_cli,
                        branch_counter,
                    )
                }
                TypeSpec::Map(inner) => {
                    let mut next_canon = canon;
                    next_canon[canon_len] = ExpandedSeg::Literal(seg);
                    const_expand_and_check(
                        ctx,
                        remap_idx,
                        remap,
                        step + 1,
                        TargetCursor::Type(inner),
                        captures,
                        next_canon,
                        canon_len + 1,
                        leaf_field,
                        is_secret || inner.is_secret(),
                        allow_cli,
                        branch_counter,
                    )
                }
                TypeSpec::Enum(variants) => {
                    let Some(v) = const_find_variant(variants, seg) else {
                        panic!("clic: remap `from` references an unknown enum variant");
                    };
                    let mut next_canon = canon;
                    next_canon[canon_len] = ExpandedSeg::Literal(v.name);
                    match v.payload {
                        Some(payload) => const_expand_and_check(
                            ctx,
                            remap_idx,
                            remap,
                            step + 1,
                            TargetCursor::Type(payload),
                            captures,
                            next_canon,
                            canon_len + 1,
                            leaf_field,
                            is_secret || payload.is_secret(),
                            allow_cli,
                            branch_counter,
                        ),
                        None if is_last => const_expand_and_check(
                            ctx,
                            remap_idx,
                            remap,
                            step + 1,
                            TargetCursor::Type(ty),
                            captures,
                            next_canon,
                            canon_len + 1,
                            leaf_field,
                            is_secret,
                            allow_cli,
                            branch_counter,
                        ),
                        None => {
                            panic!("clic: remap `from` cannot descend into a unit enum variant")
                        }
                    }
                }
                _ => panic!("clic: remap `from` cannot descend into a scalar or list field"),
            },
        },
        RemapSegment::Capture(cap_idx) => match cursor {
            TargetCursor::Scope {
                fields,
                subcommands,
            } => {
                let mut total = 0usize;
                let mut i = 0;
                while i < fields.len() {
                    let f = &fields[i];
                    if !f.positional && f.exposes_on_cli_in(false) {
                        let can_continue = is_last
                            || const_cursor_accepts_more(
                                TargetCursor::Type(&f.type_spec),
                                remap.from[step + 1],
                            );
                        if can_continue {
                            let next_caps =
                                captures.set(cap_idx, CaptureBind::Static { cli: f.long });
                            let mut next_canon = canon;
                            next_canon[canon_len] = ExpandedSeg::Literal(f.name);
                            total += const_expand_and_check(
                                ctx,
                                remap_idx,
                                remap,
                                step + 1,
                                TargetCursor::Type(&f.type_spec),
                                next_caps,
                                next_canon,
                                canon_len + 1,
                                Some(f),
                                is_secret || f.secret || f.type_spec.is_secret(),
                                allow_cli || f.allow_cli,
                                branch_counter,
                            );
                        }
                    }
                    i += 1;
                }
                if !is_last {
                    let mut s = 0;
                    while s < subcommands.len() {
                        let sub = &subcommands[s];
                        let next_cursor = TargetCursor::Scope {
                            fields: sub.fields,
                            subcommands: sub.subcommands,
                        };
                        if const_cursor_accepts_more(next_cursor, remap.from[step + 1]) {
                            let next_caps =
                                captures.set(cap_idx, CaptureBind::Static { cli: sub.name });
                            let mut next_canon = canon;
                            next_canon[canon_len] = ExpandedSeg::Literal(sub.config_key);
                            total += const_expand_and_check(
                                ctx,
                                remap_idx,
                                remap,
                                step + 1,
                                next_cursor,
                                next_caps,
                                next_canon,
                                canon_len + 1,
                                None,
                                is_secret,
                                allow_cli,
                                branch_counter,
                            );
                        }
                        s += 1;
                    }
                }
                total
            }
            TargetCursor::Type(ty) => match ty.unwrap_wrappers() {
                TypeSpec::Map(inner) => {
                    let hint = match leaf_field {
                        Some(f) => f.name,
                        None => "key",
                    };
                    let next_caps = captures.set(cap_idx, CaptureBind::Dynamic { hint });
                    let mut next_canon = canon;
                    next_canon[canon_len] = ExpandedSeg::Dynamic {
                        capture: cap_idx,
                        hint,
                    };
                    const_expand_and_check(
                        ctx,
                        remap_idx,
                        remap,
                        step + 1,
                        TargetCursor::Type(inner),
                        next_caps,
                        next_canon,
                        canon_len + 1,
                        leaf_field,
                        is_secret || inner.is_secret(),
                        allow_cli,
                        branch_counter,
                    )
                }
                TypeSpec::Struct(fields) => {
                    let mut total = 0usize;
                    let mut i = 0;
                    while i < fields.len() {
                        let f = &fields[i];
                        if !f.positional && f.exposes_on_cli_in(false) {
                            let can_continue = is_last
                                || const_cursor_accepts_more(
                                    TargetCursor::Type(&f.type_spec),
                                    remap.from[step + 1],
                                );
                            if can_continue {
                                let next_caps =
                                    captures.set(cap_idx, CaptureBind::Static { cli: f.long });
                                let mut next_canon = canon;
                                next_canon[canon_len] = ExpandedSeg::Literal(f.name);
                                total += const_expand_and_check(
                                    ctx,
                                    remap_idx,
                                    remap,
                                    step + 1,
                                    TargetCursor::Type(&f.type_spec),
                                    next_caps,
                                    next_canon,
                                    canon_len + 1,
                                    Some(f),
                                    is_secret || f.secret || f.type_spec.is_secret(),
                                    allow_cli || f.allow_cli,
                                    branch_counter,
                                );
                            }
                        }
                        i += 1;
                    }
                    total
                }
                TypeSpec::Enum(variants) => {
                    let mut total = 0usize;
                    let mut i = 0;
                    while i < variants.len() {
                        let v = &variants[i];
                        let next_caps = captures.set(cap_idx, CaptureBind::Static { cli: v.name });
                        let mut next_canon = canon;
                        next_canon[canon_len] = ExpandedSeg::Literal(v.name);
                        if let Some(payload) = v.payload {
                            if is_last
                                || const_cursor_accepts_more(
                                    TargetCursor::Type(payload),
                                    remap.from[step + 1],
                                )
                            {
                                total += const_expand_and_check(
                                    ctx,
                                    remap_idx,
                                    remap,
                                    step + 1,
                                    TargetCursor::Type(payload),
                                    next_caps,
                                    next_canon,
                                    canon_len + 1,
                                    leaf_field,
                                    is_secret || payload.is_secret(),
                                    allow_cli,
                                    branch_counter,
                                );
                            }
                        } else if is_last {
                            total += const_expand_and_check(
                                ctx,
                                remap_idx,
                                remap,
                                step + 1,
                                TargetCursor::Type(ty),
                                next_caps,
                                next_canon,
                                canon_len + 1,
                                leaf_field,
                                is_secret,
                                allow_cli,
                                branch_counter,
                            );
                        }
                        i += 1;
                    }
                    total
                }
                _ => panic!(
                    "clic: remap capture placeholder can only match a `BTreeMap`, nested struct, subcommand, or enum"
                ),
            },
        },
    }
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

#[allow(clippy::too_many_arguments)]
const fn const_build_expanded(
    remap: &RemapSpec,
    cursor: TargetCursor,
    captures: CaptureTable,
    canonical: [ExpandedSeg; MAX_REMAP_SEGS],
    canonical_len: usize,
    leaf_field: Option<&'static FieldSpec>,
    is_secret: bool,
    allow_cli: bool,
) -> ConstExpanded {
    let mut alias = [ConstExpanded::DUMMY_SEG; MAX_REMAP_SEGS];
    let mut i = 0;
    while i < remap.to.len() {
        alias[i] = match remap.to[i] {
            RemapSegment::Literal(s) => ExpandedSeg::Literal(s),
            RemapSegment::Capture(n) => match captures.get(n) {
                CaptureBind::Static { cli, .. } => ExpandedSeg::Literal(cli),
                CaptureBind::Dynamic { hint } => ExpandedSeg::Dynamic { capture: n, hint },
                CaptureBind::Unset => panic!("clic: unbound capture in remap `to`"),
            },
        };
        i += 1;
    }
    ConstExpanded {
        alias,
        alias_len: remap.to.len(),
        canonical,
        canonical_len,
        cursor,
        leaf_field,
        short: remap.short,
        exclusive: remap.exclusive,
        is_secret,
        allow_cli,
    }
}

/// Verifies one expanded remap `exp` at compile time against built-ins, own
/// scope, ancestor scopes, descendant subcommands, and all other remaps.
const fn const_verify_expanded(
    ctx: &ConstCheckCtx<'_>,
    remap_idx: usize,
    my_branch: usize,
    exp: &ConstExpanded,
) {
    let alias = exp.alias_slice();
    let root_seg = match alias[0] {
        ExpandedSeg::Literal(s) => s,
        ExpandedSeg::Dynamic { .. } => {
            panic!(
                "clic: remap alias cannot start with a dynamic BTreeMap capture; \
                 use a static prefix (such as `f.*`) or place a static segment first (such as `{{2}}.{{1}}`)"
            );
        }
    };

    if exp.short.is_some() && exp.cursor.is_container() {
        panic!("clic: remap `short` flag is only allowed when targeting a leaf value");
    }

    let accepts_flags = ctx.overrides.accepts_flags();

    // 1. Built-in meta-flag collisions.
    if accepts_flags {
        if ctx
            .meta
            .has_builtin_long(ctx.has_version, ctx.has_discover, root_seg)
        {
            panic!("clic: remap alias collides with a built-in meta-flag");
        }
        if alias.len() == 1
            && exp.cursor.is_bool()
            && has_builtin_negated(ctx.meta, ctx.has_version, ctx.has_discover, root_seg)
        {
            panic!("clic: boolean remap's `--no-<flag>` negation collides with a built-in flag");
        }
        if let Some(ch) = exp.short
            && ctx.meta.has_builtin_short(ctx.has_version, ch)
        {
            panic!("clic: remap short flag collides with a built-in short flag");
        }
    }

    // 2. Current scope fields and subcommands.
    const_check_expanded_against_scope(
        exp,
        ctx.fields,
        ctx.subcommands,
        ctx.no_cli,
        ctx.scope_canon,
        ctx.parents,
        ctx.remaps,
        ctx.depth,
        accepts_flags,
    );

    // 3. Ancestor scopes' fields, subcommands, and remaps.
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
        // Note: ancestor fields sit at `depth`, and we check root/ancestor
        // fields + remaps without descending back into our own subcommand.
        let anc_canon = truncate_canon(ctx.scope_canon, *depth);
        const_check_expanded_against_scope_fields_only(
            exp,
            fields,
            *no_cli,
            anc_canon,
            parent,
            remaps,
            *depth,
            accepts_flags,
        );
        let mut r = 0;
        while r < remaps.len() {
            const_check_pair_against_remap(
                exp,
                &remaps[r],
                TargetCursor::Scope {
                    fields,
                    subcommands,
                },
                accepts_flags,
                None,
            );
            r += 1;
        }
        anc = parent;
    }

    // 4. Descendant subcommands' fields (a parent remap cannot be shadowed by
    //    a child subcommand option unless that option is excluded by an
    //    exclusive remap).
    const_check_expanded_against_descendants(
        exp,
        ctx.subcommands,
        ctx.no_cli,
        ctx.scope_canon,
        ctx.parents,
        ctx.remaps,
        ctx.depth,
        accepts_flags,
    );

    // 5. Same-scope remaps (same remap's other branches + later remaps).
    let mut other_branch_counter = 0usize;
    const_check_pair_against_remap(
        exp,
        &ctx.remaps[remap_idx],
        TargetCursor::Scope {
            fields: ctx.fields,
            subcommands: ctx.subcommands,
        },
        accepts_flags,
        Some((my_branch, &mut other_branch_counter)),
    );
    let mut r = remap_idx + 1;
    while r < ctx.remaps.len() {
        const_check_pair_against_remap(
            exp,
            &ctx.remaps[r],
            TargetCursor::Scope {
                fields: ctx.fields,
                subcommands: ctx.subcommands,
            },
            accepts_flags,
            None,
        );
        r += 1;
    }
}

const fn truncate_canon(canon: CanonPath, len: usize) -> CanonPath {
    let mut out = canon;
    if len < out.len {
        out.len = len;
    }
    out
}

#[allow(clippy::too_many_arguments)]
const fn const_check_expanded_against_scope(
    exp: &ConstExpanded,
    fields: &'static [FieldSpec],
    subcommands: &'static [SubcommandSpec],
    scope_no_cli: bool,
    scope_canon: CanonPath,
    parents: &ScopeChain<'_>,
    current_remaps: &[RemapSpec],
    current_depth: usize,
    accepts_flags: bool,
) {
    const_check_expanded_against_scope_fields_only(
        exp,
        fields,
        scope_no_cli,
        scope_canon,
        parents,
        current_remaps,
        current_depth,
        accepts_flags,
    );
    // Also check subcommands in this scope for trie collisions.
    let alias = exp.alias_slice();
    if let ExpandedSeg::Literal(name) = alias[0] {
        let mut s = 0;
        while s < subcommands.len() {
            let sub = &subcommands[s];
            if cli_seg_eq(sub.name, name) || cli_seg_eq(sub.config_key, name) {
                let next_canon = scope_canon.push(sub.config_key);
                if !is_canon_excluded(parents, current_remaps, current_depth, next_canon.slice()) {
                    if alias.len() == 1 {
                        panic!("clic: remap alias collides with a subcommand name");
                    }
                    const_check_tail_against_cursor(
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
                    );
                }
            }
            s += 1;
        }
    }
}

#[allow(clippy::too_many_arguments)]
const fn const_check_expanded_against_scope_fields_only(
    exp: &ConstExpanded,
    fields: &'static [FieldSpec],
    scope_no_cli: bool,
    scope_canon: CanonPath,
    parents: &ScopeChain<'_>,
    current_remaps: &[RemapSpec],
    current_depth: usize,
    accepts_flags: bool,
) {
    let alias = exp.alias_slice();
    let root_seg = match alias[0] {
        ExpandedSeg::Literal(s) => s,
        ExpandedSeg::Dynamic { .. } => return,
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
                    panic!("clic: remap short flag collides with a CLI short flag");
                }
                if accepts_flags && alias.len() == 1 {
                    if exp.cursor.is_bool() && str_eq_no_prefix(f.long, root_seg) {
                        panic!(
                            "clic: boolean remap's `--no-<flag>` negation collides with a CLI option"
                        );
                    }
                    if f.type_spec.is_bool() && str_eq_no_prefix(root_seg, f.long) {
                        panic!(
                            "clic: remap alias collides with a boolean option's `--no-<flag>` negation"
                        );
                    }
                }
                if cli_seg_eq(f.long, root_seg) || cli_seg_eq(f.name, root_seg) {
                    if alias.len() == 1 {
                        panic!("clic: remap alias collides with an existing CLI option");
                    }
                    const_check_tail_against_cursor(
                        alias.split_at(1).1,
                        TargetCursor::Type(&f.type_spec),
                        false,
                        next_canon,
                        parents,
                        current_remaps,
                        current_depth,
                    );
                }
            }
        }
        i += 1;
    }
}

#[allow(clippy::too_many_arguments)]
const fn const_check_expanded_against_descendants(
    exp: &ConstExpanded,
    subcommands: &'static [SubcommandSpec],
    parent_no_cli: bool,
    parent_canon: CanonPath,
    parents: &ScopeChain<'_>,
    current_remaps: &'static [RemapSpec],
    current_depth: usize,
    accepts_flags: bool,
) {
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
        const_check_expanded_against_scope(
            exp,
            sub.fields,
            sub.subcommands,
            sub_no_cli,
            sub_canon,
            &next_parents,
            sub.remaps,
            sub_canon.len,
            accepts_flags,
        );
        const_check_expanded_against_descendants(
            exp,
            sub.subcommands,
            sub_no_cli,
            sub_canon,
            &next_parents,
            sub.remaps,
            sub_canon.len,
            accepts_flags,
        );
        s += 1;
    }
}

/// Core recursive trie collision check: verifies whether `tail` (non-empty)
/// collides with any active CLI-exposed path reachable from `cursor`.
#[allow(clippy::too_many_arguments)]
const fn const_check_tail_against_cursor(
    tail: &[ExpandedSeg],
    cursor: TargetCursor,
    scope_no_cli: bool,
    canon: CanonPath,
    parents: &ScopeChain<'_>,
    current_remaps: &[RemapSpec],
    current_depth: usize,
) {
    match tail[0] {
        ExpandedSeg::Dynamic { .. } => {
            // A dynamic segment cannot share a parent namespace with any active
            // leaf, map, or static sibling.
            match cursor {
                TargetCursor::Scope {
                    fields,
                    subcommands,
                } => {
                    if const_scope_has_active_cli(
                        fields,
                        subcommands,
                        scope_no_cli,
                        canon,
                        parents,
                        current_remaps,
                        current_depth,
                    ) {
                        panic!(
                            "clic: dynamic BTreeMap remap segment cannot share a parent namespace with static siblings"
                        );
                    }
                }
                TargetCursor::Type(ty) => match ty.unwrap_wrappers() {
                    TypeSpec::Struct(fields) => {
                        if const_scope_has_active_cli(
                            fields,
                            &[],
                            false,
                            canon,
                            parents,
                            current_remaps,
                            current_depth,
                        ) {
                            panic!(
                                "clic: dynamic BTreeMap remap segment cannot share a parent namespace with struct fields"
                            );
                        }
                    }
                    TypeSpec::Map(_) => {
                        panic!("clic: dynamic BTreeMap remap collides with an existing BTreeMap");
                    }
                    TypeSpec::Enum(variants) if !variants.is_empty() => {
                        panic!(
                            "clic: dynamic BTreeMap remap segment cannot share a parent namespace with enum variants"
                        );
                    }
                    _ => {
                        panic!("clic: remap descends under an existing leaf option");
                    }
                },
            }
        }
        ExpandedSeg::Literal(name) => match cursor {
            TargetCursor::Scope {
                fields,
                subcommands,
            } => {
                let mut i = 0;
                while i < fields.len() {
                    let f = &fields[i];
                    if !f.positional
                        && f.exposes_on_cli_in(scope_no_cli)
                        && (cli_seg_eq(f.long, name) || cli_seg_eq(f.name, name))
                    {
                        let next_canon = canon.push(f.name);
                        if !is_canon_excluded(
                            parents,
                            current_remaps,
                            current_depth,
                            next_canon.slice(),
                        ) {
                            if tail.len() == 1 {
                                panic!("clic: remap alias collides with an existing CLI path");
                            }
                            const_check_tail_against_cursor(
                                tail.split_at(1).1,
                                TargetCursor::Type(&f.type_spec),
                                false,
                                next_canon,
                                parents,
                                current_remaps,
                                current_depth,
                            );
                        }
                    }
                    i += 1;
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
                                panic!("clic: remap alias collides with a subcommand");
                            }
                            const_check_tail_against_cursor(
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
                            );
                        }
                    }
                    s += 1;
                }
            }
            TargetCursor::Type(ty) => match ty.unwrap_wrappers() {
                TypeSpec::Struct(fields) => {
                    let mut i = 0;
                    while i < fields.len() {
                        let f = &fields[i];
                        if !f.positional
                            && f.exposes_on_cli_in(false)
                            && (cli_seg_eq(f.long, name) || cli_seg_eq(f.name, name))
                        {
                            let next_canon = canon.push(f.name);
                            if !is_canon_excluded(
                                parents,
                                current_remaps,
                                current_depth,
                                next_canon.slice(),
                            ) {
                                if tail.len() == 1 {
                                    panic!(
                                        "clic: remap alias collides with an existing struct field"
                                    );
                                }
                                const_check_tail_against_cursor(
                                    tail.split_at(1).1,
                                    TargetCursor::Type(&f.type_spec),
                                    false,
                                    next_canon,
                                    parents,
                                    current_remaps,
                                    current_depth,
                                );
                            }
                        }
                        i += 1;
                    }
                }
                TypeSpec::Map(_) => {
                    panic!(
                        "clic: remap alias descends into an active BTreeMap namespace (any key is valid there)"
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
                                        panic!("clic: remap alias collides with an enum variant");
                                    }
                                    const_check_tail_against_cursor(
                                        tail.split_at(1).1,
                                        TargetCursor::Type(payload),
                                        false,
                                        next_canon,
                                        parents,
                                        current_remaps,
                                        current_depth,
                                    );
                                }
                            }
                        }
                        i += 1;
                    }
                    if !has_payload {
                        panic!("clic: remap descends under an existing leaf enum option");
                    }
                }
                _ => {
                    panic!("clic: remap descends under an existing leaf option");
                }
            },
        },
    }
}

#[allow(clippy::too_many_arguments)]
const fn const_scope_has_active_cli(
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

/// Expands `other_remap` and checks each expansion against `exp`.
/// When `same_remap_skip` is `Some((my_branch, counter))`, only compares
/// branches strictly after `my_branch` so each pair is checked once.
const fn const_check_pair_against_remap(
    exp: &ConstExpanded,
    other_remap: &RemapSpec,
    root_cursor: TargetCursor,
    accepts_flags: bool,
    same_remap_skip: Option<(usize, &mut usize)>,
) {
    const_check_pair_walk(
        exp,
        other_remap,
        0,
        root_cursor,
        CaptureTable::EMPTY,
        [ConstExpanded::DUMMY_SEG; MAX_REMAP_SEGS],
        0,
        None,
        false,
        false,
        accepts_flags,
        same_remap_skip,
    );
}

#[allow(clippy::too_many_arguments)]
const fn const_check_pair_walk(
    exp: &ConstExpanded,
    other_remap: &RemapSpec,
    step: usize,
    cursor: TargetCursor,
    captures: CaptureTable,
    canon: [ExpandedSeg; MAX_REMAP_SEGS],
    canon_len: usize,
    leaf_field: Option<&'static FieldSpec>,
    is_secret: bool,
    allow_cli: bool,
    accepts_flags: bool,
    mut same_remap_skip: Option<(usize, &mut usize)>,
) {
    if step == other_remap.from.len() {
        if let Some((my_branch, counter)) = same_remap_skip {
            let idx = *counter;
            *counter += 1;
            if idx <= my_branch {
                return;
            }
        }
        let other = const_build_expanded(
            other_remap,
            cursor,
            captures,
            canon,
            canon_len,
            leaf_field,
            is_secret,
            allow_cli,
        );
        if let Some(msg) = const_pair_collision_reason(exp, &other, accepts_flags) {
            panic!("{}", msg);
        }
        return;
    }

    let is_last = step + 1 == other_remap.from.len();
    match other_remap.from[step] {
        RemapSegment::Literal(seg) => match cursor {
            TargetCursor::Scope {
                fields,
                subcommands,
            } => {
                if let Some(f) = const_find_field(fields, seg) {
                    let mut next_canon = canon;
                    next_canon[canon_len] = ExpandedSeg::Literal(f.name);
                    const_check_pair_walk(
                        exp,
                        other_remap,
                        step + 1,
                        TargetCursor::Type(&f.type_spec),
                        captures,
                        next_canon,
                        canon_len + 1,
                        Some(f),
                        is_secret || f.secret || f.type_spec.is_secret(),
                        allow_cli || f.allow_cli,
                        accepts_flags,
                        same_remap_skip,
                    );
                } else if let Some(sub) = const_find_subcommand(subcommands, seg) {
                    let mut next_canon = canon;
                    next_canon[canon_len] = ExpandedSeg::Literal(sub.config_key);
                    const_check_pair_walk(
                        exp,
                        other_remap,
                        step + 1,
                        TargetCursor::Scope {
                            fields: sub.fields,
                            subcommands: sub.subcommands,
                        },
                        captures,
                        next_canon,
                        canon_len + 1,
                        None,
                        is_secret,
                        allow_cli,
                        accepts_flags,
                        same_remap_skip,
                    );
                }
            }
            TargetCursor::Type(ty) => match ty.unwrap_wrappers() {
                TypeSpec::Struct(fields) => {
                    if let Some(f) = const_find_field(fields, seg) {
                        let mut next_canon = canon;
                        next_canon[canon_len] = ExpandedSeg::Literal(f.name);
                        const_check_pair_walk(
                            exp,
                            other_remap,
                            step + 1,
                            TargetCursor::Type(&f.type_spec),
                            captures,
                            next_canon,
                            canon_len + 1,
                            Some(f),
                            is_secret || f.secret || f.type_spec.is_secret(),
                            allow_cli || f.allow_cli,
                            accepts_flags,
                            same_remap_skip,
                        );
                    }
                }
                TypeSpec::Map(inner) => {
                    let mut next_canon = canon;
                    next_canon[canon_len] = ExpandedSeg::Literal(seg);
                    const_check_pair_walk(
                        exp,
                        other_remap,
                        step + 1,
                        TargetCursor::Type(inner),
                        captures,
                        next_canon,
                        canon_len + 1,
                        leaf_field,
                        is_secret || inner.is_secret(),
                        allow_cli,
                        accepts_flags,
                        same_remap_skip,
                    );
                }
                TypeSpec::Enum(variants) => {
                    if let Some(v) = const_find_variant(variants, seg) {
                        let mut next_canon = canon;
                        next_canon[canon_len] = ExpandedSeg::Literal(v.name);
                        let next_cursor = match v.payload {
                            Some(p) => TargetCursor::Type(p),
                            None => TargetCursor::Type(ty),
                        };
                        const_check_pair_walk(
                            exp,
                            other_remap,
                            step + 1,
                            next_cursor,
                            captures,
                            next_canon,
                            canon_len + 1,
                            leaf_field,
                            is_secret,
                            allow_cli,
                            accepts_flags,
                            same_remap_skip,
                        );
                    }
                }
                _ => {}
            },
        },
        RemapSegment::Capture(cap_idx) => match cursor {
            TargetCursor::Scope {
                fields,
                subcommands,
            } => {
                let mut i = 0;
                while i < fields.len() {
                    let f = &fields[i];
                    if !f.positional
                        && f.exposes_on_cli_in(false)
                        && (is_last
                            || const_cursor_accepts_more(
                                TargetCursor::Type(&f.type_spec),
                                other_remap.from[step + 1],
                            ))
                    {
                        let next_caps = captures.set(cap_idx, CaptureBind::Static { cli: f.long });
                        let mut next_canon = canon;
                        next_canon[canon_len] = ExpandedSeg::Literal(f.name);
                        let skip_reborrow = match &mut same_remap_skip {
                            Some((b, c)) => Some((*b, &mut **c)),
                            None => None,
                        };
                        const_check_pair_walk(
                            exp,
                            other_remap,
                            step + 1,
                            TargetCursor::Type(&f.type_spec),
                            next_caps,
                            next_canon,
                            canon_len + 1,
                            Some(f),
                            is_secret || f.secret || f.type_spec.is_secret(),
                            allow_cli || f.allow_cli,
                            accepts_flags,
                            skip_reborrow,
                        );
                    }
                    i += 1;
                }
                if !is_last {
                    let mut s = 0;
                    while s < subcommands.len() {
                        let sub = &subcommands[s];
                        let next_cursor = TargetCursor::Scope {
                            fields: sub.fields,
                            subcommands: sub.subcommands,
                        };
                        if const_cursor_accepts_more(next_cursor, other_remap.from[step + 1]) {
                            let next_caps =
                                captures.set(cap_idx, CaptureBind::Static { cli: sub.name });
                            let mut next_canon = canon;
                            next_canon[canon_len] = ExpandedSeg::Literal(sub.config_key);
                            let skip_reborrow = match &mut same_remap_skip {
                                Some((b, c)) => Some((*b, &mut **c)),
                                None => None,
                            };
                            const_check_pair_walk(
                                exp,
                                other_remap,
                                step + 1,
                                next_cursor,
                                next_caps,
                                next_canon,
                                canon_len + 1,
                                None,
                                is_secret,
                                allow_cli,
                                accepts_flags,
                                skip_reborrow,
                            );
                        }
                        s += 1;
                    }
                }
            }
            TargetCursor::Type(ty) => match ty.unwrap_wrappers() {
                TypeSpec::Map(inner) => {
                    let hint = match leaf_field {
                        Some(f) => f.name,
                        None => "key",
                    };
                    let next_caps = captures.set(cap_idx, CaptureBind::Dynamic { hint });
                    let mut next_canon = canon;
                    next_canon[canon_len] = ExpandedSeg::Dynamic {
                        capture: cap_idx,
                        hint,
                    };
                    const_check_pair_walk(
                        exp,
                        other_remap,
                        step + 1,
                        TargetCursor::Type(inner),
                        next_caps,
                        next_canon,
                        canon_len + 1,
                        leaf_field,
                        is_secret || inner.is_secret(),
                        allow_cli,
                        accepts_flags,
                        same_remap_skip,
                    );
                }
                TypeSpec::Struct(fields) => {
                    let mut i = 0;
                    while i < fields.len() {
                        let f = &fields[i];
                        if !f.positional
                            && f.exposes_on_cli_in(false)
                            && (is_last
                                || const_cursor_accepts_more(
                                    TargetCursor::Type(&f.type_spec),
                                    other_remap.from[step + 1],
                                ))
                        {
                            let next_caps =
                                captures.set(cap_idx, CaptureBind::Static { cli: f.long });
                            let mut next_canon = canon;
                            next_canon[canon_len] = ExpandedSeg::Literal(f.name);
                            let skip_reborrow = match &mut same_remap_skip {
                                Some((b, c)) => Some((*b, &mut **c)),
                                None => None,
                            };
                            const_check_pair_walk(
                                exp,
                                other_remap,
                                step + 1,
                                TargetCursor::Type(&f.type_spec),
                                next_caps,
                                next_canon,
                                canon_len + 1,
                                Some(f),
                                is_secret || f.secret || f.type_spec.is_secret(),
                                allow_cli || f.allow_cli,
                                accepts_flags,
                                skip_reborrow,
                            );
                        }
                        i += 1;
                    }
                }
                TypeSpec::Enum(variants) => {
                    let mut i = 0;
                    while i < variants.len() {
                        let v = &variants[i];
                        let next_caps = captures.set(cap_idx, CaptureBind::Static { cli: v.name });
                        let mut next_canon = canon;
                        next_canon[canon_len] = ExpandedSeg::Literal(v.name);
                        if let Some(payload) = v.payload {
                            if is_last
                                || const_cursor_accepts_more(
                                    TargetCursor::Type(payload),
                                    other_remap.from[step + 1],
                                )
                            {
                                let skip_reborrow = match &mut same_remap_skip {
                                    Some((b, c)) => Some((*b, &mut **c)),
                                    None => None,
                                };
                                const_check_pair_walk(
                                    exp,
                                    other_remap,
                                    step + 1,
                                    TargetCursor::Type(payload),
                                    next_caps,
                                    next_canon,
                                    canon_len + 1,
                                    leaf_field,
                                    is_secret || payload.is_secret(),
                                    allow_cli,
                                    accepts_flags,
                                    skip_reborrow,
                                );
                            }
                        } else if is_last {
                            let skip_reborrow = match &mut same_remap_skip {
                                Some((b, c)) => Some((*b, &mut **c)),
                                None => None,
                            };
                            const_check_pair_walk(
                                exp,
                                other_remap,
                                step + 1,
                                TargetCursor::Type(ty),
                                next_caps,
                                next_canon,
                                canon_len + 1,
                                leaf_field,
                                is_secret,
                                allow_cli,
                                accepts_flags,
                                skip_reborrow,
                            );
                        }
                        i += 1;
                    }
                }
                _ => {}
            },
        },
    }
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

    if const_tail_overlaps_cursor(longer_tail, shorter_cursor) {
        Some("clic: overlapping CLI remap prefixes")
    } else {
        None
    }
}

/// Whether `tail` (non-empty) collides with any CLI-exposed child of `cursor`
/// (with no exclusions — used when `cursor` is the target of an active remap).
const fn const_tail_overlaps_cursor(tail: &[ExpandedSeg], cursor: TargetCursor) -> bool {
    match tail[0] {
        ExpandedSeg::Dynamic { .. } => match cursor {
            TargetCursor::Scope {
                fields,
                subcommands,
            } => !fields.is_empty() || !subcommands.is_empty(),
            TargetCursor::Type(ty) => match ty.unwrap_wrappers() {
                TypeSpec::Struct(fields) => !fields.is_empty(),
                _ => true,
            },
        },
        ExpandedSeg::Literal(name) => match cursor {
            TargetCursor::Scope {
                fields,
                subcommands,
            } => {
                if let Some(f) = const_find_field(fields, name)
                    && !f.positional
                    && f.exposes_on_cli_in(false)
                {
                    if tail.len() == 1 {
                        return true;
                    }
                    return const_tail_overlaps_cursor(
                        tail.split_at(1).1,
                        TargetCursor::Type(&f.type_spec),
                    );
                }
                if let Some(sub) = const_find_subcommand(subcommands, name) {
                    if tail.len() == 1 {
                        return true;
                    }
                    return const_tail_overlaps_cursor(
                        tail.split_at(1).1,
                        TargetCursor::Scope {
                            fields: sub.fields,
                            subcommands: sub.subcommands,
                        },
                    );
                }
                false
            }
            TargetCursor::Type(ty) => match ty.unwrap_wrappers() {
                TypeSpec::Struct(fields) => {
                    if let Some(f) = const_find_field(fields, name)
                        && !f.positional
                        && f.exposes_on_cli_in(false)
                    {
                        if tail.len() == 1 {
                            return true;
                        }
                        return const_tail_overlaps_cursor(
                            tail.split_at(1).1,
                            TargetCursor::Type(&f.type_spec),
                        );
                    }
                    false
                }
                TypeSpec::Map(_) => true,
                TypeSpec::Enum(variants) => {
                    let mut has_payload = false;
                    let mut i = 0;
                    while i < variants.len() {
                        if let Some(payload) = variants[i].payload {
                            has_payload = true;
                            if cli_seg_eq(variants[i].name, name) {
                                if tail.len() == 1 {
                                    return true;
                                }
                                return const_tail_overlaps_cursor(
                                    tail.split_at(1).1,
                                    TargetCursor::Type(payload),
                                );
                            }
                        }
                        i += 1;
                    }
                    !has_payload
                }
                _ => true,
            },
        },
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
// Runtime remap expansion, schema validation, CLI matching & exclusive checks
// ---------------------------------------------------------------------------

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
        if let Err(msg) = check_remap_syntax_runtime(remap) {
            if let Some(list) = issues.as_deref_mut() {
                list.push(Issue::new(
                    ErrorKind::Usage,
                    format!("`{scope_name}`: {msg}"),
                ));
            }
            continue;
        }
        let before = out.len();
        expand_remap_runtime(
            scope_name,
            remap,
            0,
            TargetCursor::Scope {
                fields,
                subcommands,
            },
            CaptureTable::EMPTY,
            [ConstExpanded::DUMMY_SEG; MAX_REMAP_SEGS],
            0,
            None,
            false,
            false,
            &mut out,
            &mut issues,
        );
        if out.len() == before
            && let Some(list) = issues.as_deref_mut()
        {
            list.push(Issue::new(
                ErrorKind::Usage,
                format!("`{scope_name}`: remap capture matched no CLI-usable fields or variants"),
            ));
        }
    }
    out
}

fn check_remap_syntax_runtime(remap: &RemapSpec) -> Result<(), String> {
    if remap.from.is_empty() || remap.to.is_empty() {
        return Err("remap `from` and `to` paths must not be empty".into());
    }
    if remap.from.len() > MAX_REMAP_SEGS || remap.to.len() > MAX_REMAP_SEGS {
        return Err(format!(
            "remap path exceeds maximum depth of {MAX_REMAP_SEGS} segments"
        ));
    }
    let mut from_counts = [0u8; MAX_REMAP_CAPTURES];
    let mut to_counts = [0u8; MAX_REMAP_CAPTURES];
    let mut max_cap = 0usize;

    for seg in remap.from {
        match *seg {
            RemapSegment::Literal("") => {
                return Err("remap `from` segment must not be empty".into());
            }
            RemapSegment::Capture(n) => {
                if n == 0 || usize::from(n) > MAX_REMAP_CAPTURES {
                    return Err(format!(
                        "remap capture `{{{n}}}` out of range (expected 1..={MAX_REMAP_CAPTURES})"
                    ));
                }
                from_counts[usize::from(n) - 1] += 1;
                max_cap = max_cap.max(usize::from(n));
            }
            RemapSegment::Literal(_) => {}
        }
    }
    for seg in remap.to {
        match *seg {
            RemapSegment::Literal("") => {
                return Err("remap `to` segment must not be empty".into());
            }
            RemapSegment::Capture(n) => {
                if n == 0 || usize::from(n) > MAX_REMAP_CAPTURES {
                    return Err(format!(
                        "remap capture `{{{n}}}` out of range (expected 1..={MAX_REMAP_CAPTURES})"
                    ));
                }
                to_counts[usize::from(n) - 1] += 1;
                max_cap = max_cap.max(usize::from(n));
            }
            RemapSegment::Literal(_) => {}
        }
    }
    for c in 0..max_cap {
        if from_counts[c] != 1 || to_counts[c] != 1 {
            return Err(format!(
                "remap captures must be a 1-to-1 bijection between `from` and `to` (issue with capture `{{{}}}`)",
                c + 1
            ));
        }
    }
    if remap.short.is_some()
        && (max_cap != 0 || remap.to.len() != 1 || !matches!(remap.to[0], RemapSegment::Literal(_)))
    {
        return Err(
            "remap `short` flag is only supported on concrete single-segment leaf remaps".into(),
        );
    }
    if remap.from.len() == remap.to.len()
        && remap
            .from
            .iter()
            .zip(remap.to.iter())
            .all(|(a, b)| match (a, b) {
                (RemapSegment::Literal(sa), RemapSegment::Literal(sb)) => cli_seg_eq(sa, sb),
                (RemapSegment::Capture(ca), RemapSegment::Capture(cb)) => ca == cb,
                _ => false,
            })
    {
        return Err("remap `from` and `to` must not be identical".into());
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn expand_remap_runtime(
    scope_name: &str,
    remap: &RemapSpec,
    step: usize,
    cursor: TargetCursor,
    captures: CaptureTable,
    canon: [ExpandedSeg; MAX_REMAP_SEGS],
    canon_len: usize,
    leaf_field: Option<&'static FieldSpec>,
    is_secret: bool,
    allow_cli: bool,
    out: &mut Vec<ExpandedRemap>,
    issues: &mut Option<&mut Vec<Issue>>,
) {
    if step == remap.from.len() {
        let built = const_build_expanded(
            remap, cursor, captures, canon, canon_len, leaf_field, is_secret, allow_cli,
        );
        out.push(ExpandedRemap::from_const(&built));
        return;
    }

    let is_last = step + 1 == remap.from.len();
    match remap.from[step] {
        RemapSegment::Literal(seg) => match cursor {
            TargetCursor::Scope {
                fields,
                subcommands,
            } => {
                if let Some(f) = const_find_field(fields, seg) {
                    if f.positional {
                        push_issue(
                            issues,
                            format!(
                                "`{scope_name}`: cannot remap positional argument `{}`",
                                f.name
                            ),
                        );
                        return;
                    }
                    if !f.source.allows(SourceKind::Cli) {
                        push_issue(
                            issues,
                            format!(
                                "`{scope_name}`: cannot remap field `{}` explicitly disabled on CLI",
                                f.name
                            ),
                        );
                        return;
                    }
                    let mut next_canon = canon;
                    next_canon[canon_len] = ExpandedSeg::Literal(f.name);
                    expand_remap_runtime(
                        scope_name,
                        remap,
                        step + 1,
                        TargetCursor::Type(&f.type_spec),
                        captures,
                        next_canon,
                        canon_len + 1,
                        Some(f),
                        is_secret || f.secret || f.type_spec.is_secret(),
                        allow_cli || f.allow_cli,
                        out,
                        issues,
                    );
                } else if let Some(sub) = const_find_subcommand(subcommands, seg) {
                    let mut next_canon = canon;
                    next_canon[canon_len] = ExpandedSeg::Literal(sub.config_key);
                    expand_remap_runtime(
                        scope_name,
                        remap,
                        step + 1,
                        TargetCursor::Scope {
                            fields: sub.fields,
                            subcommands: sub.subcommands,
                        },
                        captures,
                        next_canon,
                        canon_len + 1,
                        None,
                        is_secret,
                        allow_cli,
                        out,
                        issues,
                    );
                } else {
                    push_issue(
                        issues,
                        format!("`{scope_name}`: remap `from` references unknown segment `{seg}`"),
                    );
                }
            }
            TargetCursor::Type(ty) => match ty.unwrap_wrappers() {
                TypeSpec::Struct(fields) => {
                    let Some(f) = const_find_field(fields, seg) else {
                        push_issue(
                            issues,
                            format!(
                                "`{scope_name}`: remap `from` references unknown nested field `{seg}`"
                            ),
                        );
                        return;
                    };
                    if f.positional {
                        push_issue(
                            issues,
                            format!(
                                "`{scope_name}`: cannot remap positional argument `{}`",
                                f.name
                            ),
                        );
                        return;
                    }
                    if !f.source.allows(SourceKind::Cli) {
                        push_issue(
                            issues,
                            format!(
                                "`{scope_name}`: cannot remap field `{}` explicitly disabled on CLI",
                                f.name
                            ),
                        );
                        return;
                    }
                    let mut next_canon = canon;
                    next_canon[canon_len] = ExpandedSeg::Literal(f.name);
                    expand_remap_runtime(
                        scope_name,
                        remap,
                        step + 1,
                        TargetCursor::Type(&f.type_spec),
                        captures,
                        next_canon,
                        canon_len + 1,
                        Some(f),
                        is_secret || f.secret || f.type_spec.is_secret(),
                        allow_cli || f.allow_cli,
                        out,
                        issues,
                    );
                }
                TypeSpec::Map(inner) => {
                    let mut next_canon = canon;
                    next_canon[canon_len] = ExpandedSeg::Literal(seg);
                    expand_remap_runtime(
                        scope_name,
                        remap,
                        step + 1,
                        TargetCursor::Type(inner),
                        captures,
                        next_canon,
                        canon_len + 1,
                        leaf_field,
                        is_secret || inner.is_secret(),
                        allow_cli,
                        out,
                        issues,
                    );
                }
                TypeSpec::Enum(variants) => {
                    let Some(v) = const_find_variant(variants, seg) else {
                        push_issue(
                            issues,
                            format!(
                                "`{scope_name}`: remap `from` references unknown enum variant `{seg}`"
                            ),
                        );
                        return;
                    };
                    let mut next_canon = canon;
                    next_canon[canon_len] = ExpandedSeg::Literal(v.name);
                    match v.payload {
                        Some(payload) => expand_remap_runtime(
                            scope_name,
                            remap,
                            step + 1,
                            TargetCursor::Type(payload),
                            captures,
                            next_canon,
                            canon_len + 1,
                            leaf_field,
                            is_secret || payload.is_secret(),
                            allow_cli,
                            out,
                            issues,
                        ),
                        None if is_last => expand_remap_runtime(
                            scope_name,
                            remap,
                            step + 1,
                            TargetCursor::Type(ty),
                            captures,
                            next_canon,
                            canon_len + 1,
                            leaf_field,
                            is_secret,
                            allow_cli,
                            out,
                            issues,
                        ),
                        None => push_issue(
                            issues,
                            format!(
                                "`{scope_name}`: remap `from` cannot descend into unit enum variant `{}`",
                                v.name
                            ),
                        ),
                    }
                }
                _ => push_issue(
                    issues,
                    format!(
                        "`{scope_name}`: remap `from` cannot descend into leaf segment `{seg}`"
                    ),
                ),
            },
        },
        RemapSegment::Capture(cap_idx) => match cursor {
            TargetCursor::Scope {
                fields,
                subcommands,
            } => {
                for f in fields {
                    if !f.positional
                        && f.exposes_on_cli_in(false)
                        && (is_last
                            || const_cursor_accepts_more(
                                TargetCursor::Type(&f.type_spec),
                                remap.from[step + 1],
                            ))
                    {
                        let next_caps = captures.set(cap_idx, CaptureBind::Static { cli: f.long });
                        let mut next_canon = canon;
                        next_canon[canon_len] = ExpandedSeg::Literal(f.name);
                        expand_remap_runtime(
                            scope_name,
                            remap,
                            step + 1,
                            TargetCursor::Type(&f.type_spec),
                            next_caps,
                            next_canon,
                            canon_len + 1,
                            Some(f),
                            is_secret || f.secret || f.type_spec.is_secret(),
                            allow_cli || f.allow_cli,
                            out,
                            issues,
                        );
                    }
                }
                if !is_last {
                    for sub in subcommands {
                        let next_cursor = TargetCursor::Scope {
                            fields: sub.fields,
                            subcommands: sub.subcommands,
                        };
                        if const_cursor_accepts_more(next_cursor, remap.from[step + 1]) {
                            let next_caps =
                                captures.set(cap_idx, CaptureBind::Static { cli: sub.name });
                            let mut next_canon = canon;
                            next_canon[canon_len] = ExpandedSeg::Literal(sub.config_key);
                            expand_remap_runtime(
                                scope_name,
                                remap,
                                step + 1,
                                next_cursor,
                                next_caps,
                                next_canon,
                                canon_len + 1,
                                None,
                                is_secret,
                                allow_cli,
                                out,
                                issues,
                            );
                        }
                    }
                }
            }
            TargetCursor::Type(ty) => match ty.unwrap_wrappers() {
                TypeSpec::Map(inner) => {
                    let hint = leaf_field.map_or("key", |f| f.name);
                    let next_caps = captures.set(cap_idx, CaptureBind::Dynamic { hint });
                    let mut next_canon = canon;
                    next_canon[canon_len] = ExpandedSeg::Dynamic {
                        capture: cap_idx,
                        hint,
                    };
                    expand_remap_runtime(
                        scope_name,
                        remap,
                        step + 1,
                        TargetCursor::Type(inner),
                        next_caps,
                        next_canon,
                        canon_len + 1,
                        leaf_field,
                        is_secret || inner.is_secret(),
                        allow_cli,
                        out,
                        issues,
                    );
                }
                TypeSpec::Struct(fields) => {
                    for f in *fields {
                        if !f.positional
                            && f.exposes_on_cli_in(false)
                            && (is_last
                                || const_cursor_accepts_more(
                                    TargetCursor::Type(&f.type_spec),
                                    remap.from[step + 1],
                                ))
                        {
                            let next_caps =
                                captures.set(cap_idx, CaptureBind::Static { cli: f.long });
                            let mut next_canon = canon;
                            next_canon[canon_len] = ExpandedSeg::Literal(f.name);
                            expand_remap_runtime(
                                scope_name,
                                remap,
                                step + 1,
                                TargetCursor::Type(&f.type_spec),
                                next_caps,
                                next_canon,
                                canon_len + 1,
                                Some(f),
                                is_secret || f.secret || f.type_spec.is_secret(),
                                allow_cli || f.allow_cli,
                                out,
                                issues,
                            );
                        }
                    }
                }
                TypeSpec::Enum(variants) => {
                    for v in *variants {
                        let next_caps = captures.set(cap_idx, CaptureBind::Static { cli: v.name });
                        let mut next_canon = canon;
                        next_canon[canon_len] = ExpandedSeg::Literal(v.name);
                        if let Some(payload) = v.payload {
                            if is_last
                                || const_cursor_accepts_more(
                                    TargetCursor::Type(payload),
                                    remap.from[step + 1],
                                )
                            {
                                expand_remap_runtime(
                                    scope_name,
                                    remap,
                                    step + 1,
                                    TargetCursor::Type(payload),
                                    next_caps,
                                    next_canon,
                                    canon_len + 1,
                                    leaf_field,
                                    is_secret || payload.is_secret(),
                                    allow_cli,
                                    out,
                                    issues,
                                );
                            }
                        } else if is_last {
                            expand_remap_runtime(
                                scope_name,
                                remap,
                                step + 1,
                                TargetCursor::Type(ty),
                                next_caps,
                                next_canon,
                                canon_len + 1,
                                leaf_field,
                                is_secret,
                                allow_cli,
                                out,
                                issues,
                            );
                        }
                    }
                }
                _ => push_issue(
                    issues,
                    format!(
                        "`{scope_name}`: remap capture `{{{cap_idx}}}` can only match a `BTreeMap`, struct, subcommand, or enum"
                    ),
                ),
            },
        },
    }
}

fn push_issue(issues: &mut Option<&mut Vec<Issue>>, msg: String) {
    if let Some(list) = issues.as_deref_mut() {
        list.push(Issue::new(ErrorKind::Usage, msg));
    }
}

/// Runtime descriptor of an enclosing scope used by [`validate_scope_remaps`].
pub(crate) struct RuntimeScopeView {
    pub fields: &'static [FieldSpec],
    pub remaps: &'static [RemapSpec],
    pub expanded: Vec<ExpandedRemap>,
    pub no_cli: bool,
    pub canon: Vec<&'static str>,
}

/// Validates all remaps in `scope_name` against built-ins, fields, subcommands,
/// ancestor scopes, descendant subcommands, and all other remaps, collecting
/// every conflict into `issues`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn validate_scope_remaps(
    scope_name: &str,
    fields: &'static [FieldSpec],
    subcommands: &'static [SubcommandSpec],
    remaps: &'static [RemapSpec],
    scope_no_cli: bool,
    scope_canon: &[&'static str],
    ancestors: &[RuntimeScopeView],
    meta: &MetaConfig,
    has_version: bool,
    has_discover: bool,
    overrides: OverrideSyntax,
    issues: &mut Vec<Issue>,
) -> Vec<ExpandedRemap> {
    let expanded = expand_scope_remaps(scope_name, fields, subcommands, remaps, Some(issues));
    let accepts_flags = overrides.accepts_flags();

    let all_excl = |canon: &[&str]| -> bool {
        if remaps_exclude_canon(remaps, scope_canon.len(), canon) {
            return true;
        }
        ancestors
            .iter()
            .any(|anc| remaps_exclude_canon(anc.remaps, anc.canon.len(), canon))
    };

    for (idx, exp) in expanded.iter().enumerate() {
        let alias_disp = exp.format_alias();
        let Some(ExpandedSeg::Literal(root_seg)) = exp.alias.first().copied() else {
            issues.push(Issue::new(
                ErrorKind::Usage,
                format!(
                    "`{scope_name}`: remap `{alias_disp}` cannot start with a dynamic BTreeMap capture; \
                     use a static prefix (such as `f.*`) or place a static segment first (such as `{{2}}.{{1}}`)"
                ),
            ));
            continue;
        };

        if exp.short.is_some() && exp.cursor.is_container() {
            issues.push(Issue::new(
                ErrorKind::Usage,
                format!(
                    "`{scope_name}`: remap `{alias_disp}` cannot bind a short flag to a container target"
                ),
            ));
        }

        // 1. Built-in flags.
        if accepts_flags {
            if meta.has_builtin_long(has_version, has_discover, root_seg) {
                issues.push(Issue::new(
                    ErrorKind::Usage,
                    format!(
                        "`{scope_name}`: remap `--{alias_disp}` collides with built-in `--{root_seg}`"
                    ),
                ));
            }
            if exp.alias.len() == 1
                && exp.cursor.is_bool()
                && has_builtin_negated(meta, has_version, has_discover, root_seg)
            {
                issues.push(Issue::new(
                    ErrorKind::Usage,
                    format!(
                        "`{scope_name}`: boolean remap `--no-{root_seg}` collides with a built-in flag"
                    ),
                ));
            }
            if let Some(ch) = exp.short
                && meta.has_builtin_short(has_version, ch)
            {
                issues.push(Issue::new(
                    ErrorKind::Usage,
                    format!(
                        "`{scope_name}`: remap short flag `-{ch}` collides with built-in `-{ch}`"
                    ),
                ));
            }
        }

        // 2. Own scope fields & subcommands.
        runtime_check_against_scope(
            scope_name,
            exp,
            fields,
            subcommands,
            scope_no_cli,
            scope_canon,
            &all_excl,
            accepts_flags,
            issues,
        );

        // 3. Ancestor scopes' fields & remaps.
        let exp_const = to_const_expanded(exp);
        for anc in ancestors {
            runtime_check_against_fields_only(
                scope_name,
                exp,
                anc.fields,
                anc.no_cli,
                &anc.canon,
                &all_excl,
                accepts_flags,
                issues,
            );
            for anc_exp in &anc.expanded {
                if let Some(reason) = const_pair_collision_reason(
                    &exp_const,
                    &to_const_expanded(anc_exp),
                    accepts_flags,
                ) {
                    issues.push(Issue::new(
                        ErrorKind::Usage,
                        format!(
                            "`{scope_name}`: remap `{alias_disp}` collides with inherited remap `{}` ({reason})",
                            anc_exp.format_alias()
                        ),
                    ));
                }
            }
        }

        // 4. Descendant subcommands' fields.
        runtime_check_against_descendants(
            scope_name,
            exp,
            subcommands,
            scope_no_cli,
            scope_canon,
            &all_excl,
            accepts_flags,
            issues,
        );

        // 5. Other remaps in this scope.
        for other in &expanded[idx + 1..] {
            if let Some(reason) =
                const_pair_collision_reason(&exp_const, &to_const_expanded(other), accepts_flags)
            {
                issues.push(Issue::new(
                    ErrorKind::Usage,
                    format!(
                        "`{scope_name}`: remap `{alias_disp}` collides with remap `{}` ({reason})",
                        other.format_alias()
                    ),
                ));
            }
        }
    }

    expanded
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

#[allow(clippy::too_many_arguments)]
fn runtime_check_against_scope(
    scope_name: &str,
    exp: &ExpandedRemap,
    fields: &'static [FieldSpec],
    subcommands: &'static [SubcommandSpec],
    scope_no_cli: bool,
    scope_canon: &[&'static str],
    is_excl: &dyn Fn(&[&str]) -> bool,
    accepts_flags: bool,
    issues: &mut Vec<Issue>,
) {
    runtime_check_against_fields_only(
        scope_name,
        exp,
        fields,
        scope_no_cli,
        scope_canon,
        is_excl,
        accepts_flags,
        issues,
    );
    if let ExpandedSeg::Literal(name) = exp.alias[0] {
        for sub in subcommands {
            if cli_seg_eq(sub.name, name) || cli_seg_eq(sub.config_key, name) {
                let mut next = scope_canon.to_vec();
                next.push(sub.config_key);
                if !is_excl(&next) {
                    if exp.alias.len() == 1 {
                        issues.push(Issue::new(
                            ErrorKind::Usage,
                            format!(
                                "`{scope_name}`: remap `{}` collides with subcommand `{}`",
                                exp.format_alias(),
                                sub.name
                            ),
                        ));
                    } else {
                        runtime_check_tail_against_cursor(
                            scope_name,
                            exp,
                            &exp.alias[1..],
                            TargetCursor::Scope {
                                fields: sub.fields,
                                subcommands: sub.subcommands,
                            },
                            scope_no_cli || sub.no_cli,
                            &next,
                            is_excl,
                            issues,
                        );
                    }
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn runtime_check_against_fields_only(
    scope_name: &str,
    exp: &ExpandedRemap,
    fields: &'static [FieldSpec],
    scope_no_cli: bool,
    scope_canon: &[&'static str],
    is_excl: &dyn Fn(&[&str]) -> bool,
    accepts_flags: bool,
    issues: &mut Vec<Issue>,
) {
    let ExpandedSeg::Literal(root_seg) = exp.alias[0] else {
        return;
    };
    for f in fields {
        if f.positional || !f.exposes_on_cli_in(scope_no_cli) {
            continue;
        }
        let mut next = scope_canon.to_vec();
        next.push(f.name);
        if is_excl(&next) {
            continue;
        }
        if accepts_flags
            && let Some(ch) = exp.short
            && f.short == Some(ch)
        {
            issues.push(Issue::new(
                ErrorKind::Usage,
                format!(
                    "`{scope_name}`: remap short flag `-{ch}` collides with field `{}` (`-{ch}`)",
                    f.name
                ),
            ));
        }
        if accepts_flags && exp.alias.len() == 1 {
            if exp.cursor.is_bool() && str_eq_no_prefix(f.long, root_seg) {
                issues.push(Issue::new(
                    ErrorKind::Usage,
                    format!(
                        "`{scope_name}`: boolean remap `--no-{root_seg}` collides with option `--{}`",
                        f.long
                    ),
                ));
            }
            if f.type_spec.is_bool() && str_eq_no_prefix(root_seg, f.long) {
                issues.push(Issue::new(
                    ErrorKind::Usage,
                    format!(
                        "`{scope_name}`: remap `--{root_seg}` collides with boolean negation `--no-{}`",
                        f.long
                    ),
                ));
            }
        }
        if cli_seg_eq(f.long, root_seg) || cli_seg_eq(f.name, root_seg) {
            if exp.alias.len() == 1 {
                issues.push(Issue::new(
                    ErrorKind::Usage,
                    format!(
                        "`{scope_name}`: remap `{}` collides with option `--{}`",
                        exp.format_alias(),
                        f.long
                    ),
                ));
            } else {
                runtime_check_tail_against_cursor(
                    scope_name,
                    exp,
                    &exp.alias[1..],
                    TargetCursor::Type(&f.type_spec),
                    false,
                    &next,
                    is_excl,
                    issues,
                );
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn runtime_check_against_descendants(
    scope_name: &str,
    exp: &ExpandedRemap,
    subcommands: &'static [SubcommandSpec],
    parent_no_cli: bool,
    parent_canon: &[&'static str],
    is_excl: &dyn Fn(&[&str]) -> bool,
    accepts_flags: bool,
    issues: &mut Vec<Issue>,
) {
    for sub in subcommands {
        let sub_no_cli = parent_no_cli || sub.no_cli;
        let mut sub_canon = parent_canon.to_vec();
        sub_canon.push(sub.config_key);
        let sub_excl = |canon: &[&str]| -> bool {
            is_excl(canon) || remaps_exclude_canon(sub.remaps, sub_canon.len(), canon)
        };
        runtime_check_against_scope(
            scope_name,
            exp,
            sub.fields,
            sub.subcommands,
            sub_no_cli,
            &sub_canon,
            &sub_excl,
            accepts_flags,
            issues,
        );
        runtime_check_against_descendants(
            scope_name,
            exp,
            sub.subcommands,
            sub_no_cli,
            &sub_canon,
            &sub_excl,
            accepts_flags,
            issues,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn runtime_check_tail_against_cursor(
    scope_name: &str,
    exp: &ExpandedRemap,
    tail: &[ExpandedSeg],
    cursor: TargetCursor,
    scope_no_cli: bool,
    canon: &[&'static str],
    is_excl: &dyn Fn(&[&str]) -> bool,
    issues: &mut Vec<Issue>,
) {
    let alias_disp = exp.format_alias();
    let canon_disp = format_path(canon.iter().copied());
    match tail[0] {
        ExpandedSeg::Dynamic { .. } => match cursor {
            TargetCursor::Scope {
                fields,
                subcommands,
            } => {
                if runtime_scope_has_active_cli(fields, subcommands, scope_no_cli, canon, is_excl) {
                    issues.push(Issue::new(
                        ErrorKind::Usage,
                        format!(
                            "`{scope_name}`: dynamic remap `{alias_disp}` cannot share namespace `{canon_disp}` with static siblings"
                        ),
                    ));
                }
            }
            TargetCursor::Type(ty) => match ty.unwrap_wrappers() {
                TypeSpec::Struct(fields) => {
                    if runtime_scope_has_active_cli(fields, &[], false, canon, is_excl) {
                        issues.push(Issue::new(
                            ErrorKind::Usage,
                            format!(
                                "`{scope_name}`: dynamic remap `{alias_disp}` cannot share struct namespace `{canon_disp}` with static fields"
                            ),
                        ));
                    }
                }
                TypeSpec::Map(_) => {
                    issues.push(Issue::new(
                        ErrorKind::Usage,
                        format!(
                            "`{scope_name}`: dynamic remap `{alias_disp}` collides with BTreeMap `{canon_disp}`"
                        ),
                    ));
                }
                TypeSpec::Enum(variants) if !variants.is_empty() => {
                    issues.push(Issue::new(
                        ErrorKind::Usage,
                        format!(
                            "`{scope_name}`: dynamic remap `{alias_disp}` cannot share namespace `{canon_disp}` with enum variants"
                        ),
                    ));
                }
                _ => {
                    issues.push(Issue::new(
                        ErrorKind::Usage,
                        format!(
                            "`{scope_name}`: remap `{alias_disp}` descends under leaf option `{canon_disp}`"
                        ),
                    ));
                }
            },
        },
        ExpandedSeg::Literal(name) => match cursor {
            TargetCursor::Scope {
                fields,
                subcommands,
            } => {
                for f in fields {
                    if !f.positional
                        && f.exposes_on_cli_in(scope_no_cli)
                        && (cli_seg_eq(f.long, name) || cli_seg_eq(f.name, name))
                    {
                        let mut next = canon.to_vec();
                        next.push(f.name);
                        if !is_excl(&next) {
                            if tail.len() == 1 {
                                issues.push(Issue::new(
                                    ErrorKind::Usage,
                                    format!(
                                        "`{scope_name}`: remap `{alias_disp}` collides with existing path `{}`",
                                        format_path(next.iter().copied())
                                    ),
                                ));
                            } else {
                                runtime_check_tail_against_cursor(
                                    scope_name,
                                    exp,
                                    &tail[1..],
                                    TargetCursor::Type(&f.type_spec),
                                    false,
                                    &next,
                                    is_excl,
                                    issues,
                                );
                            }
                        }
                    }
                }
                for sub in subcommands {
                    if cli_seg_eq(sub.name, name) || cli_seg_eq(sub.config_key, name) {
                        let mut next = canon.to_vec();
                        next.push(sub.config_key);
                        if !is_excl(&next) {
                            if tail.len() == 1 {
                                issues.push(Issue::new(
                                    ErrorKind::Usage,
                                    format!(
                                        "`{scope_name}`: remap `{alias_disp}` collides with subcommand `{}`",
                                        sub.name
                                    ),
                                ));
                            } else {
                                runtime_check_tail_against_cursor(
                                    scope_name,
                                    exp,
                                    &tail[1..],
                                    TargetCursor::Scope {
                                        fields: sub.fields,
                                        subcommands: sub.subcommands,
                                    },
                                    scope_no_cli || sub.no_cli,
                                    &next,
                                    is_excl,
                                    issues,
                                );
                            }
                        }
                    }
                }
            }
            TargetCursor::Type(ty) => match ty.unwrap_wrappers() {
                TypeSpec::Struct(fields) => {
                    for f in *fields {
                        if !f.positional
                            && f.exposes_on_cli_in(false)
                            && (cli_seg_eq(f.long, name) || cli_seg_eq(f.name, name))
                        {
                            let mut next = canon.to_vec();
                            next.push(f.name);
                            if !is_excl(&next) {
                                if tail.len() == 1 {
                                    issues.push(Issue::new(
                                        ErrorKind::Usage,
                                        format!(
                                            "`{scope_name}`: remap `{alias_disp}` collides with struct field `{}`",
                                            format_path(next.iter().copied())
                                        ),
                                    ));
                                } else {
                                    runtime_check_tail_against_cursor(
                                        scope_name,
                                        exp,
                                        &tail[1..],
                                        TargetCursor::Type(&f.type_spec),
                                        false,
                                        &next,
                                        is_excl,
                                        issues,
                                    );
                                }
                            }
                        }
                    }
                }
                TypeSpec::Map(_) => {
                    issues.push(Issue::new(
                        ErrorKind::Usage,
                        format!(
                            "`{scope_name}`: remap `{alias_disp}` descends into active BTreeMap `{canon_disp}`"
                        ),
                    ));
                }
                TypeSpec::Enum(variants) => {
                    let mut has_payload = false;
                    for v in *variants {
                        if let Some(payload) = v.payload {
                            has_payload = true;
                            if cli_seg_eq(v.name, name) {
                                let mut next = canon.to_vec();
                                next.push(v.name);
                                if !is_excl(&next) {
                                    if tail.len() == 1 {
                                        issues.push(Issue::new(
                                            ErrorKind::Usage,
                                            format!(
                                                "`{scope_name}`: remap `{alias_disp}` collides with enum variant `{}`",
                                                v.name
                                            ),
                                        ));
                                    } else {
                                        runtime_check_tail_against_cursor(
                                            scope_name,
                                            exp,
                                            &tail[1..],
                                            TargetCursor::Type(payload),
                                            false,
                                            &next,
                                            is_excl,
                                            issues,
                                        );
                                    }
                                }
                            }
                        }
                    }
                    if !has_payload {
                        issues.push(Issue::new(
                            ErrorKind::Usage,
                            format!(
                                "`{scope_name}`: remap `{alias_disp}` descends under leaf enum `{canon_disp}`"
                            ),
                        ));
                    }
                }
                _ => {
                    issues.push(Issue::new(
                        ErrorKind::Usage,
                        format!(
                            "`{scope_name}`: remap `{alias_disp}` descends under leaf option `{canon_disp}`"
                        ),
                    ));
                }
            },
        },
    }
}

fn runtime_scope_has_active_cli(
    fields: &[FieldSpec],
    subcommands: &[SubcommandSpec],
    scope_no_cli: bool,
    canon: &[&'static str],
    is_excl: &dyn Fn(&[&str]) -> bool,
) -> bool {
    for f in fields {
        if !f.positional && f.exposes_on_cli_in(scope_no_cli) {
            let mut next = canon.to_vec();
            next.push(f.name);
            if !is_excl(&next) {
                return true;
            }
        }
    }
    for sub in subcommands {
        let mut next = canon.to_vec();
        next.push(sub.config_key);
        if !is_excl(&next) {
            return true;
        }
    }
    false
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
    for depth in (0..active_subs.len()).rev() {
        let sub = active_subs[depth];
        if sub.remaps.is_empty() {
            continue;
        }
        let expanded = expand_scope_remaps(sub.name, sub.fields, sub.subcommands, sub.remaps, None);
        if let Some(exp) = expanded.iter().find(|e| e.short == Some(short)) {
            let mut full_prefix: Vec<String> = active_subs[..=depth]
                .iter()
                .map(|s| s.config_key.to_owned())
                .collect();
            for seg in &exp.canonical {
                if let ExpandedSeg::Literal(lit) = seg {
                    full_prefix.push((*lit).to_owned());
                }
            }
            return Some(RemapMatch {
                canonical_prefix: full_prefix,
                extra_tail: Vec::new(),
                cursor: exp.cursor,
                leaf_field: exp.leaf_field,
                is_secret: exp.is_secret,
                allow_cli: exp.allow_cli,
            });
        }
    }
    if !spec.remaps.is_empty() {
        let expanded =
            expand_scope_remaps(spec.name, spec.fields, spec.subcommands, spec.remaps, None);
        if let Some(exp) = expanded.iter().find(|e| e.short == Some(short)) {
            let full_prefix = exp
                .canonical
                .iter()
                .filter_map(|seg| match seg {
                    ExpandedSeg::Literal(lit) => Some((*lit).to_owned()),
                    ExpandedSeg::Dynamic { .. } => None,
                })
                .collect();
            return Some(RemapMatch {
                canonical_prefix: full_prefix,
                extra_tail: Vec::new(),
                cursor: exp.cursor,
                leaf_field: exp.leaf_field,
                is_secret: exp.is_secret,
                allow_cli: exp.allow_cli,
            });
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
