//! Schema-guided hybrid CLI parser supporting POSIX short/long flags,
//! boolean negation (`--no-flag`), repeatable list flags, countable flags,
//! dotted nested overrides (`--a.b.c=val`), `--unset`, positionals, `--`,
//! subcommand trees, and built-in meta-flags.
//!
//! # Supported CLI grammar
//!
//! - **Long & short flags:** `--port 8080`, `--port=8080`, `-p 8080`, `-p8080`,
//!   and clustered booleans/counters (`-vq`, `-vvv`).
//! - **Boolean negation:** every `bool` flag automatically accepts `--no-<flag>`
//!   as well as `--<flag>=true|false`.
//! - **Lists:** repeat a flag (`--allow a --allow b`) or pass an inline array
//!   (`--allow='["a", "b"]'`). Any CLI occurrence replaces lower-layer lists whole.
//! - **Dotted nested overrides:** `--section.key=value`, `--map.name.field=value`,
//!   or inline tables `--map.name='{ target = "127.0.0.1:80" }'`. Commands may
//!   opt into bare `key=value` / `section.key=value` assignments via
//!   `#[clic(overrides = "bare")]` (reserving `--...` exclusively for built-in
//!   meta-flags) or `#[clic(overrides = "both")]`.
//! - **Removing inherited keys:** `--unset <path>` clears a key written by a
//!   lower layer or earlier CLI argument.
//! - **End-of-flags `--`:** treats all subsequent tokens as positional values.
//!
//! ```rust
//! # #[cfg(feature = "derive")]
//! # fn main() {
//! use clic::{Clic, Outcome};
//!
//! #[derive(Debug, PartialEq, Clic)]
//! struct Nested {
//!     host: String,
//! }
//!
//! #[derive(Debug, PartialEq, Clic)]
//! #[clic(name = "cli-demo")]
//! struct Demo {
//!     #[clic(short = 'v', count, default = 0)]
//!     verbose: u8,
//!     #[clic(default = true)]
//!     strict: bool,
//!     #[clic(default)]
//!     tags: Vec<String>,
//!     net: Nested,
//!     #[clic(positional, default)]
//!     extra: Vec<String>,
//! }
//!
//! let Outcome::Run(parsed) = Demo::parse_from(
//!     [
//!         "-vvv",
//!         "--no-strict",
//!         "--tags", "one",
//!         "--tags", "two",
//!         "--net.host=localhost",
//!         "--",
//!         "-literal",
//!     ],
//!     Vec::<(&str, &str)>::new(),
//! )
//! .unwrap()
//! else {
//!     panic!("expected Run");
//! };
//! assert_eq!(parsed.value.verbose, 3);
//! assert!(!parsed.value.strict);
//! assert_eq!(parsed.value.tags, ["one", "two"]);
//! assert_eq!(parsed.value.net.host, "localhost");
//! assert_eq!(parsed.value.extra, ["-literal"]);
//! # }
//! # #[cfg(not(feature = "derive"))]
//! # fn main() {}
//! ```

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::error::{
    Error, ErrorKind, Issue, Warning, WarningKind, format_deprecated_message, suggest,
};
use crate::format::{parse_inline_value, read_secret_file_node};
use crate::remap::{
    ExpandedSeg, RemapMatch, TargetCursor, expand_scope_remaps, find_exclusive_remap_hint,
    match_cli_remap, match_cli_remap_short,
};
use crate::render::{render_help, render_usage_hint};
use crate::schema::{CommandSpec, FieldSpec, OverrideSyntax, SubcommandSpec, TypeSpec};
use crate::tree::{
    Entry, Node, Origin, Scalar, SourceKind, Table, format_path, parse_key_path, set_at, unset_at,
};

/// Built-in meta-action requested on the CLI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MetaAction {
    Help {
        subcommand_path: Vec<String>,
        detailed: bool,
    },
    Version,
    PrintConfig {
        format: Option<String>,
        diff: bool,
    },
    PrintDefaultConfig {
        format: Option<String>,
        subcommand_path: Vec<String>,
    },
    PrintSchema {
        subcommand_path: Vec<String>,
    },
    Completions {
        shell: String,
    },
}

/// One CLI mutation applied on top of config files and environment variables.
#[derive(Debug, Clone)]
pub enum CliOp {
    /// Sets a key path to an entry.
    Set { path: Vec<String>, entry: Entry },
    /// Pushes one CLI item into a repeatable list flag (first push replaces any
    /// lower-layer list; subsequent pushes append).
    Push { path: Vec<String>, entry: Entry },
    /// Increments a countable flag (`-v`, `-vv`, `-vvv`).
    Count {
        path: Vec<String>,
        origin: Rc<Origin>,
    },
    /// Removes an inherited key (`--unset`).
    Unset {
        path: Vec<String>,
        origin: Rc<Origin>,
    },
}

/// Output of scanning raw CLI arguments against a [`CommandSpec`].
#[derive(Debug, Clone)]
pub struct CliParse {
    /// Active subcommand chain as canonical config keys (such as `["db", "migrate"]`).
    pub subcommands: Vec<String>,
    /// Active subcommand chain as CLI names (such as `["db", "migrate"]`).
    pub subcommand_cli_names: Vec<String>,
    /// Explicit `--config` / `-c` file paths in CLI order.
    pub config_files: Vec<PathBuf>,
    /// Whether `--no-config` was passed.
    pub no_config: bool,
    /// Explicit `--interactive` (`Some(true)`), `--no-interactive` (`Some(false)`), or neither.
    pub interactive: Option<bool>,
    /// Built-in meta-action requested, if any.
    pub meta: Option<MetaAction>,
    /// Ordered mutations to apply onto the merged tree.
    pub ops: Vec<CliOp>,
    /// Non-fatal warnings emitted while scanning CLI arguments (such as
    /// deprecated remap aliases).
    pub warnings: Vec<Warning>,
}

/// Parses `args` (without `argv[0]`) against `spec`.
pub fn parse_args(spec: &CommandSpec, args: &[OsString], cwd: &Path) -> Result<CliParse, Error> {
    parse_args_with_formats(spec, args, cwd, &[])
}

/// Parses `args` against `spec`, recognizing `extra_formats` as optional
/// space-separated format arguments to `--print-config` /
/// `--print-default-config`.
pub(crate) fn parse_args_with_formats(
    spec: &CommandSpec,
    args: &[OsString],
    cwd: &Path,
    extra_formats: &[&str],
) -> Result<CliParse, Error> {
    let mut out = CliParse {
        subcommands: Vec::new(),
        subcommand_cli_names: Vec::new(),
        config_files: Vec::new(),
        no_config: false,
        interactive: None,
        meta: None,
        ops: Vec::new(),
        warnings: Vec::new(),
    };

    match parse_args_inner(spec, args, cwd, extra_formats, &mut out) {
        Ok(()) => Ok(out),
        Err(err) => {
            if err.help().is_none() && err.issues().iter().any(|i| i.kind() == ErrorKind::Usage) {
                Err(err.with_help(render_usage_hint(spec, &out.subcommand_cli_names)))
            } else {
                Err(err)
            }
        }
    }
}

#[derive(Clone, Copy)]
enum InlineVal<'a> {
    Str(&'a str),
    Bytes(&'a [u8]),
}

impl<'a> InlineVal<'a> {
    fn as_str(self) -> Option<&'a str> {
        match self {
            Self::Str(s) => Some(s),
            Self::Bytes(b) => std::str::from_utf8(b).ok(),
        }
    }

    fn to_os_string(self) -> OsString {
        match self {
            Self::Str(s) => OsString::from(s),
            Self::Bytes(b) => OsString::from_vec(b.to_vec()),
        }
    }

    fn to_path_buf(self) -> PathBuf {
        match self {
            Self::Str(s) => PathBuf::from(s),
            Self::Bytes(b) => PathBuf::from(OsStr::from_bytes(b)),
        }
    }

    fn lossy(self) -> Cow<'a, str> {
        match self {
            Self::Str(s) => Cow::Borrowed(s),
            Self::Bytes(b) => String::from_utf8_lossy(b),
        }
    }
}

/// Splits raw Unix bytes on the first unquoted ASCII `=`, returning a UTF-8
/// left-hand key/flag and lossless raw right-hand bytes.
fn split_raw_eq(bytes: &[u8]) -> Option<(&str, InlineVal<'_>)> {
    let mut in_quote: Option<u8> = None;
    let mut escaped = false;
    for (idx, &b) in bytes.iter().enumerate() {
        if escaped {
            escaped = false;
            continue;
        }
        if let Some(q) = in_quote {
            if b == b'\\' {
                escaped = true;
            } else if b == q {
                in_quote = None;
            }
            continue;
        }
        match b {
            b'"' | b'\'' => in_quote = Some(b),
            b'=' => {
                let lhs = std::str::from_utf8(&bytes[..idx]).ok()?;
                let rhs = &bytes[idx + 1..];
                let val = match std::str::from_utf8(rhs) {
                    Ok(s) => InlineVal::Str(s),
                    Err(_) => InlineVal::Bytes(rhs),
                };
                return Some((lhs, val));
            }
            _ => {}
        }
    }
    None
}

fn leading_utf8_prefix(bytes: &[u8]) -> &str {
    match std::str::from_utf8(bytes) {
        Ok(s) => s,
        Err(err) => std::str::from_utf8(&bytes[..err.valid_up_to()]).unwrap_or(""),
    }
}

