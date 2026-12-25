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
//! let Outcome::Exit { stdout, code, .. } =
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

use crate::error::{Error, ErrorKind, Issue, format_deprecated_tag};
use crate::format::{ConfigFormat, FormatRegistry};
#[cfg(feature = "completions")]
use crate::remap::{ExpandedRemap, ExpandedSeg};
use crate::remap::{TargetCursor, expand_scope_remaps, find_exclusive_remap_hint};
#[cfg(feature = "completions")]
use crate::schema::ValueHint;
use crate::schema::{
    CommandSpec, Constraint, EnvBinding, FieldSpec, OverrideSyntax, RemapSpec, SubcommandSpec,
    TypeSpec, field_accepts_config, type_has_cli_opt_in,
};
use crate::tree::{
    Entry, Node, Origin, Scalar, SourceKind, Table, format_path, push_quoted_string,
};

/// Renders `--version` output (`<name> <version>\n`).
pub fn render_version(spec: &CommandSpec) -> String {
    match spec.version {
        Some(ver) => format!("{} {ver}\n", spec.name),
        None => format!("{}\n", spec.name),
    }
}

/// Resolved command or subcommand scope shared by `--help` and short usage
/// error hints.
struct ResolvedHelpScope {
    active: Vec<&'static SubcommandSpec>,
    cmd_display: String,
    about: &'static str,
    before_help: &'static str,
    after_help: &'static str,
    fields: &'static [FieldSpec],
    subcommands: &'static [SubcommandSpec],
    subcommand_required: bool,
    remaps: &'static [RemapSpec],
    active_name: &'static str,
    active_no_cli: bool,
    active_no_env: bool,
}

impl ResolvedHelpScope {
    fn resolve(spec: &CommandSpec, subcommand_path: &[String]) -> Self {
        let active = resolve_help_subs(spec, subcommand_path);
        let mut cmd_display = spec.name.to_owned();
        for sub in &active {
            cmd_display.push(' ');
            cmd_display.push_str(sub.name);
        }

        let (
            about,
            before_help,
            after_help,
            fields,
            subcommands,
            subcommand_required,
            remaps,
            active_name,
        ) = match active.last() {
            Some(sub) => (
                sub.about,
                sub.before_help,
                sub.after_help,
                sub.fields,
                sub.subcommands,
                sub.subcommand_required,
                sub.remaps,
                sub.name,
            ),
            None => (
                spec.about,
                spec.before_help,
                spec.after_help,
                spec.fields,
                spec.subcommands,
                spec.subcommand_required,
                spec.remaps,
                spec.name,
            ),
        };

        let active_no_cli = spec.no_cli || active.iter().any(|s| s.no_cli);
        let active_no_env = spec.root_no_env() || active.iter().any(|s| s.no_env);

        Self {
            active,
            cmd_display,
            about,
            before_help,
            after_help,
            fields,
            subcommands,
            subcommand_required,
            remaps,
            active_name,
            active_no_cli,
            active_no_env,
        }
    }

    fn collect_options(
        &self,
        spec: &CommandSpec,
        env_prefix: Option<&str>,
        scope_env_prefix: Option<&str>,
    ) -> (Vec<HelpOptionRow<'static>>, Vec<HelpOptionRow<'static>>) {
        let active_canon: Vec<String> = self
            .active
            .iter()
            .map(|s| s.config_key.to_owned())
            .collect();

        let mut visible_opts: Vec<HelpOptionRow<'static>> = Vec::new();
        collect_help_options(
            &HelpWalk {
                spec,
                canon_prefix: &active_canon,
                long_prefix: "",
                env_prefix: scope_env_prefix,
                scope_no_cli: self.active_no_cli,
                scope_no_env: self.active_no_env,
                skip_local: false,
                parent_defaults: None,
                parent_heading: None,
            },
            self.fields,
            &mut visible_opts,
        );
        collect_remap_help_options(
            self.active_name,
            self.fields,
            self.subcommands,
            self.remaps,
            spec.overrides,
            &mut visible_opts,
        );

        let mut globals: Vec<HelpOptionRow<'static>> = Vec::new();
        if !self.active.is_empty() {
            let root_env_prefix = build_scope_env_prefix(env_prefix, &[]);
            collect_help_options(
                &HelpWalk {
                    spec,
                    canon_prefix: &[],
                    long_prefix: "",
                    env_prefix: root_env_prefix.as_deref(),
                    scope_no_cli: spec.no_cli,
                    scope_no_env: spec.root_no_env(),
                    skip_local: true,
                    parent_defaults: None,
                    parent_heading: None,
                },
                spec.fields,
                &mut globals,
            );
            collect_remap_help_options(
                spec.name,
                spec.fields,
                spec.subcommands,
                spec.remaps,
                spec.overrides,
                &mut globals,
            );
            let mut parent_canon = Vec::new();
            let mut parent_no_cli = spec.no_cli;
            let mut parent_no_env = spec.root_no_env();
            for depth in 0..self.active.len().saturating_sub(1) {
                let sub = self.active[depth];
                parent_canon.push(sub.config_key.to_owned());
                parent_no_cli = parent_no_cli || sub.no_cli;
                parent_no_env = parent_no_env || sub.no_env;
                let pfx = build_scope_env_prefix(env_prefix, &self.active[..=depth]);
                collect_help_options(
                    &HelpWalk {
                        spec,
                        canon_prefix: &parent_canon,
                        long_prefix: "",
                        env_prefix: pfx.as_deref(),
                        scope_no_cli: parent_no_cli,
                        scope_no_env: parent_no_env,
                        skip_local: true,
                        parent_defaults: None,
                        parent_heading: None,
                    },
                    sub.fields,
                    &mut globals,
                );
                collect_remap_help_options(
                    sub.name,
                    sub.fields,
                    sub.subcommands,
                    sub.remaps,
                    spec.overrides,
                    &mut globals,
                );
            }
        }

        (visible_opts, globals)
    }

    fn write_usage_line(&self, out: &mut String, has_bare_options: bool) {
        out.push_str("Usage: ");
        out.push_str(&self.cmd_display);
        out.push_str(" [OPTIONS]");
        if has_bare_options {
            out.push_str(" [KEY=VALUE]...");
        }
        for field in self.fields {
            if !field.last
                && field.positional
                && !field.hidden
                && field.exposes_on_cli_in(self.active_no_cli)
            {
                let upper = positional_display_name(field);
                if field.variadic || field.custom_args {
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
        let last_positionals: Vec<&FieldSpec> = self
            .fields
            .iter()
            .filter(|f| {
                f.positional && f.last && !f.hidden && f.exposes_on_cli_in(self.active_no_cli)
            })
            .collect();
        if !last_positionals.is_empty() {
            let any_req = last_positionals.iter().any(|f| f.required);
            let mut parts = String::from("--");
            for field in &last_positionals {
                let upper = positional_display_name(field);
                if field.variadic {
                    if field.required {
                        let _ = write!(parts, " <{upper}>...");
                    } else {
                        let _ = write!(parts, " [{upper}]...");
                    }
                } else if field.required {
                    let _ = write!(parts, " <{upper}>");
                } else {
                    let _ = write!(parts, " [{upper}]");
                }
            }
            if any_req {
                let _ = write!(out, " {parts}");
            } else {
                let _ = write!(out, " [{parts}]");
            }
        }
        let named_subs = self
            .subcommands
            .iter()
            .any(|s| !s.is_external && (!s.hidden || self.subcommand_required));
        let has_default_sub = self.subcommands.iter().any(|s| s.is_default);
        if named_subs {
            if self.subcommand_required && !has_default_sub {
                out.push_str(" <COMMAND>");
            } else {
                out.push_str(" [COMMAND]");
            }
        }
        out.push('\n');
    }
}

fn positional_display_name(field: &FieldSpec) -> String {
    match field.value_name {
        Some(name) => name.to_owned(),
        None => field.name.to_ascii_uppercase(),
    }
}

/// Renders a concise usage line and `--help` hint for the root command or a
/// nested subcommand path after a CLI usage error.
pub(crate) fn render_usage_hint(spec: &CommandSpec, subcommand_path: &[String]) -> String {
    let scope = ResolvedHelpScope::resolve(spec, subcommand_path);
    let has_bare_options = if spec.overrides == OverrideSyntax::Bare {
        let (visible_opts, globals) = scope.collect_options(spec, None, None);
        !visible_opts.is_empty() || !globals.is_empty()
    } else {
        false
    };

    let mut out = String::new();
    scope.write_usage_line(&mut out, has_bare_options);
    let _ = writeln!(
        out,
        "\nFor more information, try '{} --{}'.",
        scope.cmd_display, spec.meta.help
    );
    out
}

/// Renders detailed `--help` for the root command or a nested subcommand path
/// without terminal-width wrapping.
pub fn render_help(spec: &CommandSpec, subcommand_path: &[String]) -> String {
    render_help_formatted(spec, subcommand_path, true, None)
}

/// Renders `--help` (`detailed = true`) or compact `-h` (`detailed = false`)
/// with optional terminal-width word wrapping.
pub fn render_help_formatted(
    spec: &CommandSpec,
    subcommand_path: &[String],
    detailed: bool,
    width: Option<usize>,
) -> String {
    let scope = ResolvedHelpScope::resolve(spec, subcommand_path);

    let mut out = String::new();
    if !scope.before_help.is_empty() {
        write_wrapped_block(&mut out, scope.before_help, width);
        out.push('\n');
    }
    out.push_str(&scope.cmd_display);
    if scope.active.is_empty()
        && let Some(ver) = spec.version
    {
        out.push(' ');
        out.push_str(ver);
    }
    out.push('\n');
    if !scope.about.is_empty() {
        if detailed {
            write_wrapped_block(&mut out, scope.about, width);
        } else {
            let first = scope.about.lines().next().unwrap_or("");
            write_wrapped_block(&mut out, first, width);
        }
    }

    let env_prefix = spec.resolve_active_env_prefix();
    let scope_env_prefix = build_scope_env_prefix(env_prefix.as_deref(), &scope.active);

    // Collect options early so Usage can show `[KEY=VALUE]...` in bare mode.
    let (visible_opts, globals) =
        scope.collect_options(spec, env_prefix.as_deref(), scope_env_prefix.as_deref());

    out.push('\n');
    let has_bare_options =
        spec.overrides == OverrideSyntax::Bare && (!visible_opts.is_empty() || !globals.is_empty());
    scope.write_usage_line(&mut out, has_bare_options);

    let fields = scope.fields;
    let subcommands = scope.subcommands;
    let active_no_cli = scope.active_no_cli;
    let active_no_env = scope.active_no_env;

    let positionals: Vec<&FieldSpec> = fields
        .iter()
        .filter(|f| f.positional && !f.hidden && f.exposes_on_cli_in(active_no_cli))
        .collect();
    if !positionals.is_empty() {
        out.push_str("\nArguments:\n");
        let rows: Vec<AlignedHelpRow> = positionals
            .into_iter()
            .map(|field| {
                let upper = positional_display_name(field);
                let label = match (field.required, field.variadic || field.custom_args) {
                    (true, true) => format!("<{upper}>..."),
                    (true, false) => format!("<{upper}>"),
                    (false, true) => format!("[{upper}]..."),
                    (false, false) => format!("[{upper}]"),
                };
                let row = HelpOptionRow {
                    label,
                    long_prefix: String::new(),
                    field: Some(field),
                    scope_fields: Some(fields),
                    fallback_type: None,
                    env_prefix: scope_env_prefix.clone(),
                    scope_no_cli: active_no_cli,
                    scope_no_env: active_no_env,
                    remaps_target: None,
                    single_alias: None,
                    parent_default: None,
                    deprecated: field.deprecated,
                    heading: None,
                    custom_doc: None,
                };
                build_field_aligned_row(&row, field, spec.overrides, spec.redacted)
            })
            .collect();
        write_aligned_rows(&mut out, &rows, detailed, width);
    }

    let visible_subs: Vec<&SubcommandSpec> = subcommands
        .iter()
        .filter(|s| !s.is_external && !s.hidden)
        .collect();
    if !visible_subs.is_empty() {
        out.push_str("\nCommands:\n");
        let mut rows: Vec<AlignedHelpRow> = Vec::with_capacity(visible_subs.len() + 1);
        for sub in visible_subs {
            let mut tags = Vec::new();
            if sub.is_default {
                tags.push("default".to_owned());
            }
            if !sub.aliases.is_empty() {
                tags.push(format!("aliases: {}", sub.aliases.join(", ")));
            }
            if let Some(note) = sub.deprecated {
                tags.push(format_deprecated_tag(note));
            }
            rows.push(AlignedHelpRow {
                label: sub.name.to_owned(),
                doc: sub.about.to_owned(),
                tags,
            });
        }
        if let Some(help_verb) = spec.meta.help_subcommand {
            rows.push(AlignedHelpRow {
                label: help_verb.to_owned(),
                doc: "Print this message or the help of the given subcommand(s)".to_owned(),
                tags: Vec::new(),
            });
        }
        write_aligned_rows(&mut out, &rows, detailed, width);
    }

    if !visible_opts.is_empty() {
        let mut ungrouped = Vec::new();
        let mut custom_groups: Vec<(&'static str, Vec<HelpOptionRow<'static>>)> = Vec::new();
        for row in visible_opts {
            if let Some(heading) = row.heading {
                if let Some((_, group)) = custom_groups.iter_mut().find(|(h, _)| *h == heading) {
                    group.push(row);
                } else {
                    custom_groups.push((heading, vec![row]));
                }
            } else {
                ungrouped.push(row);
            }
        }
        if !ungrouped.is_empty() {
            if spec.overrides == OverrideSyntax::Bare {
                out.push_str("\nOptions (key=value):\n");
            } else {
                out.push_str("\nOptions:\n");
            }
            let rows: Vec<AlignedHelpRow> = ungrouped
                .iter()
                .map(|row| build_help_aligned_row(row, spec.overrides, spec.redacted))
                .collect();
            write_aligned_rows(&mut out, &rows, detailed, width);
        }
        for (heading, group) in custom_groups {
            out.push('\n');
            out.push_str(heading);
            if !heading.ends_with(':') {
                out.push(':');
            }
            out.push('\n');
            let rows: Vec<AlignedHelpRow> = group
                .iter()
                .map(|row| build_help_aligned_row(row, spec.overrides, spec.redacted))
                .collect();
            write_aligned_rows(&mut out, &rows, detailed, width);
        }
    }

    if !globals.is_empty() {
        if spec.overrides == OverrideSyntax::Bare {
            out.push_str("\nGlobal options (key=value):\n");
        } else {
            out.push_str("\nGlobal options:\n");
        }
        let rows: Vec<AlignedHelpRow> = globals
            .iter()
            .map(|row| build_help_aligned_row(row, spec.overrides, spec.redacted))
            .collect();
        write_aligned_rows(&mut out, &rows, detailed, width);
    }

    out.push_str("\nBuilt-in options:\n");
    render_builtin_help(&mut out, spec, detailed, width);

    if !scope.after_help.is_empty() {
        out.push('\n');
        write_wrapped_block(&mut out, scope.after_help, width);
    }

    out
}

struct AlignedHelpRow {
    label: String,
    doc: String,
    tags: Vec<String>,
}

fn wrap_paragraph(text: &str, max_width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut cur = String::new();
    let mut cur_len = 0usize;
    for word in text.split_whitespace() {
        let wlen = word.chars().count();
        if cur.is_empty() {
            cur.push_str(word);
            cur_len = wlen;
        } else if cur_len + 1 + wlen <= max_width {
            cur.push(' ');
            cur.push_str(word);
            cur_len += 1 + wlen;
        } else {
            lines.push(std::mem::take(&mut cur));
            cur.push_str(word);
            cur_len = wlen;
        }
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    lines
}

fn write_wrapped_block(out: &mut String, text: &str, width: Option<usize>) {
    let Some(w) = width else {
        out.push_str(text);
        if !text.ends_with('\n') {
            out.push('\n');
        }
        return;
    };
    let max_w = w.max(20);
    for raw_line in text.lines() {
        if raw_line.trim().is_empty() {
            out.push('\n');
            continue;
        }
        let leading_spaces = raw_line.len() - raw_line.trim_start_matches(' ').len();
        let avail = max_w.saturating_sub(leading_spaces).max(16);
        let indent = " ".repeat(leading_spaces);
        for wrapped in wrap_paragraph(raw_line, avail) {
            out.push_str(&indent);
            out.push_str(&wrapped);
            out.push('\n');
        }
    }
}

fn write_aligned_rows(
    out: &mut String,
    rows: &[AlignedHelpRow],
    detailed: bool,
    width: Option<usize>,
) {
    if rows.is_empty() {
        return;
    }
    let max_label = rows
        .iter()
        .map(|r| r.label.chars().count())
        .max()
        .unwrap_or(0);
    let pad_col = match width {
        Some(w) => max_label.clamp(10, (w / 2).clamp(12, 32)),
        None => max_label.clamp(10, 44),
    };
    let indent = 2 + pad_col + 2;
    let indent_str = " ".repeat(indent);

    for row in rows {
        let mut raw_lines: Vec<String> = if detailed {
            row.doc.lines().map(|l| l.trim_end().to_owned()).collect()
        } else {
            let first = row.doc.lines().next().unwrap_or("").trim();
            if first.is_empty() {
                Vec::new()
            } else {
                vec![first.to_owned()]
            }
        };
        if !row.tags.is_empty() {
            let tag_str = format!("[{}]", row.tags.join("; "));
            if let Some(last) = raw_lines.iter_mut().rev().find(|l| !l.trim().is_empty()) {
                last.push(' ');
                last.push_str(&tag_str);
            } else {
                raw_lines.clear();
                raw_lines.push(tag_str);
            }
        }

        let label_len = row.label.chars().count();
        match width {
            None => {
                if raw_lines.is_empty() {
                    let _ = writeln!(out, "  {}", row.label);
                } else {
                    if label_len <= pad_col {
                        let pad = " ".repeat(pad_col - label_len);
                        let _ = writeln!(out, "  {}{pad}  {}", row.label, raw_lines[0]);
                    } else {
                        let _ = writeln!(out, "  {}  {}", row.label, raw_lines[0]);
                    }
                    for cont in &raw_lines[1..] {
                        if cont.is_empty() {
                            out.push('\n');
                        } else {
                            let _ = writeln!(out, "{indent_str}{cont}");
                        }
                    }
                }
            }
            Some(w) => {
                let max_w = w.max(36);
                let desc_w = max_w.saturating_sub(indent).max(16);
                let mut wrapped_lines: Vec<String> = Vec::new();
                for line in &raw_lines {
                    if line.trim().is_empty() {
                        wrapped_lines.push(String::new());
                    } else {
                        wrapped_lines.extend(wrap_paragraph(line, desc_w));
                    }
                }
                if wrapped_lines.is_empty() {
                    let _ = writeln!(out, "  {}", row.label);
                } else if label_len <= pad_col {
                    let pad = " ".repeat(pad_col - label_len);
                    let _ = writeln!(out, "  {}{pad}  {}", row.label, wrapped_lines[0]);
                    for cont in &wrapped_lines[1..] {
                        if cont.is_empty() {
                            out.push('\n');
                        } else {
                            let _ = writeln!(out, "{indent_str}{cont}");
                        }
                    }
                } else {
                    let _ = writeln!(out, "  {}", row.label);
                    for cont in &wrapped_lines {
                        if cont.is_empty() {
                            out.push('\n');
                        } else {
                            let _ = writeln!(out, "{indent_str}{cont}");
                        }
                    }
                }
            }
        }
    }
}

struct HelpOptionRow<'a> {
    label: String,
    long_prefix: String,
    field: Option<&'a FieldSpec>,
    scope_fields: Option<&'a [FieldSpec]>,
    fallback_type: Option<&'a TypeSpec>,
    env_prefix: Option<String>,
    scope_no_cli: bool,
    scope_no_env: bool,
    remaps_target: Option<String>,
    single_alias: Option<&'static str>,
    parent_default: Option<String>,
    deprecated: Option<&'static str>,
    heading: Option<&'static str>,
    custom_doc: Option<String>,
}

fn build_help_aligned_row(
    row: &HelpOptionRow<'_>,
    overrides: OverrideSyntax,
    redacted: &str,
) -> AlignedHelpRow {
    if let Some(field) = row.field {
        build_field_aligned_row(row, field, overrides, redacted)
    } else {
        let mut meta_tags = Vec::new();
        if let Some(note) = row.deprecated {
            meta_tags.push(format_deprecated_tag(note));
        }
        if let Some(target) = &row.remaps_target {
            meta_tags.push(format!("remaps {target}"));
        }
        if let Some(variants) = row.fallback_type.and_then(TypeSpec::enum_variants) {
            let names: Vec<&str> = variants.iter().map(|v| v.name).collect();
            if !names.is_empty() {
                meta_tags.push(format!("possible values: {}", names.join(", ")));
            }
        }
        AlignedHelpRow {
            label: row.label.clone(),
            doc: row.custom_doc.clone().unwrap_or_default(),
            tags: meta_tags,
        }
    }
}

struct HelpWalk<'a> {
    spec: &'a CommandSpec,
    canon_prefix: &'a [String],
    long_prefix: &'a str,
    env_prefix: Option<&'a str>,
    scope_no_cli: bool,
    scope_no_env: bool,
    skip_local: bool,
    parent_defaults: Option<&'a Table>,
    parent_heading: Option<&'static str>,
}

fn collect_help_options<'a>(
    walk: &HelpWalk<'_>,
    fields: &'a [FieldSpec],
    out: &mut Vec<HelpOptionRow<'a>>,
) {
    let spec = walk.spec;
    let overrides = spec.overrides;
    for field in fields {
        if field.positional
            || field.hidden
            || (walk.skip_local && field.local)
            || !field.source.allows(SourceKind::Cli)
        {
            continue;
        }
        let exposes = field.exposes_on_cli_in(walk.scope_no_cli);
        if !exposes && !type_has_cli_opt_in(&field.type_spec) {
            continue;
        }
        let mut field_canon = walk.canon_prefix.to_vec();
        field_canon.push(field.name.to_owned());
        if find_exclusive_remap_hint(spec, &field_canon).is_some() {
            continue;
        }
        // Hide a BTreeMap root from `--help` if all of its dynamic entries are
        // covered by an exclusive wildcard remap (such as `forwards.* => f.*`).
        if matches!(field.type_spec.unwrap_wrappers(), TypeSpec::Map(_)) {
            let mut probe = field_canon.clone();
            probe.push("*".to_owned());
            if find_exclusive_remap_hint(spec, &probe).is_some() {
                continue;
            }
        }
        if let TypeSpec::Struct(nested) = field.type_spec.unwrap_wrappers()
            && !nested.is_empty()
            && !(field.secret || field.type_spec.is_secret())
        {
            let next_long = format!("{}{}.", walk.long_prefix, field.long);
            let next_env = walk
                .env_prefix
                .map(|p| format!("{p}{}__", field.name.to_ascii_uppercase()));
            let child_no_env = !field.binds_default_env_in(walk.scope_no_env);
            let owned_default = eval_field_default_node(field);
            let child_defaults = match owned_default.as_ref() {
                Some(Node::Table(t)) => Some(t),
                _ => walk.parent_defaults.and_then(|t| match t.get(field.name) {
                    Some(Entry {
                        node: Node::Table(t),
                        ..
                    }) => Some(t),
                    _ => None,
                }),
            };
            collect_help_options(
                &HelpWalk {
                    spec,
                    canon_prefix: &field_canon,
                    long_prefix: &next_long,
                    env_prefix: next_env.as_deref(),
                    scope_no_cli: !exposes,
                    scope_no_env: child_no_env,
                    skip_local: false,
                    parent_defaults: child_defaults,
                    parent_heading: field.help_heading.or(walk.parent_heading),
                },
                nested,
                out,
            );
            continue;
        }
        if !exposes {
            continue;
        }
        let label = if field.advertises_on_cli_in(walk.scope_no_cli) {
            format_option_label(field, walk.long_prefix, overrides)
        } else {
            let ph = field.value_name.unwrap_or("secret");
            format!("    {}{} <{ph}>", walk.long_prefix, field.name)
        };
        let parent_default = walk
            .parent_defaults
            .and_then(|t| t.get(field.name))
            .map(|entry| {
                if field.secret || field.type_spec.is_secret() {
                    spec.redacted.to_owned()
                } else {
                    format_node_for_help(&entry.node, Some(&field.type_spec), spec.redacted)
                }
            });
        let heading = field.help_heading.or(walk.parent_heading);
        out.push(HelpOptionRow {
            label,
            long_prefix: walk.long_prefix.to_owned(),
            field: Some(field),
            scope_fields: Some(fields),
            fallback_type: None,
            env_prefix: walk.env_prefix.map(str::to_owned),
            scope_no_cli: walk.scope_no_cli,
            scope_no_env: walk.scope_no_env,
            remaps_target: None,
            single_alias: None,
            parent_default,
            deprecated: field.deprecated,
            heading,
            custom_doc: None,
        });
        if field.secret_file {
            let file_label = if overrides.accepts_flags() {
                format!("    --{}{}-file <file>", walk.long_prefix, field.long)
            } else {
                format!("    {}{}-file=<file>", walk.long_prefix, field.long)
            };
            out.push(HelpOptionRow {
                label: file_label,
                long_prefix: walk.long_prefix.to_owned(),
                field: None,
                scope_fields: None,
                fallback_type: None,
                env_prefix: None,
                scope_no_cli: walk.scope_no_cli,
                scope_no_env: true,
                remaps_target: None,
                single_alias: None,
                parent_default: None,
                deprecated: field.deprecated,
                heading,
                custom_doc: Some(format!("Read `{}` secret from file", field.name)),
            });
        }
    }
}

fn collect_remap_help_options<'a>(
    scope_name: &str,
    fields: &'static [FieldSpec],
    subcommands: &'static [SubcommandSpec],
    remaps: &'static [RemapSpec],
    overrides: OverrideSyntax,
    out: &mut Vec<HelpOptionRow<'a>>,
) {
    if remaps.is_empty() {
        return;
    }
    let expanded = expand_scope_remaps(scope_name, fields, subcommands, remaps, None);
    for exp in expanded {
        if exp.hidden || (exp.is_secret && !exp.allow_cli) {
            continue;
        }
        if let Some(f) = exp.leaf_field
            && f.hidden
        {
            continue;
        }
        let alias_disp = exp.format_alias();
        let canon_disp = exp.format_canonical();
        // Expand struct targets (such as `forwards.* => f.*` or `serve.forwards.web => web`)
        // into their concrete CLI-exposed leaf options.
        if let TargetCursor::Type(ty) = exp.cursor
            && let TypeSpec::Struct(nested) = ty.unwrap_wrappers()
            && !nested.is_empty()
            && !exp.is_secret
        {
            collect_remap_struct_leaves(
                &alias_disp,
                &canon_disp,
                nested,
                exp.deprecated,
                overrides,
                out,
            );
            continue;
        }
        let ty = exp.cursor.type_spec();
        let countable = exp.leaf_field.is_some_and(|f| f.countable)
            && exp.leaf_field.map(|f| &f.type_spec) == ty;
        let is_bool = exp.cursor.is_bool();
        let leaf_field = exp.leaf_field.filter(|f| ty == Some(&f.type_spec));
        let has_missing_val = leaf_field.is_some_and(|f| f.default_missing_value.is_some());
        let label = format_remap_label(
            &alias_disp,
            exp.short,
            ty,
            leaf_field.and_then(|f| f.value_name),
            countable,
            is_bool,
            has_missing_val,
            overrides,
        );
        let single_alias = exp.single_literal();
        out.push(HelpOptionRow {
            label,
            long_prefix: if single_alias.is_some() {
                String::new()
            } else {
                ".".to_owned()
            },
            field: leaf_field,
            scope_fields: None,
            fallback_type: ty,
            env_prefix: None,
            scope_no_cli: false,
            scope_no_env: true,
            remaps_target: Some(canon_disp),
            single_alias,
            parent_default: None,
            deprecated: exp
                .deprecated
                .or_else(|| leaf_field.and_then(|f| f.deprecated)),
            heading: leaf_field.and_then(|f| f.help_heading),
            custom_doc: None,
        });
    }
}

