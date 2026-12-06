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
//! - `<PREFIX>_CONFIG` accepts a platform path-list (`:` on Unix, `;` on
//!   Windows) of explicit config files.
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

use std::collections::BTreeSet;
use std::env;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::error::{Error, ErrorKind, Issue, Warning, suggest};
use crate::format::parse_inline_value;
use crate::schema::{CommandSpec, EnvBinding, FieldSpec, SubcommandSpec, TypeSpec};
use crate::tree::{Entry, Node, Origin, Scalar, Table, set_at};

/// Result of parsing environment variables against a [`CommandSpec`].
#[derive(Debug, Default)]
pub struct EnvParse {
    /// Explicit config file paths extracted from `<PREFIX>_CONFIG`.
    pub config_files: Vec<PathBuf>,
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

    // 1. Explicit `EnvBinding::Custom(...)` bindings across root + active subcommands.
    let mut custom_targets: Vec<(String, Vec<String>)> = Vec::new();
    collect_custom_bindings(spec.fields, &[], &mut custom_targets);
    let mut sub_prefix = Vec::new();
    for sub in &active_subs {
        sub_prefix.push(sub.config_key.to_owned());
        collect_custom_bindings(sub.fields, &sub_prefix, &mut custom_targets);
    }

    let mut all_custom_names = BTreeSet::new();
    collect_all_custom_names(spec.fields, spec.subcommands, &mut all_custom_names);

    for (var_name, path) in &custom_targets {
        for &(k, v) in &sorted {
            if k.to_str() == Some(var_name.as_str()) {
                consumed_custom.insert(var_name.clone());
                insert_env_value(var_name, v, path, cwd, &mut out.table, &mut issues);
            }
        }
    }

    // 2. Prefixed `<PREFIX>_*` bindings.
    let Some(prefix) = spec.env_prefix.resolve(spec.name) else {
        return finish(out, issues);
    };
    let full_prefix = format!("{prefix}_");
    let config_var = format!("{prefix}_CONFIG");
    let known_env_names = collect_active_env_names(spec, &active_subs, &prefix);