fn parse_args_inner(
    spec: &CommandSpec,
    args: &[OsString],
    cwd: &Path,
    extra_formats: &[&str],
    out: &mut CliParse,
) -> Result<(), Error> {
    let mut active_subs: Vec<&SubcommandSpec> = Vec::new();
    let mut pos_index: usize = 0;
    let mut last_pos_index: usize = 0;
    let mut trailing_active = false;
    let mut end_of_flags = false;
    let mut idx = 0;

    'arg_loop: while idx < args.len() {
        let raw_os = &args[idx];
        idx += 1;

        if trailing_active {
            push_positional(
                spec,
                &active_subs,
                &mut pos_index,
                &mut last_pos_index,
                false,
                true,
                raw_os,
                cwd,
                out,
            )?;
            continue;
        }

        if end_of_flags {
            if !has_any_positional_for_post_dash(spec, &active_subs, pos_index, last_pos_index)
                && let Some(def_sub) = active_default_subcommand(spec, &active_subs)
                && scope_has_any_positional(
                    def_sub.fields,
                    active_no_cli(spec, &active_subs) || def_sub.no_cli,
                )
            {
                enter_subcommand(
                    def_sub,
                    &mut active_subs,
                    out,
                    &mut pos_index,
                    &mut last_pos_index,
                    &mut trailing_active,
                );
            }
            let use_last = has_last_positionals(
                active_fields(spec, &active_subs),
                active_no_cli(spec, &active_subs),
            );
            if push_positional(
                spec,
                &active_subs,
                &mut pos_index,
                &mut last_pos_index,
                use_last,
                false,
                raw_os,
                cwd,
                out,
            )? {
                trailing_active = true;
            }
            continue;
        }

        let raw_bytes = raw_os.as_bytes();
        if raw_bytes == b"--" {
            end_of_flags = true;
            continue;
        }

        if let Some(after_dashes) = raw_bytes.strip_prefix(b"--") {
            let parsed_long: Option<(&str, &str, Option<InlineVal<'_>>, String, String)> =
                if let Some(arg) = raw_os.to_str() {
                    let long_body = &arg[2..];
                    let (flag_part, iv) = split_flag_value(long_body);
                    Some((
                        long_body,
                        flag_part,
                        iv.map(InlineVal::Str),
                        arg[..2 + flag_part.len()].to_owned(),
                        arg.to_owned(),
                    ))
                } else if let Some((lhs, rhs)) = split_raw_eq(after_dashes) {
                    let safe = format!("--{lhs}");
                    let disp = format!("--{lhs}={}", rhs.lossy());
                    Some((lhs, lhs, Some(rhs), safe, disp))
                } else {
                    None
                };

            let Some((long_body, flag_part, inline_val, long_flag_owned, raw_arg_display)) =
                parsed_long
            else {
                if try_trigger_tail(spec, &active_subs, &args[idx - 1..], cwd, out) {
                    break 'arg_loop;
                }
                if push_positional(
                    spec,
                    &active_subs,
                    &mut pos_index,
                    &mut last_pos_index,
                    false,
                    false,
                    raw_os,
                    cwd,
                    out,
                )? {
                    trailing_active = true;
                }
                continue;
            };
            let long_flag = long_flag_owned.as_str();
            let arg = raw_arg_display.as_str();

            if flag_part == spec.meta.help {
                if inline_val.is_some() {
                    return Err(usage_err(
                        long_flag,
                        format!("option `--{}` does not take a value", spec.meta.help),
                    ));
                }
                out.meta = Some(MetaAction::Help {
                    subcommand_path: out.subcommand_cli_names.clone(),
                    detailed: true,
                });
                return Ok(());
            }
            if flag_part == spec.meta.version && spec.version.is_some() {
                if inline_val.is_some() {
                    return Err(usage_err(
                        long_flag,
                        format!("option `--{}` does not take a value", spec.meta.version),
                    ));
                }
                out.meta = Some(MetaAction::Version);
                return Ok(());
            }
            if spec.meta.config == Some(flag_part) {
                let file = match inline_val {
                    Some(v) => v.to_path_buf(),
                    None => next_os_arg(args, &mut idx, long_flag)?.into(),
                };
                out.config_files.push(file);
                continue;
            }
            if spec.discover.any() && spec.meta.no_config == Some(flag_part) {
                if inline_val.is_some() {
                    return Err(usage_err(
                        long_flag,
                        format!("option `--{flag_part}` does not take a value"),
                    ));
                }
                out.no_config = true;
                continue;
            }
            if spec.meta.interactive == Some(flag_part) {
                if inline_val.is_some() {
                    return Err(usage_err(
                        long_flag,
                        format!("option `--{flag_part}` does not take a value"),
                    ));
                }
                out.interactive = Some(true);
                continue;
            }
            if spec.meta.no_interactive == Some(flag_part) {
                if inline_val.is_some() {
                    return Err(usage_err(
                        long_flag,
                        format!("option `--{flag_part}` does not take a value"),
                    ));
                }
                out.interactive = Some(false);
                continue;
            }
            if spec.meta.unset == Some(flag_part) {
                let raw_path = match inline_val {
                    Some(v) => v
                        .as_str()
                        .ok_or_else(|| {
                            usage_err(
                                long_flag,
                                format!("value for `{long_flag}` must be valid UTF-8"),
                            )
                        })?
                        .to_owned(),
                    None => next_str_arg(args, &mut idx, long_flag)?,
                };
                let origin = Origin::cli(format!("--{flag_part} {raw_path}"), cwd.to_path_buf());
                let path =
                    resolve_unset_path(spec, &active_subs, &raw_path, &origin, &mut out.warnings)?;
                out.ops.push(CliOp::Unset { path, origin });
                continue;
            }
            if spec.meta.print_config == Some(flag_part) {
                let format = match inline_val {
                    Some(v) => Some(
                        v.as_str()
                            .ok_or_else(|| {
                                usage_err(
                                    long_flag,
                                    format!("value for `{long_flag}` must be valid UTF-8"),
                                )
                            })?
                            .to_owned(),
                    ),
                    None => take_optional_format_arg(
                        args,
                        &mut idx,
                        active_subcommands(spec, &active_subs),
                        extra_formats,
                    ),
                };
                out.meta = Some(MetaAction::PrintConfig {
                    format,
                    diff: false,
                });
                continue;
            }
            if spec.meta.print_config_diff == Some(flag_part) {
                let format = match inline_val {
                    Some(v) => Some(
                        v.as_str()
                            .ok_or_else(|| {
                                usage_err(
                                    long_flag,
                                    format!("value for `{long_flag}` must be valid UTF-8"),
                                )
                            })?
                            .to_owned(),
                    ),
                    None => take_optional_format_arg(
                        args,
                        &mut idx,
                        active_subcommands(spec, &active_subs),
                        extra_formats,
                    ),
                };
                out.meta = Some(MetaAction::PrintConfig { format, diff: true });
                continue;
            }
            if spec.meta.print_default_config == Some(flag_part) {
                let format = match inline_val {
                    Some(v) => Some(
                        v.as_str()
                            .ok_or_else(|| {
                                usage_err(
                                    long_flag,
                                    format!("value for `{long_flag}` must be valid UTF-8"),
                                )
                            })?
                            .to_owned(),
                    ),
                    None => take_optional_format_arg(
                        args,
                        &mut idx,
                        active_subcommands(spec, &active_subs),
                        extra_formats,
                    ),
                };
                out.meta = Some(MetaAction::PrintDefaultConfig {
                    format,
                    subcommand_path: out.subcommand_cli_names.clone(),
                });
                return Ok(());
            }
            if spec.meta.print_schema == Some(flag_part) {
                if inline_val.is_some() {
                    return Err(usage_err(
                        long_flag,
                        format!("option `--{flag_part}` does not take a value"),
                    ));
                }
                out.meta = Some(MetaAction::PrintSchema {
                    subcommand_path: out.subcommand_cli_names.clone(),
                });
                return Ok(());
            }
            if spec.meta.completions == Some(flag_part) {
                let shell = match inline_val {
                    Some(v) => v
                        .as_str()
                        .ok_or_else(|| {
                            usage_err(
                                long_flag,
                                format!("value for `{long_flag}` must be valid UTF-8"),
                            )
                        })?
                        .to_owned(),
                    None => next_str_arg(args, &mut idx, long_flag)?,
                };
                out.meta = Some(MetaAction::Completions { shell });
                return Ok(());
            }

            if spec.overrides.accepts_flags() {
                if !flag_part.contains('.')
                    && let Some(matched) =
                        match_cli_remap(spec, &active_subs, &[flag_part.to_owned()])
                {
                    let mut cur = CliCursor {
                        spec,
                        args,
                        idx: &mut idx,
                        cwd,
                        out,
                    };
                    handle_remap_flag(&mut cur, matched, long_flag, arg, inline_val)?;
                    continue;
                }
                if let Some((prefix, field)) = find_long_field(spec, &active_subs, flag_part) {
                    let mut path = prefix;
                    path.push(field.name.to_owned());
                    if let Some(hint) = find_exclusive_remap_hint(spec, &path) {
                        return Err(usage_err(
                            long_flag,
                            format!("option `--{flag_part}` is remapped; use `--{hint}`"),
                        ));
                    }
                    let mut cur = CliCursor {
                        spec,
                        args,
                        idx: &mut idx,
                        cwd,
                        out,
                    };
                    handle_field_flag(&mut cur, field, path, long_flag, arg, inline_val)?;
                    continue;
                }
                if !flag_part.contains('.')
                    && let Some(base) = flag_part.strip_prefix("no-")
                    && let Some(matched) = match_cli_remap(spec, &active_subs, &[base.to_owned()])
                    && matched.extra_tail.is_empty()
                    && matched.cursor.is_bool()
                    && matched.leaf_field.is_none_or(|f| !f.no_negate)
                {
                    if inline_val.is_some() {
                        return Err(usage_err(
                            long_flag,
                            format!("negated flag `--{flag_part}` does not take a value"),
                        ));
                    }
                    let origin = Origin::cli(long_flag, cwd.to_path_buf());
                    push_deprecated_remap_warning(
                        &mut out.warnings,
                        long_flag,
                        &matched.canonical_prefix,
                        matched.deprecated,
                    );
                    out.ops.push(CliOp::Set {
                        path: matched.canonical_prefix,
                        entry: Entry::new(Node::Scalar(Scalar::Bool(false)), origin, None),
                    });
                    continue;
                }
                if let Some((prefix, field)) = find_negate_long_field(spec, &active_subs, flag_part)
                {
                    let mut path = prefix;
                    path.push(field.name.to_owned());
                    if let Some(hint) = find_exclusive_remap_hint(spec, &path) {
                        return Err(usage_err(
                            long_flag,
                            format!("option `--{flag_part}` is remapped; use `--no-{hint}`"),
                        ));
                    }
                    if inline_val.is_some() {
                        return Err(usage_err(
                            long_flag,
                            format!("negated flag `--{flag_part}` does not take a value"),
                        ));
                    }
                    let origin = Origin::cli(long_flag, cwd.to_path_buf());
                    out.ops.push(CliOp::Set {
                        path,
                        entry: Entry::new(Node::Scalar(Scalar::Bool(false)), origin, None),
                    });
                    continue;
                }
                if let Some((prefix, field)) = find_secret_file_field(spec, &active_subs, flag_part)
                {
                    let mut path = prefix;
                    path.push(field.name.to_owned());
                    if let Some(hint) = find_exclusive_remap_hint(spec, &path) {
                        return Err(usage_err(
                            long_flag,
                            format!("option `--{flag_part}` is remapped; use `--{hint}`"),
                        ));
                    }
                    let mut cur = CliCursor {
                        spec,
                        args,
                        idx: &mut idx,
                        cwd,
                        out,
                    };
                    handle_secret_file_flag(&mut cur, field, path, long_flag, inline_val)?;
                    continue;
                }

                if !flag_part.contains('.')
                    && let Some(def_sub) = active_default_subcommand(spec, &active_subs)
                    && default_sub_accepts_long(spec, &active_subs, def_sub, flag_part)
                {
                    enter_subcommand(
                        def_sub,
                        &mut active_subs,
                        out,
                        &mut pos_index,
                        &mut last_pos_index,
                        &mut trailing_active,
                    );
                    idx -= 1;
                    continue;
                }

                let dotted_parsed: Option<(Vec<String>, String, Option<InlineVal<'_>>)> =
                    if flag_part.contains('.') {
                        if let Some(InlineVal::Bytes(_)) = inline_val {
                            parse_key_path(long_body)
                                .filter(|(segs, trailing)| segs.len() >= 2 && trailing.is_empty())
                                .map(|(segs, _)| (segs, long_flag.to_owned(), inline_val))
                        } else {
                            parse_key_path(long_body)
                                .filter(|(segs, trailing)| {
                                    segs.len() >= 2
                                        && (trailing.is_empty() || trailing.starts_with('='))
                                })
                                .map(|(segs, trailing)| {
                                    let safe = format!(
                                        "--{}",
                                        &long_body[..long_body.len() - trailing.len()]
                                    );
                                    let val = trailing.strip_prefix('=').map(InlineVal::Str);
                                    (segs, safe, val)
                                })
                        }
                    } else {
                        None
                    };

                if let Some((segments, safe_flag, dotted_val)) = dotted_parsed {
                    let mut cur = CliCursor {
                        spec,
                        args,
                        idx: &mut idx,
                        cwd,
                        out,
                    };
                    if try_handle_dotted_long_flag(
                        &mut cur,
                        &active_subs,
                        &segments,
                        &safe_flag,
                        arg,
                        dotted_val,
                    )? {
                        continue;
                    }
                    if let Some(def_sub) = active_default_subcommand(spec, &active_subs)
                        && default_sub_accepts_long(spec, &active_subs, def_sub, flag_part)
                    {
                        enter_subcommand(
                            def_sub,
                            &mut active_subs,
                            out,
                            &mut pos_index,
                            &mut last_pos_index,
                            &mut trailing_active,
                        );
                        idx -= 1;
                        continue;
                    }
                    if try_trigger_tail(spec, &active_subs, &args[idx - 1..], cwd, out) {
                        break 'arg_loop;
                    }
                    let first = &segments[0];
                    let candidates = all_visible_long_flags(spec, &active_subs);
                    let mut msg = format!("unknown option root `{first}`");
                    if let Some(hint) = suggest(first, candidates.iter().map(String::as_str)) {
                        msg.push_str(&format!("; did you mean `{hint}`?"));
                    }
                    return Err(usage_err(&safe_flag, msg));
                }
            } else if let Some((segments, trailing)) = parse_key_path(long_body)
                && (trailing.is_empty() || trailing.starts_with('='))
                && (match_cli_remap(spec, &active_subs, &segments).is_some()
                    || resolve_schema_path(spec, &active_subs, &segments, true).is_some()
                    || resolve_secret_file_path(spec, &active_subs, &segments).is_some())
            {
                let bare_key = &long_body[..long_body.len() - trailing.len()];
                let safe_flag = format!("--{bare_key}");
                return Err(usage_err(
                    &safe_flag,
                    format!(
                        "unknown option `{safe_flag}`; pass user options as `{bare_key}=<value>`"
                    ),
                ));
            }

            if try_trigger_tail(spec, &active_subs, &args[idx - 1..], cwd, out) {
                break 'arg_loop;
            }
            let candidates = all_visible_long_flags(spec, &active_subs);
            let mut message = format!("unknown option `--{flag_part}`");
            if let Some(hint) = suggest(flag_part, candidates.iter().map(String::as_str)) {
                message.push_str(&format!("; did you mean `--{hint}`?"));
            }
            return Err(usage_err(long_flag, message));
        }

        if let Some(short_bytes) = raw_bytes.strip_prefix(b"-")
            && !short_bytes.is_empty()
        {
            let short_prefix = leading_utf8_prefix(short_bytes);
            if short_prefix.is_empty() {
                if try_trigger_tail(spec, &active_subs, &args[idx - 1..], cwd, out) {
                    break 'arg_loop;
                }
                if push_positional(
                    spec,
                    &active_subs,
                    &mut pos_index,
                    &mut last_pos_index,
                    false,
                    false,
                    raw_os,
                    cwd,
                    out,
                )? {
                    trailing_active = true;
                }
                continue;
            }

            // Negative numeric literal (e.g. `-5`, `-3.14`, `-.5`) goes to an
            // open positional slot unless a short flag matches its first char.
            let first_ch = short_prefix.chars().next().unwrap();
            let looks_negative_number = raw_os.to_str().is_some()
                && (first_ch.is_ascii_digit()
                    || (first_ch == '.'
                        && short_prefix
                            .as_bytes()
                            .get(1)
                            .is_some_and(u8::is_ascii_digit)));
            if looks_negative_number
                && (!spec.overrides.accepts_flags()
                    || (match_cli_remap_short(spec, &active_subs, first_ch).is_none()
                        && find_short_field(spec, &active_subs, first_ch).is_none()
                        && find_negate_short_field(spec, &active_subs, first_ch).is_none()))
                && has_positional_slot(spec, &active_subs, pos_index)
            {
                if push_positional(
                    spec,
                    &active_subs,
                    &mut pos_index,
                    &mut last_pos_index,
                    false,
                    false,
                    raw_os,
                    cwd,
                    out,
                )? {
                    trailing_active = true;
                }
                continue;
            }

            let saved_ops = out.ops.len();
            let saved_warnings = out.warnings.len();
            let saved_subs_len = active_subs.len();
            let saved_out_subs_len = out.subcommands.len();
            let saved_out_sub_names_len = out.subcommand_cli_names.len();
            let saved_pos_index = pos_index;
            let saved_last_pos_index = last_pos_index;
            let saved_trailing_active = trailing_active;
            let saved_config_files_len = out.config_files.len();

            let mut consumed_rest = false;
            let mut triggered = false;
            for (byte_idx, ch) in short_prefix.char_indices() {
                let rest_bytes = &short_bytes[byte_idx + ch.len_utf8()..];
                fn rest_inline(bytes: &[u8]) -> Option<InlineVal<'_>> {
                    if bytes.is_empty() {
                        return None;
                    }
                    let stripped = bytes.strip_prefix(b"=").unwrap_or(bytes);
                    Some(match std::str::from_utf8(stripped) {
                        Ok(s) => InlineVal::Str(s),
                        Err(_) => InlineVal::Bytes(stripped),
                    })
                }

                if ch == 'h' && spec.meta.short_help {
                    out.meta = Some(MetaAction::Help {
                        subcommand_path: out.subcommand_cli_names.clone(),
                        detailed: false,
                    });
                    return Ok(());
                }
                if ch == 'V' && spec.version.is_some() && spec.meta.short_version {
                    out.meta = Some(MetaAction::Version);
                    return Ok(());
                }
                if ch == 'c' && spec.meta.config.is_some() && spec.meta.short_config {
                    let file = match rest_inline(rest_bytes) {
                        Some(v) => v.to_path_buf(),
                        None => next_os_arg(args, &mut idx, "-c")?.into(),
                    };
                    out.config_files.push(file);
                    consumed_rest = true;
                    break;
                }

                if !spec.overrides.accepts_flags() {
                    if find_trigger_field(spec, &active_subs[..saved_subs_len])
                        .is_some_and(|f| (f.trigger.unwrap())(raw_os))
                    {
                        triggered = true;
                        break;
                    }
                    let short_flag = format!("-{ch}");
                    return Err(usage_err(&short_flag, format!("unknown option `-{ch}`")));
                }
                if let Some(matched) = match_cli_remap_short(spec, &active_subs, ch) {
                    let short_flag = format!("-{ch}");
                    let countable = matched.leaf_field.is_some_and(|f| f.countable);
                    if countable {
                        push_deprecated_remap_warning(
                            &mut out.warnings,
                            &short_flag,
                            &matched.canonical_prefix,
                            matched.deprecated,
                        );
                        let origin = Origin::cli(&short_flag, cwd.to_path_buf());
                        out.ops.push(CliOp::Count {
                            path: matched.canonical_prefix,
                            origin,
                        });
                        continue;
                    }
                    if matched.cursor.is_bool() {
                        push_deprecated_remap_warning(
                            &mut out.warnings,
                            &short_flag,
                            &matched.canonical_prefix,
                            matched.deprecated,
                        );
                        let origin = Origin::cli(&short_flag, cwd.to_path_buf());
                        out.ops.push(CliOp::Set {
                            path: matched.canonical_prefix,
                            entry: Entry::new(Node::Scalar(Scalar::Bool(true)), origin, None),
                        });
                        continue;
                    }
                    let inline = rest_inline(rest_bytes);
                    let mut cur = CliCursor {
                        spec,
                        args,
                        idx: &mut idx,
                        cwd,
                        out,
                    };
                    handle_remap_flag(&mut cur, matched, &short_flag, &short_flag, inline)?;
                    consumed_rest = true;
                    break;
                }
                if let Some((prefix, field)) = find_negate_short_field(spec, &active_subs, ch) {
                    let mut path = prefix;
                    path.push(field.name.to_owned());
                    if let Some(hint) = find_exclusive_remap_hint(spec, &path) {
                        let short_flag = format!("-{ch}");
                        return Err(usage_err(
                            &short_flag,
                            format!("option `-{ch}` is remapped; use `--no-{hint}`"),
                        ));
                    }
                    let origin = Origin::cli(format!("-{ch}"), cwd.to_path_buf());
                    out.ops.push(CliOp::Set {
                        path,
                        entry: Entry::new(Node::Scalar(Scalar::Bool(false)), origin, None),
                    });
                    continue;
                }
                let mut short_lookup = find_short_field(spec, &active_subs, ch);
                if short_lookup.is_none()
                    && let Some(def_sub) = active_default_subcommand(spec, &active_subs)
                    && default_sub_accepts_short(spec, &active_subs, def_sub, ch)
                {
                    enter_subcommand(
                        def_sub,
                        &mut active_subs,
                        out,
                        &mut pos_index,
                        &mut last_pos_index,
                        &mut trailing_active,
                    );
                    if let Some(matched) = match_cli_remap_short(spec, &active_subs, ch) {
                        let short_flag = format!("-{ch}");
                        let countable = matched.leaf_field.is_some_and(|f| f.countable);
                        if countable {
                            push_deprecated_remap_warning(
                                &mut out.warnings,
                                &short_flag,
                                &matched.canonical_prefix,
                                matched.deprecated,
                            );
                            let origin = Origin::cli(&short_flag, cwd.to_path_buf());
                            out.ops.push(CliOp::Count {
                                path: matched.canonical_prefix,
                                origin,
                            });
                            continue;
                        }
                        if matched.cursor.is_bool() {
                            push_deprecated_remap_warning(
                                &mut out.warnings,
                                &short_flag,
                                &matched.canonical_prefix,
                                matched.deprecated,
                            );
                            let origin = Origin::cli(&short_flag, cwd.to_path_buf());
                            out.ops.push(CliOp::Set {
                                path: matched.canonical_prefix,
                                entry: Entry::new(Node::Scalar(Scalar::Bool(true)), origin, None),
                            });
                            continue;
                        }
                        let inline = rest_inline(rest_bytes);
                        let mut cur = CliCursor {
                            spec,
                            args,
                            idx: &mut idx,
                            cwd,
                            out,
                        };
                        handle_remap_flag(&mut cur, matched, &short_flag, &short_flag, inline)?;
                        consumed_rest = true;
                        break;
                    }
                    if let Some((prefix, field)) = find_negate_short_field(spec, &active_subs, ch) {
                        let mut path = prefix;
                        path.push(field.name.to_owned());
                        if let Some(hint) = find_exclusive_remap_hint(spec, &path) {
                            let short_flag = format!("-{ch}");
                            return Err(usage_err(
                                &short_flag,
                                format!("option `-{ch}` is remapped; use `--no-{hint}`"),
                            ));
                        }
                        let origin = Origin::cli(format!("-{ch}"), cwd.to_path_buf());
                        out.ops.push(CliOp::Set {
                            path,
                            entry: Entry::new(Node::Scalar(Scalar::Bool(false)), origin, None),
                        });
                        continue;
                    }
                    short_lookup = find_short_field(spec, &active_subs, ch);
                }
                let Some((prefix, field)) = short_lookup else {
                    if find_trigger_field(spec, &active_subs[..saved_subs_len])
                        .is_some_and(|f| (f.trigger.unwrap())(raw_os))
                    {
                        triggered = true;
                        break;
                    }
                    let short_flag = format!("-{ch}");
                    return Err(usage_err(&short_flag, format!("unknown option `-{ch}`")));
                };
                let mut path = prefix;
                path.push(field.name.to_owned());
                if let Some(hint) = find_exclusive_remap_hint(spec, &path) {
                    let short_flag = format!("-{ch}");
                    return Err(usage_err(
                        &short_flag,
                        format!("option `-{ch}` is remapped; use `--{hint}`"),
                    ));
                }

                if field.countable {
                    let origin = Origin::cli(format!("-{ch}"), cwd.to_path_buf());
                    out.ops.push(CliOp::Count { path, origin });
                    continue;
                }
                if field.type_spec.is_bool() {
                    let origin = Origin::cli(format!("-{ch}"), cwd.to_path_buf());
                    out.ops.push(CliOp::Set {
                        path,
                        entry: Entry::new(Node::Scalar(Scalar::Bool(true)), origin, None),
                    });
                    continue;
                }

                let inline = rest_inline(rest_bytes);
                let short_flag = format!("-{ch}");
                let mut cur = CliCursor {
                    spec,
                    args,
                    idx: &mut idx,
                    cwd,
                    out,
                };
                handle_field_flag(&mut cur, field, path, &short_flag, &short_flag, inline)?;
                consumed_rest = true;
                break;
            }
            if !triggered && !consumed_rest && short_prefix.len() < short_bytes.len() {
                if find_trigger_field(spec, &active_subs[..saved_subs_len])
                    .is_some_and(|f| (f.trigger.unwrap())(raw_os))
                {
                    triggered = true;
                } else {
                    let bad = String::from_utf8_lossy(&short_bytes[short_prefix.len()..]);
                    return Err(usage_err(
                        &format!("-{bad}"),
                        format!("unknown option `-{bad}`"),
                    ));
                }
            }
            if triggered {
                out.ops.truncate(saved_ops);
                out.warnings.truncate(saved_warnings);
                active_subs.truncate(saved_subs_len);
                out.subcommands.truncate(saved_out_subs_len);
                out.subcommand_cli_names.truncate(saved_out_sub_names_len);
                pos_index = saved_pos_index;
                last_pos_index = saved_last_pos_index;
                trailing_active = saved_trailing_active;
                out.config_files.truncate(saved_config_files_len);
                let tfield = find_trigger_field(spec, &active_subs).expect("trigger matched");
                capture_triggered_args(tfield, &active_subs, &args[idx - 1..], cwd, out);
                break 'arg_loop;
            }
            continue;
        }

        if spec.overrides.accepts_bare() {
            let bare_parsed: Option<(Vec<String>, String, String, InlineVal<'_>)> =
                if let Some(arg) = raw_os.to_str() {
                    if arg.contains('=') {
                        parse_key_path(arg).and_then(|(segs, trailing)| {
                            let val = trailing.strip_prefix('=')?;
                            let safe = arg[..arg.len() - trailing.len()].to_owned();
                            Some((segs, safe, arg.to_owned(), InlineVal::Str(val)))
                        })
                    } else {
                        None
                    }
                } else {
                    split_raw_eq(raw_bytes).and_then(|(lhs, rhs)| {
                        let (segs, trailing) = parse_key_path(lhs)?;
                        if !trailing.is_empty() {
                            return None;
                        }
                        let disp = format!("{lhs}={}", rhs.lossy());
                        Some((segs, lhs.to_owned(), disp, rhs))
                    })
                };

            if let Some((segments, safe_flag, raw_disp, val)) = bare_parsed {
                if let Some(matched) = match_cli_remap(spec, &active_subs, &segments) {
                    let deprecated = matched.deprecated;
                    let Some(resolved) = resolve_remap_match(matched, true) else {
                        return Err(usage_err(
                            &safe_flag,
                            format!("option `{safe_flag}` is not enabled on the CLI"),
                        ));
                    };
                    push_deprecated_remap_warning(
                        &mut out.warnings,
                        &safe_flag,
                        &resolved.path,
                        deprecated,
                    );
                    let mut cur = CliCursor {
                        spec,
                        args,
                        idx: &mut idx,
                        cwd,
                        out,
                    };
                    let target = CliValueTarget {
                        path: resolved.path,
                        type_spec: resolved.type_spec,
                        is_secret: resolved.is_secret,
                        delimiter: resolved.leaf_field.and_then(|f| f.delimiter),
                        num_args: 1,
                        via_remap: true,
                    };
                    push_typed_cli_value(&mut cur, target, &safe_flag, &raw_disp, Some(val))?;
                    continue;
                }
                if let Some((prefix, field)) = find_long_field(spec, &active_subs, &safe_flag) {
                    let mut path = prefix;
                    path.push(field.name.to_owned());
                    if let Some(hint) = find_exclusive_remap_hint(spec, &path) {
                        let msg = if spec.overrides == OverrideSyntax::Bare {
                            format!("option `{safe_flag}` is remapped; use `{hint}=<value>`")
                        } else {
                            format!("option `{safe_flag}` is remapped; use `--{hint}`")
                        };
                        return Err(usage_err(&safe_flag, msg));
                    }
                    let mut cur = CliCursor {
                        spec,
                        args,
                        idx: &mut idx,
                        cwd,
                        out,
                    };
                    let target = CliValueTarget {
                        path,
                        type_spec: Some(&field.type_spec),
                        is_secret: field.secret || field.type_spec.contains_secret(),
                        delimiter: field.delimiter,
                        num_args: 1,
                        via_remap: false,
                    };
                    push_typed_cli_value(&mut cur, target, &safe_flag, &raw_disp, Some(val))?;
                    continue;
                }
                let bare_resolved = resolve_schema_path(spec, &active_subs, &segments, true);
                if bare_resolved.as_ref().is_none_or(|r| r.type_spec.is_none())
                    && let Some(resolved) = resolve_secret_file_path(spec, &active_subs, &segments)
                {
                    if let Some(hint) = find_exclusive_remap_hint(spec, &resolved.path) {
                        let msg = if spec.overrides == OverrideSyntax::Bare {
                            format!("option `{safe_flag}` is remapped; use `{hint}=<value>`")
                        } else {
                            format!("option `{safe_flag}` is remapped; use `--{hint}`")
                        };
                        return Err(usage_err(&safe_flag, msg));
                    }
                    let mut cur = CliCursor {
                        spec,
                        args,
                        idx: &mut idx,
                        cwd,
                        out,
                    };
                    handle_secret_file_flag(
                        &mut cur,
                        resolved.leaf_field.expect("secret_file leaf"),
                        resolved.path,
                        &safe_flag,
                        Some(val),
                    )?;
                    continue;
                }
                if let Some(resolved) = bare_resolved {
                    if let Some(hint) = find_exclusive_remap_hint(spec, &resolved.path) {
                        let msg = if spec.overrides == OverrideSyntax::Bare {
                            format!("option `{safe_flag}` is remapped; use `{hint}=<value>`")
                        } else {
                            format!("option `{safe_flag}` is remapped; use `--{hint}`")
                        };
                        return Err(usage_err(&safe_flag, msg));
                    }
                    let mut cur = CliCursor {
                        spec,
                        args,
                        idx: &mut idx,
                        cwd,
                        out,
                    };
                    let target = CliValueTarget {
                        path: resolved.path,
                        type_spec: resolved.type_spec,
                        is_secret: resolved.is_secret,
                        delimiter: resolved.leaf_field.and_then(|f| f.delimiter),
                        num_args: 1,
                        via_remap: false,
                    };
                    push_typed_cli_value(&mut cur, target, &safe_flag, &raw_disp, Some(val))?;
                    continue;
                }
                if try_trigger_tail(spec, &active_subs, &args[idx - 1..], cwd, out) {
                    break 'arg_loop;
                }
                if !(spec.overrides == OverrideSyntax::Both
                    && has_positional_slot(spec, &active_subs, pos_index))
                {
                    let first = &segments[0];
                    let candidates = all_visible_bare_keys(spec, &active_subs, segments.len() >= 2);
                    let mut msg = format!("unknown option `{first}`");
                    if let Some(hint) = suggest(first, candidates.iter().map(String::as_str)) {
                        msg.push_str(&format!("; did you mean `{hint}`?"));
                    }
                    return Err(usage_err(&safe_flag, msg));
                }
            }
        }

        let Some(arg) = raw_os.to_str() else {
            if try_trigger_tail(spec, &active_subs, &args[idx - 1..], cwd, out) {
                break 'arg_loop;
            }
            if has_positional_slot(spec, &active_subs, pos_index) {
                if push_positional(
                    spec,
                    &active_subs,
                    &mut pos_index,
                    &mut last_pos_index,
                    false,
                    false,
                    raw_os,
                    cwd,
                    out,
                )? {
                    trailing_active = true;
                }
                continue;
            }
            if let Some(def_sub) = active_default_subcommand(spec, &active_subs)
                && positional_at(
                    def_sub.fields,
                    active_no_cli(spec, &active_subs) || def_sub.no_cli,
                    0,
                )
                .is_some()
            {
                enter_subcommand(
                    def_sub,
                    &mut active_subs,
                    out,
                    &mut pos_index,
                    &mut last_pos_index,
                    &mut trailing_active,
                );
                if push_positional(
                    spec,
                    &active_subs,
                    &mut pos_index,
                    &mut last_pos_index,
                    false,
                    false,
                    raw_os,
                    cwd,
                    out,
                )? {
                    trailing_active = true;
                }
                continue;
            }
            if let Some(ext_sub) = active_external_subcommand(spec, &active_subs) {
                capture_external_subcommand(
                    ext_sub,
                    &mut active_subs,
                    raw_os,
                    &args[idx..],
                    cwd,
                    out,
                );
                return Ok(());
            }
            push_positional(
                spec,
                &active_subs,
                &mut pos_index,
                &mut last_pos_index,
                false,
                false,
                raw_os,
                cwd,
                out,
            )?;
            continue;
        };

        let subcommands = active_subcommands(spec, &active_subs);
        if (pos_index == 0 || !has_positional_slot(spec, &active_subs, pos_index))
            && !subcommands.is_empty()
        {
            if let Some(sub) = subcommands.iter().find(|s| s.matches_cli(arg)) {
                enter_subcommand(
                    sub,
                    &mut active_subs,
                    out,
                    &mut pos_index,
                    &mut last_pos_index,
                    &mut trailing_active,
                );
                continue;
            }
            if spec.meta.help_subcommand == Some(arg) && subcommands.iter().any(|s| !s.is_external)
            {
                let mut help_path = out.subcommand_cli_names.clone();
                let mut cur_subs = subcommands;
                for raw_tok in &args[idx..] {
                    let Some(tok) = raw_tok.to_str() else {
                        let disp = raw_tok.to_string_lossy();
                        return Err(usage_err(&disp, format!("unknown subcommand `{disp}`"))
                            .with_help(render_help(spec, &help_path)));
                    };
                    if let Some(matched) = cur_subs.iter().find(|s| s.matches_cli(tok)) {
                        help_path.push(matched.name.to_owned());
                        cur_subs = matched.subcommands;
                    } else if cur_subs.iter().any(|s| !s.is_external) {
                        let mut names: Vec<&str> = Vec::new();
                        for sub in cur_subs {
                            if !sub.is_external && !sub.hidden {
                                names.push(sub.name);
                                names.extend_from_slice(sub.aliases);
                            }
                        }
                        let mut msg = format!("unknown subcommand `{tok}`");
                        if let Some(hint) = suggest(tok, names.iter().copied()) {
                            msg.push_str(&format!("; did you mean `{hint}`?"));
                        }
                        return Err(usage_err(tok, msg).with_help(render_help(spec, &help_path)));
                    } else {
                        return Err(usage_err(tok, format!("unexpected argument `{tok}`"))
                            .with_help(render_help(spec, &help_path)));
                    }
                }
                out.meta = Some(MetaAction::Help {
                    subcommand_path: help_path,
                    detailed: true,
                });
                return Ok(());
            }
        }

        if try_trigger_tail(spec, &active_subs, &args[idx - 1..], cwd, out) {
            break 'arg_loop;
        }

        if has_positional_slot(spec, &active_subs, pos_index) {
            if push_positional(
                spec,
                &active_subs,
                &mut pos_index,
                &mut last_pos_index,
                false,
                false,
                raw_os,
                cwd,
                out,
            )? {
                trailing_active = true;
            }
            continue;
        }

        if let Some(def_sub) = active_default_subcommand(spec, &active_subs)
            && positional_at(
                def_sub.fields,
                active_no_cli(spec, &active_subs) || def_sub.no_cli,
                0,
            )
            .is_some()
        {
            enter_subcommand(
                def_sub,
                &mut active_subs,
                out,
                &mut pos_index,
                &mut last_pos_index,
                &mut trailing_active,
            );
            if push_positional(
                spec,
                &active_subs,
                &mut pos_index,
                &mut last_pos_index,
                false,
                false,
                raw_os,
                cwd,
                out,
            )? {
                trailing_active = true;
            }
            continue;
        }

        if let Some(ext_sub) = active_external_subcommand(spec, &active_subs) {
            capture_external_subcommand(ext_sub, &mut active_subs, raw_os, &args[idx..], cwd, out);
            return Ok(());
        }

        if subcommands.iter().any(|s| !s.is_external) {
            let mut names: Vec<&str> = Vec::new();
            let mut any_visible = false;
            for sub in subcommands {
                if !sub.is_external && !sub.hidden {
                    any_visible = true;
                    names.push(sub.name);
                    names.extend_from_slice(sub.aliases);
                }
            }
            if any_visible && let Some(help_verb) = spec.meta.help_subcommand {
                names.push(help_verb);
            }
            let mut msg = format!("unknown subcommand `{arg}`");
            if let Some(hint) = suggest(arg, names.iter().copied()) {
                msg.push_str(&format!("; did you mean `{hint}`?"));
            }
            return Err(usage_err(arg, msg).with_help(render_help(spec, &out.subcommand_cli_names)));
        }

        return Err(usage_err(arg, format!("unexpected argument `{arg}`")));
    }

    while let Some(def_sub) = active_default_subcommand(spec, &active_subs) {
        enter_subcommand(
            def_sub,
            &mut active_subs,
            out,
            &mut pos_index,
            &mut last_pos_index,
            &mut trailing_active,
        );
    }

    Ok(())
}

/// Rejects explicit CLI options (such as `--serve.port=9000` or root remaps
/// targeting `serve.port`) that landed inside an inactive subcommand section.
pub(crate) fn check_inactive_subcommand_cli_entries(
    subcommands: &[SubcommandSpec],
    table: &Table,
    active_subcommands: &[String],
) -> Result<(), Error> {
    let mut issues = Vec::new();
    collect_inactive_subcommand_cli_issues(subcommands, table, active_subcommands, &mut issues);
    match Error::from_issues(issues) {
        Some(err) => Err(err),
        None => Ok(()),
    }
}

fn collect_inactive_subcommand_cli_issues(
    subcommands: &[SubcommandSpec],
    table: &Table,
    active_subcommands: &[String],
    issues: &mut Vec<Issue>,
) {
    let active_head = active_subcommands.first().map(String::as_str);
    let active_cli_name = active_head.and_then(|key| {
        subcommands
            .iter()
            .find(|s| s.config_key == key)
            .map(|s| s.name)
    });
    for sub in subcommands {
        let Some(entry) = table.get(sub.config_key) else {
            continue;
        };
        if active_head == Some(sub.config_key) {
            if let Node::Table(inner) = &entry.node {
                collect_inactive_subcommand_cli_issues(
                    sub.subcommands,
                    inner,
                    &active_subcommands[1..],
                    issues,
                );
            }
        } else {
            collect_cli_entries_in_inactive_sub(sub.name, active_cli_name, entry, issues);
        }
    }
}

fn collect_cli_entries_in_inactive_sub(
    sub_name: &str,
    active_cli_name: Option<&str>,
    entry: &Entry,
    issues: &mut Vec<Issue>,
) {
    let push_issue = |raw_origin: &str, issues: &mut Vec<Issue>| {
        let safe_origin = sanitize_cli_usage_origin(raw_origin);
        let msg = match active_cli_name {
            Some(active) => format!(
                "option belongs to subcommand `{sub_name}`, which is not active \
                 (active subcommand is `{active}`)"
            ),
            None => format!("option belongs to subcommand `{sub_name}`, which is not active"),
        };
        issues.push(Issue::new(ErrorKind::Usage, msg).with_origin(safe_origin));
    };

    match &entry.node {
        Node::Table(map) => {
            if map.is_empty() && entry.from.kind() == SourceKind::Cli {
                push_issue(entry.from.name(), issues);
            } else {
                for child in map.values() {
                    collect_cli_entries_in_inactive_sub(sub_name, active_cli_name, child, issues);
                }
            }
        }
        Node::List(items) => {
            if let Some(first_cli) = items.iter().find(|e| e.from.kind() == SourceKind::Cli) {
                push_issue(first_cli.from.name(), issues);
            }
        }
        _ => {
            if entry.from.kind() == SourceKind::Cli {
                push_issue(entry.from.name(), issues);
            }
        }
    }
}

fn sanitize_cli_usage_origin(raw_origin: &str) -> String {
    let inner = raw_origin
        .strip_prefix('`')
        .and_then(|s| s.strip_suffix('`'))
        .unwrap_or(raw_origin);
    let trimmed = inner.split_once(' ').map_or(inner, |(flag, _)| flag);
    let trimmed = trimmed.split_once('=').map_or(trimmed, |(flag, _)| flag);
    format!("`{trimmed}`")
}

/// Applies parsed CLI operations in order onto `root`.
pub fn apply_cli_ops(root: &mut Table, ops: Vec<CliOp>) -> Result<(), Error> {
    let mut issues = Vec::new();
    let mut pushed_lists: BTreeSet<Vec<String>> = BTreeSet::new();
    let mut counts: BTreeMap<Vec<String>, (u64, Rc<Origin>)> = BTreeMap::new();

    for op in ops {
        match op {
            CliOp::Set { path, entry } => {
                if matches!(entry.node, Node::List(_)) {
                    pushed_lists.insert(path.clone());
                } else {
                    pushed_lists.remove(&path);
                }
                counts.remove(&path);
                if let Err(issue) = set_at(root, &path, entry) {
                    issues.push(issue);
                }
            }
            CliOp::Push { path, entry } => {
                if pushed_lists.insert(path.clone()) {
                    let from = Rc::clone(&entry.from);
                    let list_entry = Entry::new(Node::List(vec![entry]), from, None);
                    if let Err(issue) = set_at(root, &path, list_entry) {
                        issues.push(issue);
                    }
                } else if let Some(Node::List(items)) = get_node_mut(root, &path) {
                    items.push(entry);
                }
            }
            CliOp::Count { path, origin } => {
                let slot = counts
                    .entry(path.clone())
                    .or_insert((0, Rc::clone(&origin)));
                slot.0 = slot.0.saturating_add(1);
                slot.1 = origin;
                let entry = Entry::new(
                    Node::Scalar(Scalar::Uint(u128::from(slot.0))),
                    Rc::clone(&slot.1),
                    None,
                );
                if let Err(issue) = set_at(root, &path, entry) {
                    issues.push(issue);
                }
            }
            CliOp::Unset { path, origin } => {
                pushed_lists.remove(&path);
                counts.remove(&path);
                if let Err(issue) = unset_at(root, &path, &origin) {
                    issues.push(issue);
                }
            }
        }
    }

    match Error::from_issues(issues) {
        Some(err) => Err(err),
        None => Ok(()),
    }
}

fn get_node_mut<'a>(root: &'a mut Table, path: &[String]) -> Option<&'a mut Node> {
    let (last, around) = path.split_last()?;
    let mut table = root;
    for key in around {
        match &mut table.get_mut(key)?.node {
            Node::Table(next) => table = next,
            _ => return None,
        }
    }
    Some(&mut table.get_mut(last)?.node)
}