fn collect_remap_struct_leaves<'a>(
    alias_prefix: &str,
    canon_prefix: &str,
    fields: &'static [FieldSpec],
    remap_deprecated: Option<&'static str>,
    overrides: OverrideSyntax,
    out: &mut Vec<HelpOptionRow<'a>>,
) {
    for field in fields {
        if field.positional || field.hidden || !field.exposes_on_cli_in(false) {
            continue;
        }
        let child_alias = format!("{alias_prefix}.{}", field.long);
        let child_canon = format!("{canon_prefix}.{}", field.name);
        if let TypeSpec::Struct(nested) = field.type_spec.unwrap_wrappers()
            && !nested.is_empty()
            && !(field.secret || field.type_spec.is_secret())
        {
            collect_remap_struct_leaves(
                &child_alias,
                &child_canon,
                nested,
                remap_deprecated.or(field.deprecated),
                overrides,
                out,
            );
            continue;
        }
        if !field.advertises_on_cli_in(false) {
            continue;
        }
        let label = format_remap_label(
            &child_alias,
            None,
            Some(&field.type_spec),
            field.value_name,
            field.countable,
            field.type_spec.is_bool(),
            field.default_missing_value.is_some(),
            overrides,
        );
        out.push(HelpOptionRow {
            label,
            long_prefix: format!("{alias_prefix}."),
            field: Some(field),
            scope_fields: Some(fields),
            fallback_type: Some(&field.type_spec),
            env_prefix: None,
            scope_no_cli: false,
            scope_no_env: true,
            remaps_target: Some(child_canon),
            single_alias: None,
            parent_default: None,
            deprecated: remap_deprecated.or(field.deprecated),
            heading: field.help_heading,
            custom_doc: None,
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn format_remap_label(
    alias: &str,
    short: Option<char>,
    ty: Option<&TypeSpec>,
    value_name: Option<&str>,
    countable: bool,
    is_bool: bool,
    has_missing_val: bool,
    overrides: OverrideSyntax,
) -> String {
    if !overrides.accepts_flags() {
        let placeholder = value_name.unwrap_or_else(|| ty.map_or("value", field_value_placeholder));
        return format!("    {alias}=<{placeholder}>");
    }
    let mut s = String::new();
    if let Some(ch) = short {
        let _ = write!(s, "-{ch}, ");
    } else {
        s.push_str("    ");
    }
    let _ = write!(s, "--{alias}");
    if !countable && !is_bool {
        let placeholder = value_name.unwrap_or_else(|| ty.map_or("value", field_value_placeholder));
        if has_missing_val {
            let _ = write!(s, "[=<{placeholder}>]");
        } else {
            let _ = write!(s, " <{placeholder}>");
        }
    }
    s
}

fn format_option_label(field: &FieldSpec, long_prefix: &str, overrides: OverrideSyntax) -> String {
    if !overrides.accepts_flags() {
        let ty = field
            .value_name
            .unwrap_or_else(|| field_value_placeholder(&field.type_spec));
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
        let num_args = field.effective_num_args();
        if num_args > 1 {
            format_multi_arg_placeholders(&mut s, field, usize::from(num_args));
        } else {
            let ty = field
                .value_name
                .unwrap_or_else(|| field_value_placeholder(&field.type_spec));
            if field.default_missing_value.is_some() {
                let _ = write!(s, "[=<{ty}>]");
            } else {
                let _ = write!(s, " <{ty}>");
            }
        }
    }
    s
}

fn format_multi_arg_placeholders(out: &mut String, field: &FieldSpec, num_args: usize) {
    if let Some(vn) = field.value_name {
        let parts: Vec<&str> = vn.split_whitespace().collect();
        if parts.len() > 1 {
            for p in parts {
                if p.starts_with('<') && p.ends_with('>') {
                    let _ = write!(out, " {p}");
                } else {
                    let _ = write!(out, " <{p}>");
                }
            }
            return;
        }
        for _ in 0..num_args {
            let _ = write!(out, " <{vn}>");
        }
        return;
    }
    match field.type_spec.unwrap_wrappers() {
        TypeSpec::Map(val_ty) => {
            let _ = write!(out, " <key> <{}>", field_value_placeholder(val_ty));
        }
        TypeSpec::Tuple(elems) => {
            for e in *elems {
                let _ = write!(out, " <{}>", field_value_placeholder(e));
            }
        }
        TypeSpec::List(inner) => match inner.unwrap_wrappers() {
            TypeSpec::Tuple(elems) => {
                for e in *elems {
                    let _ = write!(out, " <{}>", field_value_placeholder(e));
                }
            }
            _ => {
                let ph = field_value_placeholder(&field.type_spec);
                for _ in 0..num_args {
                    let _ = write!(out, " <{ph}>");
                }
            }
        },
        _ => {
            let ph = field_value_placeholder(&field.type_spec);
            for _ in 0..num_args {
                let _ = write!(out, " <{ph}>");
            }
        }
    }
}

fn field_value_placeholder(ty: &TypeSpec) -> &'static str {
    match ty {
        TypeSpec::Optional(inner) | TypeSpec::Secret(inner) | TypeSpec::List(inner) => {
            field_value_placeholder(inner)
        }
        other => other.label(),
    }
}

fn build_field_aligned_row(
    row: &HelpOptionRow<'_>,
    field: &FieldSpec,
    overrides: OverrideSyntax,
    redacted: &str,
) -> AlignedHelpRow {
    let long_prefix = &row.long_prefix;
    let scope_env_prefix = row.env_prefix.as_deref();
    let scope_no_cli = row.scope_no_cli;
    let scope_no_env = row.scope_no_env;
    let remaps_target = row.remaps_target.as_deref();
    let single_alias = row.single_alias;

    let mut meta_tags = Vec::new();
    let is_secret = field.secret || field.type_spec.is_secret();
    if let Some(note) = row.deprecated.or(field.deprecated) {
        meta_tags.push(format_deprecated_tag(note));
    }
    if let Some(target) = remaps_target {
        meta_tags.push(format!("remaps {target}"));
    }
    if let Some(shown) =
        resolve_default_help_text(field, redacted).or_else(|| row.parent_default.clone())
    {
        meta_tags.push(format!("default: {shown}"));
    } else if field.required {
        meta_tags.push("required".to_owned());
    }
    if remaps_target.is_none()
        && let Some(env_hint) = default_env_hint(field, scope_env_prefix, scope_no_env)
    {
        meta_tags.push(format!("env: {env_hint}"));
    }
    let advertised = remaps_target.is_some() || field.advertises_on_cli_in(scope_no_cli);
    if !advertised && is_secret {
        meta_tags.push("config/env/prompt only".to_owned());
    }
    if !field.positional && advertised {
        if remaps_target.is_none()
            && long_prefix.is_empty()
            && (!field.aliases.is_empty()
                || (overrides.accepts_flags() && !field.short_aliases.is_empty()))
        {
            let mut alias_list = Vec::new();
            if overrides.accepts_flags() {
                for &ch in field.short_aliases {
                    alias_list.push(format!("-{ch}"));
                }
                for &a in field.aliases {
                    alias_list.push(format!("--{a}"));
                }
            } else {
                for &a in field.aliases {
                    alias_list.push(a.to_owned());
                }
            }
            if !alias_list.is_empty() {
                meta_tags.push(format!("aliases: {}", alias_list.join(", ")));
            }
        }
        let neg_name = single_alias.unwrap_or(field.long);
        if overrides.accepts_flags()
            && field.allows_negation()
            && !field.countable
            && long_prefix.is_empty()
        {
            if remaps_target.is_none() {
                let neg_long = match field.negate_long {
                    Some(custom) => format!("--{custom}"),
                    None => format!("--no-{neg_name}"),
                };
                if let Some(neg_short) = field.negate_short {
                    meta_tags.push(format!("-{neg_short}, {neg_long}"));
                } else {
                    meta_tags.push(neg_long);
                }
            } else {
                meta_tags.push(format!("--no-{neg_name}"));
            }
        }
        if field.type_spec.is_list() {
            meta_tags.push("repeatable".to_owned());
        }
    }
    if let Some(variants) = field.type_spec.enum_variants() {
        let names: Vec<&str> = variants.iter().map(|v| v.name).collect();
        if !names.is_empty() {
            meta_tags.push(format!("possible values: {}", names.join(", ")));
        }
    }
    for constraint in field.constraints {
        match *constraint {
            Constraint::MinI128(v) => meta_tags.push(format!("min: {v}")),
            Constraint::MaxI128(v) => meta_tags.push(format!("max: {v}")),
            Constraint::MinU128(v) => meta_tags.push(format!("min: {v}")),
            Constraint::MaxU128(v) => meta_tags.push(format!("max: {v}")),
            Constraint::GtI128(v) => meta_tags.push(format!("> {v}")),
            Constraint::LtI128(v) => meta_tags.push(format!("< {v}")),
            Constraint::GtU128(v) => meta_tags.push(format!("> {v}")),
            Constraint::LtU128(v) => meta_tags.push(format!("< {v}")),
            Constraint::MinF64(v) => meta_tags.push(format!("min: {v}")),
            Constraint::MaxF64(v) => meta_tags.push(format!("max: {v}")),
            Constraint::GtF64(v) => meta_tags.push(format!("> {v}")),
            Constraint::LtF64(v) => meta_tags.push(format!("< {v}")),
            Constraint::NonEmpty => meta_tags.push("non-empty".to_owned()),
            Constraint::MinLen(v) => meta_tags.push(format!("min length: {v}")),
            Constraint::MaxLen(v) => meta_tags.push(format!("max length: {v}")),
            Constraint::Unique => meta_tags.push("unique".to_owned()),
        }
    }
    if remaps_target.is_none() {
        if !field.conflicts_with.is_empty() {
            let formatted: Vec<String> = field
                .conflicts_with
                .iter()
                .map(|target| {
                    format_relation_target(
                        row.scope_fields,
                        target,
                        long_prefix,
                        scope_no_cli,
                        overrides,
                    )
                })
                .collect();
            meta_tags.push(format!("conflicts with: {}", formatted.join(", ")));
        }
        if !field.requires.is_empty() {
            let formatted: Vec<String> = field
                .requires
                .iter()
                .map(|target| {
                    format_relation_target(
                        row.scope_fields,
                        target,
                        long_prefix,
                        scope_no_cli,
                        overrides,
                    )
                })
                .collect();
            meta_tags.push(format!("requires: {}", formatted.join(", ")));
        }
    }

    AlignedHelpRow {
        label: row.label.clone(),
        doc: field.doc.to_owned(),
        tags: meta_tags,
    }
}

fn format_relation_target(
    scope_fields: Option<&[FieldSpec]>,
    target: &str,
    long_prefix: &str,
    scope_no_cli: bool,
    overrides: OverrideSyntax,
) -> String {
    let Some(mut cur_fields) = scope_fields else {
        return target.to_owned();
    };
    let mut cli_segments = Vec::new();
    let mut cur_no_cli = scope_no_cli;
    let mut leaf: Option<&FieldSpec> = None;
    let segs: Vec<&str> = target.split('.').collect();
    for (idx, seg) in segs.iter().enumerate() {
        let Some(f) = cur_fields.iter().find(|f| f.name == *seg) else {
            return target.to_owned();
        };
        if idx + 1 == segs.len() {
            leaf = Some(f);
            if f.positional || !f.exposes_on_cli_in(cur_no_cli) || f.long.is_empty() {
                return target.to_owned();
            }
            cli_segments.push(f.long);
        } else {
            cur_no_cli = !f.exposes_on_cli_in(cur_no_cli);
            cli_segments.push(f.long);
            match f.type_spec.unwrap_wrappers() {
                TypeSpec::Struct(nested) => cur_fields = nested,
                _ => return target.to_owned(),
            }
        }
    }
    let Some(_) = leaf else {
        return target.to_owned();
    };
    let joined = format!("{long_prefix}{}", cli_segments.join("."));
    if overrides.accepts_flags() {
        format!("--{joined}")
    } else {
        joined
    }
}

/// Applies zero-dependency ANSI terminal colors to rendered `--help` text
/// (bold cyan section headers, bold option/command labels, dimmed metadata tags).
pub(crate) fn colorize_help(help: &str) -> String {
    let mut out = String::with_capacity(help.len() + 128);
    let mut prev_blank = true;
    for line in help.split_inclusive('\n') {
        let (content, newline) = match line.strip_suffix('\n') {
            Some(c) => (c, "\n"),
            None => (line, ""),
        };
        let is_blank = content.is_empty();
        if let Some(rest) = content.strip_prefix("Usage: ") {
            out.push_str("\x1b[1;36mUsage:\x1b[0m \x1b[1m");
            out.push_str(rest);
            out.push_str("\x1b[0m");
            out.push_str(newline);
            prev_blank = false;
            continue;
        }
        if prev_blank
            && !content.starts_with(' ')
            && content.ends_with(':')
            && content
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic())
        {
            out.push_str("\x1b[1;36m");
            out.push_str(content);
            out.push_str("\x1b[0m");
            out.push_str(newline);
            prev_blank = false;
            continue;
        }
        if content.starts_with("  ") {
            let trimmed = content.trim_start_matches(' ');
            let lead_len = content.len() - trimmed.len();
            if lead_len <= 6 {
                if let Some(split_pos) = find_double_space_after_token(trimmed) {
                    let (head, tail) = trimmed.split_at(split_pos);
                    out.push_str(&content[..lead_len]);
                    out.push_str("\x1b[1m");
                    out.push_str(head);
                    out.push_str("\x1b[0m");
                    push_dimmed_meta_tail(&mut out, tail);
                    out.push_str(newline);
                    prev_blank = false;
                    continue;
                }
                if trimmed.starts_with('-') || trimmed.starts_with('<') || trimmed.starts_with('[')
                {
                    out.push_str(&content[..lead_len]);
                    out.push_str("\x1b[1m");
                    out.push_str(trimmed);
                    out.push_str("\x1b[0m");
                    out.push_str(newline);
                    prev_blank = false;
                    continue;
                }
            } else {
                out.push_str(&content[..lead_len]);
                push_dimmed_meta_tail(&mut out, trimmed);
                out.push_str(newline);
                prev_blank = false;
                continue;
            }
        }
        out.push_str(content);
        out.push_str(newline);
        prev_blank = is_blank;
    }
    out
}

fn find_double_space_after_token(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i + 1 < bytes.len() {
        if bytes[i] == b' ' && bytes[i + 1] == b' ' {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn push_dimmed_meta_tail(out: &mut String, tail: &str) {
    if tail.ends_with(']')
        && let Some(idx) = tail.rfind(" [")
    {
        out.push_str(&tail[..idx]);
        out.push_str(" \x1b[2m");
        out.push_str(&tail[idx + 1..]);
        out.push_str("\x1b[0m");
    } else {
        out.push_str(tail);
    }
}

fn render_builtin_help(out: &mut String, spec: &CommandSpec, detailed: bool, width: Option<usize>) {
    let meta = &spec.meta;
    let mut rows: Vec<AlignedHelpRow> = Vec::new();
    let push = |rows: &mut Vec<AlignedHelpRow>, label: String, doc: &str| {
        rows.push(AlignedHelpRow {
            label,
            doc: doc.to_owned(),
            tags: Vec::new(),
        });
    };
    let help_flag = if meta.short_help {
        format!("-h, --{}", meta.help)
    } else {
        format!("    --{}", meta.help)
    };
    push(&mut rows, help_flag, "Print help");
    if spec.version.is_some() {
        let flag = if meta.short_version {
            format!("-V, --{}", meta.version)
        } else {
            format!("    --{}", meta.version)
        };
        push(&mut rows, flag, "Print version");
    }
    if let Some(cfg) = meta.config {
        let flag = if meta.short_config {
            format!("-c, --{cfg} <file>")
        } else {
            format!("    --{cfg} <file>")
        };
        push(
            &mut rows,
            flag,
            "Load an explicit configuration file (repeatable)",
        );
    }
    if spec.discover.any()
        && let Some(no_cfg) = meta.no_config
    {
        push(
            &mut rows,
            format!("    --{no_cfg}"),
            "Disable auto-discovered configuration files",
        );
    }
    if let Some(unset) = meta.unset {
        push(
            &mut rows,
            format!("    --{unset} <path>"),
            "Remove an inherited configuration key",
        );
    }
    if let Some(int) = meta.interactive {
        push(
            &mut rows,
            format!("    --{int}"),
            "Prompt interactively for missing values on a terminal",
        );
    }
    if let Some(no_int) = meta.no_interactive {
        push(
            &mut rows,
            format!("    --{no_int}"),
            "Disable interactive prompting",
        );
    }
    if let Some(pc) = meta.print_config {
        push(
            &mut rows,
            format!("    --{pc} [{}]", print_format_help_spec()),
            "Print effective configuration with provenance",
        );
    }
    if let Some(pcd) = meta.print_config_diff {
        push(
            &mut rows,
            format!("    --{pcd} [{}]", print_format_help_spec()),
            "Print non-default effective configuration with provenance",
        );
    }
    if let Some(pdc) = meta.print_default_config {
        push(
            &mut rows,
            format!("    --{pdc} [{}]", print_format_help_spec()),
            "Print generated default configuration template",
        );
    }
    if let Some(ps) = meta.print_schema {
        push(
            &mut rows,
            format!("    --{ps}"),
            "Print JSON Schema for configuration files",
        );
    }
    if let Some(comp) = meta.completions {
        push(
            &mut rows,
            format!("    --{comp} <bash|zsh|fish>"),
            "Emit shell completion script",
        );
    }

    write_aligned_rows(out, &rows, detailed, width);
}

const fn print_format_help_spec() -> &'static str {
    #[cfg(feature = "yaml")]
    {
        "toml|json|yaml"
    }
    #[cfg(not(feature = "yaml"))]
    {
        "toml|json"
    }
}

#[cfg(feature = "completions")]
const fn print_format_completion_words() -> &'static str {
    #[cfg(feature = "yaml")]
    {
        "toml json yaml"
    }
    #[cfg(not(feature = "yaml"))]
    {
        "toml json"
    }
}

/// Renders `--print-config [toml|json|yaml|<ext>]` with loaded-file provenance
/// and secret redaction.
pub fn render_print_config(
    spec: &CommandSpec,
    active_subcommands: &[String],
    tree: &Table,
    loaded_files: &[PathBuf],
    format: Option<&str>,
) -> Result<String, Error> {
    render_print_config_with_options(
        spec,
        active_subcommands,
        tree,
        loaded_files,
        format,
        None,
        false,
    )
}

/// Renders `--print-config` or `--print-config-diff` (`diff = true`) using
/// built-in format renderers or a registered custom [`ConfigFormat`]
/// implementing [`ConfigFormat::serialize`].
pub(crate) fn render_print_config_with_options(
    spec: &CommandSpec,
    active_subcommands: &[String],
    tree: &Table,
    loaded_files: &[PathBuf],
    format: Option<&str>,
    formats: Option<&FormatRegistry>,
    diff: bool,
) -> Result<String, Error> {
    let fmt = parse_output_format(format, formats)?;
    let resolved = build_effective_view(spec, active_subcommands, tree);
    let resolved = if diff {
        filter_non_default_entries(resolved)
    } else {
        resolved
    };
    match fmt {
        OutputFormat::Toml => {
            let mut out = String::new();
            emit_comment_header(&mut out, loaded_files, active_subcommands);
            if diff && resolved.is_empty() {
                out.push_str("# (all values match defaults)\n");
            } else {
                emit_toml_table_inner(&mut out, &[], &resolved, true)?;
            }
            Ok(out)
        }
        OutputFormat::Json => {
            let mut out = String::new();
            emit_json_table(&mut out, &resolved, 0)?;
            out.push('\n');
            Ok(out)
        }
        #[cfg(feature = "yaml")]
        OutputFormat::Yaml => {
            let mut out = String::new();
            emit_comment_header(&mut out, loaded_files, active_subcommands);
            if diff && resolved.is_empty() {
                out.push_str("# (all values match defaults)\n{}\n");
            } else {
                emit_yaml_table(&mut out, &resolved, 0, true);
            }
            Ok(out)
        }
        OutputFormat::Custom { ext, format } => {
            let table = rendered_entries_to_table(&resolved);
            match format.serialize(&table) {
                Some(res) => res,
                None => Err(Error::from_issue(Issue::new(
                    ErrorKind::Usage,
                    format!("config format `{ext}` does not support serialization"),
                ))),
            }
        }
    }
}

fn filter_non_default_entries(
    entries: Vec<(String, RenderedEntry)>,
) -> Vec<(String, RenderedEntry)> {
    let mut out = Vec::new();
    for (key, entry) in entries {
        match entry.node {
            RenderedNode::Table(children) => {
                let was_empty = children.is_empty();
                let filtered = filter_non_default_entries(children);
                if !filtered.is_empty() || (was_empty && entry.provenance != "default") {
                    out.push((
                        key,
                        RenderedEntry {
                            node: RenderedNode::Table(filtered),
                            provenance: entry.provenance,
                        },
                    ));
                }
            }
            other => {
                if entry.provenance != "default" {
                    out.push((
                        key,
                        RenderedEntry {
                            node: other,
                            provenance: entry.provenance,
                        },
                    ));
                }
            }
        }
    }
    out
}

fn emit_comment_header(out: &mut String, loaded_files: &[PathBuf], active_subcommands: &[String]) {
    if loaded_files.is_empty() {
        out.push_str("# Config files loaded: (none)\n");
    } else {
        out.push_str("# Config files loaded (lowest -> highest precedence):\n");
        for path in loaded_files {
            let display = crate::tree::sanitize_comment(&path.display().to_string());
            let _ = writeln!(out, "#   - {display}");
        }
    }
    if !active_subcommands.is_empty() {
        let _ = writeln!(out, "# Active subcommand: {}", active_subcommands.join(" "));
    }
}

/// Renders `--print-default-config [toml|json|yaml|<ext>]` directly from the
/// schema.
pub fn render_print_default_config(
    spec: &CommandSpec,
    format: Option<&str>,
) -> Result<String, Error> {
    render_print_default_config_scoped(spec, &[], format, None)
}

/// Renders `--print-default-config` (scoped to `subcommand_path` when
/// non-empty) using built-in format renderers or a registered custom
/// [`ConfigFormat`] implementing [`ConfigFormat::serialize`].
pub(crate) fn render_print_default_config_scoped(
    spec: &CommandSpec,
    subcommand_path: &[String],
    format: Option<&str>,
    formats: Option<&FormatRegistry>,
) -> Result<String, Error> {
    let fmt = parse_output_format(format, formats)?;
    let active = resolve_help_subs(spec, subcommand_path);
    if !subcommand_path.is_empty() && active.len() != subcommand_path.len() {
        return Err(Error::from_issue(Issue::new(
            ErrorKind::Usage,
            format!("unknown subcommand path `{}`", subcommand_path.join(" ")),
        )));
    }
    let env_prefix = spec.resolve_active_env_prefix();
    let Some(&target_sub) = active.last() else {
        return match fmt {
            OutputFormat::Toml => {
                let mut out = String::new();
                let _ = writeln!(out, "# Default configuration template for {}", spec.name);
                let root_env = env_prefix.as_deref().map(|p| format!("{p}_"));
                emit_default_toml_scope(
                    &mut out,
                    &[],
                    spec.fields,
                    spec.subcommands,
                    DefaultTomlOpts {
                        env_prefix: root_env.as_deref(),
                        scope_no_config: spec.no_config,
                        scope_no_env: spec.root_no_env(),
                        commented_out: false,
                        redacted: spec.redacted,
                        parent_defaults: None,
                        parent_secret: false,
                    },
                );
                Ok(out)
            }
            OutputFormat::Json => {
                let table = build_default_json_scope(
                    spec.fields,
                    spec.subcommands,
                    spec.no_config,
                    spec.redacted,
                    None,
                    false,
                );
                let mut out = String::new();
                emit_json_table(&mut out, &table, 0)?;
                out.push('\n');
                Ok(out)
            }
            #[cfg(feature = "yaml")]
            OutputFormat::Yaml => {
                let mut out = String::new();
                let _ = writeln!(out, "# Default configuration template for {}", spec.name);
                let root_env = env_prefix.as_deref().map(|p| format!("{p}_"));
                emit_default_yaml_scope(
                    &mut out,
                    0,
                    spec.fields,
                    spec.subcommands,
                    DefaultTomlOpts {
                        env_prefix: root_env.as_deref(),
                        scope_no_config: spec.no_config,
                        scope_no_env: spec.root_no_env(),
                        commented_out: false,
                        redacted: spec.redacted,
                        parent_defaults: None,
                        parent_secret: false,
                    },
                );
                Ok(out)
            }
            OutputFormat::Custom { ext, format } => {
                let entries = build_default_json_scope(
                    spec.fields,
                    spec.subcommands,
                    spec.no_config,
                    spec.redacted,
                    None,
                    false,
                );
                let table = rendered_entries_to_table(&entries);
                match format.serialize(&table) {
                    Some(res) => res,
                    None => Err(Error::from_issue(Issue::new(
                        ErrorKind::Usage,
                        format!("config format `{ext}` does not support serialization"),
                    ))),
                }
            }
        };
    };

    let mut cmd_display = spec.name.to_owned();
    let mut path_keys = Vec::with_capacity(active.len());
    for sub in &active {
        cmd_display.push(' ');
        cmd_display.push_str(sub.name);
        path_keys.push(sub.config_key.to_owned());
    }
    let sub_no_config = spec.no_config || active.iter().any(|s| s.no_config);
    let sub_no_env = spec.root_no_env() || active.iter().any(|s| s.no_env);
    let sub_env_prefix = build_scope_env_prefix(env_prefix.as_deref(), &active);

    match fmt {
        OutputFormat::Toml => {
            let mut out = String::new();
            let _ = writeln!(out, "# Default configuration template for {cmd_display}");
            if !(sub_no_config && !sub_has_any_config_field(target_sub, sub_no_config)) {
                if !target_sub.about.is_empty() {
                    for line in target_sub.about.lines() {
                        let _ = writeln!(out, "# {}", crate::tree::sanitize_comment(line));
                    }
                }
                if let Some(note) = target_sub.deprecated {
                    let _ = writeln!(out, "# {}", format_deprecated_tag(note));
                }
                let _ = writeln!(
                    out,
                    "[{}]",
                    format_path(path_keys.iter().map(String::as_str))
                );
                emit_default_toml_scope(
                    &mut out,
                    &path_keys,
                    target_sub.fields,
                    target_sub.subcommands,
                    DefaultTomlOpts {
                        env_prefix: sub_env_prefix.as_deref(),
                        scope_no_config: sub_no_config,
                        scope_no_env: sub_no_env,
                        commented_out: false,
                        redacted: spec.redacted,
                        parent_defaults: None,
                        parent_secret: false,
                    },
                );
            }
            Ok(out)
        }
        OutputFormat::Json => {
            let entries =
                build_scoped_default_entries(&path_keys, target_sub, sub_no_config, spec.redacted);
            let mut out = String::new();
            emit_json_table(&mut out, &entries, 0)?;
            out.push('\n');
            Ok(out)
        }
        #[cfg(feature = "yaml")]
        OutputFormat::Yaml => {
            let mut out = String::new();
            let _ = writeln!(out, "# Default configuration template for {cmd_display}");
            if !(sub_no_config && !sub_has_any_config_field(target_sub, sub_no_config)) {
                let has_active = default_yaml_scope_has_active(
                    target_sub.fields,
                    target_sub.subcommands,
                    sub_no_config,
                    spec.redacted,
                    None,
                    false,
                );
                let hdr_pfx = if has_active { "" } else { "# " };
                for (depth, key) in path_keys.iter().enumerate() {
                    push_indent(&mut out, depth * 2);
                    let _ = writeln!(out, "{hdr_pfx}{}:", format_yaml_key(key));
                }
                emit_default_yaml_scope(
                    &mut out,
                    path_keys.len() * 2,
                    target_sub.fields,
                    target_sub.subcommands,
                    DefaultTomlOpts {
                        env_prefix: sub_env_prefix.as_deref(),
                        scope_no_config: sub_no_config,
                        scope_no_env: sub_no_env,
                        commented_out: !has_active,
                        redacted: spec.redacted,
                        parent_defaults: None,
                        parent_secret: false,
                    },
                );
            }
            Ok(out)
        }
        OutputFormat::Custom { ext, format } => {
            let entries =
                build_scoped_default_entries(&path_keys, target_sub, sub_no_config, spec.redacted);
            let table = rendered_entries_to_table(&entries);
            match format.serialize(&table) {
                Some(res) => res,
                None => Err(Error::from_issue(Issue::new(
                    ErrorKind::Usage,
                    format!("config format `{ext}` does not support serialization"),
                ))),
            }
        }
    }
}

fn build_scoped_default_entries(
    path_keys: &[String],
    target_sub: &SubcommandSpec,
    sub_no_config: bool,
    redacted: &'static str,
) -> Vec<(String, RenderedEntry)> {
    if sub_no_config && !sub_has_any_config_field(target_sub, sub_no_config) {
        return Vec::new();
    }
    let mut inner = build_default_json_scope(
        target_sub.fields,
        target_sub.subcommands,
        sub_no_config,
        redacted,
        None,
        false,
    );
    for key in path_keys.iter().rev() {
        inner = vec![(
            key.clone(),
            RenderedEntry {
                node: RenderedNode::Table(inner),
                provenance: "default".into(),
            },
        )];
    }
    inner
}

/// Renders a JSON Schema Draft 2020-12 document describing configuration files
/// for `spec`.
pub fn render_schema(spec: &CommandSpec) -> String {
    render_schema_scoped(spec, &[])
}

/// Renders a JSON Schema Draft 2020-12 document for `spec`, scoped to
/// `subcommand_path` when non-empty.
pub(crate) fn render_schema_scoped(spec: &CommandSpec, subcommand_path: &[String]) -> String {
    let active = resolve_help_subs(spec, subcommand_path);
    let mut title = spec.name.to_owned();
    for sub in &active {
        title.push(' ');
        title.push_str(sub.name);
    }

    let mut root_props: Vec<(String, JsonNode)> = vec![
        (
            "$schema".to_owned(),
            JsonNode::Str("https://json-schema.org/draft/2020-12/schema".to_owned()),
        ),
        ("title".to_owned(), JsonNode::Str(title)),
    ];

    let scope_obj = if let Some(&target) = active.last() {
        if !target.about.is_empty() {
            root_props.push((
                "description".to_owned(),
                JsonNode::Str(target.about.to_owned()),
            ));
        }
        let sub_no_config = spec.no_config || active.iter().any(|s| s.no_config);
        let mut inner = build_scope_schema_object(
            target.fields,
            target.subcommands,
            sub_no_config,
            spec.redacted,
            false,
        );
        for sub in active.iter().rev() {
            let wrapper = vec![
                ("type".to_owned(), JsonNode::Str("object".to_owned())),
                (
                    "properties".to_owned(),
                    JsonNode::Object(vec![(sub.config_key.to_owned(), inner)]),
                ),
                ("additionalProperties".to_owned(), JsonNode::Bool(false)),
            ];
            inner = JsonNode::Object(wrapper);
        }
        inner
    } else {
        if !spec.about.is_empty() {
            root_props.push((
                "description".to_owned(),
                JsonNode::Str(spec.about.to_owned()),
            ));
        }
        build_scope_schema_object(
            spec.fields,
            spec.subcommands,
            spec.no_config,
            spec.redacted,
            false,
        )
    };

    if let JsonNode::Object(fields) = scope_obj {
        root_props.extend(fields);
    }

    let mut out = String::new();
    emit_json_node(&mut out, &JsonNode::Object(root_props), 0);
    out.push('\n');
    out
}

enum JsonNode {
    Null,
    Bool(bool),
    Int(i128),
    Uint(u128),
    Float(f64),
    Str(String),
    Array(Vec<JsonNode>),
    Object(Vec<(String, JsonNode)>),
}

fn emit_json_node(out: &mut String, node: &JsonNode, indent: usize) {
    match node {
        JsonNode::Null => out.push_str("null"),
        JsonNode::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        JsonNode::Int(v) => {
            let _ = write!(out, "{v}");
        }
        JsonNode::Uint(v) => {
            let _ = write!(out, "{v}");
        }
        JsonNode::Float(v) => {
            if v.is_finite() {
                out.push_str(&format_finite_float(*v));
            } else {
                out.push_str("null");
            }
        }
        JsonNode::Str(s) => push_quoted_string(out, s),
        JsonNode::Array(items) if items.is_empty() => out.push_str("[]"),
        JsonNode::Array(items) => {
            let simple = items.iter().all(|item| {
                matches!(
                    item,
                    JsonNode::Null
                        | JsonNode::Bool(_)
                        | JsonNode::Int(_)
                        | JsonNode::Uint(_)
                        | JsonNode::Float(_)
                        | JsonNode::Str(_)
                )
            });
            if simple {
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    emit_json_node(out, item, indent);
                }
                out.push(']');
            } else {
                out.push_str("[\n");
                let child_indent = indent + 2;
                for (i, item) in items.iter().enumerate() {
                    push_indent(out, child_indent);
                    emit_json_node(out, item, child_indent);
                    if i + 1 < items.len() {
                        out.push(',');
                    }
                    out.push('\n');
                }
                push_indent(out, indent);
                out.push(']');
            }
        }
        JsonNode::Object(entries) if entries.is_empty() => out.push_str("{}"),
        JsonNode::Object(entries) => {
            out.push_str("{\n");
            let child_indent = indent + 2;
            for (i, (k, v)) in entries.iter().enumerate() {
                push_indent(out, child_indent);
                push_quoted_string(out, k);
                out.push_str(": ");
                emit_json_node(out, v, child_indent);
                if i + 1 < entries.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            push_indent(out, indent);
            out.push('}');
        }
    }
}

fn rendered_node_to_json_node(node: &RenderedNode) -> Option<JsonNode> {
    match node {
        RenderedNode::Table(children) => {
            let mut entries = Vec::with_capacity(children.len());
            for (k, v) in children {
                entries.push((k.clone(), rendered_node_to_json_node(&v.node)?));
            }
            Some(JsonNode::Object(entries))
        }
        RenderedNode::List(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(rendered_value_to_json_node(item)?);
            }
            Some(JsonNode::Array(out))
        }
        RenderedNode::Value(val) => rendered_value_to_json_node(val),
    }
}

fn rendered_value_to_json_node(val: &RenderedValue) -> Option<JsonNode> {
    match val {
        RenderedValue::String(s) => Some(JsonNode::Str(s.clone())),
        RenderedValue::Int(v) => Some(JsonNode::Int(*v)),
        RenderedValue::Uint(v) => Some(JsonNode::Uint(*v)),
        RenderedValue::Float(v) => v.is_finite().then_some(JsonNode::Float(*v)),
        RenderedValue::Bool(b) => Some(JsonNode::Bool(*b)),
        RenderedValue::Null => Some(JsonNode::Null),
        RenderedValue::List(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(rendered_value_to_json_node(item)?);
            }
            Some(JsonNode::Array(out))
        }
        RenderedValue::EmptyTable => Some(JsonNode::Object(Vec::new())),
    }
}

fn build_scope_schema_object(
    fields: &[FieldSpec],
    subcommands: &[SubcommandSpec],
    scope_no_config: bool,
    redacted: &'static str,
    parent_secret: bool,
) -> JsonNode {
    let mut properties: Vec<(String, JsonNode)> = Vec::new();
    let mut required: Vec<JsonNode> = Vec::new();

    for field in fields {
        if !field_accepts_config(field, scope_no_config) {
            continue;
        }
        let allows = field.allows_config_in(scope_no_config);
        let schema = build_field_schema(field, !allows, redacted, parent_secret);
        properties.push((field.name.to_owned(), schema));
        if allows && field.required && !field.type_spec.is_optional() {
            required.push(JsonNode::Str(field.name.to_owned()));
        }
    }

    for sub in subcommands {
        if sub.is_external || sub.hidden {
            continue;
        }
        let sub_no_config = scope_no_config || sub.no_config;
        if sub_no_config && !sub_has_any_config_field(sub, sub_no_config) {
            continue;
        }
        let mut sub_obj = match build_scope_schema_object(
            sub.fields,
            sub.subcommands,
            sub_no_config,
            redacted,
            parent_secret,
        ) {
            JsonNode::Object(v) => v,
            _ => Vec::new(),
        };
        let mut meta = Vec::new();
        if !sub.about.is_empty() {
            meta.push((
                "description".to_owned(),
                JsonNode::Str(sub.about.to_owned()),
            ));
        }
        if sub.deprecated.is_some() {
            meta.push(("deprecated".to_owned(), JsonNode::Bool(true)));
        }
        meta.append(&mut sub_obj);
        properties.push((sub.config_key.to_owned(), JsonNode::Object(meta)));
    }

    let mut obj = vec![
        ("type".to_owned(), JsonNode::Str("object".to_owned())),
        ("properties".to_owned(), JsonNode::Object(properties)),
    ];
    if !required.is_empty() {
        obj.push(("required".to_owned(), JsonNode::Array(required)));
    }
    obj.push(("additionalProperties".to_owned(), JsonNode::Bool(false)));
    JsonNode::Object(obj)
}

fn build_field_schema(
    field: &FieldSpec,
    child_no_config: bool,
    redacted: &'static str,
    parent_secret: bool,
) -> JsonNode {
    let is_secret = parent_secret || field.secret || field.type_spec.is_secret();
    let is_optional = field.type_spec.is_optional();
    let mut base = build_type_schema(
        field.type_spec.unwrap_wrappers(),
        field.constraints,
        child_no_config,
        redacted,
        is_secret,
    );

    if is_optional {
        base = JsonNode::Object(vec![(
            "anyOf".to_owned(),
            JsonNode::Array(vec![
                base,
                JsonNode::Object(vec![("type".to_owned(), JsonNode::Str("null".to_owned()))]),
            ]),
        )]);
    }

    let mut entries = match base {
        JsonNode::Object(v) => v,
        _ => Vec::new(),
    };
    let mut prefix = Vec::new();
    if !field.doc.is_empty() {
        prefix.push((
            "description".to_owned(),
            JsonNode::Str(field.doc.to_owned()),
        ));
    }
    if field.deprecated.is_some() {
        prefix.push(("deprecated".to_owned(), JsonNode::Bool(true)));
    }
    if is_secret {
        prefix.push(("writeOnly".to_owned(), JsonNode::Bool(true)));
    }
    prefix.append(&mut entries);

    if !is_secret
        && !field.type_spec.contains_secret()
        && let Some(def_entry) = resolve_default_entry(field, redacted)
        && let Some(def_json) = rendered_node_to_json_node(&def_entry.node)
    {
        prefix.push(("default".to_owned(), def_json));
    }
    JsonNode::Object(prefix)
}

#[derive(Clone, Copy)]
enum SchemaInt {
    Signed(i128),
    Unsigned(u128),
}

impl SchemaInt {
    fn to_json(self) -> JsonNode {
        match self {
            Self::Signed(v) => JsonNode::Int(v),
            Self::Unsigned(v) => JsonNode::Uint(v),
        }
    }

    fn cmp_val(self, other: Self) -> std::cmp::Ordering {
        match (self, other) {
            (Self::Signed(a), Self::Signed(b)) => a.cmp(&b),
            (Self::Unsigned(a), Self::Unsigned(b)) => a.cmp(&b),
            (Self::Signed(a), Self::Unsigned(b)) => {
                if a < 0 {
                    std::cmp::Ordering::Less
                } else {
                    (a as u128).cmp(&b)
                }
            }
            (Self::Unsigned(a), Self::Signed(b)) => {
                if b < 0 {
                    std::cmp::Ordering::Greater
                } else {
                    a.cmp(&(b as u128))
                }
            }
        }
    }
}

fn int_bit_bounds(bits: &str) -> (Option<SchemaInt>, Option<SchemaInt>) {
    match bits {
        "i8" => (
            Some(SchemaInt::Signed(i128::from(i8::MIN))),
            Some(SchemaInt::Signed(i128::from(i8::MAX))),
        ),
        "i16" => (
            Some(SchemaInt::Signed(i128::from(i16::MIN))),
            Some(SchemaInt::Signed(i128::from(i16::MAX))),
        ),
        "i32" => (
            Some(SchemaInt::Signed(i128::from(i32::MIN))),
            Some(SchemaInt::Signed(i128::from(i32::MAX))),
        ),
        "i64" => (
            Some(SchemaInt::Signed(i128::from(i64::MIN))),
            Some(SchemaInt::Signed(i128::from(i64::MAX))),
        ),
        "i128" => (
            Some(SchemaInt::Signed(i128::MIN)),
            Some(SchemaInt::Signed(i128::MAX)),
        ),
        "u8" => (
            Some(SchemaInt::Unsigned(0)),
            Some(SchemaInt::Unsigned(u128::from(u8::MAX))),
        ),
        "u16" => (
            Some(SchemaInt::Unsigned(0)),
            Some(SchemaInt::Unsigned(u128::from(u16::MAX))),
        ),
        "u32" => (
            Some(SchemaInt::Unsigned(0)),
            Some(SchemaInt::Unsigned(u128::from(u32::MAX))),
        ),
        "u64" => (
            Some(SchemaInt::Unsigned(0)),
            Some(SchemaInt::Unsigned(u128::from(u64::MAX))),
        ),
        "u128" => (
            Some(SchemaInt::Unsigned(0)),
            Some(SchemaInt::Unsigned(u128::MAX)),
        ),
        "usize" => (Some(SchemaInt::Unsigned(0)), None),
        _ => (None, None),
    }
}

fn build_type_schema(
    ty: &TypeSpec,
    constraints: &[Constraint],
    scope_no_config: bool,
    redacted: &'static str,
    parent_secret: bool,
) -> JsonNode {
    match ty {
        TypeSpec::Bool => JsonNode::Object(vec![(
            "type".to_owned(),
            JsonNode::Str("boolean".to_owned()),
        )]),
        TypeSpec::Integer(bits) => {
            let (mut min_v, mut max_v) = int_bit_bounds(bits);
            let mut gt_v: Option<SchemaInt> = None;
            let mut lt_v: Option<SchemaInt> = None;
            for c in constraints {
                match *c {
                    Constraint::MinI128(v) => {
                        let s = SchemaInt::Signed(v);
                        min_v = Some(match min_v {
                            Some(cur) if cur.cmp_val(s) == std::cmp::Ordering::Greater => cur,
                            _ => s,
                        });
                    }
                    Constraint::MinU128(v) => {
                        let s = SchemaInt::Unsigned(v);
                        min_v = Some(match min_v {
                            Some(cur) if cur.cmp_val(s) == std::cmp::Ordering::Greater => cur,
                            _ => s,
                        });
                    }
                    Constraint::MaxI128(v) => {
                        let s = SchemaInt::Signed(v);
                        max_v = Some(match max_v {
                            Some(cur) if cur.cmp_val(s) == std::cmp::Ordering::Less => cur,
                            _ => s,
                        });
                    }
                    Constraint::MaxU128(v) => {
                        let s = SchemaInt::Unsigned(v);
                        max_v = Some(match max_v {
                            Some(cur) if cur.cmp_val(s) == std::cmp::Ordering::Less => cur,
                            _ => s,
                        });
                    }
                    Constraint::GtI128(v) => {
                        let s = SchemaInt::Signed(v);
                        gt_v = Some(match gt_v {
                            Some(cur) if cur.cmp_val(s) == std::cmp::Ordering::Greater => cur,
                            _ => s,
                        });
                    }
                    Constraint::GtU128(v) => {
                        let s = SchemaInt::Unsigned(v);
                        gt_v = Some(match gt_v {
                            Some(cur) if cur.cmp_val(s) == std::cmp::Ordering::Greater => cur,
                            _ => s,
                        });
                    }
                    Constraint::LtI128(v) => {
                        let s = SchemaInt::Signed(v);
                        lt_v = Some(match lt_v {
                            Some(cur) if cur.cmp_val(s) == std::cmp::Ordering::Less => cur,
                            _ => s,
                        });
                    }
                    Constraint::LtU128(v) => {
                        let s = SchemaInt::Unsigned(v);
                        lt_v = Some(match lt_v {
                            Some(cur) if cur.cmp_val(s) == std::cmp::Ordering::Less => cur,
                            _ => s,
                        });
                    }
                    _ => {}
                }
            }
            let mut obj = vec![("type".to_owned(), JsonNode::Str("integer".to_owned()))];
            if let Some(gt) = gt_v {
                if let Some(min) = min_v
                    && min.cmp_val(gt) == std::cmp::Ordering::Greater
                {
                    obj.push(("minimum".to_owned(), min.to_json()));
                } else {
                    obj.push(("exclusiveMinimum".to_owned(), gt.to_json()));
                }
            } else if let Some(min) = min_v {
                obj.push(("minimum".to_owned(), min.to_json()));
            }
            if let Some(lt) = lt_v {
                if let Some(max) = max_v
                    && max.cmp_val(lt) == std::cmp::Ordering::Less
                {
                    obj.push(("maximum".to_owned(), max.to_json()));
                } else {
                    obj.push(("exclusiveMaximum".to_owned(), lt.to_json()));
                }
            } else if let Some(max) = max_v {
                obj.push(("maximum".to_owned(), max.to_json()));
            }
            JsonNode::Object(obj)
        }
        TypeSpec::Float(_) => {
            let mut obj = vec![("type".to_owned(), JsonNode::Str("number".to_owned()))];
            for c in constraints {
                match *c {
                    Constraint::MinF64(v) if v.is_finite() => {
                        obj.push(("minimum".to_owned(), JsonNode::Float(v)));
                    }
                    Constraint::MaxF64(v) if v.is_finite() => {
                        obj.push(("maximum".to_owned(), JsonNode::Float(v)));
                    }
                    Constraint::GtF64(v) if v.is_finite() => {
                        obj.push(("exclusiveMinimum".to_owned(), JsonNode::Float(v)));
                    }
                    Constraint::LtF64(v) if v.is_finite() => {
                        obj.push(("exclusiveMaximum".to_owned(), JsonNode::Float(v)));
                    }
                    _ => {}
                }
            }
            JsonNode::Object(obj)
        }
        TypeSpec::Char => JsonNode::Object(vec![
            ("type".to_owned(), JsonNode::Str("string".to_owned())),
            ("minLength".to_owned(), JsonNode::Uint(1)),
            ("maxLength".to_owned(), JsonNode::Uint(1)),
        ]),
        TypeSpec::String | TypeSpec::Path | TypeSpec::Written | TypeSpec::Custom(_) => {
            let mut obj = vec![("type".to_owned(), JsonNode::Str("string".to_owned()))];
            let (min_len, max_len, _) = extract_len_unique(constraints);
            if let Some(min) = min_len {
                obj.push(("minLength".to_owned(), JsonNode::Uint(min as u128)));
            }
            if let Some(max) = max_len {
                obj.push(("maxLength".to_owned(), JsonNode::Uint(max as u128)));
            }
            JsonNode::Object(obj)
        }
        TypeSpec::Optional(inner) => {
            let inner_schema =
                build_type_schema(inner, constraints, scope_no_config, redacted, parent_secret);
            JsonNode::Object(vec![(
                "anyOf".to_owned(),
                JsonNode::Array(vec![
                    inner_schema,
                    JsonNode::Object(vec![("type".to_owned(), JsonNode::Str("null".to_owned()))]),
                ]),
            )])
        }
        TypeSpec::Secret(inner) => {
            let mut obj =
                match build_type_schema(inner, constraints, scope_no_config, redacted, true) {
                    JsonNode::Object(v) => v,
                    _ => Vec::new(),
                };
            if !obj.iter().any(|(k, _)| k == "writeOnly") {
                obj.push(("writeOnly".to_owned(), JsonNode::Bool(true)));
            }
            JsonNode::Object(obj)
        }
        TypeSpec::List(elem) => {
            let elem_schema =
                build_type_schema(elem, &[], scope_no_config, redacted, parent_secret);
            let mut obj = vec![
                ("type".to_owned(), JsonNode::Str("array".to_owned())),
                ("items".to_owned(), elem_schema),
            ];
            let (min_len, max_len, unique) = extract_len_unique(constraints);
            if let Some(min) = min_len {
                obj.push(("minItems".to_owned(), JsonNode::Uint(min as u128)));
            }
            if let Some(max) = max_len {
                obj.push(("maxItems".to_owned(), JsonNode::Uint(max as u128)));
            }
            if unique {
                obj.push(("uniqueItems".to_owned(), JsonNode::Bool(true)));
            }
            JsonNode::Object(obj)
        }
        TypeSpec::Map(val_ty) => {
            let val_schema =
                build_type_schema(val_ty, &[], scope_no_config, redacted, parent_secret);
            let mut obj = vec![
                ("type".to_owned(), JsonNode::Str("object".to_owned())),
                ("additionalProperties".to_owned(), val_schema),
            ];
            let (min_len, max_len, _) = extract_len_unique(constraints);
            if let Some(min) = min_len {
                obj.push(("minProperties".to_owned(), JsonNode::Uint(min as u128)));
            }
            if let Some(max) = max_len {
                obj.push(("maxProperties".to_owned(), JsonNode::Uint(max as u128)));
            }
            JsonNode::Object(obj)
        }
        TypeSpec::Tuple(elems) => {
            let prefix_items: Vec<JsonNode> = elems
                .iter()
                .map(|e| build_type_schema(e, &[], scope_no_config, redacted, parent_secret))
                .collect();
            let count = elems.len() as u128;
            JsonNode::Object(vec![
                ("type".to_owned(), JsonNode::Str("array".to_owned())),
                ("prefixItems".to_owned(), JsonNode::Array(prefix_items)),
                ("minItems".to_owned(), JsonNode::Uint(count)),
                ("maxItems".to_owned(), JsonNode::Uint(count)),
                ("items".to_owned(), JsonNode::Bool(false)),
            ])
        }
        TypeSpec::Enum(variants) => {
            if variants.iter().all(|v| v.payload.is_none()) {
                let vals = variants
                    .iter()
                    .map(|v| JsonNode::Str(v.name.to_owned()))
                    .collect();
                JsonNode::Object(vec![
                    ("type".to_owned(), JsonNode::Str("string".to_owned())),
                    ("enum".to_owned(), JsonNode::Array(vals)),
                ])
            } else {
                let branches: Vec<JsonNode> = variants
                    .iter()
                    .map(|v| {
                        let mut b = Vec::new();
                        if !v.doc.is_empty() {
                            b.push(("description".to_owned(), JsonNode::Str(v.doc.to_owned())));
                        }
                        if v.deprecated.is_some() {
                            b.push(("deprecated".to_owned(), JsonNode::Bool(true)));
                        }
                        match v.payload {
                            None => {
                                b.push(("const".to_owned(), JsonNode::Str(v.name.to_owned())));
                            }
                            Some(payload_ty) => {
                                let p_schema = build_type_schema(
                                    payload_ty,
                                    &[],
                                    scope_no_config,
                                    redacted,
                                    parent_secret,
                                );
                                b.push(("type".to_owned(), JsonNode::Str("object".to_owned())));
                                b.push((
                                    "properties".to_owned(),
                                    JsonNode::Object(vec![(v.name.to_owned(), p_schema)]),
                                ));
                                b.push((
                                    "required".to_owned(),
                                    JsonNode::Array(vec![JsonNode::Str(v.name.to_owned())]),
                                ));
                                b.push(("additionalProperties".to_owned(), JsonNode::Bool(false)));
                            }
                        }
                        JsonNode::Object(b)
                    })
                    .collect();
                JsonNode::Object(vec![("oneOf".to_owned(), JsonNode::Array(branches))])
            }
        }
        TypeSpec::Struct(fields) => {
            build_scope_schema_object(fields, &[], scope_no_config, redacted, parent_secret)
        }
    }
}

fn extract_len_unique(constraints: &[Constraint]) -> (Option<usize>, Option<usize>, bool) {
    let mut min_len: Option<usize> = None;
    let mut max_len: Option<usize> = None;
    let mut unique = false;
    for c in constraints {
        match *c {
            Constraint::NonEmpty => {
                min_len = Some(min_len.map_or(1, |m| m.max(1)));
            }
            Constraint::MinLen(n) => {
                min_len = Some(min_len.map_or(n, |m| m.max(n)));
            }
            Constraint::MaxLen(n) => {
                max_len = Some(max_len.map_or(n, |m| m.min(n)));
            }
            Constraint::Unique => unique = true,
            _ => {}
        }
    }
    (min_len, max_len, unique)
}

/// Serializes a format-agnostic [`Table`] as TOML.
#[cfg(feature = "toml")]
pub(crate) fn serialize_table_toml(table: &Table) -> Result<String, Error> {
    let entries = table_to_rendered_entries(table);
    let mut out = String::new();
    emit_toml_table_inner(&mut out, &[], &entries, false)?;
    Ok(out)
}

/// Serializes a format-agnostic [`Table`] as pretty-printed RFC 8259 JSON.
#[cfg(feature = "json")]
pub(crate) fn serialize_table_json(table: &Table) -> Result<String, Error> {
    let entries = table_to_rendered_entries(table);
    let mut out = String::new();
    emit_json_table(&mut out, &entries, 0)?;
    out.push('\n');
    Ok(out)
}

/// Serializes a format-agnostic [`Table`] as YAML 1.2.
#[cfg(feature = "yaml")]
pub(crate) fn serialize_table_yaml(table: &Table) -> Result<String, Error> {
    let entries = table_to_rendered_entries(table);
    let mut out = String::new();
    emit_yaml_table(&mut out, &entries, 0, false);
    Ok(out)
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

enum OutputFormat<'a> {
    Toml,
    Json,
    #[cfg(feature = "yaml")]
    Yaml,
    Custom {
        ext: String,
        format: &'a dyn ConfigFormat,
    },
}

fn parse_output_format<'a>(
    format: Option<&str>,
    formats: Option<&'a FormatRegistry>,
) -> Result<OutputFormat<'a>, Error> {
    let lowered = format.map(str::to_ascii_lowercase);
    match lowered.as_deref() {
        None | Some("toml") => Ok(OutputFormat::Toml),
        Some("json") => Ok(OutputFormat::Json),
        #[cfg(feature = "yaml")]
        Some("yaml" | "yml") => Ok(OutputFormat::Yaml),
        Some(other) => {
            if let Some(fmt) = formats.and_then(|reg| reg.for_extension(other)) {
                return Ok(OutputFormat::Custom {
                    ext: other.to_owned(),
                    format: fmt,
                });
            }
            let expected = {
                #[cfg(feature = "yaml")]
                {
                    "`toml`, `json`, or `yaml`"
                }
                #[cfg(not(feature = "yaml"))]
                {
                    "`toml` or `json`"
                }
            };
            Err(Error::from_issue(Issue::new(
                ErrorKind::Usage,
                format!("unknown config output format `{other}` (expected {expected})"),
            )))
        }
    }
}

