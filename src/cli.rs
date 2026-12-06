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
//!   or inline tables `--map.name='{ target = "127.0.0.1:80" }'`.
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

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::error::{Error, ErrorKind, Issue, suggest};
use crate::format::parse_inline_value;
use crate::schema::{CommandSpec, FieldSpec, SubcommandSpec, TypeSpec};
use crate::tree::{Entry, Node, Origin, Scalar, Table, parse_key_path, set_at, unset_at};

/// Built-in meta-action requested on the CLI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MetaAction {
    Help { subcommand_path: Vec<String> },
    Version,
    PrintConfig { format: Option<String> },
    PrintDefaultConfig { format: Option<String> },
    Completions { shell: String },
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
}

/// Parses `args` (without `argv[0]`) against `spec`.
pub fn parse_args(spec: &CommandSpec, args: &[OsString], cwd: &Path) -> Result<CliParse, Error> {
    let mut out = CliParse {
        subcommands: Vec::new(),
        subcommand_cli_names: Vec::new(),
        config_files: Vec::new(),
        no_config: false,
        interactive: None,
        meta: None,
        ops: Vec::new(),
    };

    // Active command scope stack: root + entered subcommands.
    let mut active_subs: Vec<&SubcommandSpec> = Vec::new();
    let mut pos_index: usize = 0;
    let mut end_of_flags = false;
    let mut idx = 0;

    let meta_no_config = spec.meta.meta_flag("no-config");
    let meta_unset = spec.meta.meta_flag("unset");
    let meta_interactive = spec.meta.meta_flag("interactive");
    let meta_no_interactive = spec.meta.meta_flag("no-interactive");
    let meta_print_config = spec.meta.meta_flag("print-config");
    let meta_print_default = spec.meta.meta_flag("print-default-config");
    let meta_completions = spec.meta.meta_flag("completions");

    while idx < args.len() {
        let raw_os = &args[idx];
        idx += 1;

        if end_of_flags {
            push_positional(spec, &active_subs, &mut pos_index, raw_os, cwd, &mut out)?;
            continue;
        }

        let Some(arg) = raw_os.to_str() else {
            // Non-UTF-8 argument can only be a positional value.
            push_positional(spec, &active_subs, &mut pos_index, raw_os, cwd, &mut out)?;
            continue;
        };

        if arg == "--" {
            end_of_flags = true;
            continue;
        }

        if let Some(long_body) = arg.strip_prefix("--") {
            let (flag_part, inline_val) = split_flag_value(long_body);

            // 1. Built-in long flags.
            if flag_part == "help" && inline_val.is_none() {
                out.meta = Some(MetaAction::Help {
                    subcommand_path: out.subcommand_cli_names.clone(),
                });
                return Ok(out);
            }
            if flag_part == "version" && spec.version.is_some() && inline_val.is_none() {
                out.meta = Some(MetaAction::Version);
                return Ok(out);
            }
            if spec.meta.config_flag == Some(flag_part) {
                let file = match inline_val {
                    Some(v) => PathBuf::from(v),
                    None => next_os_arg(args, &mut idx, arg)?.into(),
                };
                out.config_files.push(file);
                continue;
            }
            if flag_part == meta_no_config && inline_val.is_none() {
                out.no_config = true;
                continue;
            }
            if spec.meta.interactive && flag_part == meta_interactive && inline_val.is_none() {
                out.interactive = Some(true);
                continue;
            }
            if spec.meta.interactive && flag_part == meta_no_interactive && inline_val.is_none() {
                out.interactive = Some(false);
                continue;
            }
            if flag_part == meta_unset {
                let raw_path = match inline_val {
                    Some(v) => v.to_owned(),
                    None => next_str_arg(args, &mut idx, arg)?,
                };
                let origin = Origin::cli(format!("--{meta_unset} {raw_path}"), cwd.to_path_buf());
                let path = resolve_unset_path(spec, &active_subs, &raw_path, &origin)?;
                out.ops.push(CliOp::Unset { path, origin });
                continue;
            }
            if spec.meta.print_config && flag_part == meta_print_config {
                let format = match inline_val {
                    Some(v) => Some(v.to_owned()),
                    None => take_optional_format_arg(args, &mut idx),
                };
                out.meta = Some(MetaAction::PrintConfig { format });
                continue;
            }
            if spec.meta.print_config && flag_part == meta_print_default {
                let format = match inline_val {
                    Some(v) => Some(v.to_owned()),
                    None => take_optional_format_arg(args, &mut idx),
                };
                out.meta = Some(MetaAction::PrintDefaultConfig { format });
                return Ok(out);
            }
            if spec.meta.completions && flag_part == meta_completions {
                let shell = match inline_val {
                    Some(v) => v.to_owned(),
                    None => next_str_arg(args, &mut idx, arg)?,
                };
                out.meta = Some(MetaAction::Completions { shell });
                return Ok(out);
            }

            // 2. Declared long flags (including `--no-<bool>`).
            if let Some((prefix, field)) = find_long_field(spec, &active_subs, flag_part) {
                let mut path = prefix;
                path.push(field.name.to_owned());
                handle_field_flag(field, path, arg, inline_val, args, &mut idx, cwd, &mut out)?;
                continue;
            }
            if let Some(base) = flag_part.strip_prefix("no-")
                && let Some((prefix, field)) = find_long_field(spec, &active_subs, base)
                && field.type_spec.is_bool()
            {
                if inline_val.is_some() {
                    return Err(usage_err(
                        arg,
                        format!("negated flag `--{flag_part}` does not take a value"),
                    ));
                }
                let mut path = prefix;
                path.push(field.name.to_owned());
                let origin = Origin::cli(arg, cwd.to_path_buf());
                out.ops.push(CliOp::Set {
                    path,
                    entry: Entry::new(Node::Scalar(Scalar::Bool(false)), origin, None),
                });
                continue;
            }

            // 3. Dotted nested override (`--a.b.c=val` or `--a.b.c val`).
            if long_body.contains('.')
                && let Some((segments, trailing)) = parse_key_path(long_body)
                && segments.len() >= 2
                && (trailing.is_empty() || trailing.starts_with('='))
            {
                let (node, origin) = match trailing.strip_prefix('=') {
                    Some(v) => {
                        let origin = Origin::cli(arg, cwd.to_path_buf());
                        let node = parse_inline_value(v, &origin)?;
                        (node, origin)
                    }
                    None => {
                        let raw_val = next_os_arg(args, &mut idx, arg)?;
                        os_value_to_node(arg, raw_val, cwd)?
                    }
                };
                let resolved = resolve_dotted_path(spec, &active_subs, &segments, arg)?;
                out.ops.push(CliOp::Set {
                    path: resolved,
                    entry: Entry::new(node, origin, None),
                });
                continue;
            }

            // Unknown long flag with nearest-match suggestion.
            let candidates = all_visible_long_flags(spec, &active_subs);
            let mut message = format!("unknown option `--{flag_part}`");
            if let Some(hint) = suggest(flag_part, candidates.iter().map(String::as_str)) {
                message.push_str(&format!("; did you mean `--{hint}`?"));
            }
            return Err(usage_err(arg, message));
        }

        if let Some(short_body) = arg.strip_prefix('-')
            && !short_body.is_empty()
        {
            for (byte_idx, ch) in short_body.char_indices() {
                let rest = &short_body[byte_idx + ch.len_utf8()..];
                if ch == 'h' && rest.is_empty() {
                    out.meta = Some(MetaAction::Help {
                        subcommand_path: out.subcommand_cli_names.clone(),
                    });
                    return Ok(out);
                }
                if ch == 'V' && spec.version.is_some() && spec.meta.short_version && rest.is_empty()
                {
                    out.meta = Some(MetaAction::Version);
                    return Ok(out);
                }
                if ch == 'c' && spec.meta.config_flag.is_some() && spec.meta.short_config {
                    let file = if !rest.is_empty() {
                        PathBuf::from(rest.strip_prefix('=').unwrap_or(rest))
                    } else {
                        next_os_arg(args, &mut idx, arg)?.into()
                    };
                    out.config_files.push(file);
                    break;
                }

                let Some((prefix, field)) = find_short_field(spec, &active_subs, ch) else {
                    return Err(usage_err(arg, format!("unknown option `-{ch}`")));
                };
                let mut path = prefix;
                path.push(field.name.to_owned());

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

                // Value-taking short flag consumes remainder of this token or next argument.
                let inline = if !rest.is_empty() {
                    Some(rest.strip_prefix('=').unwrap_or(rest))
                } else {
                    None
                };
                handle_field_flag(field, path, arg, inline, args, &mut idx, cwd, &mut out)?;
                break;
            }
            continue;
        }

        // Plain word: subcommand or positional argument.
        let subcommands = active_subcommands(spec, &active_subs);
        if pos_index == 0
            && !subcommands.is_empty()
            && let Some(sub) = subcommands.iter().find(|s| s.name == arg)
        {
            out.subcommands.push(sub.config_key.to_owned());
            out.subcommand_cli_names.push(sub.name.to_owned());
            active_subs.push(sub);
            pos_index = 0;
            continue;
        }

        if has_positional_slot(spec, &active_subs, pos_index) {
            push_positional(spec, &active_subs, &mut pos_index, raw_os, cwd, &mut out)?;
            continue;
        }

        if !subcommands.is_empty() {
            let names: Vec<&str> = subcommands.iter().map(|s| s.name).collect();
            let mut msg = format!("unknown subcommand `{arg}`");
            if let Some(hint) = suggest(arg, names.iter().copied()) {
                msg.push_str(&format!("; did you mean `{hint}`?"));
            }
            return Err(usage_err(arg, msg));
        }

        return Err(usage_err(arg, format!("unexpected argument `{arg}`")));
    }

    Ok(out)
}