/// Mutable cursor over the active CLI parse state.
struct CliCursor<'a> {
    spec: &'a CommandSpec,
    args: &'a [OsString],
    idx: &'a mut usize,
    cwd: &'a Path,
    out: &'a mut CliParse,
}

/// Resolved target path and schema metadata for a value-taking CLI option.
struct CliValueTarget<'a> {
    path: Vec<String>,
    type_spec: Option<&'a TypeSpec>,
    is_secret: bool,
    delimiter: Option<char>,
    num_args: u8,
    via_remap: bool,
}

fn try_handle_dotted_long_flag(
    cur: &mut CliCursor<'_>,
    active_subs: &[&SubcommandSpec],
    segments: &[String],
    safe_flag: &str,
    raw_flag: &str,
    inline_val: Option<InlineVal<'_>>,
) -> Result<bool, Error> {
    let mut fallback: Option<(ResolvedPath<'_>, bool, Option<&'static str>)> = None;
    if let Some(matched) = match_cli_remap(cur.spec, active_subs, segments) {
        let deprecated = matched.deprecated;
        let Some(resolved) = resolve_remap_match(matched, true) else {
            return Err(usage_err(
                safe_flag,
                format!("option `{safe_flag}` is not enabled on the CLI"),
            ));
        };
        if resolved.type_spec.is_some() {
            push_deprecated_remap_warning(
                &mut cur.out.warnings,
                safe_flag,
                &resolved.path,
                deprecated,
            );
            emit_dotted_resolved(cur, resolved, safe_flag, raw_flag, inline_val, true)?;
            return Ok(true);
        }
        fallback = Some((resolved, true, deprecated));
    } else if let Some(resolved) = resolve_schema_path(cur.spec, active_subs, segments, true) {
        if let Some(hint) = find_exclusive_remap_hint(cur.spec, &resolved.path) {
            return Err(usage_err(
                safe_flag,
                format!("option `{safe_flag}` is remapped; use `--{hint}`"),
            ));
        }
        if resolved.type_spec.is_some() {
            emit_dotted_resolved(cur, resolved, safe_flag, raw_flag, inline_val, false)?;
            return Ok(true);
        }
        fallback = Some((resolved, false, None));
    }

    match resolve_dotted_negation(cur.spec, active_subs, segments) {
        Some(DottedNegation::Allowed {
            resolved,
            via_remap,
            remap_deprecated,
        }) => {
            if !via_remap && let Some(hint) = find_exclusive_remap_hint(cur.spec, &resolved.path) {
                return Err(usage_err(
                    safe_flag,
                    format!("option `{safe_flag}` is remapped; use `--no-{hint}`"),
                ));
            }
            if inline_val.is_some() {
                return Err(usage_err(
                    safe_flag,
                    format!("negated flag `{safe_flag}` does not take a value"),
                ));
            }
            push_deprecated_remap_warning(
                &mut cur.out.warnings,
                safe_flag,
                &resolved.path,
                remap_deprecated,
            );
            let origin = Origin::cli(safe_flag, cur.cwd.to_path_buf());
            cur.out.ops.push(CliOp::Set {
                path: resolved.path,
                entry: Entry::new(Node::Scalar(Scalar::Bool(false)), origin, None),
            });
            return Ok(true);
        }
        Some(DottedNegation::Disabled) => {
            return Err(usage_err(
                safe_flag,
                format!("unknown option `{safe_flag}`"),
            ));
        }
        None => {}
    }

    if let Some(resolved) = resolve_secret_file_path(cur.spec, active_subs, segments) {
        if let Some(hint) = find_exclusive_remap_hint(cur.spec, &resolved.path) {
            return Err(usage_err(
                safe_flag,
                format!("option `{safe_flag}` is remapped; use `--{hint}`"),
            ));
        }
        handle_secret_file_flag(
            cur,
            resolved.leaf_field.expect("secret_file leaf"),
            resolved.path,
            safe_flag,
            inline_val,
        )?;
        return Ok(true);
    }

    if let Some((resolved, via_remap, deprecated)) = fallback {
        push_deprecated_remap_warning(&mut cur.out.warnings, safe_flag, &resolved.path, deprecated);
        emit_dotted_resolved(cur, resolved, safe_flag, raw_flag, inline_val, via_remap)?;
        return Ok(true);
    }

    Ok(false)
}