/// Internal annotated node used for TOML, JSON, and YAML rendering.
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
    build_scope_view(
        spec.fields,
        spec.subcommands,
        active_subcommands,
        tree,
        spec.no_config,
        spec.redacted,
    )
}

fn build_scope_view(
    fields: &[FieldSpec],
    subcommands: &[SubcommandSpec],
    active_subcommands: &[String],
    table: &Table,
    scope_no_config: bool,
    redacted: &'static str,
) -> Vec<(String, RenderedEntry)> {
    let mut items = Vec::new();
    let mut emitted = std::collections::BTreeSet::new();
    let has_verbosity_pack = fields.iter().any(|f| f.name == "verbose" && f.countable)
        && fields.iter().any(|f| f.name == "verbosity");

    // Omit CLI-only / env-only / `no_config` fields so generated configs can be
    // loaded back with `-c`.
    for field in fields {
        emitted.insert(field.name);
        if !field_accepts_config(field, scope_no_config) {
            continue;
        }
        let allows = field.allows_config_in(scope_no_config);
        if has_verbosity_pack
            && allows
            && field.name == "verbosity"
            && let Some((level, winner)) = crate::packs::resolve_verbosity_for_render(table)
        {
            items.push((
                field.name.to_owned(),
                RenderedEntry {
                    node: RenderedNode::Value(RenderedValue::String(level.as_str().to_owned())),
                    provenance: winner.from.provenance(winner.at, false),
                },
            ));
            continue;
        }
        if let Some(entry) = table.get(field.name) {
            let Some(rendered) = render_entry_in_scope(
                entry,
                Some(&field.type_spec),
                field.secret,
                !allows,
                redacted,
            ) else {
                continue;
            };
            let skip_empty_struct = matches!(&rendered.node, RenderedNode::Table(c) if c.is_empty())
                && matches!(field.type_spec.unwrap_wrappers(), TypeSpec::Struct(nested) if !nested.is_empty());
            if !skip_empty_struct {
                items.push((field.name.to_owned(), rendered));
            }
        } else if !field.type_spec.is_optional()
            && !field.required
            && let TypeSpec::Struct(nested) = field.type_spec.unwrap_wrappers()
        {
            // All-defaulted omitted nested struct: expand its schema defaults.
            let empty = Table::new();
            let children = build_scope_view(nested, &[], &[], &empty, !allows, redacted);
            if !children.is_empty() {
                items.push((
                    field.name.to_owned(),
                    RenderedEntry {
                        node: RenderedNode::Table(children),
                        provenance: "default".into(),
                    },
                ));
            }
        } else if allows && let Some(rendered) = resolve_default_entry(field, redacted) {
            items.push((field.name.to_owned(), rendered));
        }
    }

    if let Some((head, tail)) = active_subcommands.split_first()
        && let Some(sub) = subcommands.iter().find(|s| s.config_key == head)
    {
        emitted.insert(sub.config_key);
        let sub_no_config = scope_no_config || sub.no_config;
        let empty = Table::new();
        let (sub_table, prov) = match table.get(head) {
            Some(entry) => match &entry.node {
                Node::Table(t) => (t, entry.from.provenance(entry.at, false)),
                _ => (&empty, entry.from.provenance(entry.at, false)),
            },
            None => (&empty, "default".into()),
        };
        let children = build_scope_view(
            sub.fields,
            sub.subcommands,
            tail,
            sub_table,
            sub_no_config,
            redacted,
        );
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

    for (key, entry) in table {
        if emitted.contains(key.as_str()) {
            continue;
        }
        if subcommands.iter().any(|s| s.config_key == key) {
            continue;
        }
        if let Some(rendered) = render_entry_in_scope(entry, None, false, scope_no_config, redacted)
        {
            items.push((key.clone(), rendered));
        }
    }

    items
}

fn render_entry_in_scope(
    entry: &Entry,
    ty: Option<&TypeSpec>,
    is_secret: bool,
    scope_no_config: bool,
    redacted: &'static str,
) -> Option<RenderedEntry> {
    let secret = is_secret || ty.is_some_and(TypeSpec::is_secret);
    let prov_secret = secret || ty.is_some_and(TypeSpec::contains_secret);
    let prov = entry.from.provenance(entry.at, prov_secret);
    if secret {
        if scope_no_config {
            return None;
        }
        return Some(RenderedEntry {
            node: RenderedNode::Value(RenderedValue::String(redacted.to_owned())),
            provenance: prov,
        });
    }

    let inner_ty = ty.map(TypeSpec::unwrap_wrappers);
    let node = match &entry.node {
        Node::Table(map) => {
            let children: Vec<(String, RenderedEntry)> = match inner_ty {
                Some(TypeSpec::Struct(fields)) => {
                    build_scope_view(fields, &[], &[], map, scope_no_config, redacted)
                }
                Some(TypeSpec::Map(val_ty)) => map
                    .iter()
                    .filter_map(|(k, v)| {
                        render_entry_in_scope(v, Some(val_ty), false, scope_no_config, redacted)
                            .map(|r| (k.clone(), r))
                    })
                    .collect(),
                Some(TypeSpec::Enum(variants)) => map
                    .iter()
                    .filter_map(|(k, v)| {
                        let payload_ty = variants
                            .iter()
                            .find(|var| var.name == k)
                            .and_then(|var| var.payload);
                        render_entry_in_scope(v, payload_ty, false, scope_no_config, redacted)
                            .map(|r| (k.clone(), r))
                    })
                    .collect(),
                _ if scope_no_config => return None,
                _ => map
                    .iter()
                    .filter_map(|(k, v)| {
                        render_entry_in_scope(v, None, false, false, redacted)
                            .map(|r| (k.clone(), r))
                    })
                    .collect(),
            };
            if scope_no_config && children.is_empty() {
                return None;
            }
            RenderedNode::Table(children)
        }
        Node::List(list) => {
            if scope_no_config {
                return None;
            }
            let values = match inner_ty {
                Some(TypeSpec::List(elem)) => list
                    .iter()
                    .map(|item| entry_to_rendered_value(item, Some(*elem), redacted))
                    .collect(),
                Some(TypeSpec::Tuple(elems)) => list
                    .iter()
                    .enumerate()
                    .map(|(i, item)| entry_to_rendered_value(item, elems.get(i), redacted))
                    .collect(),
                _ => list
                    .iter()
                    .map(|item| entry_to_rendered_value(item, None, redacted))
                    .collect(),
            };
            RenderedNode::List(values)
        }
        Node::Scalar(_) | Node::Typed { .. } => {
            if scope_no_config {
                return None;
            }
            RenderedNode::Value(entry_to_rendered_value(entry, inner_ty, redacted))
        }
    };

    Some(RenderedEntry {
        node,
        provenance: prov,
    })
}

fn entry_to_rendered_value(
    entry: &Entry,
    ty: Option<&TypeSpec>,
    redacted: &'static str,
) -> RenderedValue {
    if ty.is_some_and(TypeSpec::is_secret) {
        return RenderedValue::String(redacted.to_owned());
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
                    .map(|i| entry_to_rendered_value(i, Some(*elem), redacted))
                    .collect(),
            ),
            Some(TypeSpec::Tuple(elems)) => RenderedValue::List(
                items
                    .iter()
                    .enumerate()
                    .map(|(idx, i)| entry_to_rendered_value(i, elems.get(idx), redacted))
                    .collect(),
            ),
            _ => RenderedValue::List(
                items
                    .iter()
                    .map(|i| entry_to_rendered_value(i, None, redacted))
                    .collect(),
            ),
        },
        Node::Table(_) => {
            if ty.is_some_and(TypeSpec::contains_secret) {
                RenderedValue::String(redacted.to_owned())
            } else {
                RenderedValue::String("{...}".into())
            }
        }
    }
}

