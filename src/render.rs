//! Built-in meta-action renderers: `--help`, `--version`, `--print-config`,
//! `--print-default-config`, and `--completions`.
//!
//! All meta-actions are enabled by default on `#[derive(Clic)]` commands,
//! honor `#[clic(meta(...))]` prefixing, individual renames, and opt-outs,
//! and exit with code `0` ([`crate::exit::OK`]).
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
    CommandSpec, Constraint, EnvBinding, FieldSpec, OverrideSyntax, SubcommandSpec, TypeSpec,
};
use crate::tree::{Entry, Node, Scalar, SourceKind, Table, format_path};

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

    let env_prefix = spec.env_prefix.resolve(spec.name);
    let scope_env_prefix = build_scope_env_prefix(env_prefix.as_deref(), &active);

    // Collect options early so Usage can show `[KEY=VALUE]...` in bare mode.
    let mut visible_opts: Vec<HelpOptionRow<'_>> = Vec::new();
    collect_help_options(
        fields,
        "",
        scope_env_prefix.as_deref(),
        spec.overrides,
        &mut visible_opts,
    );
    let mut globals: Vec<HelpOptionRow<'_>> = Vec::new();
    if !active.is_empty() {
        let root_env_prefix = build_scope_env_prefix(env_prefix.as_deref(), &[]);
        collect_help_options(
            spec.fields,
            "",
            root_env_prefix.as_deref(),
            spec.overrides,
            &mut globals,
        );
        for depth in 0..active.len().saturating_sub(1) {
            let pfx = build_scope_env_prefix(env_prefix.as_deref(), &active[..=depth]);
            collect_help_options(
                active[depth].fields,
                "",
                pfx.as_deref(),
                spec.overrides,
                &mut globals,
            );
        }
    }

    // Usage
    out.push_str("\nUsage: ");
    out.push_str(&cmd_display);
    out.push_str(" [OPTIONS]");
    if spec.overrides == OverrideSyntax::Bare && (!visible_opts.is_empty() || !globals.is_empty()) {
        out.push_str(" [KEY=VALUE]...");
    }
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

    // Arguments (positionals)
    let positionals: Vec<&FieldSpec> = fields
        .iter()
        .filter(|f| f.positional && !f.hidden && f.source.exposes_on_cli())
        .collect();
    if !positionals.is_empty() {
        out.push_str("\nArguments:\n");
        for field in positionals {
            let upper = field.name.to_ascii_uppercase();
            let label = match (field.required, field.variadic) {
                (true, true) => format!("<{upper}>..."),
                (true, false) => format!("<{upper}>"),
                (false, true) => format!("[{upper}]..."),
                (false, false) => format!("[{upper}]"),
            };
            render_field_help_line(
                &mut out,
                &label,
                "",
                field,
                scope_env_prefix.as_deref(),
                spec.overrides,
            );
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

    // Active scope options (expanding nested structs into dotted leaves)
    if !visible_opts.is_empty() {
        if spec.overrides == OverrideSyntax::Bare {
            out.push_str("\nOptions (key=value):\n");
        } else {
            out.push_str("\nOptions:\n");
        }
        for row in visible_opts {
            render_field_help_line(
                &mut out,
                &row.label,
                &row.long_prefix,
                row.field,
                row.env_prefix.as_deref(),
                spec.overrides,
            );
        }
    }

    // Global / inherited options when viewing a subcommand's help
    if !globals.is_empty() {
        if spec.overrides == OverrideSyntax::Bare {
            out.push_str("\nGlobal options (key=value):\n");
        } else {
            out.push_str("\nGlobal options:\n");
        }
        for row in globals {
            render_field_help_line(
                &mut out,
                &row.label,
                &row.long_prefix,
                row.field,
                row.env_prefix.as_deref(),
                spec.overrides,
            );
        }
    }

    // Built-in options
    out.push_str("\nBuilt-in options:\n");
    render_builtin_help(&mut out, spec);

    out
}

struct HelpOptionRow<'a> {
    label: String,
    long_prefix: String,
    field: &'a FieldSpec,
    env_prefix: Option<String>,
}

fn collect_help_options<'a>(
    fields: &'a [FieldSpec],
    long_prefix: &str,
    env_prefix: Option<&str>,
    overrides: OverrideSyntax,
    out: &mut Vec<HelpOptionRow<'a>>,
) {
    for field in fields {
        if field.positional || field.hidden || !field.source.exposes_on_cli() {
            continue;
        }
        if let TypeSpec::Struct(nested) = field.type_spec.unwrap_wrappers()
            && !nested.is_empty()
            && !(field.secret || field.type_spec.is_secret())
        {
            let next_long = format!("{long_prefix}{}.", field.long);
            let next_env = env_prefix.map(|p| format!("{p}{}__", field.name.to_ascii_uppercase()));
            collect_help_options(nested, &next_long, next_env.as_deref(), overrides, out);
            continue;
        }
        let label = if field.advertises_on_cli() {
            format_option_label(field, long_prefix, overrides)
        } else {
            format!("    {long_prefix}{} <secret>", field.name)
        };
        out.push(HelpOptionRow {
            label,
            long_prefix: long_prefix.to_owned(),
            field,
            env_prefix: env_prefix.map(str::to_owned),
        });
    }
}