fn emit_dotted_resolved(
    cur: &mut CliCursor<'_>,
    resolved: ResolvedPath<'_>,
    safe_flag: &str,
    raw_flag: &str,
    inline_val: Option<InlineVal<'_>>,
    via_remap: bool,
) -> Result<(), Error> {
    if inline_val.is_none() {
        if resolved.leaf_field.is_some_and(|f| f.countable) {
            let origin = Origin::cli(safe_flag, cur.cwd.to_path_buf());
            cur.out.ops.push(CliOp::Count {
                path: resolved.path,
                origin,
            });
            return Ok(());
        }
        if resolved.type_spec.is_some_and(TypeSpec::is_bool) {
            let origin = Origin::cli(safe_flag, cur.cwd.to_path_buf());
            cur.out.ops.push(CliOp::Set {
                path: resolved.path,
                entry: Entry::new(Node::Scalar(Scalar::Bool(true)), origin, None),
            });
            return Ok(());
        }
        if let Some(missing) = resolved.leaf_field.and_then(|f| f.default_missing_value) {
            let target = CliValueTarget {
                path: resolved.path,
                type_spec: resolved.type_spec,
                is_secret: resolved.is_secret,
                delimiter: resolved.leaf_field.and_then(|f| f.delimiter),
                num_args: 1,
                via_remap,
            };
            return push_typed_cli_value(
                cur,
                target,
                safe_flag,
                safe_flag,
                Some(InlineVal::Str(missing)),
            );
        }
    }
    let num_args = resolved
        .leaf_field
        .filter(|f| resolved.type_spec == Some(&f.type_spec))
        .map_or(1, FieldSpec::effective_num_args);
    let target = CliValueTarget {
        path: resolved.path,
        type_spec: resolved.type_spec,
        is_secret: resolved.is_secret,
        delimiter: resolved.leaf_field.and_then(|f| f.delimiter),
        num_args,
        via_remap,
    };
    push_typed_cli_value(cur, target, safe_flag, raw_flag, inline_val)
}

