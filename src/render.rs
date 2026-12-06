//! Built-in meta-action renderers: `--help`, `--version`, `--print-config`,
//! `--print-default-config`, and `--completions`.
//!
//! All meta-actions are enabled by default on `#[derive(Clic)]` commands,
//! honor `#[clic(meta_prefix)]` namespacing and individual opt-outs
//! (`no_print_config`, `no_completions`, `no_interactive`), and exit with code
//! `0` ([`crate::exit::OK`]).
//!
//! - `--help` / `-h` — root or subcommand usage, options, defaults, env vars,
//!   constraints, possible enum values, and active built-in flags.
//! - `--version` / `-V` — `<name> <version>`.
//! - `--print-config [toml|json]` — effective merged configuration with loaded
//!   file list, per-key provenance comments (`# from file:line`, `# from env`,
//!   `# from cli`, `# from prompt`, `# default`), and universal `"<redacted>"`
//!   secret redaction.
//! - `--print-default-config [toml|json]` — starter configuration template
//!   generated from the schema and `///` doc comments.
//! - `--completions <bash|zsh|fish>` — self-contained shell completion scripts
//!   (enabled by the default `completions` feature).
//!
//! # Example shell invocations
//!
//! ```text
//! $ toy --version
//! toy 1.0.0
//!
//! $ toy --print-default-config > toy.toml
//! $ toy --print-config=json --port 9000
//! {
//!   "port": 9000
//! }
//!
//! $ eval "$(toy --completions bash)"
//! ```
//!
//! ```rust
//! # #[cfg(feature = "derive")]
//! # fn main() {
//! use clic::{Clic, Outcome, exit};
//!
//! /// Toy daemon.
//! #[derive(Clic)]
//! #[clic(name = "toy", version = "1.0.0")]
//! struct Toy {
//!     /// Listening port
//!     #[clic(short = 'p', default = 8080)]
//!     port: u16,
//! }
//!
//! let Outcome::Exit { stdout, code } =
//!     Toy::parse_from(["--print-default-config"], Vec::<(&str, &str)>::new()).unwrap()
//! else {
//!     panic!("expected Exit");
//! };
//! assert_eq!(code, exit::OK);
//! assert!(stdout.contains("port = 8080"));
//! # }
//! # #[cfg(not(feature = "derive"))]
//! # fn main() {}
//! ```

use std::fmt::Write as _;
use std::path::PathBuf;

use crate::error::{Error, ErrorKind, Issue};
#[cfg(feature = "completions")]
use crate::schema::MetaConfig;
use crate::schema::{
    CommandSpec, Constraint, EnvBinding, FieldSpec, SourceRule, SubcommandSpec, TypeSpec,
};
use crate::tree::{Entry, Node, Origin, Scalar, SourceKind, Table, format_path};

/// Renders `--version` output (`<name> <version>\n`).
pub fn render_version(spec: &CommandSpec) -> String {
    match spec.version {
        Some(ver) => format!("{} {ver}\n", spec.name),
        None => format!("{}\n", spec.name),
    }
}

/// Renders `--help` / `-h` for the root command or a nested subcommand path.
pub fn render_help(spec: &CommandSpec, subcommand_path: &[String]) -> String {
    let active = resolve_help_subs(spec, subcommand_path);
    let mut cmd_display = spec.name.to_owned();
    for sub in &active {
        cmd_display.push(' ');
        cmd_display.push_str(sub.name);
    }

    let (about, fields, subcommands, subcommand_required) = match active.last() {
        Some(sub) => (
            sub.about,
            sub.fields,
            sub.subcommands,
            sub.subcommand_required,
        ),
        None => (
            spec.about,
            spec.fields,
            spec.subcommands,
            spec.subcommand_required,
        ),
    };

    let mut out = String::new();
    // Header
    out.push_str(&cmd_display);
    if active.is_empty()
        && let Some(ver) = spec.version
    {
        out.push(' ');
        out.push_str(ver);
    }
    out.push('\n');
    if !about.is_empty() {
        out.push_str(about);
        out.push('\n');
    }

    // Usage
    out.push_str("\nUsage: ");
    out.push_str(&cmd_display);
    out.push_str(" [OPTIONS]");
    for field in fields {
        if field.positional && !field.hidden && field.source.exposes_on_cli() {
            let upper = field.name.to_ascii_uppercase();
            if field.variadic {
                if field.required {
                    let _ = write!(out, " <{upper}>...");
                } else {
                    let _ = write!(out, " [{upper}]...");
                }
            } else if field.required {
                let _ = write!(out, " <{upper}>");
            } else {
                let _ = write!(out, " [{upper}]");
            }
        }
    }
    if !subcommands.is_empty() {
        if subcommand_required {
            out.push_str(" <COMMAND>");
        } else {
            out.push_str(" [COMMAND]");
        }
    }
    out.push('\n');

    let env_prefix = spec.env_prefix.resolve(spec.name);
    let scope_env_prefix = build_scope_env_prefix(env_prefix.as_deref(), &active);

    // Arguments (positionals)
    let positionals: Vec<&FieldSpec> = fields
        .iter()
        .filter(|f| f.positional && !f.hidden && f.source.exposes_on_cli())
        .collect();
    if !positionals.is_empty() {
        out.push_str("\nArguments:\n");
        for field in positionals {
            let upper = field.name.to_ascii_uppercase();
            let label = if field.variadic {
                format!("<{upper}>...")
            } else {
                format!("<{upper}>")
            };
            render_field_help_line(&mut out, &label, field, scope_env_prefix.as_deref());
        }
    }

    // Subcommands
    if !subcommands.is_empty() {
        out.push_str("\nCommands:\n");
        let width = subcommands
            .iter()
            .map(|s| s.name.len())
            .max()
            .unwrap_or(0)
            .max(10);
        for sub in subcommands {
            let first_line = sub.about.lines().next().unwrap_or("");
            if first_line.is_empty() {
                let _ = writeln!(out, "  {}", sub.name);
            } else {
                let _ = writeln!(out, "  {:<width$}  {first_line}", sub.name);
            }
        }
    }

    // Active scope options
    let visible_opts: Vec<&FieldSpec> = fields
        .iter()
        .filter(|f| !f.positional && !f.hidden && f.source.exposes_on_cli())
        .collect();
    if !visible_opts.is_empty() {
        out.push_str("\nOptions:\n");
        for field in visible_opts {
            let label = format_option_label(field);
            render_field_help_line(&mut out, &label, field, scope_env_prefix.as_deref());
        }
    }

    // Global / inherited options when viewing a subcommand's help
    if !active.is_empty() {
        let root_env_prefix = build_scope_env_prefix(env_prefix.as_deref(), &[]);
        let mut globals: Vec<(&FieldSpec, Option<String>)> = Vec::new();
        for field in spec.fields {
            if !field.positional && !field.hidden && field.source.exposes_on_cli() {
                globals.push((field, root_env_prefix.clone()));
            }
        }
        for depth in 0..active.len().saturating_sub(1) {
            let pfx = build_scope_env_prefix(env_prefix.as_deref(), &active[..=depth]);
            for field in active[depth].fields {
                if !field.positional && !field.hidden && field.source.exposes_on_cli() {
                    globals.push((field, pfx.clone()));
                }
            }
        }
        if !globals.is_empty() {
            out.push_str("\nGlobal options:\n");
            for (field, pfx) in globals {
                let label = format_option_label(field);
                render_field_help_line(&mut out, &label, field, pfx.as_deref());
            }
        }
    }

    // Built-in options
    out.push_str("\nBuilt-in options:\n");
    render_builtin_help(&mut out, spec);

    out
}