fn format_option_label(field: &FieldSpec, long_prefix: &str, overrides: OverrideSyntax) -> String {
    if !overrides.accepts_flags() {
        let ty = field_value_placeholder(&field.type_spec);
        return format!("    {long_prefix}{}=<{ty}>", field.long);
    }
    let mut s = String::new();
    if long_prefix.is_empty()
        && let Some(ch) = field.short
    {
        let _ = write!(s, "-{ch}, ");
    } else {
        s.push_str("    ");
    }
    let _ = write!(s, "--{long_prefix}{}", field.long);
    if !field.countable && !field.type_spec.is_bool() {
        let ty = field_value_placeholder(&field.type_spec);
        let _ = write!(s, " <{ty}>");
    }
    s
}

fn field_value_placeholder(ty: &TypeSpec) -> &'static str {
    match ty {
        TypeSpec::Optional(inner) | TypeSpec::Secret(inner) | TypeSpec::List(inner) => {
            field_value_placeholder(inner)
        }
        other => other.label(),
    }
}

fn render_field_help_line(
    out: &mut String,
    label: &str,
    long_prefix: &str,
    field: &FieldSpec,
    scope_env_prefix: Option<&str>,
    overrides: OverrideSyntax,
) {
    let mut meta_tags = Vec::new();
    let is_secret = field.secret || field.type_spec.is_secret();
    if let Some(def) = field.default_display {
        if is_secret {
            meta_tags.push("default: <redacted>".to_owned());
        } else {
            let shown = format_default_display(def, &field.type_spec);
            meta_tags.push(format!("default: {shown}"));
        }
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
    if !field.advertises_on_cli() && is_secret {
        meta_tags.push("config/env/prompt only".to_owned());
    }
    if !field.positional && field.advertises_on_cli() {
        if overrides.accepts_flags()
            && field.type_spec.is_bool()
            && !field.countable
            && long_prefix.is_empty()
        {
            meta_tags.push(format!("--no-{}", field.long));
        }
        if field.type_spec.is_list() {
            meta_tags.push("repeatable".to_owned());
        }
    }
    if let TypeSpec::Enum(variants) = field.type_spec.unwrap_wrappers() {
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
    let help_flag = if meta.short_help {
        format!("-h, --{}", meta.help)
    } else {
        format!("    --{}", meta.help)
    };
    rows.push((help_flag, "Print help".into()));
    if spec.version.is_some() {
        let flag = if meta.short_version {
            format!("-V, --{}", meta.version)
        } else {
            format!("    --{}", meta.version)
        };
        rows.push((flag, "Print version".into()));
    }
    if let Some(cfg) = meta.config {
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
    if spec.discover.any()
        && let Some(no_cfg) = meta.no_config
    {
        rows.push((
            format!("    --{no_cfg}"),
            "Disable auto-discovered configuration files".into(),
        ));
    }
    if let Some(unset) = meta.unset {
        rows.push((
            format!("    --{unset} <path>"),
            "Remove an inherited configuration key".into(),
        ));
    }
    if let Some(int) = meta.interactive {
        rows.push((
            format!("    --{int}"),
            "Prompt interactively for missing values on a terminal".into(),
        ));
    }
    if let Some(no_int) = meta.no_interactive {
        rows.push((
            format!("    --{no_int}"),
            "Disable interactive prompting".into(),
        ));
    }
    if let Some(pc) = meta.print_config {
        rows.push((
            format!("    --{pc} [toml|json]"),
            "Print effective configuration with provenance".into(),
        ));
    }
    if let Some(pdc) = meta.print_default_config {
        rows.push((
            format!("    --{pdc} [toml|json]"),
            "Print generated default configuration template".into(),
        ));
    }
    if let Some(comp) = meta.completions {
        rows.push((
            format!("    --{comp} <bash|zsh|fish>"),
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
                    let display = sanitize_comment_line(&path.display().to_string());
                    let _ = writeln!(out, "#   - {display}");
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
            let val = if field.secret || field.type_spec.is_secret() {
                RenderedValue::String("<redacted>".into())
            } else {
                try_parse_default_value(def, &field.type_spec)
                    .unwrap_or_else(|| RenderedValue::String(def.to_owned()))
            };
            items.push((
                field.name.to_owned(),
                RenderedEntry {
                    node: RenderedNode::Value(val),
                    provenance: "default".into(),
                },
            ));
        } else if !field.type_spec.is_optional()
            && !field.required
            && let TypeSpec::Struct(nested) = field.type_spec.unwrap_wrappers()
        {
            // All-defaulted omitted nested struct: expand its schema defaults.
            let empty = Table::new();
            let children = build_scope_view(nested, &[], &[], &empty);
            if !children.is_empty() {
                items.push((
                    field.name.to_owned(),
                    RenderedEntry {
                        node: RenderedNode::Table(children),
                        provenance: "default".into(),
                    },
                ));
            }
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
                Node::Table(t) => (t, entry.from.provenance(entry.at, false)),
                _ => (&empty, entry.from.provenance(entry.at, false)),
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
    let prov_secret = secret || ty.is_some_and(TypeSpec::contains_secret);
    let prov = entry.from.provenance(entry.at, prov_secret);
    if secret {
        return RenderedEntry {
            node: RenderedNode::Value(RenderedValue::String("<redacted>".into())),
            provenance: prov,
        };
    }

    let inner_ty = ty.map(TypeSpec::unwrap_wrappers);
    let node = match &entry.node {
        Node::Table(map) => {
            let children = match inner_ty {
                Some(TypeSpec::Struct(fields)) => build_scope_view(fields, &[], &[], map),
                Some(TypeSpec::Map(val_ty)) => map
                    .iter()
                    .map(|(k, v)| (k.clone(), render_entry_with_schema(v, Some(val_ty), false)))
                    .collect(),
                Some(TypeSpec::Enum(variants)) => map
                    .iter()
                    .map(|(k, v)| {
                        let payload_ty = variants
                            .iter()
                            .find(|var| var.name == k)
                            .and_then(|var| var.payload);
                        (k.clone(), render_entry_with_schema(v, payload_ty, false))
                    })
                    .collect(),
                _ => map
                    .iter()
                    .map(|(k, v)| (k.clone(), render_entry_with_schema(v, None, false)))
                    .collect(),
            };
            RenderedNode::Table(children)
        }
        Node::List(list) => {
            let values = match inner_ty {
                Some(TypeSpec::List(elem)) => list
                    .iter()
                    .map(|item| entry_to_rendered_value(item, Some(*elem)))
                    .collect(),
                Some(TypeSpec::Tuple(elems)) => list
                    .iter()
                    .enumerate()
                    .map(|(i, item)| entry_to_rendered_value(item, elems.get(i)))
                    .collect(),
                _ => list
                    .iter()
                    .map(|item| entry_to_rendered_value(item, None))
                    .collect(),
            };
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
        Node::Typed { value, .. } => match ty.map(TypeSpec::unwrap_wrappers) {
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
        Node::List(items) => match ty.map(TypeSpec::unwrap_wrappers) {
            Some(TypeSpec::List(elem)) => RenderedValue::List(
                items
                    .iter()
                    .map(|i| entry_to_rendered_value(i, Some(*elem)))
                    .collect(),
            ),
            Some(TypeSpec::Tuple(elems)) => RenderedValue::List(
                items
                    .iter()
                    .enumerate()
                    .map(|(idx, i)| entry_to_rendered_value(i, elems.get(idx)))
                    .collect(),
            ),
            _ => RenderedValue::List(
                items
                    .iter()
                    .map(|i| entry_to_rendered_value(i, None))
                    .collect(),
            ),
        },
        Node::Table(_) => {
            if ty.is_some_and(TypeSpec::contains_secret) {
                RenderedValue::String("<redacted>".into())
            } else {
                RenderedValue::String("{...}".into())
            }
        }
    }
}

fn try_parse_default_value(display: &str, ty: &TypeSpec) -> Option<RenderedValue> {
    match ty.unwrap_wrappers() {
        TypeSpec::Bool => display.parse::<bool>().ok().map(RenderedValue::Bool),
        TypeSpec::Integer(_) if display == "default" => Some(RenderedValue::Int(0)),
        TypeSpec::Integer(_) => {
            let cleaned = strip_numeric_literal_decorations(display);
            cleaned
                .parse::<i128>()
                .map(RenderedValue::Int)
                .or_else(|_| cleaned.parse::<u128>().map(RenderedValue::Uint))
                .ok()
        }
        TypeSpec::Float(_) if display == "default" => Some(RenderedValue::Float(0.0)),
        TypeSpec::Float(_) => {
            let cleaned = strip_numeric_literal_decorations(display);
            cleaned
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())
                .map(RenderedValue::Float)
        }
        TypeSpec::List(_) if display == "default" => Some(RenderedValue::List(Vec::new())),
        TypeSpec::Map(_) if display == "default" => Some(RenderedValue::EmptyTable),
        TypeSpec::String | TypeSpec::Path | TypeSpec::Written if display == "default" => {
            Some(RenderedValue::String(String::new()))
        }
        TypeSpec::String | TypeSpec::Path | TypeSpec::Written => {
            Some(RenderedValue::String(display.to_owned()))
        }
        TypeSpec::Char => {
            let trimmed = display
                .strip_prefix('\'')
                .and_then(|s| s.strip_suffix('\''))
                .unwrap_or(display);
            (trimmed.chars().count() == 1).then(|| RenderedValue::String(trimmed.to_owned()))
        }
        TypeSpec::Enum(variants) => {
            let norm = normalize_enum_default(display, variants);
            variants
                .iter()
                .any(|v| v.name == norm && v.payload.is_none())
                .then_some(RenderedValue::String(norm))
        }
        _ => None,
    }
}

fn strip_numeric_literal_decorations(raw: &str) -> String {
    let trimmed = raw.trim();
    let without_suffix = [
        "usize", "isize", "u128", "i128", "u64", "i64", "u32", "i32", "u16", "i16", "u8", "i8",
        "f64", "f32",
    ]
    .iter()
    .find_map(|sfx| trimmed.strip_suffix(sfx))
    .unwrap_or(trimmed);
    without_suffix.replace('_', "")
}

pub(crate) fn format_default_display(display: &str, ty: &TypeSpec) -> String {
    match ty.unwrap_wrappers() {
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

fn sanitize_comment_line(raw: &str) -> String {
    if !raw.contains(['\n', '\r']) {
        return raw.to_owned();
    }
    raw.chars()
        .map(|ch| if ch == '\n' || ch == '\r' { ' ' } else { ch })
        .collect()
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
                let _ = writeln!(out, "{k} = {v}  # {}", entry.provenance);
            }
            RenderedNode::Value(val) => {
                let k = format_toml_key(key);
                let v = format_toml_value(val);
                let _ = writeln!(out, "{k} = {v}  # {}", entry.provenance);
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
    emit_default_toml_scope_inner(out, path, fields, subcommands, env_prefix, false);
}

fn emit_default_toml_scope_inner(
    out: &mut String,
    path: &[String],
    fields: &[FieldSpec],
    subcommands: &[SubcommandSpec],
    env_prefix: Option<&str>,
    commented_out: bool,
) {
    let mut nested_structs: Vec<(&FieldSpec, &[FieldSpec], bool)> = Vec::new();
    let comment_pfx = if commented_out { "# " } else { "" };

    for field in fields {
        if !field.source.allows(SourceKind::File) {
            continue;
        }
        if let TypeSpec::Struct(inner) = field.type_spec.unwrap_wrappers() {
            nested_structs.push((field, inner, commented_out || field.type_spec.is_optional()));
            continue;
        }
        if !field.doc.is_empty() {
            for line in field.doc.lines() {
                let _ = writeln!(out, "# {}", sanitize_comment_line(line));
            }
        }
        let k = format_toml_key(field.name);
        let env_hint = default_env_hint(field, env_prefix);
        let is_secret = field.secret || field.type_spec.is_secret();
        if let Some(def) = field.default_display {
            if is_secret {
                let rendered = format_toml_value(&RenderedValue::String("<redacted>".into()));
                match env_hint {
                    Some(env) => {
                        let _ = writeln!(out, "{comment_pfx}{k} = {rendered}  # env: {env}");
                    }
                    None => {
                        let _ = writeln!(out, "{comment_pfx}{k} = {rendered}");
                    }
                }
            } else if let Some(val) = try_parse_default_value(def, &field.type_spec) {
                let rendered = format_toml_value(&val);
                match env_hint {
                    Some(env) => {
                        let _ = writeln!(out, "{comment_pfx}{k} = {rendered}  # env: {env}");
                    }
                    None => {
                        let _ = writeln!(out, "{comment_pfx}{k} = {rendered}");
                    }
                }
            } else {
                let ty = field.type_spec.label();
                let clean_def = sanitize_comment_line(def);
                match env_hint {
                    Some(env) => {
                        let _ = writeln!(out, "# {k} = <{ty}>  # default: {clean_def}, env: {env}");
                    }
                    None => {
                        let _ = writeln!(out, "# {k} = <{ty}>  # default: {clean_def}");
                    }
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

    for (field, inner, child_commented) in nested_structs {
        let mut next = path.to_vec();
        next.push(field.name.to_owned());
        out.push('\n');
        if !field.doc.is_empty() {
            for line in field.doc.lines() {
                let _ = writeln!(out, "# {}", sanitize_comment_line(line));
            }
        }
        let hdr_pfx = if child_commented { "# " } else { "" };
        let _ = writeln!(
            out,
            "{hdr_pfx}[{}]",
            format_path(next.iter().map(String::as_str))
        );
        let next_env = env_prefix.map(|p| format!("{p}{}__", field.name.to_ascii_uppercase()));
        emit_default_toml_scope_inner(out, &next, inner, &[], next_env.as_deref(), child_commented);
    }

    for sub in subcommands {
        let mut next = path.to_vec();
        next.push(sub.config_key.to_owned());
        out.push('\n');
        if !sub.about.is_empty() {
            for line in sub.about.lines() {
                let _ = writeln!(out, "# {}", sanitize_comment_line(line));
            }
        }
        let _ = writeln!(out, "[{}]", format_path(next.iter().map(String::as_str)));
        let next_env = env_prefix.map(|p| format!("{p}{}__", sub.config_key.to_ascii_uppercase()));
        emit_default_toml_scope_inner(
            out,
            &next,
            sub.fields,
            sub.subcommands,
            next_env.as_deref(),
            commented_out,
        );
    }
}

fn build_default_json_scope(
    fields: &[FieldSpec],
    subcommands: &[SubcommandSpec],
) -> Vec<(String, RenderedEntry)> {
    let mut items = Vec::new();
    for field in fields {
        if !field.source.allows(SourceKind::File) {
            continue;
        }
        if let TypeSpec::Struct(inner) = field.type_spec.unwrap_wrappers() {
            if field.type_spec.is_optional() {
                continue;
            }
            let children = build_default_json_scope(inner, &[]);
            items.push((
                field.name.to_owned(),
                RenderedEntry {
                    node: RenderedNode::Table(children),
                    provenance: "default".into(),
                },
            ));
        } else if let Some(def) = field.default_display {
            let val = if field.secret || field.type_spec.is_secret() {
                Some(RenderedValue::String("<redacted>".into()))
            } else {
                try_parse_default_value(def, &field.type_spec)
            };
            if let Some(val) = val {
                items.push((
                    field.name.to_owned(),
                    RenderedEntry {
                        node: RenderedNode::Value(val),
                        provenance: "default".into(),
                    },
                ));
            }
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
            if v.is_nan() {
                "nan".to_owned()
            } else if v.is_infinite() {
                if v.is_sign_negative() {
                    "-inf".to_owned()
                } else {
                    "inf".to_owned()
                }
            } else {
                let s = v.to_string();
                if !s.contains('.') && !s.contains('e') && !s.contains('E') {
                    format!("{s}.0")
                } else {
                    s
                }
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

// ---------------------------------------------------------------------------
// Shell completion generators (`completions` feature)
// ---------------------------------------------------------------------------

#[cfg(feature = "completions")]
fn shell_word(word: &str) -> String {
    if !word.is_empty()
        && word
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'/'))
    {
        word.to_owned()
    } else {
        format!("'{}'", word.replace('\'', "'\\''"))
    }
}

#[cfg(feature = "completions")]
fn sanitize_shell_ident(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    out
}

#[cfg(feature = "completions")]
fn collect_bare_keys(fields: &[FieldSpec], prefix: &str, out: &mut Vec<(String, &'static str)>) {
    for f in fields {
        if f.positional || !f.advertises_on_cli() {
            continue;
        }
        if let TypeSpec::Struct(nested) = f.type_spec.unwrap_wrappers()
            && !nested.is_empty()
            && !(f.secret || f.type_spec.is_secret())
        {
            let next = format!("{prefix}{}.", f.long);
            collect_bare_keys(nested, &next, out);
            continue;
        }
        out.push((format!("{prefix}{}=", f.long), f.doc));
    }
}

#[cfg(feature = "completions")]
fn collect_scope_flags(
    fields: &[FieldSpec],
    overrides: OverrideSyntax,
    meta: Option<&MetaConfig>,
    has_version: bool,
    has_discover: bool,
) -> Vec<String> {
    let mut flags = Vec::new();
    if let Some(m) = meta {
        for long in m.active_long_flags(has_version, has_discover) {
            flags.push(format!("--{long}"));
        }
        for short in m.active_short_flags(has_version) {
            flags.push(format!("-{short}"));
        }
    }
    if overrides.accepts_flags() {
        for f in fields {
            if f.positional || !f.advertises_on_cli() {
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
    } else {
        let mut bare = Vec::new();
        collect_bare_keys(fields, "", &mut bare);
        for (key_eq, _) in bare {
            flags.push(key_eq);
        }
    }
    flags
}

#[cfg(feature = "completions")]
fn render_bash_completions(spec: &CommandSpec) -> String {
    let name = spec.name;
    let fn_name = format!("_{}_completions", sanitize_shell_ident(name));
    let root_flags = collect_scope_flags(
        spec.fields,
        spec.overrides,
        Some(&spec.meta),
        spec.version.is_some(),
        spec.discover.any(),
    );

    let mut out = String::new();
    let _ = writeln!(out, "{fn_name}() {{");
    out.push_str("    local cur prev cmd_path\n");
    out.push_str("    cur=\"${COMP_WORDS[COMP_CWORD]}\"\n");
    out.push_str("    prev=\"${COMP_WORDS[COMP_CWORD-1]}\"\n");
    out.push_str("    cmd_path=\"\"\n");
    if !spec.subcommands.is_empty() {
        out.push_str("    for ((i=1; i<COMP_CWORD; i++)); do\n");
        out.push_str("        case \"$cmd_path:${COMP_WORDS[i]}\" in\n");
        emit_bash_subcommand_transitions(&mut out, "", spec.subcommands);
        out.push_str("        esac\n");
        out.push_str("    done\n\n");
    }

    // Value completions for built-ins, root options, and per-subcommand options.
    out.push_str("    case \"$cmd_path:$prev\" in\n");
    if let Some(cfg) = spec.meta.config {
        let pat = if spec.meta.short_config {
            format!("*:-c|*:--{cfg}")
        } else {
            format!("*:--{cfg}")
        };
        let _ = writeln!(
            out,
            "        {pat}) COMPREPLY=( $(compgen -f -- \"$cur\") ); return 0 ;;"
        );
    }
    if let Some(comp) = spec.meta.completions {
        let _ = writeln!(
            out,
            "        *:--{comp}) COMPREPLY=( $(compgen -W \"bash zsh fish\" -- \"$cur\") ); return 0 ;;"
        );
    }
    if spec.overrides.accepts_flags() {
        emit_bash_value_cases(&mut out, "*", spec.fields);
        emit_bash_subcommand_value_cases(&mut out, "", spec.subcommands);
    }
    out.push_str("    esac\n\n");

    out.push_str("    case \"$cmd_path\" in\n");
    emit_bash_scope_cases(&mut out, "", &root_flags, spec.overrides, spec.subcommands);
    let mut top_words = root_flags;
    for sub in spec.subcommands {
        top_words.push(sub.name.to_owned());
    }
    let _ = writeln!(
        out,
        "        *) COMPREPLY=( $(compgen -W \"{}\" -- \"$cur\") ) ;;",
        top_words.join(" ")
    );
    out.push_str("    esac\n");
    out.push_str("}\n");
    let _ = writeln!(out, "complete -F {fn_name} {}", shell_word(name));
    out
}

#[cfg(feature = "completions")]
fn emit_bash_subcommand_transitions(out: &mut String, prefix: &str, subs: &[SubcommandSpec]) {
    for sub in subs {
        let next = if prefix.is_empty() {
            sub.name.to_owned()
        } else {
            format!("{prefix}:{}", sub.name)
        };
        let _ = writeln!(
            out,
            "            \"{prefix}:{}\") cmd_path=\"{next}\" ;;",
            sub.name
        );
        emit_bash_subcommand_transitions(out, &next, sub.subcommands);
    }
}

#[cfg(feature = "completions")]
fn emit_bash_subcommand_value_cases(out: &mut String, prefix: &str, subs: &[SubcommandSpec]) {
    for sub in subs {
        let next = if prefix.is_empty() {
            sub.name.to_owned()
        } else {
            format!("{prefix}:{}", sub.name)
        };
        let scope_pat = if sub.subcommands.is_empty() {
            next.clone()
        } else {
            format!("{next}|{next}:*")
        };
        emit_bash_value_cases(out, &scope_pat, sub.fields);
        emit_bash_subcommand_value_cases(out, &next, sub.subcommands);
    }
}

#[cfg(feature = "completions")]
fn emit_bash_scope_cases(
    out: &mut String,
    prefix: &str,
    inherited_flags: &[String],
    overrides: OverrideSyntax,
    subs: &[SubcommandSpec],
) {
    for sub in subs {
        let next = if prefix.is_empty() {
            sub.name.to_owned()
        } else {
            format!("{prefix}:{}", sub.name)
        };
        let mut combined = collect_scope_flags(sub.fields, overrides, None, false, false);
        combined.extend(inherited_flags.iter().cloned());
        let mut words = combined.clone();
        for child in sub.subcommands {
            words.push(child.name.to_owned());
        }
        let _ = writeln!(
            out,
            "        \"{next}\") COMPREPLY=( $(compgen -W \"{}\" -- \"$cur\") ) ;;",
            words.join(" ")
        );
        emit_bash_scope_cases(out, &next, &combined, overrides, sub.subcommands);
    }
}

#[cfg(feature = "completions")]
fn emit_bash_value_cases(out: &mut String, scope_pat: &str, fields: &[FieldSpec]) {
    for f in fields {
        if f.positional || !f.advertises_on_cli() {
            continue;
        }
        let pats: Vec<String> = scope_pat
            .split('|')
            .flat_map(|sp| match f.short {
                Some(ch) => vec![format!("{sp}:-{ch}"), format!("{sp}:--{}", f.long)],
                None => vec![format!("{sp}:--{}", f.long)],
            })
            .collect();
        let pat = pats.join("|");
        match f.type_spec.unwrap_wrappers() {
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
    let fn_name = format!("_{}", sanitize_shell_ident(name));
    let mut out = String::new();
    let _ = writeln!(out, "#compdef {name}\n");
    let _ = writeln!(out, "{fn_name}() {{");
    out.push_str("    local -a opts commands\n");
    out.push_str("    opts=(\n");
    if spec.meta.short_help {
        let _ = writeln!(
            out,
            "        '(-h --{h})'{{-h,--{h}}}'[Print help]'",
            h = spec.meta.help
        );
    } else {
        let _ = writeln!(out, "        '--{}[Print help]'", spec.meta.help);
    }
    if spec.version.is_some() {
        if spec.meta.short_version {
            let _ = writeln!(
                out,
                "        '(-V --{v})'{{-V,--{v}}}'[Print version]'",
                v = spec.meta.version
            );
        } else {
            let _ = writeln!(out, "        '--{}[Print version]'", spec.meta.version);
        }
    }
    if let Some(cfg) = spec.meta.config {
        let _ = writeln!(out, "        '--{cfg}[Config file]:file:_files'");
        if spec.meta.short_config {
            let _ = writeln!(out, "        '-c[Config file]:file:_files'");
        }
    }
    if spec.discover.any()
        && let Some(no_cfg) = spec.meta.no_config
    {
        let _ = writeln!(out, "        '--{no_cfg}[Disable config discovery]'");
    }
    if let Some(unset) = spec.meta.unset {
        let _ = writeln!(out, "        '--{unset}[Remove inherited key]:path:'");
    }
    if let Some(int) = spec.meta.interactive {
        let _ = writeln!(out, "        '--{int}[Prompt interactively]'");
    }
    if let Some(no_int) = spec.meta.no_interactive {
        let _ = writeln!(out, "        '--{no_int}[Disable interactive prompting]'");
    }
    if let Some(pc) = spec.meta.print_config {
        let _ = writeln!(
            out,
            "        '--{pc}[Print effective config]:format:(toml json)'"
        );
    }
    if let Some(pdc) = spec.meta.print_default_config {
        let _ = writeln!(
            out,
            "        '--{pdc}[Print default config]:format:(toml json)'"
        );
    }
    if let Some(comp) = spec.meta.completions {
        let _ = writeln!(
            out,
            "        '--{comp}[Generate completions]:shell:(bash zsh fish)'"
        );
    }
    if spec.overrides.accepts_flags() {
        emit_zsh_field_specs(&mut out, spec.fields);
    }
    out.push_str("    )\n");

    emit_zsh_subcommand_dispatch(&mut out, &fn_name, spec.subcommands, "    ", "$opts");
    out.push_str("}\n");

    // Emit recursive helper functions for nested subcommands.
    emit_zsh_subcommand_helpers(&mut out, &fn_name, spec.overrides, spec.subcommands);

    let _ = writeln!(out, "{fn_name} \"$@\"");
    out
}

#[cfg(feature = "completions")]
fn emit_zsh_subcommand_dispatch(
    out: &mut String,
    fn_prefix: &str,
    subcommands: &[SubcommandSpec],
    indent: &str,
    opts_expr: &str,
) {
    if subcommands.is_empty() {
        let _ = writeln!(out, "{indent}_arguments -s {opts_expr}");
        return;
    }
    let _ = writeln!(out, "{indent}commands=(");
    for sub in subcommands {
        let desc = sanitize_shell_desc(sub.about);
        let _ = writeln!(out, "{indent}    '{}:{desc}'", sub.name);
    }
    let _ = writeln!(out, "{indent})");
    let _ = writeln!(
        out,
        "{indent}_arguments -s {opts_expr} '1:command:->cmd' '*::arg:->args'"
    );
    let _ = writeln!(out, "{indent}case \"$state\" in");
    let _ = writeln!(out, "{indent}    cmd) _describe 'command' commands ;;");
    let _ = writeln!(out, "{indent}    args)");
    let _ = writeln!(out, "{indent}        case \"$words[1]\" in");
    for sub in subcommands {
        let child_fn = format!("{fn_prefix}_{}", sanitize_shell_ident(sub.name));
        let _ = writeln!(out, "{indent}            {}) {child_fn} ;;", sub.name);
    }
    let _ = writeln!(out, "{indent}        esac");
    let _ = writeln!(out, "{indent}        ;;");
    let _ = writeln!(out, "{indent}esac");
}

#[cfg(feature = "completions")]
fn emit_zsh_subcommand_helpers(
    out: &mut String,
    fn_prefix: &str,
    overrides: OverrideSyntax,
    subcommands: &[SubcommandSpec],
) {
    for sub in subcommands {
        let child_fn = format!("{fn_prefix}_{}", sanitize_shell_ident(sub.name));
        let _ = writeln!(out, "\n{child_fn}() {{");
        out.push_str("    local -a sub_opts commands\n");
        out.push_str("    sub_opts=(\n");
        if overrides.accepts_flags() {
            emit_zsh_field_specs(out, sub.fields);
        }
        out.push_str("    )\n");
        emit_zsh_subcommand_dispatch(out, &child_fn, sub.subcommands, "    ", "$opts $sub_opts");
        out.push_str("}\n");
        emit_zsh_subcommand_helpers(out, &child_fn, overrides, sub.subcommands);
    }
}

#[cfg(feature = "completions")]
fn emit_zsh_field_specs(out: &mut String, fields: &[FieldSpec]) {
    for f in fields {
        if f.positional || !f.advertises_on_cli() {
            continue;
        }
        let desc = sanitize_shell_desc(f.doc);
        let suffix = match f.type_spec.unwrap_wrappers() {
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
    if spec.meta.short_help {
        let _ = writeln!(
            out,
            "complete -c {name} -s h -l {} -d 'Print help'",
            spec.meta.help
        );
    } else {
        let _ = writeln!(
            out,
            "complete -c {name} -l {} -d 'Print help'",
            spec.meta.help
        );
    }
    if spec.version.is_some() {
        let short = if spec.meta.short_version { "-s V " } else { "" };
        let _ = writeln!(
            out,
            "complete -c {name} {short}-l {} -d 'Print version'",
            spec.meta.version
        );
    }
    if let Some(cfg) = spec.meta.config {
        let short = if spec.meta.short_config { "-s c " } else { "" };
        let _ = writeln!(
            out,
            "complete -c {name} {short}-l {cfg} -r -F -d 'Load config file'"
        );
    }
    if spec.discover.any()
        && let Some(no_cfg) = spec.meta.no_config
    {
        let _ = writeln!(
            out,
            "complete -c {name} -l {no_cfg} -d 'Disable config discovery'"
        );
    }
    if let Some(unset) = spec.meta.unset {
        let _ = writeln!(
            out,
            "complete -c {name} -l {unset} -r -d 'Remove inherited key'"
        );
    }
    if let Some(int) = spec.meta.interactive {
        let _ = writeln!(out, "complete -c {name} -l {int} -d 'Prompt interactively'");
    }
    if let Some(no_int) = spec.meta.no_interactive {
        let _ = writeln!(
            out,
            "complete -c {name} -l {no_int} -d 'Disable interactive prompting'"
        );
    }
    if let Some(pc) = spec.meta.print_config {
        let _ = writeln!(
            out,
            "complete -c {name} -l {pc} -a 'toml json' -d 'Print effective config'"
        );
    }
    if let Some(pdc) = spec.meta.print_default_config {
        let _ = writeln!(
            out,
            "complete -c {name} -l {pdc} -a 'toml json' -d 'Print default config'"
        );
    }
    if let Some(comp) = spec.meta.completions {
        let _ = writeln!(
            out,
            "complete -c {name} -l {comp} -x -a 'bash zsh fish' -d 'Generate shell completions'"
        );
    }

    emit_fish_fields(&mut out, name, None, spec.overrides, spec.fields);
    emit_fish_subcommands(&mut out, name, &[], spec.overrides, spec.subcommands);
    out
}

#[cfg(feature = "completions")]
fn emit_fish_subcommands(
    out: &mut String,
    cmd: &str,
    ancestors: &[&str],
    overrides: OverrideSyntax,
    subcommands: &[SubcommandSpec],
) {
    if subcommands.is_empty() {
        return;
    }
    let siblings: Vec<&str> = subcommands.iter().map(|s| s.name).collect();
    let mut parts: Vec<String> = ancestors
        .iter()
        .map(|a| format!("__fish_seen_subcommand_from {a}"))
        .collect();
    parts.push(format!(
        "not __fish_seen_subcommand_from {}",
        siblings.join(" ")
    ));
    let sub_cond = parts.join("; and ");

    for sub in subcommands {
        let desc = sanitize_fish_desc(sub.about);
        let _ = writeln!(
            out,
            "complete -c {cmd} -n '{sub_cond}' -f -a '{}' -d '{desc}'",
            sub.name
        );
        let mut next_ancestors = ancestors.to_vec();
        next_ancestors.push(sub.name);
        let field_cond: String = next_ancestors
            .iter()
            .map(|a| format!("__fish_seen_subcommand_from {a}"))
            .collect::<Vec<_>>()
            .join("; and ");
        emit_fish_fields(out, cmd, Some(&field_cond), overrides, sub.fields);
        emit_fish_subcommands(out, cmd, &next_ancestors, overrides, sub.subcommands);
    }
}

#[cfg(feature = "completions")]
fn emit_fish_fields(
    out: &mut String,
    cmd: &str,
    cond: Option<&str>,
    overrides: OverrideSyntax,
    fields: &[FieldSpec],
) {
    let cond_arg = match cond {
        Some(c) => format!(" -n '{c}'"),
        None => String::new(),
    };
    if !overrides.accepts_flags() {
        let mut bare = Vec::new();
        collect_bare_keys(fields, "", &mut bare);
        for (key_eq, doc) in bare {
            let desc = sanitize_fish_desc(doc);
            let _ = writeln!(
                out,
                "complete -c {cmd}{cond_arg} -f -a '{key_eq}' -d '{desc}'"
            );
        }
        return;
    }
    for f in fields {
        if f.positional || !f.advertises_on_cli() {
            continue;
        }
        let desc = sanitize_fish_desc(f.doc);
        let short = match f.short {
            Some(ch) => format!(" -s {ch}"),
            None => String::new(),
        };
        let extra = match f.type_spec.unwrap_wrappers() {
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

#[cfg(feature = "completions")]
fn sanitize_fish_desc(doc: &str) -> String {
    doc.lines()
        .next()
        .unwrap_or("")
        .replace('\\', "\\\\")
        .replace('\'', "\\'")
        .trim()
        .to_owned()
}
