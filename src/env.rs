//! Schema-guided environment variable mapper supporting `<PREFIX>_*` with `__`
//! nesting, explicit custom env names, `<PREFIX>_CONFIG`, sibling-subcommand
//! awareness, and unknown-variable warnings (or hard errors under `strict_env`).
//!
//! # Mapping rules
//!
//! - The default prefix is the command's `name` in `SCREAMING_SNAKE_CASE`
//!   (customizable via `#[clic(env_prefix = "...")]` or disabled with
//!   `#[clic(no_env)]`).
//! - Single `_` separates words inside a field name (`APP_READ_TIMEOUT`);
//!   double `__` descends into nested structs, subcommands, and `BTreeMap` keys
//!   (`APP_SERVE__ROUTES__API__TARGET`, with dynamic map keys lowercased).
//! - `<PREFIX>_CONFIG` accepts a `:`-separated path-list of explicit config
//!   files.
//! - Variables targeting inactive sibling subcommands are silently ignored.
//! - Unknown `<PREFIX>_*` variables emit a [`Warning`] with a nearest-match
//!   suggestion by default, or fail with [`ErrorKind::Deserialize`] under
//!   `#[clic(strict_env)]`.
//!
//! ```rust
//! # #[cfg(feature = "derive")]
//! # fn main() {
//! use std::collections::BTreeMap;
//! use clic::{Clic, Outcome};
//!
//! #[derive(Debug, PartialEq, Clic)]
//! #[clic(name = "svc")]
//! struct Svc {
//!     #[clic(default = 8080)]
//!     port: u16,
//!     #[clic(env = "CUSTOM_HOST", default = "127.0.0.1")]
//!     host: String,
//!     #[clic(default)]
//!     labels: BTreeMap<String, String>,
//! }
//!
//! let Outcome::Run(parsed) = Svc::parse_from(
//!     Vec::<&str>::new(),
//!     [
//!         ("SVC_PORT", "9000"),
//!         ("CUSTOM_HOST", "0.0.0.0"),
//!         ("SVC_LABELS__ENV", "prod"),
//!         ("SVC_PROT", "1234"), // typo -> non-fatal warning with suggestion
//!     ],
//! )
//! .unwrap()
//! else {
//!     panic!("expected Run");
//! };
//! assert_eq!(parsed.value.port, 9000);
//! assert_eq!(parsed.value.host, "0.0.0.0");
//! assert_eq!(parsed.value.labels["env"], "prod");
//! assert_eq!(parsed.warnings.len(), 1);
//! assert!(parsed.warnings[0].to_string().contains("SVC_PORT"));
//! # }
//! # #[cfg(not(feature = "derive"))]
//! # fn main() {}
//! ```

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use crate::error::{Error, ErrorKind, Issue, Warning, WarningKind, suggest};
use crate::format::{parse_inline_value, read_secret_file_node};
use crate::schema::{CommandSpec, EnvBinding, FieldSpec, SubcommandSpec, TypeSpec};
use crate::tree::{Entry, Node, Origin, Scalar, SourceKind, Table, set_at};

/// Result of parsing environment variables against a [`CommandSpec`].
#[derive(Debug, Default)]
pub struct EnvParse {
    /// Explicit config file paths extracted from `<PREFIX>_CONFIG`.
    pub config_files: Vec<PathBuf>,
    /// Raw `<PREFIX>_CONFIG` values preserving `<fmt>:<path>` hints for format-aware splitting.
    pub(crate) config_env_raw: Vec<OsString>,
    /// Merged environment-layer tree.
    pub table: Table,
    /// Non-fatal warnings (such as unknown `<PREFIX>_*` variables).
    pub warnings: Vec<Warning>,
}