/// Applies parsed CLI operations in order onto `root`.
pub fn apply_cli_ops(root: &mut Table, ops: Vec<CliOp>) -> Result<(), Error> {
    let mut issues = Vec::new();
    let mut pushed_lists: BTreeSet<Vec<String>> = BTreeSet::new();
    let mut counts: BTreeMap<Vec<String>, (u64, Rc<Origin>)> = BTreeMap::new();

    for op in ops {
        match op {
            CliOp::Set { path, entry } => {
                pushed_lists.remove(&path);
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

#[allow(clippy::too_many_arguments)]
fn handle_field_flag(
    field: &FieldSpec,
    path: Vec<String>,
    raw_flag: &str,
    inline_val: Option<&str>,
    args: &[OsString],
    idx: &mut usize,
    cwd: &Path,
    out: &mut CliParse,
) -> Result<(), Error> {
    if field.countable && inline_val.is_none() {
        let origin = Origin::cli(raw_flag, cwd.to_path_buf());
        out.ops.push(CliOp::Count { path, origin });
        return Ok(());
    }
    if field.type_spec.is_bool() && inline_val.is_none() {
        let origin = Origin::cli(raw_flag, cwd.to_path_buf());
        out.ops.push(CliOp::Set {
            path,
            entry: Entry::new(Node::Scalar(Scalar::Bool(true)), origin, None),
        });
        return Ok(());
    }

    let (node, origin) = match inline_val {
        Some(v) => {
            let origin = Origin::cli(raw_flag, cwd.to_path_buf());
            let node = parse_inline_value(v, &origin)?;
            (node, origin)
        }
        None => {
            let raw_val = next_os_arg(args, idx, raw_flag)?;
            os_value_to_node(raw_flag, raw_val, cwd)?
        }
    };

    if matches!(field.type_spec, TypeSpec::List(_)) {
        let is_explicit_list = matches!(&node, Node::List(_))
            || matches!(
                &node,
                Node::Typed {
                    value: raw,
                    parse_error: Some(_)
                } if raw.starts_with('[')
            );
        if is_explicit_list {
            out.ops.push(CliOp::Set {
                path,
                entry: Entry::new(node, origin, None),
            });
        } else {
            out.ops.push(CliOp::Push {
                path,
                entry: Entry::new(node, origin, None),
            });
        }
    } else {
        out.ops.push(CliOp::Set {
            path,
            entry: Entry::new(node, origin, None),
        });
    }
    Ok(())
}

fn push_positional(
    spec: &CommandSpec,
    active_subs: &[&SubcommandSpec],
    pos_index: &mut usize,
    raw_os: &OsString,
    cwd: &Path,
    out: &mut CliParse,
) -> Result<(), Error> {
    let fields = active_fields(spec, active_subs);
    let positionals: Vec<&FieldSpec> = fields.iter().filter(|f| f.positional).collect();
    let Some(field) = positionals
        .get(*pos_index)
        .copied()
        .or_else(|| positionals.last().copied().filter(|f| f.variadic))
    else {
        let shown = raw_os.to_string_lossy();
        return Err(usage_err(&shown, format!("unexpected argument `{shown}`")));
    };
    if !field.variadic {
        *pos_index += 1;
    }

    let mut path: Vec<String> = active_subs
        .iter()
        .map(|s| s.config_key.to_owned())
        .collect();
    path.push(field.name.to_owned());

    let (node, origin) = match raw_os.to_str() {
        Some(text) => (Node::typed(text), Origin::cli(text, cwd.to_path_buf())),
        None => (
            Node::Scalar(Scalar::OsString(raw_os.clone())),
            Origin::cli(raw_os.to_string_lossy(), cwd.to_path_buf()),
        ),
    };
    if field.variadic || matches!(field.type_spec, TypeSpec::List(_)) {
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
    Ok(())
}

fn has_positional_slot(
    spec: &CommandSpec,
    active_subs: &[&SubcommandSpec],
    pos_index: usize,
) -> bool {
    let fields = active_fields(spec, active_subs);
    let positionals: Vec<&FieldSpec> = fields.iter().filter(|f| f.positional).collect();
    pos_index < positionals.len() || positionals.last().is_some_and(|f| f.variadic)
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

/// Splits `foo=bar` into `("foo", Some("bar"))`, respecting quotes before `=`.
fn split_flag_value(body: &str) -> (&str, Option<&str>) {
    let mut in_quote: Option<char> = None;
    for (i, ch) in body.char_indices() {
        match in_quote {
            Some(q) if ch == q => in_quote = None,
            Some(_) => {}
            None if ch == '"' || ch == '\'' => in_quote = Some(ch),
            None if ch == '=' => return (&body[..i], Some(&body[i + 1..])),
            None => {}
        }
    }
    (body, None)
}

fn find_long_field<'a>(
    spec: &'a CommandSpec,
    active_subs: &[&'a SubcommandSpec],
    long: &str,
) -> Option<(Vec<String>, &'a FieldSpec)> {
    // Search innermost subcommand outward to root.
    for depth in (0..active_subs.len()).rev() {
        if let Some(field) = active_subs[depth]
            .fields
            .iter()
            .find(|f| !f.positional && f.source.exposes_on_cli() && f.long == long)
        {
            let prefix = active_subs[..=depth]
                .iter()
                .map(|s| s.config_key.to_owned())
                .collect();
            return Some((prefix, field));
        }
    }
    spec.fields
        .iter()
        .find(|f| !f.positional && f.source.exposes_on_cli() && f.long == long)
        .map(|f| (Vec::new(), f))
}

fn find_short_field<'a>(
    spec: &'a CommandSpec,
    active_subs: &[&'a SubcommandSpec],
    short: char,
) -> Option<(Vec<String>, &'a FieldSpec)> {
    for depth in (0..active_subs.len()).rev() {
        if let Some(field) = active_subs[depth]
            .fields
            .iter()
            .find(|f| !f.positional && f.source.exposes_on_cli() && f.short == Some(short))
        {
            let prefix = active_subs[..=depth]
                .iter()
                .map(|s| s.config_key.to_owned())
                .collect();
            return Some((prefix, field));
        }
    }
    spec.fields
        .iter()
        .find(|f| !f.positional && f.source.exposes_on_cli() && f.short == Some(short))
        .map(|f| (Vec::new(), f))
}

fn resolve_dotted_path(
    spec: &CommandSpec,
    active_subs: &[&SubcommandSpec],
    segments: &[String],
    raw_arg: &str,
) -> Result<Vec<String>, Error> {
    let first = &segments[0];
    // 1. Check active subcommands innermost -> outermost.
    for depth in (0..active_subs.len()).rev() {
        if let Some(field) = find_field_by_cli_or_key(active_subs[depth].fields, first) {
            let mut out: Vec<String> = active_subs[..=depth]
                .iter()
                .map(|s| s.config_key.to_owned())
                .collect();
            out.push(field.name.to_owned());
            normalize_tail(&field.type_spec, &segments[1..], &mut out);
            return Ok(out);
        }
    }
    // 2. Check root fields.
    if let Some(field) = find_field_by_cli_or_key(spec.fields, first) {
        let mut out = vec![field.name.to_owned()];
        normalize_tail(&field.type_spec, &segments[1..], &mut out);
        return Ok(out);
    }
    // 3. Check explicit subcommand path (`--serve.port=8080`).
    if let Some(sub) = spec
        .subcommands
        .iter()
        .find(|s| s.name == first || s.config_key == first)
    {
        let mut out = vec![sub.config_key.to_owned()];
        normalize_subcommand_tail(sub, &segments[1..], &mut out);
        return Ok(out);
    }

    let candidates = all_visible_long_flags(spec, active_subs);
    let mut msg = format!("unknown option root `{first}`");
    if let Some(hint) = suggest(first, candidates.iter().map(String::as_str)) {
        msg.push_str(&format!("; did you mean `{hint}`?"));
    }
    Err(usage_err(raw_arg, msg))
}

fn resolve_unset_path(
    spec: &CommandSpec,
    active_subs: &[&SubcommandSpec],
    raw_path: &str,
    origin: &Rc<Origin>,
) -> Result<Vec<String>, Error> {
    let Some((segments, trailing)) = parse_key_path(raw_path) else {
        return Err(Error::from_issue(
            Issue::new(ErrorKind::Usage, format!("invalid key path `{raw_path}`"))
                .with_origin(origin.name.clone()),
        ));
    };
    if !trailing.is_empty() {
        return Err(Error::from_issue(
            Issue::new(ErrorKind::Usage, format!("invalid key path `{raw_path}`"))
                .with_origin(origin.name.clone()),
        ));
    }
    let first = &segments[0];
    for depth in (0..active_subs.len()).rev() {
        if let Some(field) = find_field_by_cli_or_key(active_subs[depth].fields, first) {
            let mut out: Vec<String> = active_subs[..=depth]
                .iter()
                .map(|s| s.config_key.to_owned())
                .collect();
            out.push(field.name.to_owned());
            normalize_tail(&field.type_spec, &segments[1..], &mut out);
            return Ok(out);
        }
    }
    if let Some(field) = find_field_by_cli_or_key(spec.fields, first) {
        let mut out = vec![field.name.to_owned()];
        normalize_tail(&field.type_spec, &segments[1..], &mut out);
        return Ok(out);
    }
    if let Some(sub) = spec
        .subcommands
        .iter()
        .find(|s| s.name == first || s.config_key == first)
    {
        let mut out = vec![sub.config_key.to_owned()];
        normalize_subcommand_tail(sub, &segments[1..], &mut out);
        return Ok(out);
    }
    // Preserve raw path so `unset_at` reports `nothing is at ...` with exact path.
    Ok(segments)
}

fn find_field_by_cli_or_key<'a>(fields: &'a [FieldSpec], seg: &str) -> Option<&'a FieldSpec> {
    fields
        .iter()
        .find(|f| f.long == seg || f.name == seg || f.name == seg.replace('-', "_"))
}

fn normalize_subcommand_tail(sub: &SubcommandSpec, rest: &[String], out: &mut Vec<String>) {
    let Some((head, tail)) = rest.split_first() else {
        return;
    };
    if let Some(field) = find_field_by_cli_or_key(sub.fields, head) {
        out.push(field.name.to_owned());
        normalize_tail(&field.type_spec, tail, out);
    } else if let Some(child) = sub
        .subcommands
        .iter()
        .find(|s| s.name == head || s.config_key == head)
    {
        out.push(child.config_key.to_owned());
        normalize_subcommand_tail(child, tail, out);
    } else {
        out.extend(rest.iter().cloned());
    }
}

fn normalize_tail(ty: &TypeSpec, rest: &[String], out: &mut Vec<String>) {
    let Some((head, tail)) = rest.split_first() else {
        return;
    };
    let ty = unwrap_wrapper(ty);
    match ty {
        TypeSpec::Struct(fields) => {
            if let Some(field) = find_field_by_cli_or_key(fields, head) {
                out.push(field.name.to_owned());
                normalize_tail(&field.type_spec, tail, out);
            } else {
                out.extend(rest.iter().cloned());
            }
        }
        TypeSpec::Map(inner) => {
            // Dynamic BTreeMap key keeps exact spelling.
            out.push(head.clone());
            normalize_tail(inner, tail, out);
        }
        TypeSpec::Enum(variants) => {
            if let Some(v) = variants.iter().find(|v| v.name == head) {
                out.push(v.name.to_owned());
                if let Some(payload) = v.payload {
                    normalize_tail(payload, tail, out);
                } else {
                    out.extend(tail.iter().cloned());
                }
            } else {
                out.extend(rest.iter().cloned());
            }
        }
        _ => out.extend(rest.iter().cloned()),
    }
}

fn unwrap_wrapper(mut ty: &TypeSpec) -> &TypeSpec {
    while let TypeSpec::Secret(inner) = ty {
        ty = inner;
    }
    ty
}

fn take_optional_format_arg(args: &[OsString], idx: &mut usize) -> Option<String> {
    let next = args.get(*idx)?.to_str()?;
    if matches!(next, "toml" | "json") {
        *idx += 1;
        Some(next.to_owned())
    } else {
        None
    }
}

fn os_value_to_node(
    raw_flag: &str,
    raw_val: OsString,
    cwd: &Path,
) -> Result<(Node, Rc<Origin>), Error> {
    match raw_val.to_str() {
        Some(text) => {
            let origin = Origin::cli(format!("{raw_flag} {text}"), cwd.to_path_buf());
            let node = parse_inline_value(text, &origin)?;
            Ok((node, origin))
        }
        None => {
            let origin = Origin::cli(
                format!("{raw_flag} {}", raw_val.to_string_lossy()),
                cwd.to_path_buf(),
            );
            Ok((Node::Scalar(Scalar::OsString(raw_val)), origin))
        }
    }
}

fn all_visible_long_flags(spec: &CommandSpec, active_subs: &[&SubcommandSpec]) -> Vec<String> {
    let mut flags = spec.meta.active_long_flags(spec.version.is_some());
    for field in spec.fields {
        if !field.positional && !field.hidden && field.source.exposes_on_cli() {
            flags.push(field.long.to_owned());
        }
    }
    for sub in active_subs {
        for field in sub.fields {
            if !field.positional && !field.hidden && field.source.exposes_on_cli() {
                flags.push(field.long.to_owned());
            }
        }
    }
    flags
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