enum DottedNegation<'a> {
    Allowed {
        resolved: ResolvedPath<'a>,
        via_remap: bool,
        remap_deprecated: Option<&'static str>,
    },
    Disabled,
}

fn resolve_dotted_negation<'a>(
    spec: &'a CommandSpec,
    active_subs: &[&'a SubcommandSpec],
    segments: &[String],
) -> Option<DottedNegation<'a>> {
    if let Some(stripped) = segments.first().and_then(|s| s.strip_prefix("no-"))
        && !stripped.is_empty()
    {
        let mut cand = segments.to_vec();
        cand[0] = stripped.to_owned();
        if let Some(neg) = try_negatable_dotted(spec, active_subs, &cand) {
            return Some(neg);
        }
    }
    if let Some(stripped) = segments.last().and_then(|s| s.strip_prefix("no-"))
        && !stripped.is_empty()
    {
        let mut cand = segments.to_vec();
        let last = cand.len() - 1;
        cand[last] = stripped.to_owned();
        if let Some(neg) = try_negatable_dotted(spec, active_subs, &cand) {
            return Some(neg);
        }
    }
    None
}

fn try_negatable_dotted<'a>(
    spec: &'a CommandSpec,
    active_subs: &[&'a SubcommandSpec],
    cand: &[String],
) -> Option<DottedNegation<'a>> {
    if let Some(matched) = match_cli_remap(spec, active_subs, cand) {
        let remap_deprecated = matched.deprecated;
        if let Some(resolved) = resolve_remap_match(matched, true)
            && resolved.type_spec.is_some_and(TypeSpec::is_bool)
        {
            return Some(if resolved.leaf_field.is_none_or(|f| !f.no_negate) {
                DottedNegation::Allowed {
                    resolved,
                    via_remap: true,
                    remap_deprecated,
                }
            } else {
                DottedNegation::Disabled
            });
        }
    }
    if let Some(resolved) = resolve_schema_path(spec, active_subs, cand, true)
        && resolved.type_spec.is_some_and(TypeSpec::is_bool)
    {
        return Some(
            if resolved
                .leaf_field
                .is_none_or(|f| !f.no_negate && f.negate_long.is_none())
            {
                DottedNegation::Allowed {
                    resolved,
                    via_remap: false,
                    remap_deprecated: None,
                }
            } else {
                DottedNegation::Disabled
            },
        );
    }
    None
}

fn handle_secret_file_flag(
    cur: &mut CliCursor<'_>,
    field: &FieldSpec,
    path: Vec<String>,
    safe_flag: &str,
    inline_val: Option<InlineVal<'_>>,
) -> Result<(), Error> {
    let raw_path: PathBuf = match inline_val {
        Some(v) => v.to_path_buf(),
        None => next_os_arg(cur.args, cur.idx, safe_flag)?.into(),
    };
    let label = format!("{safe_flag} {}", raw_path.display());
    let origin = Origin::cli_secret_file(label, cur.cwd.to_path_buf());
    let node = read_secret_file_node(
        &raw_path,
        cur.cwd,
        Some(&field.type_spec),
        field.delimiter,
        &origin,
    )
    .map_err(Error::from_issue)?;
    cur.out.ops.push(CliOp::Set {
        path,
        entry: Entry::new(node, origin, None),
    });
    Ok(())
}

fn resolve_secret_file_path<'a>(
    spec: &'a CommandSpec,
    active_subs: &[&'a SubcommandSpec],
    segments: &[String],
) -> Option<ResolvedPath<'a>> {
    let last = segments.last()?;
    let base = last
        .strip_suffix("-file")
        .or_else(|| last.strip_suffix("_file"))?;
    if base.is_empty() {
        return None;
    }
    let mut cand = segments.to_vec();
    *cand.last_mut().expect("non-empty") = base.to_owned();
    let resolved = resolve_schema_path(spec, active_subs, &cand, true)?;
    resolved
        .leaf_field
        .is_some_and(|f| f.secret_file)
        .then_some(resolved)
}

fn handle_field_flag(
    cur: &mut CliCursor<'_>,
    field: &FieldSpec,
    path: Vec<String>,
    safe_flag: &str,
    raw_flag: &str,
    inline_val: Option<InlineVal<'_>>,
) -> Result<(), Error> {
    if field.countable && inline_val.is_none() {
        let origin = Origin::cli(safe_flag, cur.cwd.to_path_buf());
        cur.out.ops.push(CliOp::Count { path, origin });
        return Ok(());
    }
    if field.type_spec.is_bool() && inline_val.is_none() {
        let origin = Origin::cli(safe_flag, cur.cwd.to_path_buf());
        cur.out.ops.push(CliOp::Set {
            path,
            entry: Entry::new(Node::Scalar(Scalar::Bool(true)), origin, None),
        });
        return Ok(());
    }
    let (eff_inline, eff_raw_flag) = match (inline_val, field.default_missing_value) {
        (None, Some(missing)) => (Some(InlineVal::Str(missing)), safe_flag),
        (other, _) => (other, raw_flag),
    };

    let target = CliValueTarget {
        path,
        type_spec: Some(&field.type_spec),
        is_secret: field.secret || field.type_spec.contains_secret(),
        delimiter: field.delimiter,
        num_args: field.effective_num_args(),
        via_remap: false,
    };
    push_typed_cli_value(cur, target, safe_flag, eff_raw_flag, eff_inline)
}

fn handle_remap_flag(
    cur: &mut CliCursor<'_>,
    matched: RemapMatch,
    safe_flag: &str,
    raw_flag: &str,
    inline_val: Option<InlineVal<'_>>,
) -> Result<(), Error> {
    let deprecated = matched.deprecated;
    let missing_val = matched
        .extra_tail
        .is_empty()
        .then(|| matched.leaf_field.and_then(|f| f.default_missing_value))
        .flatten();
    if matched.extra_tail.is_empty() {
        if let Some(field) = matched.leaf_field
            && matched.cursor.type_spec() == Some(&field.type_spec)
        {
            if field.countable && inline_val.is_none() {
                push_deprecated_remap_warning(
                    &mut cur.out.warnings,
                    safe_flag,
                    &matched.canonical_prefix,
                    deprecated,
                );
                let origin = Origin::cli(safe_flag, cur.cwd.to_path_buf());
                cur.out.ops.push(CliOp::Count {
                    path: matched.canonical_prefix,
                    origin,
                });
                return Ok(());
            }
            if field.type_spec.is_bool() && inline_val.is_none() {
                push_deprecated_remap_warning(
                    &mut cur.out.warnings,
                    safe_flag,
                    &matched.canonical_prefix,
                    deprecated,
                );
                let origin = Origin::cli(safe_flag, cur.cwd.to_path_buf());
                cur.out.ops.push(CliOp::Set {
                    path: matched.canonical_prefix,
                    entry: Entry::new(Node::Scalar(Scalar::Bool(true)), origin, None),
                });
                return Ok(());
            }
        } else if matched.cursor.is_bool() && inline_val.is_none() {
            push_deprecated_remap_warning(
                &mut cur.out.warnings,
                safe_flag,
                &matched.canonical_prefix,
                deprecated,
            );
            let origin = Origin::cli(safe_flag, cur.cwd.to_path_buf());
            cur.out.ops.push(CliOp::Set {
                path: matched.canonical_prefix,
                entry: Entry::new(Node::Scalar(Scalar::Bool(true)), origin, None),
            });
            return Ok(());
        }
    }
    let Some(resolved) = resolve_remap_match(matched, true) else {
        return Err(usage_err(
            safe_flag,
            format!("option `{safe_flag}` is not enabled on the CLI"),
        ));
    };
    push_deprecated_remap_warning(&mut cur.out.warnings, safe_flag, &resolved.path, deprecated);
    let (eff_inline, eff_raw_flag) = match (inline_val, missing_val) {
        (None, Some(missing)) => (Some(InlineVal::Str(missing)), safe_flag),
        (other, _) => (other, raw_flag),
    };
    let num_args = resolved
        .leaf_field
        .filter(|f| resolved.type_spec == Some(&f.type_spec))
        .map_or(1, FieldSpec::effective_num_args);
    let target = CliValueTarget {
        path: resolved.path,
        type_spec: resolved.type_spec,
        is_secret: resolved.is_secret,
        delimiter: resolved.leaf_field.and_then(|f| f.delimiter),
        num_args,
        via_remap: true,
    };
    push_typed_cli_value(cur, target, safe_flag, eff_raw_flag, eff_inline)
}

fn push_deprecated_remap_warning(
    warnings: &mut Vec<Warning>,
    safe_flag: &str,
    path: &[String],
    deprecated: Option<&'static str>,
) {
    let Some(note) = deprecated else {
        return;
    };
    let warning = Warning::typed(
        WarningKind::Deprecated,
        format_deprecated_message(&format!("option `{safe_flag}`"), note),
    )
    .with_origin(format!("`{safe_flag}`"))
    .with_path(path.to_vec());
    if !warnings.contains(&warning) {
        warnings.push(warning);
    }
}

fn push_typed_cli_value(
    cur: &mut CliCursor<'_>,
    target: CliValueTarget<'_>,
    safe_flag: &str,
    raw_flag: &str,
    inline_val: Option<InlineVal<'_>>,
) -> Result<(), Error> {
    if target.num_args > 1 {
        if inline_val.is_some() && safe_flag.starts_with('-') {
            return Err(usage_err(
                safe_flag,
                format!(
                    "option `{safe_flag}` requires {} separate arguments (cannot use inline value)",
                    target.num_args
                ),
            ));
        }
        if inline_val.is_none() {
            return push_multi_arg_cli_value(cur, target, safe_flag);
        }
    }

    let raw_os: OsString;
    let (text_opt, raw_non_utf8, origin) = match inline_val {
        Some(v) => {
            let label = if target.is_secret {
                safe_flag.to_owned()
            } else if raw_flag.contains('=') || raw_flag.starts_with("--") {
                raw_flag.to_owned()
            } else {
                format!("{raw_flag}{}", v.lossy())
            };
            let origin = Origin::cli(label, cur.cwd.to_path_buf());
            match v.as_str() {
                Some(text) => (Some(text), None, origin),
                None => (None, Some(v.to_os_string()), origin),
            }
        }
        None => {
            raw_os = next_os_arg(cur.args, cur.idx, safe_flag)?;
            let label = if target.is_secret {
                safe_flag.to_owned()
            } else {
                format!("{safe_flag} {}", raw_os.to_string_lossy())
            };
            let origin = Origin::cli(label, cur.cwd.to_path_buf());
            match raw_os.to_str() {
                Some(text) => (Some(text), None, origin),
                None => (None, Some(cur.args[*cur.idx - 1].clone()), origin),
            }
        }
    };

    if let Some(TypeSpec::List(elem)) = target.type_spec.map(TypeSpec::unwrap_wrappers) {
        if let Some(text) = text_opt
            && text.starts_with('[')
            && let Ok(Node::List(items)) = parse_inline_value(text, &origin)
        {
            cur.out.ops.push(CliOp::Set {
                path: target.path,
                entry: Entry::new(Node::List(items), origin, None),
            });
            return Ok(());
        }
        if let Some(delim) = target.delimiter
            && let Some(text) = text_opt
        {
            if text.is_empty() {
                cur.out.ops.push(CliOp::Set {
                    path: target.path,
                    entry: Entry::new(Node::List(Vec::new()), origin, None),
                });
            } else {
                for part in text.split(delim) {
                    let node = parse_scalar_or_inline(part, Some(elem), &origin)?;
                    cur.out.ops.push(CliOp::Push {
                        path: target.path.clone(),
                        entry: Entry::new(node, Rc::clone(&origin), None),
                    });
                }
            }
            return Ok(());
        }
        let node = match text_opt {
            Some(text) => parse_scalar_or_inline(text, Some(elem), &origin)?,
            None => Node::Scalar(Scalar::OsString(raw_non_utf8.expect("non-UTF-8 value"))),
        };
        cur.out.ops.push(CliOp::Push {
            path: target.path,
            entry: Entry::new(node, origin, None),
        });
        return Ok(());
    }

    if let Some(TypeSpec::Map(val_ty)) = target.type_spec.map(TypeSpec::unwrap_wrappers)
        && !text_opt.is_some_and(|t| t.starts_with('{'))
    {
        let kv: Option<(&str, InlineVal<'_>)> = match (text_opt, raw_non_utf8.as_ref()) {
            (Some(text), _) => text.split_once('=').map(|(k, v)| (k, InlineVal::Str(v))),
            (None, Some(raw)) => split_raw_eq(raw.as_bytes()),
            (None, None) => None,
        };
        let Some((key, val)) = kv else {
            return Err(usage_err(
                safe_flag,
                format!("expected `KEY=VALUE` or inline table `{{ ... }}` for `{safe_flag}`"),
            ));
        };
        if key.is_empty() {
            return Err(usage_err(
                safe_flag,
                format!("map key must not be empty for `{safe_flag}`"),
            ));
        }
        let mut entry_path = target.path;
        entry_path.push(key.to_owned());
        let node = match val {
            InlineVal::Str(text) => parse_scalar_or_inline(text, Some(*val_ty), &origin)?,
            InlineVal::Bytes(b) => Node::Scalar(Scalar::OsString(OsString::from_vec(b.to_vec()))),
        };
        if matches!(node, Node::Table(_)) {
            validate_cli_inline_node(
                cur.spec,
                &entry_path,
                Some(*val_ty),
                &node,
                safe_flag,
                target.via_remap,
            )?;
        }
        cur.out.ops.push(CliOp::Set {
            path: entry_path,
            entry: Entry::new(node, origin, None),
        });
        return Ok(());
    }

    let node = match text_opt {
        Some(text) => parse_scalar_or_inline(text, target.type_spec, &origin)?,
        None => Node::Scalar(Scalar::OsString(raw_non_utf8.expect("non-UTF-8 value"))),
    };
    if matches!(node, Node::Table(_)) {
        validate_cli_inline_node(
            cur.spec,
            &target.path,
            target.type_spec,
            &node,
            safe_flag,
            target.via_remap,
        )?;
    }
    cur.out.ops.push(CliOp::Set {
        path: target.path,
        entry: Entry::new(node, origin, None),
    });
    Ok(())
}