/// Parses `vars` against `spec` for the active `active_subcommands` chain
/// (canonical `config_key` names, such as `&["serve"]` or `&["db", "migrate"]`).
pub fn parse_env(
    spec: &CommandSpec,
    active_subcommands: &[String],
    vars: &[(OsString, OsString)],
    cwd: &Path,
) -> Result<EnvParse, Error> {
    let mut out = EnvParse::default();
    let mut issues = Vec::new();

    // Sort by key for deterministic diagnostics and override order.
    let mut sorted: Vec<(&OsString, &OsString)> = vars.iter().map(|(k, v)| (k, v)).collect();
    sorted.sort_by_key(|(a, _)| *a);

    let active_subs = resolve_active_subs(spec, active_subcommands);
    let mut consumed_custom = BTreeSet::new();

    // 1. Explicit `EnvBinding::Custom` / `EnvBinding::CustomList` bindings
    //    across root + active subcommands (first set variable in a list wins).
    let mut custom_targets: Vec<CustomEnvTarget<'_>> = Vec::new();
    collect_custom_bindings(spec.fields, &[], false, &mut custom_targets);
    let mut sub_prefix = Vec::new();
    for sub in &active_subs {
        sub_prefix.push(sub.config_key.to_owned());
        collect_custom_bindings(sub.fields, &sub_prefix, false, &mut custom_targets);
    }

    let mut all_custom_names = BTreeSet::new();
    collect_all_custom_names(spec.fields, spec.subcommands, &mut all_custom_names);

    for target in &custom_targets {
        for &name in target.var_names {
            consumed_custom.insert(name.to_owned());
            if target.secret_file {
                consumed_custom.insert(format!("{name}_FILE"));
            }
        }
        for &var_name in target.var_names {
            let direct_vals = lookup_sorted_env(&sorted, OsStr::new(var_name));
            let file_var = target.secret_file.then(|| format!("{var_name}_FILE"));
            let file_vals = file_var
                .as_deref()
                .map(|fv| lookup_sorted_env(&sorted, OsStr::new(fv)))
                .unwrap_or(&[]);
            if !direct_vals.is_empty() && !file_vals.is_empty() {
                let fv = file_var.as_deref().expect("checked");
                issues.push(
                    Issue::new(
                        ErrorKind::Usage,
                        format!("cannot set both `{var_name}` and `{fv}` in the environment"),
                    )
                    .with_origin(format!("env {fv}")),
                );
                break;
            }
            if !file_vals.is_empty() {
                let fv = file_var.as_deref().expect("checked");
                for &(_, v) in file_vals {
                    insert_env_secret_file(
                        fv,
                        v,
                        &target.path,
                        target.ty,
                        target.delimiter,
                        cwd,
                        &mut out.table,
                        &mut issues,
                    );
                }
                break;
            }
            if !direct_vals.is_empty() {
                for &(_, v) in direct_vals {
                    insert_env_value(
                        var_name,
                        v,
                        &target.path,
                        target.ty,
                        target.delimiter,
                        cwd,
                        &mut out.table,
                        &mut issues,
                    );
                }
                break;
            }
        }
    }

    // 2. Prefixed `<PREFIX>_*` bindings.
    let root_no_env = spec.root_no_env();
    let Some(prefix) = spec.resolve_active_env_prefix() else {
        return finish(out, issues);
    };
    let full_prefix = format!("{prefix}_");
    let config_var = spec.config_env_var();
    let mut known_env_names: Option<Vec<String>> = None;
    let mut prefixed_sources: BTreeMap<Vec<String>, (Option<String>, Option<String>)> =
        BTreeMap::new();

    for &(k, v) in &sorted {
        let Some(name) = k.to_str() else {
            continue;
        };
        if consumed_custom.contains(name) {
            continue;
        }
        if config_var.as_deref() == Some(name) {
            if !v.is_empty() {
                out.config_env_raw.push(v.clone());
            }
            for path in env::split_paths(v) {
                if !path.as_os_str().is_empty() {
                    out.config_files.push(path);
                }
            }
            continue;
        }
        let Some(rest) = name.strip_prefix(&full_prefix) else {
            continue;
        };
        if rest.is_empty() {
            continue;
        }

        let segments: Vec<&str> = rest.split("__").collect();
        if segments.len() > crate::tree::MAX_TREE_DEPTH {
            issues.push(
                Issue::new(
                    ErrorKind::Operation,
                    format!(
                        "environment variable `{name}` exceeds maximum nesting depth of {}",
                        crate::tree::MAX_TREE_DEPTH
                    ),
                )
                .with_origin(format!("env {name}")),
            );
            continue;
        }
        match resolve_env_segments(
            spec.fields,
            spec.subcommands,
            active_subcommands,
            &segments,
            root_no_env,
        ) {
            EnvMatch::Resolved {
                path,
                ty,
                delimiter,
                secret_file,
            } => {
                let slot = prefixed_sources.entry(path.clone()).or_default();
                if secret_file {
                    if let Some(direct) = &slot.0 {
                        issues.push(
                            Issue::new(
                                ErrorKind::Usage,
                                format!(
                                    "cannot set both `{direct}` and `{name}` in the environment"
                                ),
                            )
                            .with_origin(format!("env {name}")),
                        );
                        continue;
                    }
                    slot.1 = Some(name.to_owned());
                    insert_env_secret_file(
                        name,
                        v,
                        &path,
                        ty,
                        delimiter,
                        cwd,
                        &mut out.table,
                        &mut issues,
                    );
                } else {
                    if let Some(file_var) = &slot.1 {
                        issues.push(
                            Issue::new(
                                ErrorKind::Usage,
                                format!(
                                    "cannot set both `{name}` and `{file_var}` in the environment"
                                ),
                            )
                            .with_origin(format!("env {file_var}")),
                        );
                        continue;
                    }
                    slot.0 = Some(name.to_owned());
                    insert_env_value(
                        name,
                        v,
                        &path,
                        ty,
                        delimiter,
                        cwd,
                        &mut out.table,
                        &mut issues,
                    );
                }
            }
            EnvMatch::InactiveSubcommand => {}
            EnvMatch::Unknown => {
                // Suppress warnings for custom env vars owned by inactive subcommands.
                if all_custom_names.contains(name) {
                    continue;
                }
                let candidates = known_env_names
                    .get_or_insert_with(|| collect_active_env_names(spec, &active_subs, &prefix));
                let mut msg = format!("unknown environment variable `{name}`");
                if let Some(hint) = suggest(name, candidates.iter().map(String::as_str)) {
                    msg.push_str(&format!("; did you mean `{hint}`?"));
                }
                if spec.strict_env {
                    issues.push(
                        Issue::new(ErrorKind::Deserialize, msg).with_origin(format!("env {name}")),
                    );
                } else {
                    out.warnings.push(
                        Warning::typed(WarningKind::UnknownEnv, msg)
                            .with_origin(format!("env {name}")),
                    );
                }
            }
        }
    }

    finish(out, issues)
}