fn eval_field_default_node(field: &FieldSpec) -> Option<Node> {
    if let Some(eval) = field.default_value {
        return eval();
    }
    #[cfg(feature = "json")]
    if let Some(raw_json) = field.default_json {
        let origin = crate::tree::Origin::default_origin();
        if let Ok(node) = crate::format::json::parse_value(raw_json, &origin) {
            if matches!(node, Node::Scalar(Scalar::Null)) && field.type_spec.is_optional() {
                return None;
            }
            return Some(node);
        }
    }
    None
}

fn resolve_default_entry(field: &FieldSpec, redacted: &'static str) -> Option<RenderedEntry> {
    if field.secret || field.type_spec.is_secret() {
        return field
            .default_display
            .filter(|def| !(field.type_spec.is_optional() && matches!(*def, "default" | "None")))
            .map(|_| RenderedEntry {
                node: RenderedNode::Value(RenderedValue::String(redacted.to_owned())),
                provenance: "default".into(),
            });
    }
    if field.default_value.is_some() || field.default_json.is_some() {
        if let Some(node) = eval_field_default_node(field) {
            if matches!(field.type_spec.unwrap_wrappers(), TypeSpec::Map(_))
                && matches!(&node, Node::Table(t) if t.is_empty())
            {
                return Some(RenderedEntry {
                    node: RenderedNode::Value(RenderedValue::EmptyTable),
                    provenance: "default".into(),
                });
            }
            let entry = Entry::new(node, crate::tree::Origin::default_origin(), None);
            return render_entry_in_scope(&entry, Some(&field.type_spec), false, false, redacted);
        }
        if field.type_spec.is_optional() {
            return None;
        }
    }
    let def = field.default_display?;
    if field.type_spec.is_optional() && matches!(def, "default" | "None") {
        return None;
    }
    if field.type_spec.contains_secret() {
        return match field.type_spec.unwrap_wrappers() {
            TypeSpec::List(_) if matches!(def, "default" | "[]") => Some(RenderedEntry {
                node: RenderedNode::Value(RenderedValue::List(Vec::new())),
                provenance: "default".into(),
            }),
            TypeSpec::Map(_) if matches!(def, "default" | "{}") => Some(RenderedEntry {
                node: RenderedNode::Value(RenderedValue::EmptyTable),
                provenance: "default".into(),
            }),
            _ => None,
        };
    }
    try_parse_default_value(def, &field.type_spec).map(|val| RenderedEntry {
        node: RenderedNode::Value(val),
        provenance: "default".into(),
    })
}