fn push_multi_arg_cli_value(
    cur: &mut CliCursor<'_>,
    target: CliValueTarget<'_>,
    safe_flag: &str,
) -> Result<(), Error> {
    let n = usize::from(target.num_args);
    let mut tokens = Vec::with_capacity(n);
    for _ in 0..n {
        if *cur.idx < cur.args.len() {
            tokens.push(cur.args[*cur.idx].clone());
            *cur.idx += 1;
        } else {
            return Err(usage_err(
                safe_flag,
                format!("option `{safe_flag}` requires {n} arguments"),
            ));
        }
    }

    let origin = if target.is_secret {
        Origin::cli(safe_flag, cur.cwd.to_path_buf())
    } else {
        let mut label = safe_flag.to_owned();
        for tok in &tokens {
            label.push(' ');
            label.push_str(&tok.to_string_lossy());
        }
        Origin::cli(label, cur.cwd.to_path_buf())
    };

    match target.type_spec.map(TypeSpec::unwrap_wrappers) {
        Some(TypeSpec::Map(val_ty)) => {
            let key = tokens[0].to_str().ok_or_else(|| {
                usage_err(
                    safe_flag,
                    format!("map key for `{safe_flag}` must be valid UTF-8"),
                )
            })?;
            if key.is_empty() {
                return Err(usage_err(
                    safe_flag,
                    format!("map key must not be empty for `{safe_flag}`"),
                ));
            }
            let mut entry_path = target.path;
            entry_path.push(key.to_owned());
            let node = match tokens[1].to_str() {
                Some(text) => parse_scalar_or_inline(text, Some(*val_ty), &origin)?,
                None => Node::Scalar(Scalar::OsString(tokens[1].clone())),
            };
            if matches!(node, Node::Table(_)) {
                validate_cli_inline_node(
                    cur.spec,
                    &entry_path,
                    Some(*val_ty),
                    &node,
                    safe_flag,
                    target.via_remap,
                )?;
            }
            cur.out.ops.push(CliOp::Set {
                path: entry_path,
                entry: Entry::new(node, origin, None),
            });
            Ok(())
        }
        Some(TypeSpec::Tuple(elems)) => {
            let mut items = Vec::with_capacity(n);
            for (tok, elem_ty) in tokens.into_iter().zip(elems.iter()) {
                let node = match tok.to_str() {
                    Some(text) => parse_scalar_or_inline(text, Some(elem_ty), &origin)?,
                    None => Node::Scalar(Scalar::OsString(tok)),
                };
                items.push(Entry::new(node, Rc::clone(&origin), None));
            }
            cur.out.ops.push(CliOp::Set {
                path: target.path,
                entry: Entry::new(Node::List(items), origin, None),
            });
            Ok(())
        }
        Some(TypeSpec::List(inner)) => {
            let elems: &[TypeSpec] = match inner.unwrap_wrappers() {
                TypeSpec::Tuple(elems) => elems,
                _ => &[],
            };
            let mut items = Vec::with_capacity(n);
            for (i, tok) in tokens.into_iter().enumerate() {
                let elem_ty = elems.get(i);
                let node = match tok.to_str() {
                    Some(text) => parse_scalar_or_inline(text, elem_ty, &origin)?,
                    None => Node::Scalar(Scalar::OsString(tok)),
                };
                items.push(Entry::new(node, Rc::clone(&origin), None));
            }
            cur.out.ops.push(CliOp::Push {
                path: target.path,
                entry: Entry::new(Node::List(items), origin, None),
            });
            Ok(())
        }
        _ => Err(usage_err(
            safe_flag,
            format!("option `{safe_flag}` does not accept {n} arguments"),
        )),
    }
}

/// Validates that an inline CLI table (`--net='{...}'`) does not write through
/// any exclusively-remapped canonical path or any nested field disabled on CLI.
fn validate_cli_inline_node(
    spec: &CommandSpec,
    path: &[String],
    target_ty: Option<&TypeSpec>,
    node: &Node,
    raw_flag: &str,
    via_remap: bool,
) -> Result<(), Error> {
    let Node::Table(table) = node else {
        return Ok(());
    };
    for (key, child) in table {
        let mut child_path = path.to_vec();
        child_path.push(key.clone());
        if !via_remap && let Some(hint) = find_exclusive_remap_hint(spec, &child_path) {
            let shown = format_path(child_path.iter().map(String::as_str));
            let msg = if spec.overrides == OverrideSyntax::Bare {
                format!("option `{shown}` is remapped; use `{hint}=<value>`")
            } else {
                format!("option `--{shown}` is remapped; use `--{hint}`")
            };
            return Err(usage_err(raw_flag, msg));
        }
        let child_ty = match target_ty.map(TypeSpec::unwrap_wrappers) {
            Some(TypeSpec::Struct(fields)) => {
                if let Some(f) = fields
                    .iter()
                    .find(|f| f.name == key || f.long == key || eq_kebab_or_snake(f.name, key))
                {
                    if !f.exposes_on_cli_in(false) {
                        let shown = format_path(child_path.iter().map(String::as_str));
                        return Err(usage_err(
                            raw_flag,
                            format!("option `{shown}` is not enabled on the CLI"),
                        ));
                    }
                    Some(&f.type_spec)
                } else {
                    None
                }
            }
            Some(TypeSpec::Map(inner)) => Some(*inner),
            Some(TypeSpec::Enum(variants)) => variants
                .iter()
                .find(|v| v.name == key)
                .and_then(|v| v.payload),
            _ => None,
        };
        validate_cli_inline_node(
            spec,
            &child_path,
            child_ty,
            &child.node,
            raw_flag,
            via_remap,
        )?;
    }
    Ok(())
}

fn parse_scalar_or_inline(
    text: &str,
    target_ty: Option<&TypeSpec>,
    origin: &Rc<Origin>,
) -> Result<Node, Error> {
    if target_ty.is_none_or(TypeSpec::expects_structured_inline) {
        parse_inline_value(text, origin)
    } else {
        Ok(Node::typed(text))
    }
}

#[allow(clippy::too_many_arguments)]
fn push_positional(
    spec: &CommandSpec,
    active_subs: &[&SubcommandSpec],
    pos_index: &mut usize,
    last_pos_index: &mut usize,
    use_last: bool,
    verbatim_trailing: bool,
    raw_os: &OsString,
    cwd: &Path,
    out: &mut CliParse,
) -> Result<bool, Error> {
    let fields = active_fields(spec, active_subs);
    let no_cli = active_no_cli(spec, active_subs);
    let field = if use_last {
        last_positional_at(fields, no_cli, *last_pos_index)
    } else {
        positional_at(fields, no_cli, *pos_index)
    };
    let Some(field) = field else {
        let shown = raw_os.to_string_lossy();
        return Err(usage_err(&shown, format!("unexpected argument `{shown}`")));
    };
    if !field.variadic && !field.custom_args {
        if use_last {
            *last_pos_index += 1;
        } else {
            *pos_index += 1;
        }
    }

    let mut path: Vec<String> = active_subs
        .iter()
        .map(|s| s.config_key.to_owned())
        .collect();
    path.push(field.name.to_owned());

    let is_secret = field.secret || field.type_spec.contains_secret();
    let origin = if is_secret {
        Origin::cli(format!("<{}>", field.name), cwd.to_path_buf())
    } else {
        Origin::cli(raw_os.to_string_lossy(), cwd.to_path_buf())
    };

    let elem_ty = match field.type_spec.unwrap_wrappers() {
        TypeSpec::List(elem) => Some(*elem),
        other => Some(other),
    };
    if (field.variadic || field.type_spec.is_list())
        && !field.trailing
        && !verbatim_trailing
        && let Some(delim) = field.delimiter
        && let Some(text) = raw_os.to_str()
    {
        if text.starts_with('[')
            && let Ok(Node::List(items)) = parse_inline_value(text, &origin)
        {
            out.ops.push(CliOp::Set {
                path,
                entry: Entry::new(Node::List(items), origin, None),
            });
            return Ok(false);
        }
        if text.is_empty() {
            out.ops.push(CliOp::Set {
                path,
                entry: Entry::new(Node::List(Vec::new()), origin, None),
            });
        } else {
            for part in text.split(delim) {
                let node = parse_scalar_or_inline(part, elem_ty, &origin)?;
                out.ops.push(CliOp::Push {
                    path: path.clone(),
                    entry: Entry::new(node, Rc::clone(&origin), None),
                });
            }
        }
        return Ok(false);
    }

    let node = match raw_os.to_str() {
        Some(text) if field.trailing || verbatim_trailing => Node::typed(text),
        Some(text) => parse_scalar_or_inline(text, elem_ty, &origin)?,
        None => Node::Scalar(Scalar::OsString(raw_os.clone())),
    };
    if field.variadic || field.custom_args || field.type_spec.is_list() {
        out.ops.push(CliOp::Push {
            path,
            entry: Entry::new(node, origin, None),
        });
    } else {
        out.ops.push(CliOp::Set {
            path,
            entry: Entry::new(node, origin, None),
        });
    }
    Ok(field.trailing)
}

fn find_trigger_field<'a>(
    spec: &'a CommandSpec,
    active_subs: &[&'a SubcommandSpec],
) -> Option<&'a FieldSpec> {
    let fields = active_fields(spec, active_subs);
    let no_cli = active_no_cli(spec, active_subs);
    fields
        .iter()
        .find(|f| f.positional && f.trailing && f.trigger.is_some() && f.exposes_on_cli_in(no_cli))
}

fn try_trigger_tail(
    spec: &CommandSpec,
    active_subs: &[&SubcommandSpec],
    remaining: &[OsString],
    cwd: &Path,
    out: &mut CliParse,
) -> bool {
    let Some(first) = remaining.first() else {
        return false;
    };
    let Some(field) = find_trigger_field(spec, active_subs) else {
        return false;
    };
    let pred = field.trigger.expect("trigger present");
    if !pred(first.as_os_str()) {
        return false;
    }
    capture_triggered_args(field, active_subs, remaining, cwd, out);
    true
}

fn capture_triggered_args(
    field: &FieldSpec,
    active_subs: &[&SubcommandSpec],
    remaining: &[OsString],
    cwd: &Path,
    out: &mut CliParse,
) {
    let mut path: Vec<String> = active_subs
        .iter()
        .map(|s| s.config_key.to_owned())
        .collect();
    path.push(field.name.to_owned());

    let is_secret = field.secret || field.type_spec.contains_secret();
    let list_origin = if is_secret {
        Origin::cli(format!("<{}>", field.name), cwd.to_path_buf())
    } else {
        let first_label = remaining
            .first()
            .map(|os| os.to_string_lossy().into_owned())
            .unwrap_or_default();
        Origin::cli(first_label, cwd.to_path_buf())
    };
    let mut items = Vec::with_capacity(remaining.len());
    for raw_os in remaining {
        let item_origin = if is_secret {
            Rc::clone(&list_origin)
        } else {
            Origin::cli(raw_os.to_string_lossy(), cwd.to_path_buf())
        };
        let node = match raw_os.to_str() {
            Some(text) => Node::typed(text),
            None => Node::Scalar(Scalar::OsString(raw_os.clone())),
        };
        items.push(Entry::new(node, item_origin, None));
    }
    out.ops.push(CliOp::Set {
        path,
        entry: Entry::new(Node::List(items), list_origin, None),
    });
}

fn enter_subcommand<'a>(
    sub: &'a SubcommandSpec,
    active_subs: &mut Vec<&'a SubcommandSpec>,
    out: &mut CliParse,
    pos_index: &mut usize,
    last_pos_index: &mut usize,
    trailing_active: &mut bool,
) {
    out.subcommands.push(sub.config_key.to_owned());
    out.subcommand_cli_names.push(sub.name.to_owned());
    active_subs.push(sub);
    *pos_index = 0;
    *last_pos_index = 0;
    *trailing_active = false;
}

fn active_subcommand_required(spec: &CommandSpec, active_subs: &[&SubcommandSpec]) -> bool {
    active_subs
        .last()
        .map_or(spec.subcommand_required, |sub| sub.subcommand_required)
}