fn format_option_label(field: &FieldSpec) -> String {
    let mut s = String::new();
    if let Some(ch) = field.short {
        let _ = write!(s, "-{ch}, ");
    } else {
        s.push_str("    ");
    }
    let _ = write!(s, "--{}", field.long);
    if !field.countable && !field.type_spec.is_bool() {
        let ty = field_value_placeholder(&field.type_spec);
        let _ = write!(s, " <{ty}>");
    }
    s
}

fn field_value_placeholder(ty: &TypeSpec) -> &'static str {
    match ty {
        TypeSpec::Secret(inner) => field_value_placeholder(inner),
        TypeSpec::List(inner) => field_value_placeholder(inner),
        other => other.label(),
    }
}

fn render_field_help_line(
    out: &mut String,
    label: &str,
    field: &FieldSpec,
    scope_env_prefix: Option<&str>,
) {
    let mut meta_tags = Vec::new();
    if let Some(def) = field.default_display {
        let shown = format_default_display(def, &field.type_spec);
        meta_tags.push(format!("default: {shown}"));
    } else if field.required {
        meta_tags.push("required".to_owned());
    }
    if field.source.allows(SourceKind::Env) {
        match field.env {
            EnvBinding::Custom(var) => meta_tags.push(format!("env: {var}")),
            EnvBinding::Default => {
                if let Some(pfx) = scope_env_prefix {
                    meta_tags.push(format!("env: {pfx}{}", field.name.to_ascii_uppercase()));
                }
            }
            EnvBinding::Disabled => {}
        }
    }
    if let TypeSpec::Enum(variants) = unwrap_secret(&field.type_spec) {
        let names: Vec<&str> = variants.iter().map(|v| v.name).collect();
        if !names.is_empty() {
            meta_tags.push(format!("possible values: {}", names.join(", ")));
        }
    }
    for constraint in field.constraints {
        match *constraint {
            Constraint::MinI128(v) => meta_tags.push(format!("min: {v}")),
            Constraint::MaxI128(v) => meta_tags.push(format!("max: {v}")),
            Constraint::MinF64(v) => meta_tags.push(format!("min: {v}")),
            Constraint::MaxF64(v) => meta_tags.push(format!("max: {v}")),
            Constraint::NonEmpty => meta_tags.push("non-empty".to_owned()),
        }
    }

    let first_doc = field.doc.lines().next().unwrap_or("");
    let _ = write!(out, "  {label:<28}");
    if !first_doc.is_empty() {
        out.push_str("  ");
        out.push_str(first_doc);
    }
    if !meta_tags.is_empty() {
        let _ = write!(out, " [{}]", meta_tags.join("; "));
    }
    out.push('\n');
}

fn render_builtin_help(out: &mut String, spec: &CommandSpec) {
    let meta = &spec.meta;
    let mut rows: Vec<(String, String)> = Vec::new();
    rows.push(("-h, --help".into(), "Print help".into()));
    if spec.version.is_some() {
        let flag = if meta.short_version {
            "-V, --version"
        } else {
            "    --version"
        };
        rows.push((flag.into(), "Print version".into()));
    }
    if let Some(cfg) = meta.config_flag {
        let flag = if meta.short_config {
            format!("-c, --{cfg} <file>")
        } else {
            format!("    --{cfg} <file>")
        };
        rows.push((
            flag,
            "Load an explicit configuration file (repeatable)".into(),
        ));
    }
    rows.push((
        format!("    --{}", meta.meta_flag("no-config")),
        "Disable auto-discovered configuration files".into(),
    ));
    rows.push((
        format!("    --{} <path>", meta.meta_flag("unset")),
        "Remove an inherited configuration key".into(),
    ));
    if meta.interactive {
        rows.push((
            format!("    --{}", meta.meta_flag("interactive")),
            "Prompt interactively for missing values on a terminal".into(),
        ));
        rows.push((
            format!("    --{}", meta.meta_flag("no-interactive")),
            "Disable interactive prompting".into(),
        ));
    }
    if meta.print_config {
        rows.push((
            format!("    --{} [toml|json]", meta.meta_flag("print-config")),
            "Print effective configuration with provenance".into(),
        ));
        rows.push((
            format!(
                "    --{} [toml|json]",
                meta.meta_flag("print-default-config")
            ),
            "Print generated default configuration template".into(),
        ));
    }
    if meta.completions {
        rows.push((
            format!("    --{} <bash|zsh|fish>", meta.meta_flag("completions")),
            "Emit shell completion script".into(),
        ));
    }

    for (flag, desc) in rows {
        let _ = writeln!(out, "  {flag:<28}  {desc}");
    }
}