fn finish(out: EnvParse, issues: Vec<Issue>) -> Result<EnvParse, Error> {
    match Error::from_issues(issues) {
        Some(error) => Err(error),
        None => Ok(out),
    }
}

#[allow(clippy::too_many_arguments)]
fn insert_env_value(
    var_name: &str,
    raw_val: &OsString,
    path: &[String],
    target_ty: &TypeSpec,
    delimiter: Option<char>,
    cwd: &Path,
    table: &mut Table,
    issues: &mut Vec<Issue>,
) {
    let origin = Origin::env(var_name, cwd.to_path_buf());
    let node = match raw_val.to_str() {
        Some(text)
            if matches!(target_ty.unwrap_wrappers(), TypeSpec::List(_))
                && delimiter.is_some()
                && !text.starts_with('[') =>
        {
            let delim = delimiter.expect("checked is_some");
            let TypeSpec::List(elem) = target_ty.unwrap_wrappers() else {
                unreachable!();
            };
            if text.is_empty() {
                Node::List(Vec::new())
            } else {
                let mut entries = Vec::new();
                for part in text.split(delim) {
                    let item = if elem.expects_structured_inline() {
                        match parse_inline_value(part, &origin) {
                            Ok(n) => n,
                            Err(err) => {
                                issues.extend(err.issues().iter().cloned());
                                return;
                            }
                        }
                    } else {
                        Node::typed(part)
                    };
                    entries.push(Entry::new(item, origin.clone(), None));
                }
                Node::List(entries)
            }
        }
        Some(text) if target_ty.expects_structured_inline() => {
            match parse_inline_value(text, &origin) {
                Ok(node) => node,
                Err(err) => {
                    issues.extend(err.issues().iter().cloned());
                    return;
                }
            }
        }
        Some(text) => Node::typed(text),
        None => Node::Scalar(Scalar::OsString(raw_val.clone())),
    };
    if let Err(issue) = set_at(table, path, Entry::new(node, origin, None)) {
        issues.push(issue);
    }
}