pub(crate) fn resolve_default_help_text(field: &FieldSpec, redacted: &str) -> Option<String> {
    if field.secret || field.type_spec.is_secret() {
        return field
            .default_display
            .filter(|def| !(field.type_spec.is_optional() && matches!(*def, "default" | "None")))
            .map(|_| redacted.to_owned());
    }
    if field.default_value.is_some() || field.default_json.is_some() {
        if let Some(node) = eval_field_default_node(field) {
            return Some(format_node_for_help(
                &node,
                Some(&field.type_spec),
                redacted,
            ));
        }
        if field.type_spec.is_optional()
            && matches!(field.default_display, None | Some("default" | "None"))
        {
            return None;
        }
    }
    let def = field.default_display?;
    if field.type_spec.is_optional() && matches!(def, "default" | "None") {
        return None;
    }
    if field.type_spec.contains_secret() {
        return Some(match field.type_spec.unwrap_wrappers() {
            TypeSpec::List(_) if matches!(def, "default" | "[]") => "[]".to_owned(),
            TypeSpec::Map(_) if matches!(def, "default" | "{}") => "{}".to_owned(),
            _ => redacted.to_owned(),
        });
    }
    Some(format_default_display(def, &field.type_spec))
}

fn format_node_for_help(node: &Node, ty: Option<&TypeSpec>, redacted: &str) -> String {
    if ty.is_some_and(TypeSpec::is_secret) {
        return redacted.to_owned();
    }
    let inner_ty = ty.map(TypeSpec::unwrap_wrappers);
    match node {
        Node::Scalar(Scalar::String(s)) => s.clone(),
        Node::Scalar(Scalar::OsString(s)) => s.to_string_lossy().into_owned(),
        Node::Scalar(Scalar::Int(v)) => v.to_string(),
        Node::Scalar(Scalar::Uint(v)) => v.to_string(),
        Node::Scalar(Scalar::Float(v)) => v.to_string(),
        Node::Scalar(Scalar::Bool(b)) => b.to_string(),
        Node::Scalar(Scalar::Null) => "null".to_owned(),
        Node::Typed { value, .. } => value.clone(),
        Node::List(items) => {
            let parts: Vec<String> = items
                .iter()
                .enumerate()
                .map(|(i, e)| {
                    let elem_ty = match inner_ty {
                        Some(TypeSpec::List(elem)) => Some(*elem),
                        Some(TypeSpec::Tuple(elems)) => elems.get(i),
                        _ => None,
                    };
                    format_node_for_help(&e.node, elem_ty, redacted)
                })
                .collect();
            format!("[{}]", parts.join(", "))
        }
        Node::Table(map) if map.is_empty() => "{}".to_owned(),
        Node::Table(map) => {
            let parts: Vec<String> = map
                .iter()
                .map(|(k, v)| {
                    let child_ty = match inner_ty {
                        Some(TypeSpec::Map(val_ty)) => Some(*val_ty),
                        Some(TypeSpec::Struct(fields)) => {
                            fields.iter().find(|f| f.name == k).map(|f| &f.type_spec)
                        }
                        Some(TypeSpec::Enum(variants)) => variants
                            .iter()
                            .find(|var| var.name == k)
                            .and_then(|var| var.payload),
                        _ => None,
                    };
                    let child_secret = matches!(
                        inner_ty,
                        Some(TypeSpec::Struct(fields))
                            if fields.iter().any(|f| f.name == k && f.secret)
                    );
                    let val = if child_secret {
                        redacted.to_owned()
                    } else {
                        format_node_for_help(&v.node, child_ty, redacted)
                    };
                    format!("{k} = {val}")
                })
                .collect();
            format!("{{{}}}", parts.join(", "))
        }
    }
}

fn format_toml_inline_table(children: &[(String, RenderedEntry)]) -> String {
    let parts: Vec<String> = children
        .iter()
        .map(|(k, e)| {
            let key = format_toml_key(k);
            let val = match &e.node {
                RenderedNode::Value(v) => format_toml_value(v),
                RenderedNode::List(items) => format_toml_list(items),
                RenderedNode::Table(nested) => format_toml_inline_table(nested),
            };
            format!("{key} = {val}")
        })
        .collect();
    format!("{{ {} }}", parts.join(", "))
}