/// Renders `--print-config [toml|json]` with loaded-file provenance and
/// secret redaction.
pub fn render_print_config(
    spec: &CommandSpec,
    active_subcommands: &[String],
    tree: &Table,
    loaded_files: &[PathBuf],
    format: Option<&str>,
) -> Result<String, Error> {
    let fmt = parse_output_format(format)?;
    let resolved = build_effective_view(spec, active_subcommands, tree);
    match fmt {
        OutputFormat::Toml => {
            let mut out = String::new();
            if loaded_files.is_empty() {
                out.push_str("# Config files loaded: (none)\n");
            } else {
                out.push_str("# Config files loaded (lowest -> highest precedence):\n");
                for path in loaded_files {
                    let _ = writeln!(out, "#   - {}", path.display());
                }
            }
            if !active_subcommands.is_empty() {
                let _ = writeln!(out, "# Active subcommand: {}", active_subcommands.join(" "));
            }
            emit_toml_table(&mut out, &[], &resolved);
            Ok(out)
        }
        OutputFormat::Json => {
            let mut out = String::new();
            emit_json_table(&mut out, &resolved, 0);
            out.push('\n');
            Ok(out)
        }
    }
}

/// Renders `--print-default-config [toml|json]` directly from the schema.
pub fn render_print_default_config(
    spec: &CommandSpec,
    format: Option<&str>,
) -> Result<String, Error> {
    let fmt = parse_output_format(format)?;
    match fmt {
        OutputFormat::Toml => {
            let mut out = String::new();
            let _ = writeln!(out, "# Default configuration template for {}", spec.name);
            let env_prefix = spec.env_prefix.resolve(spec.name);
            let root_env = env_prefix.as_deref().map(|p| format!("{p}_"));
            emit_default_toml_scope(
                &mut out,
                &[],
                spec.fields,
                spec.subcommands,
                root_env.as_deref(),
            );
            Ok(out)
        }
        OutputFormat::Json => {
            let table = build_default_json_scope(spec.fields, spec.subcommands);
            let mut out = String::new();
            emit_json_table(&mut out, &table, 0);
            out.push('\n');
            Ok(out)
        }
    }
}

/// Renders shell completion scripts for `bash`, `zsh`, or `fish`.
pub fn render_completions(spec: &CommandSpec, shell: &str) -> Result<String, Error> {
    #[cfg(not(feature = "completions"))]
    {
        let _ = (spec, shell);
        Err(Error::new(
            ErrorKind::Usage,
            "shell completions are disabled (enable the `completions` crate feature)",
        ))
    }

    #[cfg(feature = "completions")]
    match shell.to_ascii_lowercase().as_str() {
        "bash" => Ok(render_bash_completions(spec)),
        "zsh" => Ok(render_zsh_completions(spec)),
        "fish" => Ok(render_fish_completions(spec)),
        other => Err(Error::from_issue(Issue::new(
            ErrorKind::Usage,
            format!("unknown shell `{other}` (expected one of: bash, zsh, fish)"),
        ))),
    }
}

#[derive(Clone, Copy)]
enum OutputFormat {
    Toml,
    Json,
}

fn parse_output_format(format: Option<&str>) -> Result<OutputFormat, Error> {
    match format.map(str::to_ascii_lowercase).as_deref() {
        None | Some("toml") => Ok(OutputFormat::Toml),
        Some("json") => Ok(OutputFormat::Json),
        Some(other) => Err(Error::from_issue(Issue::new(
            ErrorKind::Usage,
            format!("unknown config output format `{other}` (expected `toml` or `json`)"),
        ))),
    }
}

/// Internal annotated node used for clean TOML and JSON serialization.
enum RenderedNode {
    Table(Vec<(String, RenderedEntry)>),
    List(Vec<RenderedValue>),
    Value(RenderedValue),
}

struct RenderedEntry {
    node: RenderedNode,
    provenance: String,
}

#[derive(Clone)]
enum RenderedValue {
    String(String),
    Int(i128),
    Uint(u128),
    Float(f64),
    Bool(bool),
    Null,
    List(Vec<RenderedValue>),
    EmptyTable,
}

fn build_effective_view(
    spec: &CommandSpec,
    active_subcommands: &[String],
    tree: &Table,
) -> Vec<(String, RenderedEntry)> {
    build_scope_view(spec.fields, spec.subcommands, active_subcommands, tree)
}

fn build_scope_view(
    fields: &[FieldSpec],
    subcommands: &[SubcommandSpec],
    active_subcommands: &[String],
    table: &Table,
) -> Vec<(String, RenderedEntry)> {
    let mut items = Vec::new();
    let mut emitted = std::collections::BTreeSet::new();

    // 1. Declared fields (with schema defaults for absent defaulted fields).
    for field in fields {
        emitted.insert(field.name);
        if let Some(entry) = table.get(field.name) {
            items.push((
                field.name.to_owned(),
                render_entry_with_schema(entry, Some(&field.type_spec), field.secret),
            ));
        } else if let Some(def) = field.default_display {
            let val = if field.secret {
                RenderedValue::String("<redacted>".into())
            } else {
                parse_default_value(def, &field.type_spec)
            };
            items.push((
                field.name.to_owned(),
                RenderedEntry {
                    node: RenderedNode::Value(val),
                    provenance: "default".into(),
                },
            ));
        }
    }

    // 2. Active subcommand (if any).
    if let Some((head, tail)) = active_subcommands.split_first()
        && let Some(sub) = subcommands.iter().find(|s| s.config_key == head)
    {
        emitted.insert(sub.config_key);
        let empty = Table::new();
        let (sub_table, prov) = match table.get(head) {
            Some(entry) => match &entry.node {
                Node::Table(t) => (t, provenance_label(&entry.from, entry.at, false)),
                _ => (&empty, provenance_label(&entry.from, entry.at, false)),
            },
            None => (&empty, "default".into()),
        };
        let children = build_scope_view(sub.fields, sub.subcommands, tail, sub_table);
        if !children.is_empty() {
            items.push((
                sub.config_key.to_owned(),
                RenderedEntry {
                    node: RenderedNode::Table(children),
                    provenance: prov,
                },
            ));
        }
    }

    // 3. Any remaining dynamic keys in `table` (ignoring inactive sibling subcommands).
    for (key, entry) in table {
        if emitted.contains(key.as_str()) {
            continue;
        }
        if subcommands.iter().any(|s| s.config_key == key) {
            continue;
        }
        items.push((key.clone(), render_entry_with_schema(entry, None, false)));
    }

    items
}