fn lookup_sorted_env<'a>(
    sorted: &'a [(&'a OsString, &'a OsString)],
    target_os: &OsStr,
) -> &'a [(&'a OsString, &'a OsString)] {
    let start = sorted.partition_point(|(k, _)| k.as_os_str() < target_os);
    let end = sorted[start..]
        .iter()
        .take_while(|(k, _)| k.as_os_str() == target_os)
        .count();
    &sorted[start..start + end]
}

#[allow(clippy::too_many_arguments)]
fn insert_env_secret_file(
    var_name: &str,
    raw_path: &OsString,
    path: &[String],
    target_ty: &TypeSpec,
    delimiter: Option<char>,
    cwd: &Path,
    table: &mut Table,
    issues: &mut Vec<Issue>,
) {
    let origin = Origin::env_secret_file(var_name, cwd.to_path_buf());
    let node = match read_secret_file_node(
        Path::new(raw_path.as_os_str()),
        cwd,
        Some(target_ty),
        delimiter,
        &origin,
    ) {
        Ok(node) => node,
        Err(issue) => {
            issues.push(issue);
            return;
        }
    };
    if let Err(issue) = set_at(table, path, Entry::new(node, origin, None)) {
        issues.push(issue);
    }
}

fn strip_file_suffix_ci(seg: &str) -> Option<&str> {
    let bytes = seg.as_bytes();
    if bytes.len() <= 5 {
        return None;
    }
    let split = bytes.len() - 5;
    if bytes[split..].eq_ignore_ascii_case(b"_file") {
        Some(&seg[..split])
    } else {
        None
    }
}

enum EnvMatch<'a> {
    Resolved {
        path: Vec<String>,
        ty: &'a TypeSpec,
        delimiter: Option<char>,
        secret_file: bool,
    },
    InactiveSubcommand,
    Unknown,
}