fn try_parse_default_value(display: &str, ty: &TypeSpec) -> Option<RenderedValue> {
    match ty.unwrap_wrappers() {
        TypeSpec::Bool if display == "default" => Some(RenderedValue::Bool(false)),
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
    let kebab = crate::kebab::to_kebab_case(tail);
    if let Some(found) = variants
        .iter()
        .find(|v| v.name.eq_ignore_ascii_case(&kebab) || v.name.eq_ignore_ascii_case(tail))
    {
        return found.name.to_owned();
    }
    display.to_owned()
}

fn emit_toml_table_inner(
    out: &mut String,
    path: &[String],
    entries: &[(String, RenderedEntry)],
    with_provenance: bool,
) -> Result<(), Error> {
    // Emit leaf keys first (required by TOML before sub-table headers).
    let mut sub_tables: Vec<(&str, &[(String, RenderedEntry)])> = Vec::new();
    for (key, entry) in entries {
        match &entry.node {
            RenderedNode::Table(children) => {
                sub_tables.push((key.as_str(), children.as_slice()));
            }
            RenderedNode::List(items) => {
                let k = format_toml_key(key);
                let v = format_toml_list_checked(items, !with_provenance)?;
                if with_provenance && !entry.provenance.is_empty() {
                    let _ = writeln!(out, "{k} = {v}  # {}", entry.provenance);
                } else {
                    let _ = writeln!(out, "{k} = {v}");
                }
            }
            RenderedNode::Value(val) => {
                let k = format_toml_key(key);
                let v = format_toml_value_checked(val, !with_provenance)?;
                if with_provenance && !entry.provenance.is_empty() {
                    let _ = writeln!(out, "{k} = {v}  # {}", entry.provenance);
                } else {
                    let _ = writeln!(out, "{k} = {v}");
                }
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
            if !out.is_empty() {
                out.push('\n');
            }
            let _ = writeln!(
                out,
                "[{}]",
                format_path(next_path.iter().map(String::as_str))
            );
        }
        emit_toml_table_inner(out, &next_path, children, with_provenance)?;
    }
    Ok(())
}

#[cfg(any(feature = "toml", feature = "json", feature = "yaml"))]
fn table_to_rendered_entries(table: &Table) -> Vec<(String, RenderedEntry)> {
    table
        .iter()
        .map(|(k, entry)| (k.clone(), entry_to_plain_rendered(entry)))
        .collect()
}

#[cfg(any(feature = "toml", feature = "json", feature = "yaml"))]
fn entry_to_plain_rendered(entry: &Entry) -> RenderedEntry {
    let node = match &entry.node {
        Node::Table(map) => RenderedNode::Table(table_to_rendered_entries(map)),
        Node::List(items) => {
            RenderedNode::List(items.iter().map(entry_to_plain_rendered_value).collect())
        }
        _ => RenderedNode::Value(entry_to_plain_rendered_value(entry)),
    };
    RenderedEntry {
        node,
        provenance: String::new(),
    }
}

#[cfg(any(feature = "toml", feature = "json", feature = "yaml"))]
fn entry_to_plain_rendered_value(entry: &Entry) -> RenderedValue {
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
        Node::Typed { value, .. } => RenderedValue::String(value.clone()),
        Node::List(items) => {
            RenderedValue::List(items.iter().map(entry_to_plain_rendered_value).collect())
        }
        Node::Table(_) => RenderedValue::EmptyTable,
    }
}

fn rendered_entries_to_table(entries: &[(String, RenderedEntry)]) -> Table {
    let origin = Origin::file("rendered", PathBuf::new(), String::new());
    let mut table = Table::new();
    for (k, entry) in entries {
        table.insert(
            k.clone(),
            Entry::new(
                rendered_node_to_node(&entry.node, &origin),
                origin.clone(),
                None,
            ),
        );
    }
    table
}

fn rendered_node_to_node(node: &RenderedNode, origin: &std::rc::Rc<Origin>) -> Node {
    match node {
        RenderedNode::Table(children) => {
            let mut table = Table::new();
            for (k, child) in children {
                table.insert(
                    k.clone(),
                    Entry::new(
                        rendered_node_to_node(&child.node, origin),
                        origin.clone(),
                        None,
                    ),
                );
            }
            Node::Table(table)
        }
        RenderedNode::List(items) => Node::List(
            items
                .iter()
                .map(|v| Entry::new(rendered_value_to_node(v, origin), origin.clone(), None))
                .collect(),
        ),
        RenderedNode::Value(val) => rendered_value_to_node(val, origin),
    }
}

fn rendered_value_to_node(val: &RenderedValue, origin: &std::rc::Rc<Origin>) -> Node {
    match val {
        RenderedValue::String(s) => Node::Scalar(Scalar::String(s.clone())),
        RenderedValue::Int(v) => Node::Scalar(Scalar::Int(*v)),
        RenderedValue::Uint(v) => Node::Scalar(Scalar::Uint(*v)),
        RenderedValue::Float(v) => Node::Scalar(Scalar::Float(*v)),
        RenderedValue::Bool(b) => Node::Scalar(Scalar::Bool(*b)),
        RenderedValue::Null => Node::Scalar(Scalar::Null),
        RenderedValue::List(items) => Node::List(
            items
                .iter()
                .map(|v| Entry::new(rendered_value_to_node(v, origin), origin.clone(), None))
                .collect(),
        ),
        RenderedValue::EmptyTable => Node::Table(Table::new()),
    }
}

#[cfg(feature = "yaml")]
fn emit_yaml_table(
    out: &mut String,
    entries: &[(String, RenderedEntry)],
    indent: usize,
    with_provenance: bool,
) {
    if indent == 0 && entries.is_empty() {
        out.push_str("{}\n");
        return;
    }
    for (key, entry) in entries {
        push_indent(out, indent);
        let k = format_yaml_key(key);
        match &entry.node {
            RenderedNode::Table(children) if children.is_empty() => {
                if with_provenance && !entry.provenance.is_empty() {
                    let _ = writeln!(out, "{k}: {{}}  # {}", entry.provenance);
                } else {
                    let _ = writeln!(out, "{k}: {{}}");
                }
            }
            RenderedNode::Table(children) => {
                let _ = writeln!(out, "{k}:");
                emit_yaml_table(out, children, indent + 2, with_provenance);
            }
            RenderedNode::List(items) => {
                let v = format_yaml_list(items);
                if with_provenance && !entry.provenance.is_empty() {
                    let _ = writeln!(out, "{k}: {v}  # {}", entry.provenance);
                } else {
                    let _ = writeln!(out, "{k}: {v}");
                }
            }
            RenderedNode::Value(val) => {
                let v = format_yaml_value(val);
                if with_provenance && !entry.provenance.is_empty() {
                    let _ = writeln!(out, "{k}: {v}  # {}", entry.provenance);
                } else {
                    let _ = writeln!(out, "{k}: {v}");
                }
            }
        }
    }
}

#[cfg(feature = "yaml")]
fn emit_yaml_default_nested(
    out: &mut String,
    entries: &[(String, RenderedEntry)],
    indent: usize,
    comment_pfx: &str,
) {
    for (key, entry) in entries {
        push_indent(out, indent);
        let k = format_yaml_key(key);
        match &entry.node {
            RenderedNode::Table(children) if children.is_empty() => {
                let _ = writeln!(out, "{comment_pfx}{k}: {{}}");
            }
            RenderedNode::Table(children) => {
                let _ = writeln!(out, "{comment_pfx}{k}:");
                emit_yaml_default_nested(out, children, indent + 2, comment_pfx);
            }
            RenderedNode::List(items) => {
                let _ = writeln!(out, "{comment_pfx}{k}: {}", format_yaml_list(items));
            }
            RenderedNode::Value(val) => {
                let _ = writeln!(out, "{comment_pfx}{k}: {}", format_yaml_value(val));
            }
        }
    }
}

#[cfg(feature = "yaml")]
fn default_yaml_scope_has_active(
    fields: &[FieldSpec],
    subcommands: &[SubcommandSpec],
    scope_no_config: bool,
    redacted: &'static str,
    parent_defaults: Option<&Table>,
    parent_secret: bool,
) -> bool {
    for field in fields {
        if !field_accepts_config(field, scope_no_config) {
            continue;
        }
        let allows = field.allows_config_in(scope_no_config);
        if let TypeSpec::Struct(inner) = field.type_spec.unwrap_wrappers() {
            if field.type_spec.is_optional() {
                continue;
            }
            let child_secret = parent_secret || field.secret || field.type_spec.is_secret();
            let owned_default = if child_secret {
                None
            } else {
                eval_field_default_node(field)
            };
            let child_defaults = if child_secret {
                None
            } else {
                match owned_default.as_ref() {
                    Some(Node::Table(t)) => Some(t),
                    _ => parent_defaults.and_then(|t| match t.get(field.name) {
                        Some(Entry {
                            node: Node::Table(t),
                            ..
                        }) => Some(t),
                        _ => None,
                    }),
                }
            };
            if default_yaml_scope_has_active(
                inner,
                &[],
                !allows,
                redacted,
                child_defaults,
                child_secret,
            ) {
                return true;
            }
            continue;
        }
        if allows
            && resolve_default_entry_with_parent(field, parent_defaults, parent_secret, redacted)
                .is_some()
        {
            return true;
        }
    }
    for sub in subcommands {
        if sub.is_external || sub.hidden {
            continue;
        }
        let sub_no_config = scope_no_config || sub.no_config;
        if sub_no_config && !sub_has_any_config_field(sub, sub_no_config) {
            continue;
        }
        if default_yaml_scope_has_active(
            sub.fields,
            sub.subcommands,
            sub_no_config,
            redacted,
            None,
            false,
        ) {
            return true;
        }
    }
    false
}

#[cfg(feature = "yaml")]
fn emit_default_yaml_scope(
    out: &mut String,
    indent: usize,
    fields: &[FieldSpec],
    subcommands: &[SubcommandSpec],
    opts: DefaultTomlOpts<'_>,
) {
    let mut nested_structs: Vec<(&FieldSpec, &[FieldSpec], bool, bool, bool)> = Vec::new();
    let comment_pfx = if opts.commented_out { "# " } else { "" };

    for field in fields {
        if !field_accepts_config(field, opts.scope_no_config) {
            continue;
        }
        let allows = field.allows_config_in(opts.scope_no_config);
        let child_no_env = !field.binds_default_env_in(opts.scope_no_env);
        if let TypeSpec::Struct(inner) = field.type_spec.unwrap_wrappers() {
            nested_structs.push((
                field,
                inner,
                opts.commented_out || field.type_spec.is_optional(),
                !allows,
                child_no_env,
            ));
            continue;
        }
        if !allows {
            continue;
        }
        if !field.doc.is_empty() {
            for line in field.doc.lines() {
                push_indent(out, indent);
                let _ = writeln!(out, "# {}", crate::tree::sanitize_comment(line));
            }
        }
        if let Some(note) = field.deprecated {
            push_indent(out, indent);
            let _ = writeln!(out, "# {}", format_deprecated_tag(note));
        }
        let k = format_yaml_key(field.name);
        let env_hint = default_env_hint(field, opts.env_prefix, opts.scope_no_env);
        if let Some(rendered_entry) = resolve_default_entry_with_parent(
            field,
            opts.parent_defaults,
            opts.parent_secret,
            opts.redacted,
        ) {
            push_indent(out, indent);
            match &rendered_entry.node {
                RenderedNode::Value(val) => {
                    let rendered = format_yaml_value(val);
                    match env_hint {
                        Some(env) => {
                            let _ = writeln!(out, "{comment_pfx}{k}: {rendered}  # env: {env}");
                        }
                        None => {
                            let _ = writeln!(out, "{comment_pfx}{k}: {rendered}");
                        }
                    }
                }
                RenderedNode::List(items) => {
                    let rendered = format_yaml_list(items);
                    match env_hint {
                        Some(env) => {
                            let _ = writeln!(out, "{comment_pfx}{k}: {rendered}  # env: {env}");
                        }
                        None => {
                            let _ = writeln!(out, "{comment_pfx}{k}: {rendered}");
                        }
                    }
                }
                RenderedNode::Table(children) if children.is_empty() => match env_hint {
                    Some(env) => {
                        let _ = writeln!(out, "{comment_pfx}{k}: {{}}  # env: {env}");
                    }
                    None => {
                        let _ = writeln!(out, "{comment_pfx}{k}: {{}}");
                    }
                },
                RenderedNode::Table(children) => {
                    match env_hint {
                        Some(env) => {
                            let _ = writeln!(out, "{comment_pfx}{k}:  # env: {env}");
                        }
                        None => {
                            let _ = writeln!(out, "{comment_pfx}{k}:");
                        }
                    }
                    emit_yaml_default_nested(out, children, indent + 2, comment_pfx);
                }
            }
        } else if let Some(def) = field.default_display
            && !(field.type_spec.is_optional() && matches!(def, "default" | "None"))
        {
            let ty = field.type_spec.label();
            let clean_def = if field.secret || field.type_spec.contains_secret() {
                opts.redacted.to_owned()
            } else {
                crate::tree::sanitize_comment(def)
            };
            push_indent(out, indent);
            match env_hint {
                Some(env) => {
                    let _ = writeln!(out, "# {k}: <{ty}>  # default: {clean_def}, env: {env}");
                }
                None => {
                    let _ = writeln!(out, "# {k}: <{ty}>  # default: {clean_def}");
                }
            }
        } else {
            let ty = field.type_spec.label();
            let req = if field.required {
                "required"
            } else {
                "optional"
            };
            push_indent(out, indent);
            match env_hint {
                Some(env) => {
                    let _ = writeln!(out, "# {k}: <{ty}>  # {req}, env: {env}");
                }
                None => {
                    let _ = writeln!(out, "# {k}: <{ty}>  # {req}");
                }
            }
        }
    }

    for (field, inner, child_commented, child_no_config, child_no_env) in nested_structs {
        if indent == 0 {
            out.push('\n');
        }
        if !field.doc.is_empty() {
            for line in field.doc.lines() {
                push_indent(out, indent);
                let _ = writeln!(out, "# {}", crate::tree::sanitize_comment(line));
            }
        }
        if let Some(note) = field.deprecated {
            push_indent(out, indent);
            let _ = writeln!(out, "# {}", format_deprecated_tag(note));
        }
        let child_secret = opts.parent_secret || field.secret || field.type_spec.is_secret();
        let owned_default = if child_secret {
            None
        } else {
            eval_field_default_node(field)
        };
        let child_defaults = if child_secret {
            None
        } else {
            match owned_default.as_ref() {
                Some(Node::Table(t)) => Some(t),
                _ => opts.parent_defaults.and_then(|t| match t.get(field.name) {
                    Some(Entry {
                        node: Node::Table(t),
                        ..
                    }) => Some(t),
                    _ => None,
                }),
            }
        };
        let has_active = !child_commented
            && default_yaml_scope_has_active(
                inner,
                &[],
                child_no_config,
                opts.redacted,
                child_defaults,
                child_secret,
            );
        let effective_commented = child_commented || !has_active;
        let hdr_pfx = if effective_commented { "# " } else { "" };
        push_indent(out, indent);
        let _ = writeln!(out, "{hdr_pfx}{}:", format_yaml_key(field.name));
        let next_env = opts
            .env_prefix
            .map(|p| format!("{p}{}__", field.name.to_ascii_uppercase()));
        emit_default_yaml_scope(
            out,
            indent + 2,
            inner,
            &[],
            DefaultTomlOpts {
                env_prefix: next_env.as_deref(),
                scope_no_config: child_no_config,
                scope_no_env: child_no_env,
                commented_out: effective_commented,
                redacted: opts.redacted,
                parent_defaults: child_defaults,
                parent_secret: child_secret,
            },
        );
    }

    for sub in subcommands {
        if sub.is_external || sub.hidden {
            continue;
        }
        let sub_no_config = opts.scope_no_config || sub.no_config;
        let sub_no_env = opts.scope_no_env || sub.no_env;
        if sub_no_config && !sub_has_any_config_field(sub, sub_no_config) {
            continue;
        }
        if indent == 0 {
            out.push('\n');
        }
        if !sub.about.is_empty() {
            for line in sub.about.lines() {
                push_indent(out, indent);
                let _ = writeln!(out, "# {}", crate::tree::sanitize_comment(line));
            }
        }
        if let Some(note) = sub.deprecated {
            push_indent(out, indent);
            let _ = writeln!(out, "# {}", format_deprecated_tag(note));
        }
        let has_active = !opts.commented_out
            && default_yaml_scope_has_active(
                sub.fields,
                sub.subcommands,
                sub_no_config,
                opts.redacted,
                None,
                false,
            );
        let effective_commented = opts.commented_out || !has_active;
        let hdr_pfx = if effective_commented { "# " } else { "" };
        push_indent(out, indent);
        let _ = writeln!(out, "{hdr_pfx}{}:", format_yaml_key(sub.config_key));
        let next_env = opts
            .env_prefix
            .map(|p| format!("{p}{}__", sub.config_key.to_ascii_uppercase()));
        emit_default_yaml_scope(
            out,
            indent + 2,
            sub.fields,
            sub.subcommands,
            DefaultTomlOpts {
                env_prefix: next_env.as_deref(),
                scope_no_config: sub_no_config,
                scope_no_env: sub_no_env,
                commented_out: effective_commented,
                redacted: opts.redacted,
                parent_defaults: None,
                parent_secret: false,
            },
        );
    }
}

#[cfg(feature = "yaml")]
fn format_yaml_key(key: &str) -> String {
    let mut chars = key.chars();
    let plain_ok = matches!(chars.next(), Some(c) if c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
        && !matches!(
            key.to_ascii_lowercase().as_str(),
            "null" | "true" | "false" | "yes" | "no" | "on" | "off" | "y" | "n" | "nan" | "inf"
        );
    if plain_ok {
        key.to_owned()
    } else {
        let mut out = String::with_capacity(key.len() + 2);
        push_yaml_quoted_string(&mut out, key);
        out
    }
}

#[cfg(feature = "yaml")]
fn push_yaml_quoted_string(out: &mut String, text: &str) {
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0C}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20
                || c == '\u{7F}'
                || (0x80..=0x9F).contains(&(c as u32))
                || matches!(c, '\u{2028}' | '\u{2029}') =>
            {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

#[cfg(feature = "yaml")]
fn format_yaml_list(items: &[RenderedValue]) -> String {
    let parts: Vec<String> = items.iter().map(format_yaml_value).collect();
    format!("[{}]", parts.join(", "))
}

#[cfg(feature = "yaml")]
fn format_yaml_value(value: &RenderedValue) -> String {
    match value {
        RenderedValue::String(s) => {
            let mut out = String::with_capacity(s.len() + 2);
            push_yaml_quoted_string(&mut out, s);
            out
        }
        RenderedValue::Int(v) => v.to_string(),
        RenderedValue::Uint(v) => v.to_string(),
        RenderedValue::Float(v) => {
            if v.is_nan() {
                ".nan".to_owned()
            } else if v.is_infinite() {
                if v.is_sign_negative() {
                    "-.inf".to_owned()
                } else {
                    ".inf".to_owned()
                }
            } else {
                format_finite_float(*v)
            }
        }
        RenderedValue::Bool(b) => if *b { "true" } else { "false" }.to_owned(),
        RenderedValue::Null => "null".to_owned(),
        RenderedValue::List(items) => format_yaml_list(items),
        RenderedValue::EmptyTable => "{}".to_owned(),
    }
}

fn resolve_default_entry_with_parent(
    field: &FieldSpec,
    parent_defaults: Option<&Table>,
    parent_secret: bool,
    redacted: &'static str,
) -> Option<RenderedEntry> {
    if parent_secret {
        let has_def = field.default_display.is_some()
            || field.default_value.is_some()
            || field.default_json.is_some()
            || parent_defaults.is_some_and(|t| t.contains_key(field.name));
        return has_def.then(|| RenderedEntry {
            node: RenderedNode::Value(RenderedValue::String(redacted.to_owned())),
            provenance: "default".into(),
        });
    }
    if let Some(entry) = resolve_default_entry(field, redacted) {
        return Some(entry);
    }
    let parent_entry = parent_defaults?.get(field.name)?;
    if field.secret || field.type_spec.is_secret() {
        return Some(RenderedEntry {
            node: RenderedNode::Value(RenderedValue::String(redacted.to_owned())),
            provenance: "default".into(),
        });
    }
    if matches!(field.type_spec.unwrap_wrappers(), TypeSpec::Map(_))
        && matches!(&parent_entry.node, Node::Table(t) if t.is_empty())
    {
        return Some(RenderedEntry {
            node: RenderedNode::Value(RenderedValue::EmptyTable),
            provenance: "default".into(),
        });
    }
    render_entry_in_scope(parent_entry, Some(&field.type_spec), false, false, redacted)
}

#[derive(Clone, Copy)]
struct DefaultTomlOpts<'a> {
    env_prefix: Option<&'a str>,
    scope_no_config: bool,
    scope_no_env: bool,
    commented_out: bool,
    redacted: &'static str,
    parent_defaults: Option<&'a Table>,
    parent_secret: bool,
}

fn emit_default_toml_scope(
    out: &mut String,
    path: &[String],
    fields: &[FieldSpec],
    subcommands: &[SubcommandSpec],
    opts: DefaultTomlOpts<'_>,
) {
    let mut nested_structs: Vec<(&FieldSpec, &[FieldSpec], bool, bool, bool)> = Vec::new();
    let comment_pfx = if opts.commented_out { "# " } else { "" };

    for field in fields {
        if !field_accepts_config(field, opts.scope_no_config) {
            continue;
        }
        let allows = field.allows_config_in(opts.scope_no_config);
        let child_no_env = !field.binds_default_env_in(opts.scope_no_env);
        if let TypeSpec::Struct(inner) = field.type_spec.unwrap_wrappers() {
            nested_structs.push((
                field,
                inner,
                opts.commented_out || field.type_spec.is_optional(),
                !allows,
                child_no_env,
            ));
            continue;
        }
        if !allows {
            continue;
        }
        if !field.doc.is_empty() {
            for line in field.doc.lines() {
                let _ = writeln!(out, "# {}", crate::tree::sanitize_comment(line));
            }
        }
        if let Some(note) = field.deprecated {
            let _ = writeln!(out, "# {}", format_deprecated_tag(note));
        }
        let k = format_toml_key(field.name);
        let env_hint = default_env_hint(field, opts.env_prefix, opts.scope_no_env);
        if let Some(rendered_entry) = resolve_default_entry_with_parent(
            field,
            opts.parent_defaults,
            opts.parent_secret,
            opts.redacted,
        ) {
            let rendered = match &rendered_entry.node {
                RenderedNode::Value(val) => format_toml_value(val),
                RenderedNode::List(items) => format_toml_list(items),
                RenderedNode::Table(children) => format_toml_inline_table(children),
            };
            match env_hint {
                Some(env) => {
                    let _ = writeln!(out, "{comment_pfx}{k} = {rendered}  # env: {env}");
                }
                None => {
                    let _ = writeln!(out, "{comment_pfx}{k} = {rendered}");
                }
            }
        } else if let Some(def) = field.default_display
            && !(field.type_spec.is_optional() && matches!(def, "default" | "None"))
        {
            let ty = field.type_spec.label();
            let clean_def = if field.secret || field.type_spec.contains_secret() {
                opts.redacted.to_owned()
            } else {
                crate::tree::sanitize_comment(def)
            };
            match env_hint {
                Some(env) => {
                    let _ = writeln!(out, "# {k} = <{ty}>  # default: {clean_def}, env: {env}");
                }
                None => {
                    let _ = writeln!(out, "# {k} = <{ty}>  # default: {clean_def}");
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

    for (field, inner, child_commented, child_no_config, child_no_env) in nested_structs {
        let mut next = path.to_vec();
        next.push(field.name.to_owned());
        out.push('\n');
        if !field.doc.is_empty() {
            for line in field.doc.lines() {
                let _ = writeln!(out, "# {}", crate::tree::sanitize_comment(line));
            }
        }
        if let Some(note) = field.deprecated {
            let _ = writeln!(out, "# {}", format_deprecated_tag(note));
        }
        let hdr_pfx = if child_commented { "# " } else { "" };
        let _ = writeln!(
            out,
            "{hdr_pfx}[{}]",
            format_path(next.iter().map(String::as_str))
        );
        let next_env = opts
            .env_prefix
            .map(|p| format!("{p}{}__", field.name.to_ascii_uppercase()));
        let child_secret = opts.parent_secret || field.secret || field.type_spec.is_secret();
        let owned_default = if child_secret {
            None
        } else {
            eval_field_default_node(field)
        };
        let child_defaults = if child_secret {
            None
        } else {
            match owned_default.as_ref() {
                Some(Node::Table(t)) => Some(t),
                _ => opts.parent_defaults.and_then(|t| match t.get(field.name) {
                    Some(Entry {
                        node: Node::Table(t),
                        ..
                    }) => Some(t),
                    _ => None,
                }),
            }
        };
        emit_default_toml_scope(
            out,
            &next,
            inner,
            &[],
            DefaultTomlOpts {
                env_prefix: next_env.as_deref(),
                scope_no_config: child_no_config,
                scope_no_env: child_no_env,
                commented_out: child_commented,
                redacted: opts.redacted,
                parent_defaults: child_defaults,
                parent_secret: child_secret,
            },
        );
    }

    for sub in subcommands {
        if sub.is_external || sub.hidden {
            continue;
        }
        let mut next = path.to_vec();
        next.push(sub.config_key.to_owned());
        let sub_no_config = opts.scope_no_config || sub.no_config;
        let sub_no_env = opts.scope_no_env || sub.no_env;
        if sub_no_config && !sub_has_any_config_field(sub, sub_no_config) {
            continue;
        }
        out.push('\n');
        if !sub.about.is_empty() {
            for line in sub.about.lines() {
                let _ = writeln!(out, "# {}", crate::tree::sanitize_comment(line));
            }
        }
        if let Some(note) = sub.deprecated {
            let _ = writeln!(out, "# {}", format_deprecated_tag(note));
        }
        let _ = writeln!(out, "[{}]", format_path(next.iter().map(String::as_str)));
        let next_env = opts
            .env_prefix
            .map(|p| format!("{p}{}__", sub.config_key.to_ascii_uppercase()));
        emit_default_toml_scope(
            out,
            &next,
            sub.fields,
            sub.subcommands,
            DefaultTomlOpts {
                env_prefix: next_env.as_deref(),
                scope_no_config: sub_no_config,
                scope_no_env: sub_no_env,
                commented_out: opts.commented_out,
                redacted: opts.redacted,
                parent_defaults: None,
                parent_secret: false,
            },
        );
    }
}

fn sub_has_any_config_field(sub: &SubcommandSpec, scope_no_config: bool) -> bool {
    sub.fields
        .iter()
        .any(|f| field_accepts_config(f, scope_no_config))
        || sub
            .subcommands
            .iter()
            .any(|child| sub_has_any_config_field(child, scope_no_config || child.no_config))
}

fn build_default_json_scope(
    fields: &[FieldSpec],
    subcommands: &[SubcommandSpec],
    scope_no_config: bool,
    redacted: &'static str,
    parent_defaults: Option<&Table>,
    parent_secret: bool,
) -> Vec<(String, RenderedEntry)> {
    let mut items = Vec::new();
    for field in fields {
        if !field_accepts_config(field, scope_no_config) {
            continue;
        }
        let allows = field.allows_config_in(scope_no_config);
        if let TypeSpec::Struct(inner) = field.type_spec.unwrap_wrappers() {
            if field.type_spec.is_optional() {
                continue;
            }
            let child_secret = parent_secret || field.secret || field.type_spec.is_secret();
            let owned_default = if child_secret {
                None
            } else {
                eval_field_default_node(field)
            };
            let child_defaults = if child_secret {
                None
            } else {
                match owned_default.as_ref() {
                    Some(Node::Table(t)) => Some(t),
                    _ => parent_defaults.and_then(|t| match t.get(field.name) {
                        Some(Entry {
                            node: Node::Table(t),
                            ..
                        }) => Some(t),
                        _ => None,
                    }),
                }
            };
            let children = build_default_json_scope(
                inner,
                &[],
                !allows,
                redacted,
                child_defaults,
                child_secret,
            );
            if !allows && children.is_empty() {
                continue;
            }
            items.push((
                field.name.to_owned(),
                RenderedEntry {
                    node: RenderedNode::Table(children),
                    provenance: "default".into(),
                },
            ));
        } else if allows
            && let Some(rendered) =
                resolve_default_entry_with_parent(field, parent_defaults, parent_secret, redacted)
        {
            items.push((field.name.to_owned(), rendered));
        }
    }
    for sub in subcommands {
        if sub.is_external || sub.hidden {
            continue;
        }
        let sub_no_config = scope_no_config || sub.no_config;
        if sub_no_config && !sub_has_any_config_field(sub, sub_no_config) {
            continue;
        }
        let children = build_default_json_scope(
            sub.fields,
            sub.subcommands,
            sub_no_config,
            redacted,
            None,
            false,
        );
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

fn default_env_hint(
    field: &FieldSpec,
    env_prefix: Option<&str>,
    scope_no_env: bool,
) -> Option<String> {
    if !field.source.allows(SourceKind::Env) {
        return None;
    }
    match field.env {
        EnvBinding::Custom(_) | EnvBinding::CustomList(_) => {
            let names = field.env.custom_names();
            if names.is_empty() {
                return None;
            }
            if !field.secret_file {
                return Some(names.join(", "));
            }
            let mut all = Vec::with_capacity(names.len() * 2);
            for &name in names {
                all.push(name.to_owned());
                all.push(format!("{name}_FILE"));
            }
            Some(all.join(", "))
        }
        EnvBinding::Default if field.binds_default_env_in(scope_no_env) => env_prefix.map(|p| {
            let base = format!("{p}{}", field.name.to_ascii_uppercase());
            if field.secret_file {
                format!("{base}, {base}_FILE")
            } else {
                base
            }
        }),
        _ => None,
    }
}

fn emit_json_table(
    out: &mut String,
    entries: &[(String, RenderedEntry)],
    indent: usize,
) -> Result<(), Error> {
    if entries.is_empty() {
        out.push_str("{}");
        return Ok(());
    }
    out.push_str("{\n");
    let child_indent = indent + 2;
    for (i, (key, entry)) in entries.iter().enumerate() {
        push_indent(out, child_indent);
        push_quoted_string(out, key);
        out.push_str(": ");
        match &entry.node {
            RenderedNode::Table(children) => emit_json_table(out, children, child_indent)?,
            RenderedNode::List(items) => emit_json_list(out, items)?,
            RenderedNode::Value(val) => emit_json_value(out, val)?,
        }
        if i + 1 < entries.len() {
            out.push(',');
        }
        out.push('\n');
    }
    push_indent(out, indent);
    out.push('}');
    Ok(())
}

fn emit_json_list(out: &mut String, items: &[RenderedValue]) -> Result<(), Error> {
    out.push('[');
    for (i, item) in items.iter().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        emit_json_value(out, item)?;
    }
    out.push(']');
    Ok(())
}

fn emit_json_value(out: &mut String, value: &RenderedValue) -> Result<(), Error> {
    match value {
        RenderedValue::String(s) => push_quoted_string(out, s),
        RenderedValue::Int(v) => {
            let _ = write!(out, "{v}");
        }
        RenderedValue::Uint(v) => {
            let _ = write!(out, "{v}");
        }
        RenderedValue::Float(v) if v.is_finite() => {
            out.push_str(&format_finite_float(*v));
        }
        RenderedValue::Float(v) => {
            return Err(Error::from_issue(Issue::new(
                ErrorKind::Operation,
                format!("cannot render non-finite float `{v}` as JSON"),
            )));
        }
        RenderedValue::Null => out.push_str("null"),
        RenderedValue::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        RenderedValue::List(items) => emit_json_list(out, items)?,
        RenderedValue::EmptyTable => out.push_str("{}"),
    }
    Ok(())
}

fn format_finite_float(v: f64) -> String {
    if v != 0.0 && (v.abs() >= 1e16 || v.abs() < 1e-4) {
        format!("{v:e}")
    } else {
        let s = v.to_string();
        if !s.contains('.') && !s.contains('e') && !s.contains('E') {
            format!("{s}.0")
        } else {
            s
        }
    }
}

fn push_indent(out: &mut String, n: usize) {
    for _ in 0..n {
        out.push(' ');
    }
}

fn format_toml_key(key: &str) -> String {
    format_path([key])
}

fn format_toml_list(items: &[RenderedValue]) -> String {
    let parts: Vec<String> = items.iter().map(format_toml_value).collect();
    format!("[{}]", parts.join(", "))
}

fn format_toml_list_checked(items: &[RenderedValue], reject_null: bool) -> Result<String, Error> {
    let mut parts = Vec::with_capacity(items.len());
    for item in items {
        parts.push(format_toml_value_checked(item, reject_null)?);
    }
    Ok(format!("[{}]", parts.join(", ")))
}

fn format_toml_value_checked(value: &RenderedValue, reject_null: bool) -> Result<String, Error> {
    match value {
        RenderedValue::Null if reject_null => Err(Error::from_issue(Issue::new(
            ErrorKind::Operation,
            "cannot render `null` value as TOML",
        ))),
        RenderedValue::List(items) => format_toml_list_checked(items, reject_null),
        _ => Ok(format_toml_value(value)),
    }
}

fn format_toml_value(value: &RenderedValue) -> String {
    match value {
        RenderedValue::String(s) => {
            let mut out = String::with_capacity(s.len() + 2);
            push_quoted_string(&mut out, s);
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
                format_finite_float(*v)
            }
        }
        RenderedValue::Bool(b) => if *b { "true" } else { "false" }.to_owned(),
        RenderedValue::Null => "\"null\"".to_owned(),
        RenderedValue::List(items) => format_toml_list(items),
        RenderedValue::EmptyTable => "{}".to_owned(),
    }
}

fn resolve_help_subs(
    spec: &CommandSpec,
    subcommand_path: &[String],
) -> Vec<&'static SubcommandSpec> {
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
#[derive(Clone, Copy)]
enum CompletionAction {
    None,
    Enum(&'static [crate::schema::VariantSpec]),
    Path,
    Dir,
    Command,
    Hostname,
}

#[cfg(feature = "completions")]
fn resolve_completion_action(hint: ValueHint, ty: Option<&'static TypeSpec>) -> CompletionAction {
    match hint {
        ValueHint::Path => return CompletionAction::Path,
        ValueHint::Dir => return CompletionAction::Dir,
        ValueHint::Command => return CompletionAction::Command,
        ValueHint::Hostname => return CompletionAction::Hostname,
        ValueHint::None => {}
    }
    let Some(ty) = ty else {
        return CompletionAction::None;
    };
    match ty.unwrap_wrappers() {
        TypeSpec::Enum(variants) => CompletionAction::Enum(variants),
        TypeSpec::Path | TypeSpec::Written => CompletionAction::Path,
        TypeSpec::List(elem) => match elem.unwrap_wrappers() {
            TypeSpec::Enum(variants) => CompletionAction::Enum(variants),
            TypeSpec::Path | TypeSpec::Written => CompletionAction::Path,
            _ => CompletionAction::None,
        },
        _ => CompletionAction::None,
    }
}

#[cfg(feature = "completions")]
struct CompletionOpt {
    long: String,
    aliases: &'static [&'static str],
    short: Option<char>,
    short_aliases: &'static [char],
    negate_short: Option<char>,
    negate_long: Option<&'static str>,
    local: bool,
    doc: &'static str,
    type_spec: Option<&'static TypeSpec>,
    value_hint: ValueHint,
    countable: bool,
    allows_negation: bool,
}

#[cfg(feature = "completions")]
fn bash_escape_dq(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        if matches!(ch, '\\' | '"' | '$' | '`') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

#[cfg(feature = "completions")]
fn bash_case_flag(flag: &str) -> String {
    if flag
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        flag.to_owned()
    } else {
        format!("'{}'", flag.replace('\'', "'\\''"))
    }
}

#[cfg(feature = "completions")]
fn zsh_escape_flag_spec(flag: &str) -> String {
    let mut out = String::with_capacity(flag.len());
    for ch in flag.chars() {
        match ch {
            '\'' => out.push_str("'\\''"),
            '\\' | '[' | ']' | ':' => {
                out.push('\\');
                out.push(ch);
            }
            other => out.push(other),
        }
    }
    out
}

#[cfg(feature = "completions")]
fn fish_short_arg(ch: char) -> String {
    if ch.is_ascii_alphanumeric() {
        format!(" -s {ch}")
    } else if ch == '\'' {
        " -s \"'\"".to_owned()
    } else {
        format!(" -s '{ch}'")
    }
}

#[cfg(feature = "completions")]
fn fish_long_arg(long: &str) -> String {
    if long
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        format!(" -l {long}")
    } else {
        format!(" -l '{}'", long.replace('\\', "\\\\").replace('\'', "\\'"))
    }
}

#[cfg(feature = "completions")]
struct CompletionPos {
    label: String,
    doc: &'static str,
    variadic: bool,
    action: CompletionAction,
}

#[cfg(feature = "completions")]
fn collect_scope_positionals(
    fields: &'static [FieldSpec],
    scope_no_cli: bool,
) -> Vec<CompletionPos> {
    let mut out = Vec::new();
    for f in fields {
        if !f.positional || !f.advertises_on_cli_in(scope_no_cli) {
            continue;
        }
        let action = resolve_completion_action(f.value_hint, Some(&f.type_spec));
        out.push(CompletionPos {
            label: f.value_name.unwrap_or(f.name).to_owned(),
            doc: f.doc,
            variadic: f.variadic || f.custom_args,
            action,
        });
    }
    out
}

#[cfg(feature = "completions")]
fn collect_field_completion_opts(
    spec: &CommandSpec,
    fields: &'static [FieldSpec],
    canon_prefix: &[String],
    long_prefix: &str,
    scope_no_cli: bool,
    out: &mut Vec<CompletionOpt>,
) {
    for f in fields {
        if f.positional || f.hidden || !f.source.allows(SourceKind::Cli) {
            continue;
        }
        let exposes = f.exposes_on_cli_in(scope_no_cli);
        if !exposes && !type_has_cli_opt_in(&f.type_spec) {
            continue;
        }
        let mut canon = canon_prefix.to_vec();
        canon.push(f.name.to_owned());
        if find_exclusive_remap_hint(spec, &canon).is_some() {
            continue;
        }
        if matches!(f.type_spec.unwrap_wrappers(), TypeSpec::Map(_)) {
            let mut probe = canon.clone();
            probe.push("*".to_owned());
            if find_exclusive_remap_hint(spec, &probe).is_some() {
                continue;
            }
        }
        if let TypeSpec::Struct(nested) = f.type_spec.unwrap_wrappers()
            && !nested.is_empty()
            && !(f.secret || f.type_spec.is_secret())
        {
            let next_long = format!("{long_prefix}{}.", f.long);
            collect_field_completion_opts(spec, nested, &canon, &next_long, !exposes, out);
            continue;
        }
        if !exposes {
            continue;
        }
        if f.advertises_on_cli_in(scope_no_cli) {
            out.push(CompletionOpt {
                long: format!("{long_prefix}{}", f.long),
                aliases: if long_prefix.is_empty() {
                    f.aliases
                } else {
                    &[]
                },
                short: if long_prefix.is_empty() {
                    f.short
                } else {
                    None
                },
                short_aliases: if long_prefix.is_empty() {
                    f.short_aliases
                } else {
                    &[]
                },
                negate_short: if long_prefix.is_empty() {
                    f.negate_short
                } else {
                    None
                },
                negate_long: if long_prefix.is_empty() {
                    f.negate_long
                } else {
                    None
                },
                local: f.local,
                doc: f.doc,
                type_spec: Some(&f.type_spec),
                value_hint: f.value_hint,
                countable: f.countable,
                allows_negation: f.allows_negation(),
            });
        }
        if f.secret_file {
            out.push(CompletionOpt {
                long: format!("{long_prefix}{}-file", f.long),
                aliases: &[],
                short: None,
                short_aliases: &[],
                negate_short: None,
                negate_long: None,
                local: f.local,
                doc: f.doc,
                type_spec: None,
                value_hint: ValueHint::Path,
                countable: false,
                allows_negation: false,
            });
        }
    }
}

#[cfg(feature = "completions")]
fn collect_scope_completion_opts(
    spec: &CommandSpec,
    scope_name: &str,
    fields: &'static [FieldSpec],
    subcommands: &'static [SubcommandSpec],
    remaps: &'static [RemapSpec],
    canon_prefix: &[String],
    scope_no_cli: bool,
) -> Vec<CompletionOpt> {
    let mut opts = Vec::new();
    collect_field_completion_opts(spec, fields, canon_prefix, "", scope_no_cli, &mut opts);
    if !remaps.is_empty() {
        for exp in expand_scope_remaps(scope_name, fields, subcommands, remaps, None) {
            collect_remap_completion_opts(&exp, &mut opts);
        }
    }
    opts
}

#[cfg(feature = "completions")]
fn collect_remap_completion_opts(exp: &ExpandedRemap, out: &mut Vec<CompletionOpt>) {
    if exp.hidden || (exp.is_secret && !exp.allow_cli) {
        return;
    }
    if exp.leaf_field.is_some_and(|f| f.hidden) {
        return;
    }
    if exp
        .alias
        .iter()
        .any(|seg| matches!(seg, ExpandedSeg::Dynamic { .. }))
    {
        return;
    }
    let alias = exp.format_alias();
    if let TargetCursor::Type(ty) = exp.cursor
        && let TypeSpec::Struct(nested) = ty.unwrap_wrappers()
        && !nested.is_empty()
        && !exp.is_secret
    {
        collect_remap_struct_completion_opts(&alias, nested, out);
        return;
    }
    let ty = exp.cursor.type_spec();
    let doc = exp.leaf_field.map_or("", |f| f.doc);
    let value_hint = exp
        .leaf_field
        .filter(|f| ty == Some(&f.type_spec))
        .map_or(ValueHint::None, |f| f.value_hint);
    let countable =
        exp.leaf_field.is_some_and(|f| f.countable) && exp.leaf_field.map(|f| &f.type_spec) == ty;
    out.push(CompletionOpt {
        long: alias,
        aliases: &[],
        short: exp.short,
        short_aliases: &[],
        negate_short: None,
        negate_long: None,
        local: false,
        doc,
        type_spec: ty,
        value_hint,
        countable,
        allows_negation: exp.allows_negation(),
    });
}

#[cfg(feature = "completions")]
fn collect_remap_struct_completion_opts(
    prefix: &str,
    fields: &'static [FieldSpec],
    out: &mut Vec<CompletionOpt>,
) {
    for f in fields {
        if f.positional || !f.advertises_on_cli_in(false) {
            continue;
        }
        let next = format!("{prefix}.{}", f.long);
        if let TypeSpec::Struct(nested) = f.type_spec.unwrap_wrappers()
            && !nested.is_empty()
            && !(f.secret || f.type_spec.is_secret())
        {
            collect_remap_struct_completion_opts(&next, nested, out);
            continue;
        }
        out.push(CompletionOpt {
            long: next,
            aliases: &[],
            short: None,
            short_aliases: &[],
            negate_short: None,
            negate_long: None,
            local: false,
            doc: f.doc,
            type_spec: Some(&f.type_spec),
            value_hint: f.value_hint,
            countable: f.countable,
            allows_negation: f.allows_negation(),
        });
    }
}

#[cfg(feature = "completions")]
fn collect_bare_keys(
    spec: &CommandSpec,
    fields: &'static [FieldSpec],
    canon_prefix: &[String],
    prefix: &str,
    scope_no_cli: bool,
    out: &mut Vec<(String, &'static str)>,
) {
    for f in fields {
        if f.positional || !f.source.allows(SourceKind::Cli) {
            continue;
        }
        let exposes = f.exposes_on_cli_in(scope_no_cli);
        if !exposes && !type_has_cli_opt_in(&f.type_spec) {
            continue;
        }
        let mut canon = canon_prefix.to_vec();
        canon.push(f.name.to_owned());
        if find_exclusive_remap_hint(spec, &canon).is_some() {
            continue;
        }
        if let TypeSpec::Struct(nested) = f.type_spec.unwrap_wrappers()
            && !nested.is_empty()
            && !(f.secret || f.type_spec.is_secret())
        {
            let next = format!("{prefix}{}.", f.long);
            collect_bare_keys(spec, nested, &canon, &next, !exposes, out);
            continue;
        }
        if !exposes {
            continue;
        }
        if f.advertises_on_cli_in(scope_no_cli) {
            out.push((format!("{prefix}{}=", f.long), f.doc));
            if prefix.is_empty() {
                for &alias in f.aliases {
                    out.push((format!("{alias}="), f.doc));
                }
            }
        }
        if f.secret_file && !f.hidden {
            out.push((format!("{prefix}{}-file=", f.long), f.doc));
        }
    }
}

#[cfg(feature = "completions")]
fn collect_scope_bare_entries(
    spec: &CommandSpec,
    scope: &CompletionScope<'_>,
) -> Vec<(String, &'static str)> {
    let mut bare = Vec::new();
    collect_bare_keys(
        spec,
        scope.fields,
        scope.canon_prefix,
        "",
        scope.no_cli,
        &mut bare,
    );
    if !scope.remaps.is_empty() {
        let mut remap_opts = Vec::new();
        for exp in expand_scope_remaps(
            scope.name,
            scope.fields,
            scope.subcommands,
            scope.remaps,
            None,
        ) {
            collect_remap_completion_opts(&exp, &mut remap_opts);
        }
        for opt in remap_opts {
            bare.push((format!("{}=", opt.long), opt.doc));
        }
    }
    bare
}

#[cfg(feature = "completions")]
struct CompletionScope<'a> {
    name: &'a str,
    fields: &'static [FieldSpec],
    subcommands: &'static [SubcommandSpec],
    remaps: &'static [RemapSpec],
    canon_prefix: &'a [String],
    no_cli: bool,
}

#[cfg(feature = "completions")]
fn push_opt_flag_words(opt: &CompletionOpt, flags: &mut Vec<String>) {
    flags.push(format!("--{}", opt.long));
    for &alias in opt.aliases {
        flags.push(format!("--{alias}"));
    }
    if opt.allows_negation {
        match opt.negate_long {
            Some(custom) => flags.push(format!("--{custom}")),
            None => {
                flags.push(format!("--no-{}", opt.long));
                for &alias in opt.aliases {
                    flags.push(format!("--no-{alias}"));
                }
            }
        }
        if let Some(neg_ch) = opt.negate_short {
            flags.push(format!("-{neg_ch}"));
        }
    }
    if let Some(ch) = opt.short {
        flags.push(format!("-{ch}"));
    }
    for &ch in opt.short_aliases {
        flags.push(format!("-{ch}"));
    }
}

#[cfg(feature = "completions")]
fn collect_scope_flags(
    spec: &CommandSpec,
    scope: &CompletionScope<'_>,
    include_meta: bool,
    include_local: bool,
) -> Vec<String> {
    let mut flags = Vec::new();
    if include_meta {
        let has_version = spec.version.is_some();
        let has_discover = spec.discover.any();
        for long in spec.meta.active_long_flags(has_version, has_discover) {
            flags.push(format!("--{long}"));
        }
        for short in spec.meta.active_short_flags(has_version) {
            flags.push(format!("-{short}"));
        }
    }
    if spec.overrides.accepts_flags() {
        for opt in collect_scope_completion_opts(
            spec,
            scope.name,
            scope.fields,
            scope.subcommands,
            scope.remaps,
            scope.canon_prefix,
            scope.no_cli,
        ) {
            if !include_local && opt.local {
                continue;
            }
            push_opt_flag_words(&opt, &mut flags);
        }
    } else {
        for (key_eq, _) in collect_scope_bare_entries(spec, scope) {
            flags.push(key_eq);
        }
    }
    flags
}

#[cfg(feature = "completions")]
fn bash_compgen_action(
    action: CompletionAction,
    val_var: &str,
    prefix_opt: Option<&str>,
) -> Option<String> {
    let pfx = match prefix_opt {
        Some(opt) => format!("-P \"{opt}=\" "),
        None => String::new(),
    };
    match action {
        CompletionAction::None => None,
        CompletionAction::Enum(variants) => {
            let vals: Vec<&str> = variants.iter().map(|v| v.name).collect();
            Some(format!(
                "$(compgen {pfx}-W \"{}\" -- \"{val_var}\")",
                vals.join(" ")
            ))
        }
        CompletionAction::Path => Some(format!("$(compgen {pfx}-f -- \"{val_var}\")")),
        CompletionAction::Dir => Some(format!("$(compgen {pfx}-d -- \"{val_var}\")")),
        CompletionAction::Command => Some(format!("$(compgen {pfx}-c -- \"{val_var}\")")),
        CompletionAction::Hostname => Some(format!("$(compgen {pfx}-A hostname -- \"{val_var}\")")),
    }
}

#[cfg(feature = "completions")]
fn render_bash_completions(spec: &CommandSpec) -> String {
    let name = spec.name;
    let fn_name = format!("_{}_completions", sanitize_shell_ident(name));
    let root_scope = CompletionScope {
        name: spec.name,
        fields: spec.fields,
        subcommands: spec.subcommands,
        remaps: spec.remaps,
        canon_prefix: &[],
        no_cli: spec.no_cli,
    };
    let root_all_flags = collect_scope_flags(spec, &root_scope, true, true);
    let root_inherited_flags = collect_scope_flags(spec, &root_scope, true, false);
    let root_opts = if spec.overrides.accepts_flags() {
        collect_scope_completion_opts(
            spec,
            spec.name,
            spec.fields,
            spec.subcommands,
            spec.remaps,
            &[],
            spec.no_cli,
        )
    } else {
        Vec::new()
    };
    let root_local_opts: Vec<&CompletionOpt> = root_opts.iter().filter(|o| o.local).collect();
    let root_global_opts: Vec<&CompletionOpt> = root_opts.iter().filter(|o| !o.local).collect();

    let mut out = String::new();
    let _ = writeln!(out, "{fn_name}() {{");
    out.push_str("    local cur prev cmd_path opt val\n");
    out.push_str("    cur=\"${COMP_WORDS[COMP_CWORD]}\"\n");
    out.push_str("    prev=\"${COMP_WORDS[COMP_CWORD-1]}\"\n");
    out.push_str("    cmd_path=\"\"\n");
    if spec.subcommands.iter().any(|s| !s.is_external && !s.hidden) {
        out.push_str("    for ((i=1; i<COMP_CWORD; i++)); do\n");
        out.push_str("        case \"$cmd_path:${COMP_WORDS[i]}\" in\n");
        emit_bash_subcommand_transitions(&mut out, "", spec.subcommands);
        out.push_str("        esac\n");
        out.push_str("    done\n\n");
    }

    out.push_str("    if [[ \"$cur\" == --*=* ]]; then\n");
    out.push_str("        opt=\"${cur%%=*}\"\n");
    out.push_str("        val=\"${cur#*=}\"\n");
    out.push_str("        case \"$cmd_path:$opt\" in\n");
    emit_bash_builtin_value_cases(&mut out, spec, "$val", Some("$opt"), false);
    if spec.overrides.accepts_flags() {
        emit_bash_value_cases(&mut out, "", &root_local_opts, "$val", Some("$opt"), false);
        emit_bash_value_cases(
            &mut out,
            "*",
            &root_global_opts,
            "$val",
            Some("$opt"),
            false,
        );
        emit_bash_subcommand_value_cases(
            &mut out,
            spec,
            "",
            &[],
            spec.no_cli,
            spec.subcommands,
            "$val",
            Some("$opt"),
            false,
        );
    }
    out.push_str("        esac\n");
    out.push_str("    fi\n\n");

    out.push_str("    case \"$cmd_path:$prev\" in\n");
    emit_bash_builtin_value_cases(&mut out, spec, "$cur", None, true);
    if spec.overrides.accepts_flags() {
        emit_bash_value_cases(&mut out, "", &root_local_opts, "$cur", None, true);
        emit_bash_value_cases(&mut out, "*", &root_global_opts, "$cur", None, true);
        emit_bash_subcommand_value_cases(
            &mut out,
            spec,
            "",
            &[],
            spec.no_cli,
            spec.subcommands,
            "$cur",
            None,
            true,
        );
    }
    out.push_str("    esac\n\n");

    out.push_str("    case \"$cmd_path\" in\n");
    emit_bash_scope_cases(
        &mut out,
        spec,
        "",
        &[],
        spec.no_cli,
        &root_inherited_flags,
        spec.subcommands,
    );
    let mut top_words = root_all_flags;
    let mut any_visible_sub = false;
    for sub in spec.subcommands {
        if sub.is_external || sub.hidden {
            continue;
        }
        any_visible_sub = true;
        top_words.push(sub.name.to_owned());
        for &alias in sub.aliases {
            top_words.push(alias.to_owned());
        }
    }
    if any_visible_sub && let Some(help_verb) = spec.meta.help_subcommand {
        top_words.push(help_verb.to_owned());
    }
    let root_pos = collect_scope_positionals(spec.fields, spec.no_cli);
    emit_bash_scope_reply(&mut out, "*", &top_words, &root_pos);
    out.push_str("    esac\n");
    out.push_str("}\n");
    let _ = writeln!(out, "complete -F {fn_name} {}", shell_word(name));
    out
}

#[cfg(feature = "completions")]
fn emit_bash_builtin_value_cases(
    out: &mut String,
    spec: &CommandSpec,
    val_var: &str,
    prefix_opt: Option<&str>,
    include_short: bool,
) {
    let pfx = match prefix_opt {
        Some(opt) => format!("-P \"{opt}=\" "),
        None => String::new(),
    };
    let indent = if prefix_opt.is_some() {
        "            "
    } else {
        "        "
    };
    if let Some(cfg) = spec.meta.config {
        let pat = if include_short && spec.meta.short_config {
            format!("*:-c|*:--{cfg}")
        } else {
            format!("*:--{cfg}")
        };
        let _ = writeln!(
            out,
            "{indent}{pat}) COMPREPLY=( $(compgen {pfx}-f -- \"{val_var}\") ); return 0 ;;"
        );
    }
    if let Some(pc) = spec.meta.print_config {
        let _ = writeln!(
            out,
            "{indent}*:--{pc}) COMPREPLY=( $(compgen {pfx}-W \"{}\" -- \"{val_var}\") ); return 0 ;;",
            print_format_completion_words()
        );
    }
    if let Some(pcd) = spec.meta.print_config_diff {
        let _ = writeln!(
            out,
            "{indent}*:--{pcd}) COMPREPLY=( $(compgen {pfx}-W \"{}\" -- \"{val_var}\") ); return 0 ;;",
            print_format_completion_words()
        );
    }
    if let Some(pdc) = spec.meta.print_default_config {
        let _ = writeln!(
            out,
            "{indent}*:--{pdc}) COMPREPLY=( $(compgen {pfx}-W \"{}\" -- \"{val_var}\") ); return 0 ;;",
            print_format_completion_words()
        );
    }
    if let Some(comp) = spec.meta.completions {
        let _ = writeln!(
            out,
            "{indent}*:--{comp}) COMPREPLY=( $(compgen {pfx}-W \"bash zsh fish\" -- \"{val_var}\") ); return 0 ;;"
        );
    }
}

#[cfg(feature = "completions")]
fn emit_bash_scope_reply(
    out: &mut String,
    pat: &str,
    words: &[String],
    positionals: &[CompletionPos],
) {
    let escaped_words = bash_escape_dq(&words.join(" "));
    let pos_exprs: Vec<String> = positionals
        .iter()
        .filter_map(|p| bash_compgen_action(p.action, "$cur", None))
        .collect();
    if pos_exprs.is_empty() {
        let _ = writeln!(
            out,
            "        {pat}) COMPREPLY=( $(compgen -W \"{escaped_words}\" -- \"$cur\") ) ;;"
        );
    } else {
        let _ = writeln!(
            out,
            "        {pat}) if [[ \"$cur\" == -* ]]; then COMPREPLY=( $(compgen -W \"{escaped_words}\" -- \"$cur\") ); else COMPREPLY=( $(compgen -W \"{escaped_words}\" -- \"$cur\") {} ); fi ;;",
            pos_exprs.join(" ")
        );
    }
}

#[cfg(feature = "completions")]
fn emit_bash_subcommand_transitions(out: &mut String, prefix: &str, subs: &[SubcommandSpec]) {
    for sub in subs {
        if sub.is_external || sub.hidden {
            continue;
        }
        let next = if prefix.is_empty() {
            sub.name.to_owned()
        } else {
            format!("{prefix}:{}", sub.name)
        };
        let mut pats = vec![format!("\"{prefix}:{}\"", sub.name)];
        for &alias in sub.aliases {
            pats.push(format!("\"{prefix}:{alias}\""));
        }
        let _ = writeln!(
            out,
            "            {}) cmd_path=\"{next}\" ;;",
            pats.join("|")
        );
        emit_bash_subcommand_transitions(out, &next, sub.subcommands);
    }
}

#[cfg(feature = "completions")]
#[allow(clippy::too_many_arguments)]
fn emit_bash_subcommand_value_cases(
    out: &mut String,
    spec: &CommandSpec,
    prefix: &str,
    canon_prefix: &[String],
    parent_no_cli: bool,
    subs: &'static [SubcommandSpec],
    val_var: &str,
    prefix_opt: Option<&str>,
    include_short: bool,
) {
    for sub in subs {
        if sub.is_external || sub.hidden {
            continue;
        }
        let next = if prefix.is_empty() {
            sub.name.to_owned()
        } else {
            format!("{prefix}:{}", sub.name)
        };
        let mut next_canon = canon_prefix.to_vec();
        next_canon.push(sub.config_key.to_owned());
        let sub_no_cli = parent_no_cli || sub.no_cli;
        let scope_pat = if sub.subcommands.iter().all(|s| s.is_external || s.hidden) {
            next.clone()
        } else {
            format!("{next}|{next}:*")
        };
        let opts = collect_scope_completion_opts(
            spec,
            sub.name,
            sub.fields,
            sub.subcommands,
            sub.remaps,
            &next_canon,
            sub_no_cli,
        );
        let local_opts: Vec<&CompletionOpt> = opts.iter().filter(|o| o.local).collect();
        let global_opts: Vec<&CompletionOpt> = opts.iter().filter(|o| !o.local).collect();
        emit_bash_value_cases(out, &next, &local_opts, val_var, prefix_opt, include_short);
        emit_bash_value_cases(
            out,
            &scope_pat,
            &global_opts,
            val_var,
            prefix_opt,
            include_short,
        );
        emit_bash_subcommand_value_cases(
            out,
            spec,
            &next,
            &next_canon,
            sub_no_cli,
            sub.subcommands,
            val_var,
            prefix_opt,
            include_short,
        );
    }
}

#[cfg(feature = "completions")]
fn emit_bash_scope_cases(
    out: &mut String,
    spec: &CommandSpec,
    prefix: &str,
    canon_prefix: &[String],
    parent_no_cli: bool,
    inherited_flags: &[String],
    subs: &'static [SubcommandSpec],
) {
    for sub in subs {
        if sub.is_external || sub.hidden {
            continue;
        }
        let next = if prefix.is_empty() {
            sub.name.to_owned()
        } else {
            format!("{prefix}:{}", sub.name)
        };
        let mut next_canon = canon_prefix.to_vec();
        next_canon.push(sub.config_key.to_owned());
        let sub_no_cli = parent_no_cli || sub.no_cli;
        let sub_scope = CompletionScope {
            name: sub.name,
            fields: sub.fields,
            subcommands: sub.subcommands,
            remaps: sub.remaps,
            canon_prefix: &next_canon,
            no_cli: sub_no_cli,
        };
        let mut combined_all = collect_scope_flags(spec, &sub_scope, false, true);
        combined_all.extend(inherited_flags.iter().cloned());
        let mut combined_inherited = collect_scope_flags(spec, &sub_scope, false, false);
        combined_inherited.extend(inherited_flags.iter().cloned());
        let mut words = combined_all;
        let mut any_visible_child = false;
        for child in sub.subcommands {
            if child.is_external || child.hidden {
                continue;
            }
            any_visible_child = true;
            words.push(child.name.to_owned());
            for &alias in child.aliases {
                words.push(alias.to_owned());
            }
        }
        if any_visible_child && let Some(help_verb) = spec.meta.help_subcommand {
            words.push(help_verb.to_owned());
        }
        let pos = collect_scope_positionals(sub.fields, sub_no_cli);
        emit_bash_scope_reply(out, &format!("\"{next}\""), &words, &pos);
        emit_bash_scope_cases(
            out,
            spec,
            &next,
            &next_canon,
            sub_no_cli,
            &combined_inherited,
            sub.subcommands,
        );
    }
}

#[cfg(feature = "completions")]
fn emit_bash_value_cases(
    out: &mut String,
    scope_pat: &str,
    opts: &[&CompletionOpt],
    val_var: &str,
    prefix_opt: Option<&str>,
    include_short: bool,
) {
    let indent = if prefix_opt.is_some() {
        "            "
    } else {
        "        "
    };
    for &opt in opts {
        let action = resolve_completion_action(opt.value_hint, opt.type_spec);
        let Some(expr) = bash_compgen_action(action, val_var, prefix_opt) else {
            continue;
        };
        let mut flag_pats: Vec<String> = Vec::new();
        if include_short {
            if let Some(ch) = opt.short {
                flag_pats.push(bash_case_flag(&format!("-{ch}")));
            }
            for &ch in opt.short_aliases {
                flag_pats.push(bash_case_flag(&format!("-{ch}")));
            }
        }
        flag_pats.push(bash_case_flag(&format!("--{}", opt.long)));
        for &alias in opt.aliases {
            flag_pats.push(bash_case_flag(&format!("--{alias}")));
        }
        let pats: Vec<String> = scope_pat
            .split('|')
            .flat_map(|sp| flag_pats.iter().map(move |fp| format!("{sp}:{fp}")))
            .collect();
        let pat = pats.join("|");
        let _ = writeln!(out, "{indent}{pat}) COMPREPLY=( {expr} ); return 0 ;;");
    }
}

#[cfg(feature = "completions")]
fn zsh_action_suffix(label: &str, action: CompletionAction) -> String {
    match action {
        CompletionAction::None => format!(":{label}: "),
        CompletionAction::Enum(variants) => {
            let vals: Vec<&str> = variants.iter().map(|v| v.name).collect();
            format!(":{label}:({})", vals.join(" "))
        }
        CompletionAction::Path => format!(":{label}:_files"),
        CompletionAction::Dir => format!(":{label}:_files -/"),
        CompletionAction::Command => format!(":{label}:_command_names -e"),
        CompletionAction::Hostname => format!(":{label}:_hosts"),
    }
}

#[cfg(feature = "completions")]
fn render_zsh_completions(spec: &CommandSpec) -> String {
    let name = spec.name;
    let fn_name = format!("_{}", sanitize_shell_ident(name));
    let mut out = String::new();
    let _ = writeln!(out, "#compdef {name}\n");
    let _ = writeln!(out, "{fn_name}() {{");
    out.push_str("    local -a opts local_opts commands bare_opts\n");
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
            "        '--{pc}[Print effective config]:format:({})'",
            print_format_completion_words()
        );
    }
    if let Some(pcd) = spec.meta.print_config_diff {
        let _ = writeln!(
            out,
            "        '--{pcd}[Print non-default effective config]:format:({})'",
            print_format_completion_words()
        );
    }
    if let Some(pdc) = spec.meta.print_default_config {
        let _ = writeln!(
            out,
            "        '--{pdc}[Print default config]:format:({})'",
            print_format_completion_words()
        );
    }
    if let Some(ps) = spec.meta.print_schema {
        let _ = writeln!(out, "        '--{ps}[Print JSON Schema]'");
    }
    if let Some(comp) = spec.meta.completions {
        let _ = writeln!(
            out,
            "        '--{comp}[Generate completions]:shell:(bash zsh fish)'"
        );
    }
    let mut root_local_opts = Vec::new();
    if spec.overrides.accepts_flags() {
        let root_opts = collect_scope_completion_opts(
            spec,
            spec.name,
            spec.fields,
            spec.subcommands,
            spec.remaps,
            &[],
            spec.no_cli,
        );
        let global_opts: Vec<&CompletionOpt> = root_opts.iter().filter(|o| !o.local).collect();
        emit_zsh_opt_specs(&mut out, &global_opts);
        root_local_opts = root_opts.into_iter().filter(|o| o.local).collect();
    }
    out.push_str("    )\n");
    if !root_local_opts.is_empty() {
        out.push_str("    local_opts=(\n");
        let refs: Vec<&CompletionOpt> = root_local_opts.iter().collect();
        emit_zsh_opt_specs(&mut out, &refs);
        out.push_str("    )\n");
    }

    let root_scope = CompletionScope {
        name: spec.name,
        fields: spec.fields,
        subcommands: spec.subcommands,
        remaps: spec.remaps,
        canon_prefix: &[],
        no_cli: spec.no_cli,
    };
    let root_bare = if !spec.overrides.accepts_flags() {
        collect_scope_bare_entries(spec, &root_scope)
    } else {
        Vec::new()
    };
    let root_pos = collect_scope_positionals(spec.fields, spec.no_cli);
    let root_opts_expr = if root_local_opts.is_empty() {
        "$opts"
    } else {
        "$opts $local_opts"
    };

    emit_zsh_scope_dispatch(
        &mut out,
        spec,
        &fn_name,
        spec.subcommands,
        &root_pos,
        &root_bare,
        "    ",
        root_opts_expr,
    );
    out.push_str("}\n");

    emit_zsh_subcommand_helpers(
        &mut out,
        spec,
        &fn_name,
        &[],
        spec.no_cli,
        spec.overrides,
        spec.subcommands,
    );

    let _ = writeln!(out, "{fn_name} \"$@\"");
    out
}

#[cfg(feature = "completions")]
#[allow(clippy::too_many_arguments)]
fn emit_zsh_scope_dispatch(
    out: &mut String,
    spec: &CommandSpec,
    fn_prefix: &str,
    subcommands: &[SubcommandSpec],
    positionals: &[CompletionPos],
    bare_entries: &[(String, &'static str)],
    indent: &str,
    opts_expr: &str,
) {
    let visible_subs: Vec<&SubcommandSpec> = subcommands
        .iter()
        .filter(|s| !s.is_external && !s.hidden)
        .collect();
    if visible_subs.is_empty() {
        let mut extra_specs = Vec::new();
        for (idx, pos) in positionals.iter().enumerate() {
            let label = sanitize_shell_desc(&pos.label);
            let suffix = zsh_action_suffix(&label, pos.action);
            if pos.variadic {
                extra_specs.push(format!("'*{suffix}'"));
            } else {
                extra_specs.push(format!("'{}{suffix}'", idx + 1));
            }
        }
        if !bare_entries.is_empty() {
            let _ = writeln!(out, "{indent}bare_opts=(");
            for (key_eq, doc) in bare_entries {
                let desc = sanitize_shell_desc(doc);
                let _ = writeln!(out, "{indent}    '{key_eq}:{desc}'");
            }
            let _ = writeln!(out, "{indent})");
            extra_specs.push("'*::key=value:->bare'".to_owned());
            let _ = writeln!(
                out,
                "{indent}_arguments -s {opts_expr} {}",
                extra_specs.join(" ")
            );
            let _ = writeln!(
                out,
                "{indent}[[ \"$state\" == bare ]] && _describe -t options 'option' bare_opts -S ''"
            );
        } else if extra_specs.is_empty() {
            let _ = writeln!(out, "{indent}_arguments -s {opts_expr}");
        } else {
            let _ = writeln!(
                out,
                "{indent}_arguments -s {opts_expr} {}",
                extra_specs.join(" ")
            );
        }
        return;
    }
    let _ = writeln!(out, "{indent}commands=(");
    for sub in &visible_subs {
        let desc = sanitize_shell_desc(sub.about);
        let _ = writeln!(out, "{indent}    '{}:{desc}'", sub.name);
        for &alias in sub.aliases {
            let _ = writeln!(out, "{indent}    '{alias}:{desc}'");
        }
    }
    if let Some(help_verb) = spec.meta.help_subcommand {
        let _ = writeln!(out, "{indent}    '{help_verb}:Print help for a subcommand'");
    }
    let _ = writeln!(out, "{indent})");
    if !bare_entries.is_empty() {
        let _ = writeln!(out, "{indent}bare_opts=(");
        for (key_eq, doc) in bare_entries {
            let desc = sanitize_shell_desc(doc);
            let _ = writeln!(out, "{indent}    '{key_eq}:{desc}'");
        }
        let _ = writeln!(out, "{indent})");
    }
    let _ = writeln!(
        out,
        "{indent}_arguments -s {opts_expr} '1:command:->cmd' '*::arg:->args'"
    );
    let _ = writeln!(out, "{indent}case \"$state\" in");
    if bare_entries.is_empty() {
        let _ = writeln!(out, "{indent}    cmd) _describe 'command' commands ;;");
    } else {
        let _ = writeln!(
            out,
            "{indent}    cmd) _describe 'command' commands; _describe -t options 'option' bare_opts -S '' ;;"
        );
    }
    let _ = writeln!(out, "{indent}    args)");
    let _ = writeln!(out, "{indent}        case \"$words[1]\" in");
    for sub in visible_subs {
        let child_fn = format!("{fn_prefix}_{}", sanitize_shell_ident(sub.name));
        let mut names = vec![sub.name];
        names.extend_from_slice(sub.aliases);
        let _ = writeln!(
            out,
            "{indent}            {}) {child_fn} ;;",
            names.join("|")
        );
    }
    let _ = writeln!(out, "{indent}        esac");
    let _ = writeln!(out, "{indent}        ;;");
    let _ = writeln!(out, "{indent}esac");
}

#[cfg(feature = "completions")]
fn emit_zsh_subcommand_helpers(
    out: &mut String,
    spec: &CommandSpec,
    fn_prefix: &str,
    canon_prefix: &[String],
    parent_no_cli: bool,
    overrides: OverrideSyntax,
    subcommands: &'static [SubcommandSpec],
) {
    for sub in subcommands {
        if sub.is_external || sub.hidden {
            continue;
        }
        let child_fn = format!("{fn_prefix}_{}", sanitize_shell_ident(sub.name));
        let mut next_canon = canon_prefix.to_vec();
        next_canon.push(sub.config_key.to_owned());
        let sub_no_cli = parent_no_cli || sub.no_cli;
        let _ = writeln!(out, "\n{child_fn}() {{");
        out.push_str("    local -a sub_opts commands bare_opts\n");
        out.push_str("    sub_opts=(\n");
        let sub_scope = CompletionScope {
            name: sub.name,
            fields: sub.fields,
            subcommands: sub.subcommands,
            remaps: sub.remaps,
            canon_prefix: &next_canon,
            no_cli: sub_no_cli,
        };
        if overrides.accepts_flags() {
            let sub_opts = collect_scope_completion_opts(
                spec,
                sub.name,
                sub.fields,
                sub.subcommands,
                sub.remaps,
                &next_canon,
                sub_no_cli,
            );
            let refs: Vec<&CompletionOpt> = sub_opts.iter().collect();
            emit_zsh_opt_specs(out, &refs);
        }
        out.push_str("    )\n");
        let sub_bare = if !overrides.accepts_flags() {
            collect_scope_bare_entries(spec, &sub_scope)
        } else {
            Vec::new()
        };
        let sub_pos = collect_scope_positionals(sub.fields, sub_no_cli);
        emit_zsh_scope_dispatch(
            out,
            spec,
            &child_fn,
            sub.subcommands,
            &sub_pos,
            &sub_bare,
            "    ",
            "$opts $sub_opts",
        );
        out.push_str("}\n");
        emit_zsh_subcommand_helpers(
            out,
            spec,
            &child_fn,
            &next_canon,
            sub_no_cli,
            overrides,
            sub.subcommands,
        );
    }
}

#[cfg(feature = "completions")]
fn emit_zsh_opt_specs(out: &mut String, opts: &[&CompletionOpt]) {
    for &opt in opts {
        let desc = sanitize_shell_desc(opt.doc);
        let label_name = opt.long.rsplit('.').next().unwrap_or(&opt.long);
        let is_flag_only = opt.countable
            || opt
                .type_spec
                .is_some_and(|t| matches!(t.unwrap_wrappers(), TypeSpec::Bool));
        let suffix = if is_flag_only {
            String::new()
        } else {
            let action = resolve_completion_action(opt.value_hint, opt.type_spec);
            match action {
                CompletionAction::None => match opt.type_spec.map(TypeSpec::unwrap_wrappers) {
                    Some(other) => format!(":{}: ", other.label()),
                    None => ":value: ".to_owned(),
                },
                other => zsh_action_suffix(label_name, other),
            }
        };
        let long_esc = zsh_escape_flag_spec(&opt.long);
        let _ = writeln!(out, "        '--{long_esc}[{desc}]{suffix}'");
        for &alias in opt.aliases {
            let alias_esc = zsh_escape_flag_spec(alias);
            let _ = writeln!(out, "        '--{alias_esc}[{desc}]{suffix}'");
        }
        if opt.allows_negation {
            match opt.negate_long {
                Some(custom) => {
                    let custom_esc = zsh_escape_flag_spec(custom);
                    let _ = writeln!(out, "        '--{custom_esc}[Disable {}]'", opt.long);
                }
                None => {
                    let _ = writeln!(out, "        '--no-{long_esc}[Disable {}]'", opt.long);
                    for &alias in opt.aliases {
                        let alias_esc = zsh_escape_flag_spec(alias);
                        let _ = writeln!(out, "        '--no-{alias_esc}[Disable {}]'", opt.long);
                    }
                }
            }
            if let Some(neg_ch) = opt.negate_short {
                let mut buf = [0u8; 4];
                let ch_esc = zsh_escape_flag_spec(neg_ch.encode_utf8(&mut buf));
                let _ = writeln!(out, "        '-{ch_esc}[Disable {}]'", opt.long);
            }
        }
        if let Some(ch) = opt.short {
            let mut buf = [0u8; 4];
            let ch_esc = zsh_escape_flag_spec(ch.encode_utf8(&mut buf));
            let _ = writeln!(out, "        '-{ch_esc}[{desc}]{suffix}'");
        }
        for &ch in opt.short_aliases {
            let mut buf = [0u8; 4];
            let ch_esc = zsh_escape_flag_spec(ch.encode_utf8(&mut buf));
            let _ = writeln!(out, "        '-{ch_esc}[{desc}]{suffix}'");
        }
    }
}

#[cfg(feature = "completions")]
fn fish_action_args(action: CompletionAction, is_flag: bool) -> String {
    match action {
        CompletionAction::None => {
            if is_flag {
                " -r".to_owned()
            } else {
                String::new()
            }
        }
        CompletionAction::Enum(variants) => {
            let vals: Vec<&str> = variants.iter().map(|v| v.name).collect();
            if is_flag {
                format!(" -x -a '{}'", vals.join(" "))
            } else {
                format!(" -f -a '{}'", vals.join(" "))
            }
        }
        CompletionAction::Path => {
            if is_flag {
                " -r -F".to_owned()
            } else {
                " -F".to_owned()
            }
        }
        CompletionAction::Dir => {
            if is_flag {
                " -r -f -a '(__fish_complete_directories)'".to_owned()
            } else {
                " -f -a '(__fish_complete_directories)'".to_owned()
            }
        }
        CompletionAction::Command => {
            if is_flag {
                " -x -a '(__fish_complete_command)'".to_owned()
            } else {
                " -f -a '(__fish_complete_command)'".to_owned()
            }
        }
        CompletionAction::Hostname => {
            if is_flag {
                " -x -a '(__fish_print_hostnames)'".to_owned()
            } else {
                " -f -a '(__fish_print_hostnames)'".to_owned()
            }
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
            "complete -c {name} -l {pc} -a '{}' -d 'Print effective config'",
            print_format_completion_words()
        );
    }
    if let Some(pcd) = spec.meta.print_config_diff {
        let _ = writeln!(
            out,
            "complete -c {name} -l {pcd} -a '{}' -d 'Print non-default effective config'",
            print_format_completion_words()
        );
    }
    if let Some(pdc) = spec.meta.print_default_config {
        let _ = writeln!(
            out,
            "complete -c {name} -l {pdc} -a '{}' -d 'Print default config'",
            print_format_completion_words()
        );
    }
    if let Some(ps) = spec.meta.print_schema {
        let _ = writeln!(
            out,
            "complete -c {name} -l {ps} -d 'Print JSON Schema for configuration files'"
        );
    }
    if let Some(comp) = spec.meta.completions {
        let _ = writeln!(
            out,
            "complete -c {name} -l {comp} -x -a 'bash zsh fish' -d 'Generate shell completions'"
        );
    }

    let root_scope = CompletionScope {
        name: spec.name,
        fields: spec.fields,
        subcommands: spec.subcommands,
        remaps: spec.remaps,
        canon_prefix: &[],
        no_cli: spec.no_cli,
    };
    emit_fish_fields(&mut out, spec, None, &root_scope);
    emit_fish_subcommands(&mut out, spec, &[], &[], spec.no_cli, spec.subcommands);
    out
}

#[cfg(feature = "completions")]
fn emit_fish_subcommands(
    out: &mut String,
    spec: &CommandSpec,
    ancestors: &[&str],
    canon_prefix: &[String],
    parent_no_cli: bool,
    subcommands: &'static [SubcommandSpec],
) {
    let visible_subs: Vec<&SubcommandSpec> = subcommands
        .iter()
        .filter(|s| !s.is_external && !s.hidden)
        .collect();
    if visible_subs.is_empty() {
        return;
    }
    let cmd = spec.name;
    let mut siblings: Vec<&str> = Vec::new();
    for s in &visible_subs {
        siblings.push(s.name);
        siblings.extend_from_slice(s.aliases);
    }
    if let Some(help_verb) = spec.meta.help_subcommand {
        siblings.push(help_verb);
    }
    let mut parts: Vec<String> = ancestors
        .iter()
        .map(|a| format!("__fish_seen_subcommand_from {a}"))
        .collect();
    parts.push(format!(
        "not __fish_seen_subcommand_from {}",
        siblings.join(" ")
    ));
    let sub_cond = parts.join("; and ");

    for sub in &visible_subs {
        let desc = sanitize_fish_desc(sub.about);
        let _ = writeln!(
            out,
            "complete -c {cmd} -n '{sub_cond}' -f -a '{}' -d '{desc}'",
            sub.name
        );
        for &alias in sub.aliases {
            let _ = writeln!(
                out,
                "complete -c {cmd} -n '{sub_cond}' -f -a '{alias}' -d '{desc}'"
            );
        }
    }
    if let Some(help_verb) = spec.meta.help_subcommand {
        let _ = writeln!(
            out,
            "complete -c {cmd} -n '{sub_cond}' -f -a '{help_verb}' -d 'Print help for a subcommand'"
        );
    }

    for sub in visible_subs {
        let mut names = vec![sub.name];
        names.extend_from_slice(sub.aliases);
        let sub_tokens = names.join(" ");
        let mut next_ancestors: Vec<String> = ancestors.iter().map(|s| (*s).to_owned()).collect();
        next_ancestors.push(sub_tokens);
        let next_anc_refs: Vec<&str> = next_ancestors.iter().map(String::as_str).collect();
        let mut next_canon = canon_prefix.to_vec();
        next_canon.push(sub.config_key.to_owned());
        let sub_no_cli = parent_no_cli || sub.no_cli;
        let field_cond: String = next_anc_refs
            .iter()
            .map(|a| format!("__fish_seen_subcommand_from {a}"))
            .collect::<Vec<_>>()
            .join("; and ");
        let sub_scope = CompletionScope {
            name: sub.name,
            fields: sub.fields,
            subcommands: sub.subcommands,
            remaps: sub.remaps,
            canon_prefix: &next_canon,
            no_cli: sub_no_cli,
        };
        emit_fish_fields(out, spec, Some(&field_cond), &sub_scope);
        emit_fish_subcommands(
            out,
            spec,
            &next_anc_refs,
            &next_canon,
            sub_no_cli,
            sub.subcommands,
        );
    }
}

#[cfg(feature = "completions")]
fn fish_local_cond(base_cond: Option<&str>, subcommands: &[SubcommandSpec]) -> Option<String> {
    let mut children: Vec<&str> = Vec::new();
    for s in subcommands {
        if !s.is_external && !s.hidden {
            children.push(s.name);
            children.extend_from_slice(s.aliases);
        }
    }
    if children.is_empty() {
        return base_cond.map(str::to_owned);
    }
    let not_seen = format!("not __fish_seen_subcommand_from {}", children.join(" "));
    Some(match base_cond {
        Some(base) => format!("{base}; and {not_seen}"),
        None => not_seen,
    })
}

#[cfg(feature = "completions")]
fn emit_fish_fields(
    out: &mut String,
    spec: &CommandSpec,
    cond: Option<&str>,
    scope: &CompletionScope<'_>,
) {
    let cmd = spec.name;
    let cond_arg = match cond {
        Some(c) => format!(" -n '{c}'"),
        None => String::new(),
    };
    let local_cond_str = fish_local_cond(cond, scope.subcommands);
    let local_cond_arg = match local_cond_str.as_deref() {
        Some(c) => format!(" -n '{c}'"),
        None => String::new(),
    };
    for pos in collect_scope_positionals(scope.fields, scope.no_cli) {
        let action_arg = fish_action_args(pos.action, false);
        if !action_arg.is_empty() {
            let desc = sanitize_fish_desc(pos.doc);
            let _ = writeln!(out, "complete -c {cmd}{cond_arg}{action_arg} -d '{desc}'");
        }
    }
    if !spec.overrides.accepts_flags() {
        for (key_eq, doc) in collect_scope_bare_entries(spec, scope) {
            let desc = sanitize_fish_desc(doc);
            let _ = writeln!(
                out,
                "complete -c {cmd}{cond_arg} -f -a '{key_eq}' -d '{desc}'"
            );
        }
        return;
    }
    for opt in collect_scope_completion_opts(
        spec,
        scope.name,
        scope.fields,
        scope.subcommands,
        scope.remaps,
        scope.canon_prefix,
        scope.no_cli,
    ) {
        let opt_cond = if opt.local {
            &local_cond_arg
        } else {
            &cond_arg
        };
        let desc = sanitize_fish_desc(opt.doc);
        let short = match opt.short {
            Some(ch) => fish_short_arg(ch),
            None => String::new(),
        };
        let is_flag_only = opt.countable
            || opt
                .type_spec
                .is_some_and(|t| matches!(t.unwrap_wrappers(), TypeSpec::Bool));
        let extra = if is_flag_only {
            String::new()
        } else {
            let action = resolve_completion_action(opt.value_hint, opt.type_spec);
            fish_action_args(action, true)
        };
        let _ = writeln!(
            out,
            "complete -c {cmd}{opt_cond}{short}{}{extra} -d '{desc}'",
            fish_long_arg(&opt.long)
        );
        for &alias in opt.aliases {
            let _ = writeln!(
                out,
                "complete -c {cmd}{opt_cond}{}{extra} -d '{desc}'",
                fish_long_arg(alias)
            );
        }
        for &ch in opt.short_aliases {
            let _ = writeln!(
                out,
                "complete -c {cmd}{opt_cond}{}{extra} -d '{desc}'",
                fish_short_arg(ch)
            );
        }
        if opt.allows_negation {
            let neg_short = match opt.negate_short {
                Some(ch) => fish_short_arg(ch),
                None => String::new(),
            };
            match opt.negate_long {
                Some(custom) => {
                    let _ = writeln!(
                        out,
                        "complete -c {cmd}{opt_cond}{neg_short}{} -d 'Disable {}'",
                        fish_long_arg(custom),
                        opt.long
                    );
                }
                None => {
                    let _ = writeln!(
                        out,
                        "complete -c {cmd}{opt_cond}{neg_short}{} -d 'Disable {}'",
                        fish_long_arg(&format!("no-{}", opt.long)),
                        opt.long
                    );
                    for &alias in opt.aliases {
                        let _ = writeln!(
                            out,
                            "complete -c {cmd}{opt_cond}{} -d 'Disable {}'",
                            fish_long_arg(&format!("no-{alias}")),
                            opt.long
                        );
                    }
                }
            }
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