fn render_entry_with_schema(
    entry: &Entry,
    ty: Option<&TypeSpec>,
    is_secret: bool,
) -> RenderedEntry {
    let secret = is_secret || ty.is_some_and(TypeSpec::is_secret);
    let prov = provenance_label(&entry.from, entry.at, secret);
    if secret {
        return RenderedEntry {
            node: RenderedNode::Value(RenderedValue::String("<redacted>".into())),
            provenance: prov,
        };
    }

    let inner_ty = ty.map(unwrap_secret);
    let node = match &entry.node {
        Node::Table(map) => {
            let children = match inner_ty {
                Some(TypeSpec::Struct(fields)) => build_scope_view(fields, &[], &[], map),
                Some(TypeSpec::Map(val_ty)) => map
                    .iter()
                    .map(|(k, v)| (k.clone(), render_entry_with_schema(v, Some(val_ty), false)))
                    .collect(),
                _ => map
                    .iter()
                    .map(|(k, v)| (k.clone(), render_entry_with_schema(v, None, false)))
                    .collect(),
            };
            RenderedNode::Table(children)
        }
        Node::List(list) => {
            let elem_ty = match inner_ty {
                Some(TypeSpec::List(inner)) => Some(*inner),
                _ => None,
            };
            let values = list
                .iter()
                .map(|item| entry_to_rendered_value(item, elem_ty))
                .collect();
            RenderedNode::List(values)
        }
        Node::Scalar(_) | Node::Typed { .. } => {
            RenderedNode::Value(entry_to_rendered_value(entry, inner_ty))
        }
    };

    RenderedEntry {
        node,
        provenance: prov,
    }
}

fn entry_to_rendered_value(entry: &Entry, ty: Option<&TypeSpec>) -> RenderedValue {
    if ty.is_some_and(TypeSpec::is_secret) {
        return RenderedValue::String("<redacted>".into());
    }
    match &entry.node {
        Node::Scalar(Scalar::String(s)) => RenderedValue::String(s.clone()),
        Node::Scalar(Scalar::OsString(s)) => {
            RenderedValue::String(s.to_string_lossy().into_owned())
        }
        Node::Scalar(Scalar::Int(v)) => RenderedValue::Int(*v),
        Node::Scalar(Scalar::Uint(v)) => RenderedValue::Uint(*v),
        Node::Scalar(Scalar::Float(v)) => RenderedValue::Float(*v),
        Node::Scalar(Scalar::Bool(b)) => RenderedValue::Bool(*b),
        Node::Scalar(Scalar::Null) => RenderedValue::Null,
        Node::Typed { value, .. } => match ty.map(unwrap_secret) {
            Some(TypeSpec::Bool) => value
                .parse::<bool>()
                .map(RenderedValue::Bool)
                .unwrap_or_else(|_| RenderedValue::String(value.clone())),
            Some(TypeSpec::Integer(_)) => value
                .parse::<i128>()
                .map(RenderedValue::Int)
                .or_else(|_| value.parse::<u128>().map(RenderedValue::Uint))
                .unwrap_or_else(|_| RenderedValue::String(value.clone())),
            Some(TypeSpec::Float(_)) => value
                .parse::<f64>()
                .map(RenderedValue::Float)
                .unwrap_or_else(|_| RenderedValue::String(value.clone())),
            _ => RenderedValue::String(value.clone()),
        },
        Node::List(items) => {
            let elem_ty = match ty.map(unwrap_secret) {
                Some(TypeSpec::List(inner)) => Some(*inner),
                _ => None,
            };
            RenderedValue::List(
                items
                    .iter()
                    .map(|i| entry_to_rendered_value(i, elem_ty))
                    .collect(),
            )
        }
        Node::Table(_) => RenderedValue::String("{...}".into()),
    }
}

fn parse_default_value(display: &str, ty: &TypeSpec) -> RenderedValue {
    match unwrap_secret(ty) {
        TypeSpec::Bool => display
            .parse::<bool>()
            .map(RenderedValue::Bool)
            .unwrap_or_else(|_| RenderedValue::String(display.to_owned())),
        TypeSpec::Integer(_) if display == "default" => RenderedValue::Int(0),
        TypeSpec::Integer(_) => display
            .parse::<i128>()
            .map(RenderedValue::Int)
            .or_else(|_| display.parse::<u128>().map(RenderedValue::Uint))
            .unwrap_or_else(|_| RenderedValue::String(display.to_owned())),
        TypeSpec::Float(_) if display == "default" => RenderedValue::Float(0.0),
        TypeSpec::Float(_) => display
            .parse::<f64>()
            .map(RenderedValue::Float)
            .unwrap_or_else(|_| RenderedValue::String(display.to_owned())),
        TypeSpec::List(_) if display == "default" => RenderedValue::List(Vec::new()),
        TypeSpec::Map(_) if display == "default" => RenderedValue::EmptyTable,
        TypeSpec::String | TypeSpec::Path | TypeSpec::Written if display == "default" => {
            RenderedValue::String(String::new())
        }
        TypeSpec::Enum(variants) => {
            RenderedValue::String(normalize_enum_default(display, variants))
        }
        _ => RenderedValue::String(display.to_owned()),
    }
}

fn format_default_display(display: &str, ty: &TypeSpec) -> String {
    match unwrap_secret(ty) {
        TypeSpec::Enum(variants) => normalize_enum_default(display, variants),
        TypeSpec::List(_) if display == "default" => "[]".to_owned(),
        TypeSpec::Map(_) if display == "default" => "{}".to_owned(),
        TypeSpec::String | TypeSpec::Path | TypeSpec::Written if display == "default" => {
            "\"\"".to_owned()
        }
        TypeSpec::Integer(_) if display == "default" => "0".to_owned(),
        TypeSpec::Float(_) if display == "default" => "0.0".to_owned(),
        _ => display.to_owned(),
    }
}

fn normalize_enum_default(display: &str, variants: &[crate::schema::VariantSpec]) -> String {
    if variants.iter().any(|v| v.name == display) {
        return display.to_owned();
    }
    let tail = display.rsplit("::").next().unwrap_or(display).trim();
    let kebab = pascal_to_kebab(tail);
    if let Some(found) = variants
        .iter()
        .find(|v| v.name.eq_ignore_ascii_case(&kebab) || v.name.eq_ignore_ascii_case(tail))
    {
        return found.name.to_owned();
    }
    display.to_owned()
}