fn resolve_env_segments<'a>(
    fields: &'a [FieldSpec],
    subcommands: &'a [SubcommandSpec],
    active_subcommands: &[String],
    segments: &[&str],
    scope_no_env: bool,
) -> EnvMatch<'a> {
    let Some((&first, tail)) = segments.split_first() else {
        return EnvMatch::Unknown;
    };
    if first.is_empty() {
        return EnvMatch::Unknown;
    }

    // 1. Try matching a declared field in the current scope.
    if let Some(field) = fields
        .iter()
        .find(|f| matches!(f.env, EnvBinding::Default) && f.name.eq_ignore_ascii_case(first))
    {
        let child_no_env = !field.binds_default_env_in(scope_no_env);
        let mut path = vec![field.name.to_owned()];
        return match resolve_type_tail(
            &field.type_spec,
            field.delimiter,
            tail,
            child_no_env,
            &mut path,
        ) {
            Some((ty, delimiter, secret_file)) => EnvMatch::Resolved {
                path,
                ty,
                delimiter,
                secret_file,
            },
            None => EnvMatch::Unknown,
        };
    }

    // 1b. Try matching `<FIELD>_FILE` for a `secret_file` field in the current scope.
    if tail.is_empty()
        && let Some(base) = strip_file_suffix_ci(first)
        && let Some(field) = fields.iter().find(|f| {
            matches!(f.env, EnvBinding::Default)
                && f.secret_file
                && f.name.eq_ignore_ascii_case(base)
        })
        && field.binds_default_env_in(scope_no_env)
    {
        return EnvMatch::Resolved {
            path: vec![field.name.to_owned()],
            ty: &field.type_spec,
            delimiter: field.delimiter,
            secret_file: true,
        };
    }

    // 2. Try matching a subcommand in the current scope.
    if let Some(sub) = subcommands
        .iter()
        .find(|s| s.config_key.eq_ignore_ascii_case(first))
    {
        let is_active = active_subcommands
            .first()
            .is_some_and(|active| active == sub.config_key);
        if !is_active {
            return EnvMatch::InactiveSubcommand;
        }
        if tail.is_empty() {
            return EnvMatch::Unknown;
        }
        return match resolve_env_segments(
            sub.fields,
            sub.subcommands,
            &active_subcommands[1..],
            tail,
            scope_no_env || sub.no_env,
        ) {
            EnvMatch::Resolved {
                mut path,
                ty,
                delimiter,
                secret_file,
            } => {
                let mut full = Vec::with_capacity(path.len() + 1);
                full.push(sub.config_key.to_owned());
                full.append(&mut path);
                EnvMatch::Resolved {
                    path: full,
                    ty,
                    delimiter,
                    secret_file,
                }
            }
            other => other,
        };
    }

    EnvMatch::Unknown
}

fn resolve_type_tail<'a>(
    ty: &'a TypeSpec,
    current_delimiter: Option<char>,
    tail: &[&str],
    scope_no_env: bool,
    out: &mut Vec<String>,
) -> Option<(&'a TypeSpec, Option<char>, bool)> {
    let Some((&head, rest)) = tail.split_first() else {
        return (!scope_no_env).then_some((ty, current_delimiter, false));
    };
    if head.is_empty() {
        return None;
    }
    match ty.unwrap_wrappers() {
        TypeSpec::Struct(fields) => {
            if let Some(field) = fields
                .iter()
                .find(|f| matches!(f.env, EnvBinding::Default) && f.name.eq_ignore_ascii_case(head))
            {
                let child_no_env = !field.binds_default_env_in(scope_no_env);
                out.push(field.name.to_owned());
                return resolve_type_tail(
                    &field.type_spec,
                    field.delimiter,
                    rest,
                    child_no_env,
                    out,
                );
            }
            if rest.is_empty()
                && let Some(base) = strip_file_suffix_ci(head)
                && let Some(field) = fields.iter().find(|f| {
                    matches!(f.env, EnvBinding::Default)
                        && f.secret_file
                        && f.name.eq_ignore_ascii_case(base)
                })
                && field.binds_default_env_in(scope_no_env)
            {
                out.push(field.name.to_owned());
                return Some((&field.type_spec, field.delimiter, true));
            }
            None
        }
        TypeSpec::Map(inner) => {
            // Dynamic map keys are lowercased deterministically for TOML/JSON interop.
            out.push(head.to_ascii_lowercase());
            resolve_type_tail(inner, None, rest, scope_no_env, out)
        }
        TypeSpec::Enum(variants) => {
            let candidate = head.to_ascii_lowercase().replace('_', "-");
            let variant = variants.iter().find(|v| {
                v.name.eq_ignore_ascii_case(&candidate) || v.name.eq_ignore_ascii_case(head)
            })?;
            out.push(variant.name.to_owned());
            match variant.payload {
                Some(payload) => resolve_type_tail(payload, None, rest, scope_no_env, out),
                None => (rest.is_empty() && !scope_no_env).then_some((ty, None, false)),
            }
        }
        _ => None,
    }
}