    for &(k, v) in &sorted {
        let Some(name) = k.to_str() else {
            continue;
        };
        if consumed_custom.contains(name) {
            continue;
        }
        if name == config_var {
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
        if rest.is_empty() || all_custom_names.contains(name) {
            continue;
        }

        let segments: Vec<&str> = rest.split("__").collect();
        match resolve_env_segments(spec.fields, spec.subcommands, active_subcommands, &segments) {
            EnvMatch::Resolved(path) => {
                insert_env_value(name, v, &path, cwd, &mut out.table, &mut issues);
            }
            EnvMatch::InactiveSubcommand => {}
            EnvMatch::Unknown => {
                let mut msg = format!("unknown environment variable `{name}`");
                if let Some(hint) = suggest(name, known_env_names.iter().map(String::as_str)) {
                    msg.push_str(&format!("; did you mean `{hint}`?"));
                }
                if spec.strict_env {
                    issues.push(
                        Issue::new(ErrorKind::Deserialize, msg).with_origin(format!("env {name}")),
                    );
                } else {
                    out.warnings
                        .push(Warning::new(msg).with_origin(format!("env {name}")));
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

fn insert_env_value(
    var_name: &str,
    raw_val: &OsString,
    path: &[String],
    cwd: &Path,
    table: &mut Table,
    issues: &mut Vec<Issue>,
) {
    let origin = Origin::env(var_name, cwd.to_path_buf());
    let node = match raw_val.to_str() {
        Some(text) => match parse_inline_value(text, &origin) {
            Ok(node) => node,
            Err(err) => {
                issues.extend(err.issues().iter().cloned());
                return;
            }
        },
        None => Node::Scalar(Scalar::OsString(raw_val.clone())),
    };
    if let Err(issue) = set_at(table, path, Entry::new(node, origin, None)) {
        issues.push(issue);
    }
}

enum EnvMatch {
    Resolved(Vec<String>),
    InactiveSubcommand,
    Unknown,
}

fn resolve_env_segments(
    fields: &[FieldSpec],
    subcommands: &[SubcommandSpec],
    active_subcommands: &[String],
    segments: &[&str],
) -> EnvMatch {
    let Some((&first, tail)) = segments.split_first() else {
        return EnvMatch::Unknown;
    };
    if first.is_empty() {
        return EnvMatch::Unknown;
    }

    // 1. Try matching a declared field in the current scope.
    if let Some(field) = fields
        .iter()
        .find(|f| f.env == EnvBinding::Default && f.name.eq_ignore_ascii_case(first))
    {
        let mut path = vec![field.name.to_owned()];
        return if resolve_type_tail(&field.type_spec, tail, &mut path) {
            EnvMatch::Resolved(path)
        } else {
            EnvMatch::Unknown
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
        ) {
            EnvMatch::Resolved(mut rest) => {
                let mut path = Vec::with_capacity(rest.len() + 1);
                path.push(sub.config_key.to_owned());
                path.append(&mut rest);
                EnvMatch::Resolved(path)
            }
            other => other,
        };
    }

    EnvMatch::Unknown
}

fn resolve_type_tail(ty: &TypeSpec, tail: &[&str], out: &mut Vec<String>) -> bool {
    let Some((&head, rest)) = tail.split_first() else {
        return true;
    };
    if head.is_empty() {
        return false;
    }
    match unwrap_wrapper(ty) {
        TypeSpec::Struct(fields) => {
            if let Some(field) = fields
                .iter()
                .find(|f| f.env == EnvBinding::Default && f.name.eq_ignore_ascii_case(head))
            {
                out.push(field.name.to_owned());
                resolve_type_tail(&field.type_spec, rest, out)
            } else {
                false
            }
        }
        TypeSpec::Map(inner) => {
            // Dynamic map keys are lowercased deterministically for TOML/JSON interop.
            out.push(head.to_ascii_lowercase());
            resolve_type_tail(inner, rest, out)
        }
        TypeSpec::Enum(variants) => {
            let candidate = head.to_ascii_lowercase().replace('_', "-");
            if let Some(variant) = variants.iter().find(|v| {
                v.name.eq_ignore_ascii_case(&candidate) || v.name.eq_ignore_ascii_case(head)
            }) {
                out.push(variant.name.to_owned());
                match variant.payload {
                    Some(payload) => resolve_type_tail(payload, rest, out),
                    None => rest.is_empty(),
                }
            } else {
                false
            }
        }
        _ => false,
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

fn collect_custom_bindings(
    fields: &[FieldSpec],
    prefix: &[String],
    out: &mut Vec<(String, Vec<String>)>,
) {
    for field in fields {
        let mut path = prefix.to_vec();
        path.push(field.name.to_owned());
        if let EnvBinding::Custom(var) = field.env {
            out.push((var.to_owned(), path.clone()));
        }
        if let TypeSpec::Struct(nested) = unwrap_wrapper(&field.type_spec) {
            collect_custom_bindings(nested, &path, out);
        }
    }
}

fn collect_all_custom_names(
    fields: &[FieldSpec],
    subcommands: &[SubcommandSpec],
    out: &mut BTreeSet<String>,
) {
    for field in fields {
        if let EnvBinding::Custom(var) = field.env {
            out.insert(var.to_owned());
        }
        if let TypeSpec::Struct(nested) = unwrap_wrapper(&field.type_spec) {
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
    let mut names = vec![format!("{prefix}_CONFIG")];
    collect_field_env_names(spec.fields, prefix, &mut names);
    let mut sub_prefix = prefix.to_owned();
    for sub in active_subs {
        sub_prefix.push('_');
        if sub_prefix.len() > prefix.len() + 1 {
            sub_prefix.push('_');
        }
        sub_prefix.push_str(&sub.config_key.to_ascii_uppercase());
        collect_field_env_names(sub.fields, &format!("{sub_prefix}__"), &mut names);
    }
    names
}

fn collect_field_env_names(fields: &[FieldSpec], prefix: &str, out: &mut Vec<String>) {
    let sep = if prefix.ends_with('_') { "" } else { "_" };
    for field in fields {
        if field.env != EnvBinding::Default {
            continue;
        }
        let name = format!("{prefix}{sep}{}", field.name.to_ascii_uppercase());
        match unwrap_wrapper(&field.type_spec) {
            TypeSpec::Struct(nested) => {
                collect_field_env_names(nested, &format!("{name}__"), out);
            }
            _ => out.push(name),
        }
    }
}

fn unwrap_wrapper(mut ty: &TypeSpec) -> &TypeSpec {
    while let TypeSpec::Secret(inner) = ty {
        ty = inner;
    }
    ty
}