fn pascal_to_kebab(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let chars: Vec<char> = s.chars().collect();
    for (i, &ch) in chars.iter().enumerate() {
        if ch == '_' {
            out.push('-');
        } else if ch.is_ascii_uppercase() {
            if i > 0 {
                let prev = chars[i - 1];
                let next_lower = chars.get(i + 1).is_some_and(|c| c.is_ascii_lowercase());
                if prev.is_ascii_lowercase()
                    || prev.is_ascii_digit()
                    || (prev.is_ascii_uppercase() && next_lower)
                {
                    out.push('-');
                }
            }
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}

fn provenance_label(origin: &Origin, at: Option<usize>, is_secret: bool) -> String {
    match origin.kind {
        SourceKind::File => match at.and_then(|offset| origin.line_number(offset)) {
            Some(line) => format!("{}:{line}", origin.name),
            None => origin.name.clone(),
        },
        SourceKind::Env => origin.name.clone(),
        SourceKind::Cli => {
            if is_secret {
                "cli".to_owned()
            } else {
                let raw = origin
                    .name
                    .strip_prefix('`')
                    .and_then(|s| s.strip_suffix('`'))
                    .unwrap_or(&origin.name);
                format!("cli {raw}")
            }
        }
        SourceKind::Prompt => "prompt".into(),
        SourceKind::Default => "default".into(),
    }
}

fn emit_toml_table(out: &mut String, path: &[String], entries: &[(String, RenderedEntry)]) {
    // Emit leaf keys first (required by TOML before sub-table headers).
    let mut sub_tables: Vec<(&str, &[(String, RenderedEntry)])> = Vec::new();
    for (key, entry) in entries {
        match &entry.node {
            RenderedNode::Table(children) => {
                sub_tables.push((key.as_str(), children.as_slice()));
            }
            RenderedNode::List(items) => {
                let k = format_toml_key(key);
                let v = format_toml_list(items);
                let _ = writeln!(out, "{k} = {v}  # from {}", entry.provenance);
            }
            RenderedNode::Value(val) => {
                let k = format_toml_key(key);
                let v = format_toml_value(val);
                let suffix = if entry.provenance == "default" {
                    "# default".to_owned()
                } else {
                    format!("# from {}", entry.provenance)
                };
                let _ = writeln!(out, "{k} = {v}  {suffix}");
            }
        }
    }

    for (key, children) in sub_tables {
        let mut next_path = path.to_vec();
        next_path.push(key.to_owned());
        let has_direct_leaves = children
            .iter()
            .any(|(_, e)| !matches!(e.node, RenderedNode::Table(_)));
        if has_direct_leaves || children.is_empty() {
            let _ = writeln!(
                out,
                "\n[{}]",
                format_path(next_path.iter().map(String::as_str))
            );
        }
        emit_toml_table(out, &next_path, children);
    }
}

fn emit_default_toml_scope(
    out: &mut String,
    path: &[String],
    fields: &[FieldSpec],
    subcommands: &[SubcommandSpec],
    env_prefix: Option<&str>,
) {
    let mut nested_structs: Vec<(&FieldSpec, &[FieldSpec])> = Vec::new();

    for field in fields {
        if field.source == SourceRule::CliOnly || field.source == SourceRule::NoConfig {
            continue;
        }
        if let TypeSpec::Struct(inner) = unwrap_secret(&field.type_spec) {
            nested_structs.push((field, inner));
            continue;
        }
        if !field.doc.is_empty() {
            for line in field.doc.lines() {
                let _ = writeln!(out, "# {line}");
            }
        }
        let k = format_toml_key(field.name);
        let env_hint = default_env_hint(field, env_prefix);
        if let Some(def) = field.default_display {
            let val = parse_default_value(def, &field.type_spec);
            let rendered = format_toml_value(&val);
            match env_hint {
                Some(env) => {
                    let _ = writeln!(out, "{k} = {rendered}  # env: {env}");
                }
                None => {
                    let _ = writeln!(out, "{k} = {rendered}");
                }
            }
        } else {
            let ty = field.type_spec.label();
            let req = if field.required {
                "required"
            } else {
                "optional"
            };
            match env_hint {
                Some(env) => {
                    let _ = writeln!(out, "# {k} = <{ty}>  # {req}, env: {env}");
                }
                None => {
                    let _ = writeln!(out, "# {k} = <{ty}>  # {req}");
                }
            }
        }
    }

    for (field, inner) in nested_structs {
        let mut next = path.to_vec();
        next.push(field.name.to_owned());
        out.push('\n');
        if !field.doc.is_empty() {
            for line in field.doc.lines() {
                let _ = writeln!(out, "# {line}");
            }
        }
        let _ = writeln!(out, "[{}]", format_path(next.iter().map(String::as_str)));
        let next_env = env_prefix.map(|p| format!("{p}{}__", field.name.to_ascii_uppercase()));
        emit_default_toml_scope(out, &next, inner, &[], next_env.as_deref());
    }

    for sub in subcommands {
        let mut next = path.to_vec();
        next.push(sub.config_key.to_owned());
        out.push('\n');
        if !sub.about.is_empty() {
            for line in sub.about.lines() {
                let _ = writeln!(out, "# {line}");
            }
        }
        let _ = writeln!(out, "[{}]", format_path(next.iter().map(String::as_str)));
        let next_env = env_prefix.map(|p| format!("{p}{}__", sub.config_key.to_ascii_uppercase()));
        emit_default_toml_scope(out, &next, sub.fields, sub.subcommands, next_env.as_deref());
    }
}

fn build_default_json_scope(
    fields: &[FieldSpec],
    subcommands: &[SubcommandSpec],
) -> Vec<(String, RenderedEntry)> {
    let mut items = Vec::new();
    for field in fields {
        if field.source == SourceRule::CliOnly || field.source == SourceRule::NoConfig {
            continue;
        }
        if let TypeSpec::Struct(inner) = unwrap_secret(&field.type_spec) {
            let children = build_default_json_scope(inner, &[]);
            items.push((
                field.name.to_owned(),
                RenderedEntry {
                    node: RenderedNode::Table(children),
                    provenance: "default".into(),
                },
            ));
        } else if let Some(def) = field.default_display {
            items.push((
                field.name.to_owned(),
                RenderedEntry {
                    node: RenderedNode::Value(parse_default_value(def, &field.type_spec)),
                    provenance: "default".into(),
                },
            ));
        }
    }
    for sub in subcommands {
        let children = build_default_json_scope(sub.fields, sub.subcommands);
        items.push((
            sub.config_key.to_owned(),
            RenderedEntry {
                node: RenderedNode::Table(children),
                provenance: "default".into(),
            },
        ));
    }
    items
}

fn default_env_hint(field: &FieldSpec, env_prefix: Option<&str>) -> Option<String> {
    if !field.source.allows(SourceKind::Env) {
        return None;
    }
    match field.env {
        EnvBinding::Custom(var) => Some(var.to_owned()),
        EnvBinding::Default => {
            env_prefix.map(|p| format!("{p}{}", field.name.to_ascii_uppercase()))
        }
        EnvBinding::Disabled => None,
    }
}

fn emit_json_table(out: &mut String, entries: &[(String, RenderedEntry)], indent: usize) {
    if entries.is_empty() {
        out.push_str("{}");
        return;
    }
    out.push_str("{\n");
    let child_indent = indent + 2;
    for (i, (key, entry)) in entries.iter().enumerate() {
        push_indent(out, child_indent);
        push_json_string(out, key);
        out.push_str(": ");
        match &entry.node {
            RenderedNode::Table(children) => emit_json_table(out, children, child_indent),
            RenderedNode::List(items) => emit_json_list(out, items),
            RenderedNode::Value(val) => emit_json_value(out, val),
        }
        if i + 1 < entries.len() {
            out.push(',');
        }
        out.push('\n');
    }
    push_indent(out, indent);
    out.push('}');
}

fn emit_json_list(out: &mut String, items: &[RenderedValue]) {
    out.push('[');
    for (i, item) in items.iter().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        emit_json_value(out, item);
    }
    out.push(']');
}

fn emit_json_value(out: &mut String, value: &RenderedValue) {
    match value {
        RenderedValue::String(s) => push_json_string(out, s),
        RenderedValue::Int(v) => {
            let _ = write!(out, "{v}");
        }
        RenderedValue::Uint(v) => {
            let _ = write!(out, "{v}");
        }
        RenderedValue::Float(v) if v.is_finite() => {
            let _ = write!(out, "{v}");
        }
        RenderedValue::Float(_) | RenderedValue::Null => out.push_str("null"),
        RenderedValue::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        RenderedValue::List(items) => emit_json_list(out, items),
        RenderedValue::EmptyTable => out.push_str("{}"),
    }
}

fn push_indent(out: &mut String, n: usize) {
    for _ in 0..n {
        out.push(' ');
    }
}

fn push_json_string(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0C}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn format_toml_key(key: &str) -> String {
    format_path([key])
}

fn format_toml_list(items: &[RenderedValue]) -> String {
    let parts: Vec<String> = items.iter().map(format_toml_value).collect();
    format!("[{}]", parts.join(", "))
}

fn format_toml_value(value: &RenderedValue) -> String {
    match value {
        RenderedValue::String(s) => {
            let mut out = String::with_capacity(s.len() + 2);
            push_json_string(&mut out, s);
            out
        }
        RenderedValue::Int(v) => v.to_string(),
        RenderedValue::Uint(v) => v.to_string(),
        RenderedValue::Float(v) => {
            let s = v.to_string();
            if v.is_finite() && !s.contains('.') && !s.contains('e') && !s.contains('E') {
                format!("{s}.0")
            } else {
                s
            }
        }
        RenderedValue::Bool(b) => if *b { "true" } else { "false" }.to_owned(),
        RenderedValue::Null => "\"null\"".to_owned(),
        RenderedValue::List(items) => format_toml_list(items),
        RenderedValue::EmptyTable => "{}".to_owned(),
    }
}

fn resolve_help_subs<'a>(
    spec: &'a CommandSpec,
    subcommand_path: &[String],
) -> Vec<&'a SubcommandSpec> {
    let mut out = Vec::new();
    let mut subs = spec.subcommands;
    for name in subcommand_path {
        let Some(found) = subs.iter().find(|s| s.name == name || s.config_key == name) else {
            break;
        };
        out.push(found);
        subs = found.subcommands;
    }
    out
}