fn resolve_active_subs<'a>(
    spec: &'a CommandSpec,
    active_subcommands: &[String],
) -> Vec<&'a SubcommandSpec> {
    let mut out = Vec::new();
    let mut subs = spec.subcommands;
    for key in active_subcommands {
        let Some(found) = subs.iter().find(|s| s.config_key == key) else {
            break;
        };
        out.push(found);
        subs = found.subcommands;
    }
    out
}

struct CustomEnvTarget<'a> {
    var_names: &'a [&'a str],
    path: Vec<String>,
    ty: &'a TypeSpec,
    delimiter: Option<char>,
    secret_file: bool,
}

fn collect_custom_bindings<'a>(
    fields: &'a [FieldSpec],
    prefix: &[String],
    hard_no_env: bool,
    out: &mut Vec<CustomEnvTarget<'a>>,
) {
    for field in fields {
        let field_hard_no_env = hard_no_env || !field.source.allows(SourceKind::Env);
        if field_hard_no_env {
            continue;
        }
        let mut path = prefix.to_vec();
        path.push(field.name.to_owned());
        let var_names = field.env.custom_names();
        if !var_names.is_empty() {
            out.push(CustomEnvTarget {
                var_names,
                path: path.clone(),
                ty: &field.type_spec,
                delimiter: field.delimiter,
                secret_file: field.secret_file,
            });
        }
        if let TypeSpec::Struct(nested) = field.type_spec.unwrap_wrappers() {
            collect_custom_bindings(nested, &path, false, out);
        }
    }
}

fn collect_all_custom_names(
    fields: &[FieldSpec],
    subcommands: &[SubcommandSpec],
    out: &mut BTreeSet<String>,
) {
    for field in fields {
        for &var in field.env.custom_names() {
            out.insert(var.to_owned());
            if field.secret_file {
                out.insert(format!("{var}_FILE"));
            }
        }
        if let TypeSpec::Struct(nested) = field.type_spec.unwrap_wrappers() {
            collect_all_custom_names(nested, &[], out);
        }
    }
    for sub in subcommands {
        collect_all_custom_names(sub.fields, sub.subcommands, out);
    }
}

fn collect_active_env_names(
    spec: &CommandSpec,
    active_subs: &[&SubcommandSpec],
    prefix: &str,
) -> Vec<String> {
    let root_no_env = spec.root_no_env();
    let mut names = Vec::new();
    if let Some(cfg_var) = spec.config_env_var() {
        names.push(cfg_var);
    }
    collect_field_env_names(spec.fields, prefix, root_no_env, &mut names);
    let mut sub_prefix = prefix.to_owned();
    let mut sub_no_env = root_no_env;
    for sub in active_subs {
        sub_no_env = sub_no_env || sub.no_env;
        sub_prefix.push('_');
        if sub_prefix.len() > prefix.len() + 1 {
            sub_prefix.push('_');
        }
        sub_prefix.push_str(&sub.config_key.to_ascii_uppercase());
        collect_field_env_names(
            sub.fields,
            &format!("{sub_prefix}__"),
            sub_no_env,
            &mut names,
        );
    }
    names
}

fn collect_field_env_names(
    fields: &[FieldSpec],
    prefix: &str,
    scope_no_env: bool,
    out: &mut Vec<String>,
) {
    let sep = if prefix.ends_with('_') { "" } else { "_" };
    for field in fields {
        if !matches!(field.env, EnvBinding::Default) || !field.source.allows(SourceKind::Env) {
            continue;
        }
        let binds = field.binds_default_env_in(scope_no_env);
        let name = format!("{prefix}{sep}{}", field.name.to_ascii_uppercase());
        match field.type_spec.unwrap_wrappers() {
            TypeSpec::Struct(nested) => {
                collect_field_env_names(nested, &format!("{name}__"), !binds, out);
            }
            _ if binds => {
                if field.secret_file {
                    out.push(format!("{name}_FILE"));
                }
                out.push(name);
            }
            _ => {}
        }
    }
}