fn active_default_subcommand<'a>(
    spec: &'a CommandSpec,
    active_subs: &[&'a SubcommandSpec],
) -> Option<&'a SubcommandSpec> {
    if !active_subcommand_required(spec, active_subs) {
        return None;
    }
    active_subcommands(spec, active_subs)
        .iter()
        .find(|s| s.is_default)
}

fn active_external_subcommand<'a>(
    spec: &'a CommandSpec,
    active_subs: &[&'a SubcommandSpec],
) -> Option<&'a SubcommandSpec> {
    active_subcommands(spec, active_subs)
        .iter()
        .find(|s| s.is_external)
}

fn capture_external_subcommand<'a>(
    ext_sub: &'a SubcommandSpec,
    active_subs: &mut Vec<&'a SubcommandSpec>,
    first_arg: &OsString,
    rest_args: &[OsString],
    cwd: &Path,
    out: &mut CliParse,
) {
    out.subcommands.push(ext_sub.config_key.to_owned());
    let mut path: Vec<String> = active_subs
        .iter()
        .map(|s| s.config_key.to_owned())
        .collect();
    path.push(ext_sub.config_key.to_owned());
    path.push("args".to_owned());
    active_subs.push(ext_sub);
    for raw_os in std::iter::once(first_arg).chain(rest_args.iter()) {
        let origin = Origin::cli(raw_os.to_string_lossy(), cwd.to_path_buf());
        let node = match raw_os.to_str() {
            Some(text) => Node::typed(text),
            None => Node::Scalar(Scalar::OsString(raw_os.clone())),
        };
        out.ops.push(CliOp::Push {
            path: path.clone(),
            entry: Entry::new(node, origin, None),
        });
    }
}

fn default_sub_accepts_long(
    spec: &CommandSpec,
    active_subs: &[&SubcommandSpec],
    def_sub: &SubcommandSpec,
    flag_part: &str,
) -> bool {
    let mut probe = active_subs.to_vec();
    probe.push(def_sub);
    if (!flag_part.contains('.')
        && match_cli_remap(spec, &probe, &[flag_part.to_owned()]).is_some())
        || find_long_field(spec, &probe, flag_part).is_some()
        || find_negate_long_field(spec, &probe, flag_part).is_some()
        || find_secret_file_field(spec, &probe, flag_part).is_some()
    {
        return true;
    }
    if !flag_part.contains('.')
        && let Some(base) = flag_part.strip_prefix("no-")
        && let Some(matched) = match_cli_remap(spec, &probe, &[base.to_owned()])
        && matched.extra_tail.is_empty()
        && matched.cursor.is_bool()
        && matched.leaf_field.is_none_or(|f| !f.no_negate)
    {
        return true;
    }
    false
}

fn default_sub_accepts_short(
    spec: &CommandSpec,
    active_subs: &[&SubcommandSpec],
    def_sub: &SubcommandSpec,
    ch: char,
) -> bool {
    let mut probe = active_subs.to_vec();
    probe.push(def_sub);
    match_cli_remap_short(spec, &probe, ch).is_some()
        || find_short_field(spec, &probe, ch).is_some()
        || find_negate_short_field(spec, &probe, ch).is_some()
}

fn has_positional_slot(
    spec: &CommandSpec,
    active_subs: &[&SubcommandSpec],
    pos_index: usize,
) -> bool {
    positional_at(
        active_fields(spec, active_subs),
        active_no_cli(spec, active_subs),
        pos_index,
    )
    .is_some()
}

fn has_last_positionals(fields: &[FieldSpec], scope_no_cli: bool) -> bool {
    fields
        .iter()
        .any(|f| f.positional && f.last && f.exposes_on_cli_in(scope_no_cli))
}

fn scope_has_any_positional(fields: &[FieldSpec], scope_no_cli: bool) -> bool {
    fields
        .iter()
        .any(|f| f.positional && f.exposes_on_cli_in(scope_no_cli))
}

fn has_any_positional_for_post_dash(
    spec: &CommandSpec,
    active_subs: &[&SubcommandSpec],
    pos_index: usize,
    last_pos_index: usize,
) -> bool {
    let fields = active_fields(spec, active_subs);
    let no_cli = active_no_cli(spec, active_subs);
    if has_last_positionals(fields, no_cli) {
        last_positional_at(fields, no_cli, last_pos_index).is_some()
    } else {
        positional_at(fields, no_cli, pos_index).is_some()
    }
}

fn positional_at(fields: &[FieldSpec], scope_no_cli: bool, pos_index: usize) -> Option<&FieldSpec> {
    let mut seen = 0;
    let mut last_variadic = None;
    for field in fields {
        if field.positional
            && !field.last
            && field.trigger.is_none()
            && field.exposes_on_cli_in(scope_no_cli)
        {
            if seen == pos_index {
                return Some(field);
            }
            if field.variadic || field.custom_args {
                last_variadic = Some(field);
            }
            seen += 1;
        }
    }
    last_variadic
}

fn last_positional_at(
    fields: &[FieldSpec],
    scope_no_cli: bool,
    last_pos_index: usize,
) -> Option<&FieldSpec> {
    let mut seen = 0;
    let mut last_variadic = None;
    for field in fields {
        if field.positional && field.last && field.exposes_on_cli_in(scope_no_cli) {
            if seen == last_pos_index {
                return Some(field);
            }
            if field.variadic || field.custom_args {
                last_variadic = Some(field);
            }
            seen += 1;
        }
    }
    last_variadic
}

fn active_no_cli(spec: &CommandSpec, active_subs: &[&SubcommandSpec]) -> bool {
    spec.no_cli || active_subs.iter().any(|s| s.no_cli)
}

fn scope_no_cli_at(spec: &CommandSpec, active_subs: &[&SubcommandSpec], depth: usize) -> bool {
    spec.no_cli || active_subs[..=depth].iter().any(|s| s.no_cli)
}

fn active_fields<'a>(spec: &'a CommandSpec, active_subs: &[&'a SubcommandSpec]) -> &'a [FieldSpec] {
    active_subs.last().map_or(spec.fields, |sub| sub.fields)
}

fn active_subcommands<'a>(
    spec: &'a CommandSpec,
    active_subs: &[&'a SubcommandSpec],
) -> &'a [SubcommandSpec] {
    active_subs
        .last()
        .map_or(spec.subcommands, |sub| sub.subcommands)
}

/// Splits `foo=bar` into `("foo", Some("bar"))`, respecting quotes (and `\`
/// escapes inside double quotes) before `=`.
fn split_flag_value(body: &str) -> (&str, Option<&str>) {
    let mut in_quote: Option<char> = None;
    let mut escaped = false;
    for (i, ch) in body.char_indices() {
        match in_quote {
            Some('"') if escaped => escaped = false,
            Some('"') if ch == '\\' => escaped = true,
            Some(q) if ch == q => in_quote = None,
            Some(_) => {}
            None if ch == '"' || ch == '\'' => in_quote = Some(ch),
            None if ch == '=' => return (&body[..i], Some(&body[i + 1..])),
            None => {}
        }
    }
    (body, None)
}

fn find_scoped_field<'a>(
    spec: &'a CommandSpec,
    active_subs: &[&'a SubcommandSpec],
    mut pred: impl FnMut(&FieldSpec) -> bool,
) -> Option<(Vec<String>, &'a FieldSpec)> {
    for depth in (0..active_subs.len()).rev() {
        let is_active = depth + 1 == active_subs.len();
        let no_cli = scope_no_cli_at(spec, active_subs, depth);
        if let Some(field) = active_subs[depth].fields.iter().find(|f| {
            !f.positional && (is_active || !f.local) && f.exposes_on_cli_in(no_cli) && pred(f)
        }) {
            let prefix = active_subs[..=depth]
                .iter()
                .map(|s| s.config_key.to_owned())
                .collect();
            return Some((prefix, field));
        }
    }
    let root_is_active = active_subs.is_empty();
    spec.fields
        .iter()
        .find(|f| {
            !f.positional
                && (root_is_active || !f.local)
                && f.exposes_on_cli_in(spec.no_cli)
                && pred(f)
        })
        .map(|f| (Vec::new(), f))
}

fn find_long_field<'a>(
    spec: &'a CommandSpec,
    active_subs: &[&'a SubcommandSpec],
    long: &str,
) -> Option<(Vec<String>, &'a FieldSpec)> {
    find_scoped_field(spec, active_subs, |f| f.matches_long(long))
}

fn find_short_field<'a>(
    spec: &'a CommandSpec,
    active_subs: &[&'a SubcommandSpec],
    short: char,
) -> Option<(Vec<String>, &'a FieldSpec)> {
    find_scoped_field(spec, active_subs, |f| f.matches_short(short))
}

fn find_negate_long_field<'a>(
    spec: &'a CommandSpec,
    active_subs: &[&'a SubcommandSpec],
    flag: &str,
) -> Option<(Vec<String>, &'a FieldSpec)> {
    find_scoped_field(spec, active_subs, |f| f.matches_negate_long(flag))
}

fn find_negate_short_field<'a>(
    spec: &'a CommandSpec,
    active_subs: &[&'a SubcommandSpec],
    short: char,
) -> Option<(Vec<String>, &'a FieldSpec)> {
    find_scoped_field(spec, active_subs, |f| f.matches_negate_short(short))
}

fn find_secret_file_field<'a>(
    spec: &'a CommandSpec,
    active_subs: &[&'a SubcommandSpec],
    flag: &str,
) -> Option<(Vec<String>, &'a FieldSpec)> {
    find_scoped_field(spec, active_subs, |f| f.matches_secret_file_long(flag))
}

struct ResolvedPath<'a> {
    path: Vec<String>,
    type_spec: Option<&'a TypeSpec>,
    leaf_field: Option<&'a FieldSpec>,
    is_secret: bool,
}

fn resolve_remap_match(
    matched: RemapMatch,
    require_cli_exposed: bool,
) -> Option<ResolvedPath<'static>> {
    let mut path = matched.canonical_prefix;
    if matched.extra_tail.is_empty() {
        return Some(ResolvedPath {
            path,
            type_spec: matched.cursor.type_spec(),
            leaf_field: matched.leaf_field,
            is_secret: matched.is_secret
                || matched
                    .cursor
                    .type_spec()
                    .is_some_and(TypeSpec::contains_secret),
        });
    }
    match matched.cursor {
        TargetCursor::Type(ty) => {
            let (resolved_ty, leaf_field, secret) = normalize_tail(
                ty,
                None,
                &matched.extra_tail,
                &mut path,
                matched.is_secret,
                false,
                require_cli_exposed,
            )?;
            Some(ResolvedPath {
                path,
                type_spec: resolved_ty,
                leaf_field,
                is_secret: secret,
            })
        }
        TargetCursor::Scope {
            fields,
            subcommands,
        } => {
            let (resolved_ty, leaf_field, secret) = normalize_scope_tail(
                fields,
                subcommands,
                &matched.extra_tail,
                &mut path,
                false,
                require_cli_exposed,
            )?;
            Some(ResolvedPath {
                path,
                type_spec: resolved_ty,
                leaf_field,
                is_secret: secret || matched.is_secret,
            })
        }
    }
}

fn resolve_schema_path<'a>(
    spec: &'a CommandSpec,
    active_subs: &[&'a SubcommandSpec],
    segments: &[String],
    require_cli_exposed: bool,
) -> Option<ResolvedPath<'a>> {
    let first = &segments[0];
    for depth in (0..active_subs.len()).rev() {
        let is_active = depth + 1 == active_subs.len();
        let scope_no_cli = scope_no_cli_at(spec, active_subs, depth);
        if let Some(field) = find_field_by_cli_or_key(
            active_subs[depth].fields,
            first,
            require_cli_exposed,
            !require_cli_exposed || is_active,
            segments.len() > 1,
            scope_no_cli,
        ) {
            let mut out: Vec<String> = active_subs[..=depth]
                .iter()
                .map(|s| s.config_key.to_owned())
                .collect();
            out.push(field.name.to_owned());
            let child_no_cli = !field.exposes_on_cli_in(scope_no_cli);
            let (ty, leaf_field, secret) = normalize_tail(
                &field.type_spec,
                Some(field),
                &segments[1..],
                &mut out,
                field.secret || field.type_spec.is_secret(),
                child_no_cli,
                require_cli_exposed,
            )?;
            return Some(ResolvedPath {
                path: out,
                type_spec: ty,
                leaf_field,
                is_secret: secret,
            });
        }
        if (!require_cli_exposed || segments.len() >= 2)
            && let Some(sub) = active_subs[depth]
                .subcommands
                .iter()
                .find(|s| s.name == first || s.config_key == first)
        {
            let mut out: Vec<String> = active_subs[..=depth]
                .iter()
                .map(|s| s.config_key.to_owned())
                .collect();
            out.push(sub.config_key.to_owned());
            let (ty, leaf_field, secret) = normalize_subcommand_tail(
                sub,
                &segments[1..],
                &mut out,
                scope_no_cli || sub.no_cli,
                require_cli_exposed,
            )?;
            return Some(ResolvedPath {
                path: out,
                type_spec: ty,
                leaf_field,
                is_secret: secret,
            });
        }
    }
    if let Some(field) = find_field_by_cli_or_key(
        spec.fields,
        first,
        require_cli_exposed,
        !require_cli_exposed || active_subs.is_empty(),
        segments.len() > 1,
        spec.no_cli,
    ) {
        let mut out = vec![field.name.to_owned()];
        let child_no_cli = !field.exposes_on_cli_in(spec.no_cli);
        let (ty, leaf_field, secret) = normalize_tail(
            &field.type_spec,
            Some(field),
            &segments[1..],
            &mut out,
            field.secret || field.type_spec.is_secret(),
            child_no_cli,
            require_cli_exposed,
        )?;
        return Some(ResolvedPath {
            path: out,
            type_spec: ty,
            leaf_field,
            is_secret: secret,
        });
    }
    if (!require_cli_exposed || segments.len() >= 2)
        && let Some(sub) = spec
            .subcommands
            .iter()
            .find(|s| s.name == first || s.config_key == first)
    {
        let mut out = vec![sub.config_key.to_owned()];
        let (ty, leaf_field, secret) = normalize_subcommand_tail(
            sub,
            &segments[1..],
            &mut out,
            spec.no_cli || sub.no_cli,
            require_cli_exposed,
        )?;
        return Some(ResolvedPath {
            path: out,
            type_spec: ty,
            leaf_field,
            is_secret: secret,
        });
    }
    None
}