fn build_scope_env_prefix(root: Option<&str>, active: &[&SubcommandSpec]) -> Option<String> {
    let root = root?;
    let mut out = format!("{root}_");
    for sub in active {
        out.push_str(&sub.config_key.to_ascii_uppercase());
        out.push_str("__");
    }
    Some(out)
}

fn unwrap_secret(mut ty: &TypeSpec) -> &TypeSpec {
    while let TypeSpec::Secret(inner) = ty {
        ty = inner;
    }
    ty
}

// ---------------------------------------------------------------------------
// Shell completion generators (`completions` feature)
// ---------------------------------------------------------------------------

#[cfg(feature = "completions")]
fn collect_scope_flags(
    fields: &[FieldSpec],
    meta: Option<&MetaConfig>,
    has_version: bool,
) -> Vec<String> {
    let mut flags = Vec::new();
    if let Some(m) = meta {
        for long in m.active_long_flags(has_version) {
            flags.push(format!("--{long}"));
        }
        for short in m.active_short_flags(has_version) {
            flags.push(format!("-{short}"));
        }
    }
    for f in fields {
        if f.positional || f.hidden || !f.source.exposes_on_cli() {
            continue;
        }
        flags.push(format!("--{}", f.long));
        if f.type_spec.is_bool() {
            flags.push(format!("--no-{}", f.long));
        }
        if let Some(ch) = f.short {
            flags.push(format!("-{ch}"));
        }
    }
    flags
}

#[cfg(feature = "completions")]
fn render_bash_completions(spec: &CommandSpec) -> String {
    let name = spec.name;
    let fn_name = format!("_{}_completions", name.replace('-', "_"));
    let root_flags = collect_scope_flags(spec.fields, Some(&spec.meta), spec.version.is_some());
    let sub_names: Vec<&str> = spec.subcommands.iter().map(|s| s.name).collect();

    let mut out = String::new();
    let _ = writeln!(out, "{fn_name}() {{");
    out.push_str("    local cur prev subcmd\n");
    out.push_str("    cur=\"${COMP_WORDS[COMP_CWORD]}\"\n");
    out.push_str("    prev=\"${COMP_WORDS[COMP_CWORD-1]}\"\n");
    out.push_str("    subcmd=\"\"\n");
    out.push_str("    for ((i=1; i<COMP_CWORD; i++)); do\n");
    out.push_str("        case \"${COMP_WORDS[i]}\" in\n");
    if !sub_names.is_empty() {
        let _ = writeln!(
            out,
            "            {}) subcmd=\"${{COMP_WORDS[i]}}\"; break ;;",
            sub_names.join("|")
        );
    }
    out.push_str("        esac\n");
    out.push_str("    done\n\n");

    // Value completions for enums and paths.
    out.push_str("    case \"$prev\" in\n");
    if let Some(cfg) = spec.meta.config_flag {
        let pat = if spec.meta.short_config {
            format!("-c|--{cfg}")
        } else {
            format!("--{cfg}")
        };
        let _ = writeln!(
            out,
            "        {pat}) COMPREPLY=( $(compgen -f -- \"$cur\") ); return 0 ;;"
        );
    }
    if spec.meta.completions {
        let _ = writeln!(
            out,
            "        --{}) COMPREPLY=( $(compgen -W \"bash zsh fish\" -- \"$cur\") ); return 0 ;;",
            spec.meta.meta_flag("completions")
        );
    }
    emit_bash_value_cases(&mut out, spec.fields);
    for sub in spec.subcommands {
        emit_bash_value_cases(&mut out, sub.fields);
    }
    out.push_str("    esac\n\n");

    out.push_str("    case \"$subcmd\" in\n");
    for sub in spec.subcommands {
        let mut words = collect_scope_flags(sub.fields, None, false);
        words.extend(root_flags.iter().cloned());
        for child in sub.subcommands {
            words.push(child.name.to_owned());
        }
        let _ = writeln!(
            out,
            "        {}) COMPREPLY=( $(compgen -W \"{}\" -- \"$cur\") ) ;;",
            sub.name,
            words.join(" ")
        );
    }
    let mut top_words = root_flags;
    top_words.extend(sub_names.iter().map(|s| (*s).to_owned()));
    let _ = writeln!(
        out,
        "        *) COMPREPLY=( $(compgen -W \"{}\" -- \"$cur\") ) ;;",
        top_words.join(" ")
    );
    out.push_str("    esac\n");
    out.push_str("}\n");
    let _ = writeln!(out, "complete -F {fn_name} {name}");
    out
}

#[cfg(feature = "completions")]
fn emit_bash_value_cases(out: &mut String, fields: &[FieldSpec]) {
    for f in fields {
        if f.positional || f.hidden || !f.source.exposes_on_cli() {
            continue;
        }
        let pat = match f.short {
            Some(ch) => format!("-{ch}|--{}", f.long),
            None => format!("--{}", f.long),
        };
        match unwrap_secret(&f.type_spec) {
            TypeSpec::Enum(variants) => {
                let vals: Vec<&str> = variants.iter().map(|v| v.name).collect();
                let _ = writeln!(
                    out,
                    "        {pat}) COMPREPLY=( $(compgen -W \"{}\" -- \"$cur\") ); return 0 ;;",
                    vals.join(" ")
                );
            }
            TypeSpec::Path => {
                let _ = writeln!(
                    out,
                    "        {pat}) COMPREPLY=( $(compgen -f -- \"$cur\") ); return 0 ;;"
                );
            }
            _ => {}
        }
    }
}

#[cfg(feature = "completions")]
fn render_zsh_completions(spec: &CommandSpec) -> String {
    let name = spec.name;
    let fn_name = format!("_{}", name.replace('-', "_"));
    let mut out = String::new();
    let _ = writeln!(out, "#compdef {name}\n");
    let _ = writeln!(out, "{fn_name}() {{");
    out.push_str("    local -a opts commands\n");
    out.push_str("    opts=(\n");
    let _ = writeln!(out, "        '(-h --help)'{{-h,--help}}'[Print help]'");
    if spec.version.is_some() {
        if spec.meta.short_version {
            let _ = writeln!(
                out,
                "        '(-V --version)'{{-V,--version}}'[Print version]'"
            );
        } else {
            let _ = writeln!(out, "        '--version[Print version]'");
        }
    }
    if let Some(cfg) = spec.meta.config_flag {
        let _ = writeln!(out, "        '--{cfg}[Config file]:file:_files'");
        if spec.meta.short_config {
            let _ = writeln!(out, "        '-c[Config file]:file:_files'");
        }
    }
    for (base, desc, arg) in [
        ("no-config", "Disable config discovery", ""),
        ("unset", "Remove inherited key", ":path:"),
    ] {
        let f = spec.meta.meta_flag(base);
        let _ = writeln!(out, "        '--{f}[{desc}]{arg}'");
    }
    if spec.meta.interactive {
        let _ = writeln!(
            out,
            "        '--{}[Prompt interactively]'",
            spec.meta.meta_flag("interactive")
        );
        let _ = writeln!(
            out,
            "        '--{}[Disable interactive prompting]'",
            spec.meta.meta_flag("no-interactive")
        );
    }
    if spec.meta.print_config {
        let _ = writeln!(
            out,
            "        '--{}[Print effective config]:format:(toml json)'",
            spec.meta.meta_flag("print-config")
        );
        let _ = writeln!(
            out,
            "        '--{}[Print default config]:format:(toml json)'",
            spec.meta.meta_flag("print-default-config")
        );
    }
    if spec.meta.completions {
        let _ = writeln!(
            out,
            "        '--{}[Generate completions]:shell:(bash zsh fish)'",
            spec.meta.meta_flag("completions")
        );
    }
    emit_zsh_field_specs(&mut out, spec.fields);
    out.push_str("    )\n");

    if !spec.subcommands.is_empty() {
        out.push_str("    commands=(\n");
        for sub in spec.subcommands {
            let desc = sanitize_shell_desc(sub.about);
            let _ = writeln!(out, "        '{}:{desc}'", sub.name);
        }
        out.push_str("    )\n");
        out.push_str("    _arguments -s $opts '1:command:->cmd' '*::arg:->args'\n");
        out.push_str("    case \"$state\" in\n");
        out.push_str("        cmd) _describe 'command' commands ;;\n");
        out.push_str("        args)\n");
        out.push_str("            case \"$words[1]\" in\n");
        for sub in spec.subcommands {
            let _ = writeln!(out, "                {})", sub.name);
            out.push_str("                    local -a sub_opts\n");
            out.push_str("                    sub_opts=(\n");
            emit_zsh_field_specs(&mut out, sub.fields);
            out.push_str("                    )\n");
            out.push_str("                    _arguments -s $opts $sub_opts\n");
            out.push_str("                    ;;\n");
        }
        out.push_str("            esac\n");
        out.push_str("            ;;\n");
        out.push_str("    esac\n");
    } else {
        out.push_str("    _arguments -s $opts\n");
    }
    out.push_str("}\n");
    let _ = writeln!(out, "{fn_name} \"$@\"");
    out
}