fn resolve_unset_path(
    spec: &CommandSpec,
    active_subs: &[&SubcommandSpec],
    raw_path: &str,
    origin: &Rc<Origin>,
    warnings: &mut Vec<Warning>,
) -> Result<Vec<String>, Error> {
    let Some((segments, trailing)) = parse_key_path(raw_path) else {
        return Err(Error::from_issue(
            Issue::new(ErrorKind::Usage, format!("invalid key path `{raw_path}`"))
                .with_origin(origin.name().to_owned()),
        ));
    };
    if !trailing.is_empty() {
        return Err(Error::from_issue(
            Issue::new(ErrorKind::Usage, format!("invalid key path `{raw_path}`"))
                .with_origin(origin.name().to_owned()),
        ));
    }
    if let Some(matched) = match_cli_remap(spec, active_subs, &segments) {
        let deprecated = matched.deprecated;
        if let Some(resolved) = resolve_remap_match(matched, false) {
            push_deprecated_remap_warning(warnings, raw_path, &resolved.path, deprecated);
            return Ok(resolved.path);
        }
    }
    Ok(resolve_schema_path(spec, active_subs, &segments, false)
        .map_or(segments, |resolved| resolved.path))
}

fn find_field_by_cli_or_key<'a>(
    fields: &'a [FieldSpec],
    seg: &str,
    require_cli_exposed: bool,
    allow_local: bool,
    has_tail: bool,
    scope_no_cli: bool,
) -> Option<&'a FieldSpec> {
    fields.iter().find(|f| {
        let allowed = if !require_cli_exposed {
            true
        } else if f.positional || !f.source.allows(SourceKind::Cli) || (!allow_local && f.local) {
            false
        } else if has_tail {
            true
        } else {
            f.exposes_on_cli_in(scope_no_cli)
        };
        allowed && (f.matches_long(seg) || eq_kebab_or_snake(f.name, seg))
    })
}

fn eq_kebab_or_snake(snake_name: &str, seg: &str) -> bool {
    let a = snake_name.as_bytes();
    let b = seg.as_bytes();
    if a.len() != b.len() {
        return false;
    }
    a.iter()
        .zip(b.iter())
        .all(|(&x, &y)| x == y || (x == b'_' && y == b'-'))
}

fn normalize_subcommand_tail<'a>(
    sub: &'a SubcommandSpec,
    rest: &[String],
    out: &mut Vec<String>,
    scope_no_cli: bool,
    require_cli_exposed: bool,
) -> Option<(Option<&'a TypeSpec>, Option<&'a FieldSpec>, bool)> {
    normalize_scope_tail(
        sub.fields,
        sub.subcommands,
        rest,
        out,
        scope_no_cli,
        require_cli_exposed,
    )
}

fn normalize_scope_tail<'a>(
    fields: &'a [FieldSpec],
    subcommands: &'a [SubcommandSpec],
    rest: &[String],
    out: &mut Vec<String>,
    scope_no_cli: bool,
    require_cli_exposed: bool,
) -> Option<(Option<&'a TypeSpec>, Option<&'a FieldSpec>, bool)> {
    let Some((head, tail)) = rest.split_first() else {
        return Some((None, None, false));
    };
    if let Some(field) = fields
        .iter()
        .find(|f| f.matches_long(head) || eq_kebab_or_snake(f.name, head))
    {
        if require_cli_exposed && (field.positional || !field.source.allows(SourceKind::Cli)) {
            return None;
        }
        let child_no_cli = !field.exposes_on_cli_in(scope_no_cli);
        out.push(field.name.to_owned());
        normalize_tail(
            &field.type_spec,
            Some(field),
            tail,
            out,
            field.secret || field.type_spec.is_secret(),
            child_no_cli,
            require_cli_exposed,
        )
    } else if let Some(child) = subcommands
        .iter()
        .find(|s| s.name == head || s.config_key == head)
    {
        out.push(child.config_key.to_owned());
        normalize_subcommand_tail(
            child,
            tail,
            out,
            scope_no_cli || child.no_cli,
            require_cli_exposed,
        )
    } else if require_cli_exposed && scope_no_cli {
        None
    } else {
        out.extend(rest.iter().cloned());
        Some((None, None, false))
    }
}

fn normalize_tail<'a>(
    ty: &'a TypeSpec,
    current_field: Option<&'a FieldSpec>,
    rest: &[String],
    out: &mut Vec<String>,
    secret: bool,
    scope_no_cli: bool,
    require_cli_exposed: bool,
) -> Option<(Option<&'a TypeSpec>, Option<&'a FieldSpec>, bool)> {
    let secret = secret || ty.is_secret();
    let Some((head, tail)) = rest.split_first() else {
        if require_cli_exposed && scope_no_cli {
            return None;
        }
        return Some((Some(ty), current_field, secret || ty.contains_secret()));
    };
    match ty.unwrap_wrappers() {
        TypeSpec::Struct(fields) => {
            if let Some(field) = fields
                .iter()
                .find(|f| f.matches_long(head) || eq_kebab_or_snake(f.name, head))
            {
                if require_cli_exposed
                    && (field.positional || !field.source.allows(SourceKind::Cli))
                {
                    return None;
                }
                let child_no_cli = !field.exposes_on_cli_in(scope_no_cli);
                out.push(field.name.to_owned());
                normalize_tail(
                    &field.type_spec,
                    Some(field),
                    tail,
                    out,
                    secret || field.secret || field.type_spec.is_secret(),
                    child_no_cli,
                    require_cli_exposed,
                )
            } else if require_cli_exposed && scope_no_cli {
                None
            } else {
                out.extend(rest.iter().cloned());
                Some((None, None, secret))
            }
        }
        TypeSpec::Map(inner) => {
            // Dynamic BTreeMap key keeps exact spelling.
            out.push(head.clone());
            normalize_tail(
                inner,
                None,
                tail,
                out,
                secret,
                scope_no_cli,
                require_cli_exposed,
            )
        }
        TypeSpec::Enum(variants) => {
            if let Some(v) = variants.iter().find(|v| v.name == head) {
                out.push(v.name.to_owned());
                if let Some(payload) = v.payload {
                    normalize_tail(
                        payload,
                        None,
                        tail,
                        out,
                        secret,
                        scope_no_cli,
                        require_cli_exposed,
                    )
                } else if require_cli_exposed && scope_no_cli {
                    None
                } else {
                    out.extend(tail.iter().cloned());
                    Some((None, None, secret))
                }
            } else if require_cli_exposed && scope_no_cli {
                None
            } else {
                out.extend(rest.iter().cloned());
                Some((None, None, secret))
            }
        }
        _ => {
            if require_cli_exposed && scope_no_cli {
                return None;
            }
            out.extend(rest.iter().cloned());
            Some((None, None, secret))
        }
    }
}

fn take_optional_format_arg(
    args: &[OsString],
    idx: &mut usize,
    active_subs: &[SubcommandSpec],
    extra_formats: &[&str],
) -> Option<String> {
    let next = args.get(*idx)?.to_str()?;
    let is_builtin = {
        #[cfg(feature = "yaml")]
        {
            matches!(next, "toml" | "json" | "yaml" | "yml")
        }
        #[cfg(not(feature = "yaml"))]
        {
            matches!(next, "toml" | "json")
        }
    };
    let is_extra = extra_formats
        .iter()
        .any(|ext| ext.eq_ignore_ascii_case(next));
    if (is_builtin || is_extra) && !active_subs.iter().any(|s| s.name == next) {
        *idx += 1;
        Some(next.to_owned())
    } else {
        None
    }
}

fn all_visible_long_flags(spec: &CommandSpec, active_subs: &[&SubcommandSpec]) -> Vec<String> {
    let mut flags: Vec<String> = spec
        .meta
        .active_long_flags(spec.version.is_some(), spec.discover.any())
        .into_iter()
        .map(str::to_owned)
        .collect();
    if spec.overrides.accepts_flags() {
        let root_is_active = active_subs.is_empty();
        for field in spec.fields {
            if !field.positional
                && (root_is_active || !field.local)
                && find_exclusive_remap_hint(spec, &[field.name.to_owned()]).is_none()
            {
                if field.advertises_on_cli_in(spec.no_cli) {
                    flags.push(field.long.to_owned());
                    for &alias in field.aliases {
                        flags.push(alias.to_owned());
                    }
                    if let Some(neg) = field.negate_long {
                        flags.push(neg.to_owned());
                    }
                }
                if field.secret_file && !field.hidden && field.exposes_on_cli_in(spec.no_cli) {
                    flags.push(format!("{}-file", field.long));
                    for &alias in field.aliases {
                        flags.push(format!("{alias}-file"));
                    }
                }
            }
        }
        collect_remap_root_candidates(
            spec.name,
            spec.fields,
            spec.subcommands,
            spec.remaps,
            &mut flags,
        );
        let mut sub_prefix = Vec::new();
        for (depth, sub) in active_subs.iter().enumerate() {
            let is_active = depth + 1 == active_subs.len();
            sub_prefix.push(sub.config_key.to_owned());
            let no_cli = scope_no_cli_at(spec, active_subs, depth);
            for field in sub.fields {
                let mut full = sub_prefix.clone();
                full.push(field.name.to_owned());
                if !field.positional
                    && (is_active || !field.local)
                    && find_exclusive_remap_hint(spec, &full).is_none()
                {
                    if field.advertises_on_cli_in(no_cli) {
                        flags.push(field.long.to_owned());
                        for &alias in field.aliases {
                            flags.push(alias.to_owned());
                        }
                        if let Some(neg) = field.negate_long {
                            flags.push(neg.to_owned());
                        }
                    }
                    if field.secret_file && !field.hidden && field.exposes_on_cli_in(no_cli) {
                        flags.push(format!("{}-file", field.long));
                        for &alias in field.aliases {
                            flags.push(format!("{alias}-file"));
                        }
                    }
                }
            }
            collect_remap_root_candidates(
                sub.name,
                sub.fields,
                sub.subcommands,
                sub.remaps,
                &mut flags,
            );
        }
    }
    flags
}

fn collect_remap_root_candidates(
    scope_name: &str,
    fields: &'static [FieldSpec],
    subcommands: &'static [SubcommandSpec],
    remaps: &'static [crate::schema::RemapSpec],
    out: &mut Vec<String>,
) {
    if remaps.is_empty() {
        return;
    }
    for exp in expand_scope_remaps(scope_name, fields, subcommands, remaps, None) {
        if exp.hidden || (exp.is_secret && !exp.allow_cli) {
            continue;
        }
        if exp.leaf_field.is_some_and(|f| f.hidden) {
            continue;
        }
        if let Some(ExpandedSeg::Literal(root)) = exp.alias.first().copied() {
            out.push(root.to_owned());
        }
    }
}

fn all_visible_bare_keys(
    spec: &CommandSpec,
    active_subs: &[&SubcommandSpec],
    include_subcommands: bool,
) -> Vec<String> {
    let mut keys = Vec::new();
    let root_is_active = active_subs.is_empty();
    for field in spec.fields {
        if !field.positional
            && (root_is_active || !field.local)
            && find_exclusive_remap_hint(spec, &[field.name.to_owned()]).is_none()
        {
            if field.advertises_on_cli_in(spec.no_cli) {
                keys.push(field.long.to_owned());
                if field.name != field.long {
                    keys.push(field.name.to_owned());
                }
                for &alias in field.aliases {
                    keys.push(alias.to_owned());
                }
            }
            if field.secret_file && !field.hidden && field.exposes_on_cli_in(spec.no_cli) {
                keys.push(format!("{}-file", field.long));
                keys.push(format!("{}_file", field.name));
                for &alias in field.aliases {
                    keys.push(format!("{alias}-file"));
                }
            }
        }
    }
    collect_remap_root_candidates(
        spec.name,
        spec.fields,
        spec.subcommands,
        spec.remaps,
        &mut keys,
    );
    let mut sub_prefix = Vec::new();
    for (depth, sub) in active_subs.iter().enumerate() {
        let is_active = depth + 1 == active_subs.len();
        sub_prefix.push(sub.config_key.to_owned());
        let no_cli = scope_no_cli_at(spec, active_subs, depth);
        for field in sub.fields {
            let mut full = sub_prefix.clone();
            full.push(field.name.to_owned());
            if !field.positional
                && (is_active || !field.local)
                && find_exclusive_remap_hint(spec, &full).is_none()
            {
                if field.advertises_on_cli_in(no_cli) {
                    keys.push(field.long.to_owned());
                    if field.name != field.long {
                        keys.push(field.name.to_owned());
                    }
                    for &alias in field.aliases {
                        keys.push(alias.to_owned());
                    }
                }
                if field.secret_file && !field.hidden && field.exposes_on_cli_in(no_cli) {
                    keys.push(format!("{}-file", field.long));
                    keys.push(format!("{}_file", field.name));
                    for &alias in field.aliases {
                        keys.push(format!("{alias}-file"));
                    }
                }
            }
        }
        collect_remap_root_candidates(sub.name, sub.fields, sub.subcommands, sub.remaps, &mut keys);
    }
    if include_subcommands {
        for sub in spec.subcommands {
            if !sub.is_external && !sub.hidden {
                keys.push(sub.name.to_owned());
            }
        }
        for active in active_subs {
            for sub in active.subcommands {
                if !sub.is_external && !sub.hidden {
                    keys.push(sub.name.to_owned());
                }
            }
        }
    }
    keys
}

fn next_os_arg(args: &[OsString], idx: &mut usize, flag: &str) -> Result<OsString, Error> {
    if *idx < args.len() {
        let val = args[*idx].clone();
        *idx += 1;
        Ok(val)
    } else {
        Err(usage_err(flag, format!("option `{flag}` requires a value")))
    }
}

fn next_str_arg(args: &[OsString], idx: &mut usize, flag: &str) -> Result<String, Error> {
    let os = next_os_arg(args, idx, flag)?;
    os.into_string()
        .map_err(|_| usage_err(flag, format!("value for `{flag}` must be valid UTF-8")))
}

fn usage_err(origin: &str, message: impl Into<String>) -> Error {
    Error::from_issue(Issue::new(ErrorKind::Usage, message).with_origin(format!("`{origin}`")))
}