#[cfg(feature = "completions")]
fn emit_zsh_field_specs(out: &mut String, fields: &[FieldSpec]) {
    for f in fields {
        if f.positional || f.hidden || !f.source.exposes_on_cli() {
            continue;
        }
        let desc = sanitize_shell_desc(f.doc);
        let suffix = match unwrap_secret(&f.type_spec) {
            TypeSpec::Bool => String::new(),
            TypeSpec::Enum(variants) => {
                let vals: Vec<&str> = variants.iter().map(|v| v.name).collect();
                format!(":{}:({})", f.name, vals.join(" "))
            }
            TypeSpec::Path => format!(":{}:_files", f.name),
            _ if f.countable => String::new(),
            other => format!(":{}: ", other.label()),
        };
        let _ = writeln!(out, "        '--{}[{desc}]{suffix}'", f.long);
        if f.type_spec.is_bool() {
            let _ = writeln!(out, "        '--no-{}[Disable {}]'", f.long, f.long);
        }
        if let Some(ch) = f.short {
            let _ = writeln!(out, "        '-{ch}[{desc}]{suffix}'");
        }
    }
}

#[cfg(feature = "completions")]
fn render_fish_completions(spec: &CommandSpec) -> String {
    let name = spec.name;
    let mut out = String::new();
    let _ = writeln!(out, "# Fish completions for {name}");
    let _ = writeln!(out, "complete -c {name} -s h -l help -d 'Print help'");
    if spec.version.is_some() {
        let short = if spec.meta.short_version { "-s V " } else { "" };
        let _ = writeln!(
            out,
            "complete -c {name} {short}-l version -d 'Print version'"
        );
    }
    if let Some(cfg) = spec.meta.config_flag {
        let short = if spec.meta.short_config { "-s c " } else { "" };
        let _ = writeln!(
            out,
            "complete -c {name} {short}-l {cfg} -r -F -d 'Load config file'"
        );
    }
    let _ = writeln!(
        out,
        "complete -c {name} -l {} -d 'Disable config discovery'",
        spec.meta.meta_flag("no-config")
    );
    let _ = writeln!(
        out,
        "complete -c {name} -l {} -r -d 'Remove inherited key'",
        spec.meta.meta_flag("unset")
    );
    if spec.meta.interactive {
        let _ = writeln!(
            out,
            "complete -c {name} -l {} -d 'Prompt interactively'",
            spec.meta.meta_flag("interactive")
        );
        let _ = writeln!(
            out,
            "complete -c {name} -l {} -d 'Disable interactive prompting'",
            spec.meta.meta_flag("no-interactive")
        );
    }
    if spec.meta.print_config {
        let _ = writeln!(
            out,
            "complete -c {name} -l {} -a 'toml json' -d 'Print effective config'",
            spec.meta.meta_flag("print-config")
        );
        let _ = writeln!(
            out,
            "complete -c {name} -l {} -a 'toml json' -d 'Print default config'",
            spec.meta.meta_flag("print-default-config")
        );
    }
    if spec.meta.completions {
        let _ = writeln!(
            out,
            "complete -c {name} -l {} -x -a 'bash zsh fish' -d 'Generate shell completions'",
            spec.meta.meta_flag("completions")
        );
    }

    emit_fish_fields(&mut out, name, None, spec.fields);
    if !spec.subcommands.is_empty() {
        let all_subs: Vec<&str> = spec.subcommands.iter().map(|s| s.name).collect();
        let no_sub = format!("not __fish_seen_subcommand_from {}", all_subs.join(" "));
        for sub in spec.subcommands {
            let desc = sanitize_shell_desc(sub.about);
            let _ = writeln!(
                out,
                "complete -c {name} -n '{no_sub}' -f -a '{}' -d '{desc}'",
                sub.name
            );
            let cond = format!("__fish_seen_subcommand_from {}", sub.name);
            emit_fish_fields(&mut out, name, Some(&cond), sub.fields);
        }
    }
    out
}

#[cfg(feature = "completions")]
fn emit_fish_fields(out: &mut String, cmd: &str, cond: Option<&str>, fields: &[FieldSpec]) {
    let cond_arg = match cond {
        Some(c) => format!(" -n '{c}'"),
        None => String::new(),
    };
    for f in fields {
        if f.positional || f.hidden || !f.source.exposes_on_cli() {
            continue;
        }
        let desc = sanitize_shell_desc(f.doc);
        let short = match f.short {
            Some(ch) => format!(" -s {ch}"),
            None => String::new(),
        };
        let extra = match unwrap_secret(&f.type_spec) {
            TypeSpec::Bool => String::new(),
            TypeSpec::Enum(variants) => {
                let vals: Vec<&str> = variants.iter().map(|v| v.name).collect();
                format!(" -x -a '{}'", vals.join(" "))
            }
            TypeSpec::Path => " -r -F".to_owned(),
            _ if f.countable => String::new(),
            _ => " -r".to_owned(),
        };
        let _ = writeln!(
            out,
            "complete -c {cmd}{cond_arg}{short} -l {}{extra} -d '{desc}'",
            f.long
        );
        if f.type_spec.is_bool() {
            let _ = writeln!(
                out,
                "complete -c {cmd}{cond_arg} -l no-{} -d 'Disable {}'",
                f.long, f.long
            );
        }
    }
}

#[cfg(feature = "completions")]
fn sanitize_shell_desc(doc: &str) -> String {
    doc.lines()
        .next()
        .unwrap_or("")
        .replace('\'', "")
        .replace(['[', ']', ':'], " ")
        .trim()
        .to_owned()
}
