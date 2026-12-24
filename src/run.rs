//! Root [`Clic`] trait, [`ParseOptions`], and the unified layering pipeline
//! combining auto-discovered config files, explicit config files, environment
//! variables, CLI arguments, and optional interactive prompts.
//!
//! # Layer precedence (lowest -> highest)
//!
//! 1. Schema defaults (`#[clic(default)]`, `#[clic(default = ...)]`, and
//!    implicit defaults on `Option<T>`, `bool`, all-defaulted nested structs,
//!    and standard option packs)
//! 2. Auto-discovered config files (opt-in via `#[clic(discover(...))]`,
//!    skipped when `--no-config` is passed):
//!    - `system`: `/etc/<name>/config.<ext>`
//!    - `user`: `$XDG_CONFIG_HOME/<name>/config.<ext>` (fallback
//!      `~/.config/<name>/config.<ext>`)
//!    - `walk_up`: ancestor directories down to `cwd`, stopping at filesystem
//!      (`st_dev`) or owner (`st_uid`) boundaries
//!    - `local`: `./<config_name>.<ext>`
//! 3. Explicit config files: `<PREFIX>_CONFIG` environment variable
//!    (`:`-separated path-list), then `-c` / `--config` CLI flags in order
//! 4. Environment variables (`<PREFIX>_*` and explicit `#[clic(env = "...")]`)
//! 5. CLI arguments (flags, dotted nested overrides, positionals, `--unset`)
//!    applied left-to-right
//! 6. Interactive prompts (TTY-only, when active) for remaining missing fields
//!
//! # Entrypoints
//!
//! - [`Clic::parse`] / [`Clic::parse_details`] read `std::env::args_os()` and
//!   `std::env::vars_os()`, print warnings or diagnostics to `stderr`, handle
//!   meta-actions (`--help`, `--version`, etc.) on `stdout`, and exit with
//!   standardized [`crate::exit`] codes.
//! - [`Clic::parse_from`] / [`Clic::parse_with`] are pure and non-exiting for
//!   libraries and tests, returning `Result<`[`Outcome`]`<Self>, `[`Error`]`>`.
//! - [`Clic::validate`] runs all declarative constraints (`min`, `max`,
//!   `non_empty`), custom `validate` callbacks, and cross-field relations
//!   (`conflicts_with`, `requires`) recursively on a directly instantiated
//!   Rust struct.
//!
//! ```rust
//! # #[cfg(feature = "derive")]
//! # fn main() {
//! use clic::{Clic, Outcome, ParseOptions};
//!
//! #[derive(Debug, PartialEq, Clic)]
//! #[clic(name = "app", version = "1.0.0")]
//! struct App {
//!     #[clic(short = 'p', default = 8080, min = 1, max = 65535)]
//!     port: u16,
//! }
//!
//! // Pure parsing via `parse_from`: env overrides defaults, CLI overrides env.
//! let Outcome::Run(parsed) = App::parse_from(["--port", "9090"], [("APP_PORT", "7000")]).unwrap()
//! else {
//!     panic!("expected Run");
//! };
//! assert_eq!(parsed.value.port, 9090);
//!
//! // Direct Rust instantiation can run the same field checkers via `.validate()`.
//! assert!(App { port: 8080 }.validate().is_ok());
//! assert!(App { port: 0 }.validate().is_err());
//!
//! // Meta-actions return `Outcome::Exit` instead of terminating the process.
//! let Outcome::Exit { stdout, code, .. } =
//!     App::parse_with(["--version"], Vec::<(&str, &str)>::new(), ParseOptions::new()).unwrap()
//! else {
//!     panic!("expected Exit");
//! };
//! assert_eq!(code, 0);
//! assert_eq!(stdout, "app 1.0.0\n");
//! # }
//! # #[cfg(not(feature = "derive"))]
//! # fn main() {}
//! ```

use std::env;
use std::ffi::OsString;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process;

use crate::cli::{
    MetaAction, apply_cli_ops, check_inactive_subcommand_cli_entries, parse_args_with_formats,
};
use crate::env::parse_env;
use crate::error::{
    Error, ErrorKind, Issue, Warning, WarningKind, exit, format_deprecated_message,
};
use crate::format::{ConfigFormat, FormatRegistry, discover_files_in};
use crate::prompt::{NoPrompt, PromptRun, Prompter, prompt_missing_with_hook};
use crate::render::{
    render_completions, render_help, render_print_config_with_formats,
    render_print_default_config_with_formats, render_usage_hint, render_version,
};
use crate::schema::{CommandSpec, FieldSpec, SubcommandSpec, TypeSpec};
use crate::tree::{
    Entry, Node, Scalar, SourceKind, Table, lay, mark_secret_lines, validate_no_table_in_list,
};
use crate::value::{ReadCtx, Value};
use crate::{Outcome, Parsed};

/// Options controlling parsing via [`Clic::parse_with`],
/// [`Clic::parse_with_options`], and [`Clic::parse_details_with`].
pub struct ParseOptions {
    formats: FormatRegistry,
    cwd: Option<PathBuf>,
    system_config_dir: Option<PathBuf>,
    prompter: Option<Box<dyn Prompter>>,
}

impl Default for ParseOptions {
    fn default() -> Self {
        Self {
            formats: FormatRegistry::defaults(),
            cwd: None,
            system_config_dir: None,
            prompter: None,
        }
    }
}

impl ParseOptions {
    /// Creates default parse options.
    pub fn new() -> Self {
        Self::default()
    }

    /// Replaces the config format registry.
    pub fn with_formats(mut self, formats: FormatRegistry) -> Self {
        self.formats = formats;
        self
    }

    /// Registers an additional custom [`ConfigFormat`].
    pub fn with_format(mut self, format: impl ConfigFormat + 'static) -> Self {
        self.formats.register(Box::new(format));
        self
    }

    /// Sets the working directory used for relative paths and config discovery.
    pub fn with_cwd(mut self, cwd: impl Into<PathBuf>) -> Self {
        self.cwd = Some(cwd.into());
        self
    }

    /// Overrides the system config root directory (useful in tests).
    pub fn with_system_config_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.system_config_dir = Some(dir.into());
        self
    }

    /// Injects a custom [`Prompter`] for interactive missing-field prompts.
    pub fn with_prompter(mut self, prompter: impl Prompter + 'static) -> Self {
        self.prompter = Some(Box::new(prompter));
        self
    }

    /// Registered configuration file formats.
    pub fn formats(&self) -> &FormatRegistry {
        &self.formats
    }

    /// Explicit working directory override, if set.
    pub fn cwd(&self) -> Option<&Path> {
        self.cwd.as_deref()
    }

    /// Explicit system config directory override, if set.
    pub fn system_config_dir(&self) -> Option<&Path> {
        self.system_config_dir.as_deref()
    }
}

/// Root command interface implemented by `#[derive(Clic)]` structs.
///
/// Sealed so only `#[derive(Clic)]` structs implement it.
///
/// Provides zero-boilerplate process entrypoints ([`Clic::parse`],
/// [`Clic::parse_details`], [`Clic::parse_with_options`],
/// [`Clic::parse_details_with`]), non-exiting process entrypoints
/// ([`Clic::try_parse`], [`Clic::try_parse_with`]), and pure library
/// entrypoints ([`Clic::parse_from`], [`Clic::parse_with`]).
pub trait Clic: Value + crate::__private::Sealed {
    /// Complete validated static command specification.
    #[doc(hidden)]
    const SPEC: CommandSpec;

    /// Materializes `Self` from the final merged `table` and `active_subcommands`.
    #[doc(hidden)]
    fn from_merged(table: &Table, active_subcommands: &[String], ctx: &mut ReadCtx)
    -> Option<Self>;

    /// Validates declarative field constraints (`min`, `max`, `non_empty`),
    /// custom `validate` callbacks, and cross-field relations
    /// (`conflicts_with`, `requires`) recursively on an already-constructed
    /// value, collecting all errors together.
    ///
    /// Useful when instantiating a `#[derive(Clic)]` struct directly in Rust
    /// rather than going through CLI/config/env parsing. Source-layer rules
    /// (`cli_only`, `config_only`, `env_only`, `allow_cli`) do not apply to
    /// direct Rust instances.
    fn validate(&self) -> Result<(), Error> {
        let mut ctx = ReadCtx::new().with_redacted_marker(Self::SPEC.redacted);
        self.validate_into(&mut ctx);
        ctx.finish()
    }

    /// Parses process arguments, environment variables, and config files.
    ///
    /// Prints warnings to `stderr`. Exits with `0` after printing built-in
    /// meta-action output (`--help`, `--version`, etc.), or exits with
    /// [`Error::exit_code`] after printing diagnostics to `stderr`.
    fn parse() -> Self {
        Self::parse_details().value
    }

    /// Same as [`Clic::parse`], returning the full [`Parsed`] result including
    /// loaded config file paths and non-fatal warnings.
    fn parse_details() -> Parsed<Self> {
        Self::parse_details_with(ParseOptions::default())
    }

    /// Like [`Clic::parse`], applying custom [`ParseOptions`] (such as a custom
    /// [`ConfigFormat`] or [`Prompter`]) while keeping standard process
    /// argument/env reading, printing, and exit codes.
    fn parse_with_options(options: ParseOptions) -> Self {
        Self::parse_details_with(options).value
    }

    /// Like [`Clic::parse_details`], applying custom [`ParseOptions`].
    fn parse_details_with(options: ParseOptions) -> Parsed<Self> {
        let result = Self::try_parse_with(options);
        let mut stdout = io::stdout().lock();
        let mut stderr = io::stderr().lock();
        match write_outcome(result, &mut stdout, &mut stderr) {
            Ok(parsed) => parsed,
            Err(code) => process::exit(i32::from(code)),
        }
    }

    /// Reads process arguments and environment variables (attaching
    /// `TerminalPrompter` when the `interactive` feature is enabled) without
    /// printing or calling `process::exit`.
    ///
    /// Pair with [`write_outcome`] inside `fn main() -> std::process::ExitCode`
    /// so Rust destructors run cleanly on `--help`, `--version`, and errors.
    fn try_parse() -> Result<Outcome<Self>, Error> {
        Self::try_parse_with(ParseOptions::default())
    }

    /// Like [`Clic::try_parse`], applying custom [`ParseOptions`].
    fn try_parse_with(options: ParseOptions) -> Result<Outcome<Self>, Error> {
        let args: Vec<OsString> = env::args_os().skip(1).collect();
        let vars: Vec<(OsString, OsString)> = env::vars_os().collect();
        #[cfg(feature = "interactive")]
        let options = if options.prompter.is_none() {
            options.with_prompter(crate::prompt::TerminalPrompter::new())
        } else {
            options
        };
        Self::parse_with(args, vars, options)
    }

    /// Pure, non-exiting parse from explicit CLI arguments (without `argv[0]`)
    /// and environment key-value pairs using default [`ParseOptions`].
    fn parse_from<A, Arg, E, K, V>(args: A, env: E) -> Result<Outcome<Self>, Error>
    where
        A: IntoIterator<Item = Arg>,
        Arg: Into<OsString>,
        E: IntoIterator<Item = (K, V)>,
        K: Into<OsString>,
        V: Into<OsString>,
    {
        Self::parse_with(args, env, ParseOptions::default())
    }

    /// Pure, non-exiting parse with custom [`ParseOptions`].
    fn parse_with<A, Arg, E, K, V>(
        args: A,
        env: E,
        options: ParseOptions,
    ) -> Result<Outcome<Self>, Error>
    where
        A: IntoIterator<Item = Arg>,
        Arg: Into<OsString>,
        E: IntoIterator<Item = (K, V)>,
        K: Into<OsString>,
        V: Into<OsString>,
    {
        run_spec(&Self::SPEC, args, env, options, Self::from_merged)
    }
}

/// Writes the CLI-facing output of a [`Clic::try_parse`] / [`Clic::parse_with`]
/// result to `stdout` and `stderr` without terminating the process.
///
/// - On [`Outcome::Run`], writes any warnings to `stderr` and returns `Ok(parsed)`.
/// - On [`Outcome::Exit`], writes `stdout` text to `stdout`, flushes it, and
///   returns `Err(code)`.
/// - On [`Err`], writes `error: ...` (plus optional usage help) to `stderr` and
///   returns `Err(error.exit_code())`.
pub fn write_outcome<T>(
    result: Result<Outcome<T>, Error>,
    stdout: &mut impl Write,
    stderr: &mut impl Write,
) -> Result<Parsed<T>, u8> {
    match result {
        Ok(Outcome::Run(parsed)) => {
            for warning in &parsed.warnings {
                let _ = writeln!(stderr, "{warning}");
            }
            Ok(parsed)
        }
        Ok(Outcome::Exit {
            stdout: text, code, ..
        }) => {
            let _ = stdout.write_all(text.as_bytes());
            let _ = stdout.flush();
            Err(code)
        }
        Err(error) => {
            let _ = writeln!(stderr, "error: {error}");
            if let Some(help) = error.help() {
                let _ = writeln!(stderr);
                let _ = stderr.write_all(help.as_bytes());
                if !help.ends_with('\n') {
                    let _ = writeln!(stderr);
                }
            }
            Err(error.exit_code())
        }
    }
}

/// Runs `clic`'s full parsing pipeline (CLI flags, env vars, opt-in
/// auto-discovery, explicit config files, merging, interactive prompting, and
/// built-in meta-actions) against any [`CommandSpec`], materializing the final
/// value with `materialize`.
#[doc(hidden)]
pub fn run_spec<T, A, Arg, E, K, V>(
    spec: &CommandSpec,
    args: A,
    env: E,
    options: ParseOptions,
    materialize: impl FnOnce(&Table, &[String], &mut ReadCtx) -> Option<T>,
) -> Result<Outcome<T>, Error>
where
    A: IntoIterator<Item = Arg>,
    Arg: Into<OsString>,
    E: IntoIterator<Item = (K, V)>,
    K: Into<OsString>,
    V: Into<OsString>,
{
    run_spec_with_prompt_validator(spec, args, env, options, |_, _| Ok(()), materialize)
}

/// Like [`run_spec`], additionally invoking `prompt_validator` for each
/// interactively prompted field so host-language custom validators can trigger
/// live re-prompting.
#[doc(hidden)]
pub fn run_spec_with_prompt_validator<T, A, Arg, E, K, V>(
    spec: &CommandSpec,
    args: A,
    env: E,
    options: ParseOptions,
    mut prompt_validator: impl FnMut(&[String], &Entry) -> Result<(), String>,
    materialize: impl FnOnce(&Table, &[String], &mut ReadCtx) -> Option<T>,
) -> Result<Outcome<T>, Error>
where
    A: IntoIterator<Item = Arg>,
    Arg: Into<OsString>,
    E: IntoIterator<Item = (K, V)>,
    K: Into<OsString>,
    V: Into<OsString>,
{
    let args_vec: Vec<OsString> = args.into_iter().map(Into::into).collect();
    let env_vec: Vec<(OsString, OsString)> =
        env.into_iter().map(|(k, v)| (k.into(), v.into())).collect();
    let cwd = match options.cwd {
        Some(dir) => dir,
        None => env::current_dir().map_err(|error| {
            Error::from_issue(Issue::new(
                ErrorKind::Io,
                format!("could not determine working directory: {error}"),
            ))
            .with_source(error)
        })?,
    };
    let system_dir = options
        .system_config_dir
        .unwrap_or_else(|| PathBuf::from("/etc"));

    let mut prompter = options.prompter.unwrap_or_else(|| Box::new(NoPrompt));
    let format_exts = options.formats.extensions();
    let cli = parse_args_with_formats(spec, &args_vec, &cwd, &format_exts)?;

    // Early meta-actions that do not depend on merged config values.
    if let Some(meta) = &cli.meta {
        match meta {
            MetaAction::Version => {
                return Ok(Outcome::Exit {
                    stdout: render_version(spec),
                    code: exit::OK,
                });
            }
            MetaAction::Help { subcommand_path } => {
                return Ok(Outcome::Exit {
                    stdout: render_help(spec, subcommand_path),
                    code: exit::OK,
                });
            }
            MetaAction::PrintDefaultConfig { format } => {
                return Ok(Outcome::Exit {
                    stdout: render_print_default_config_with_formats(
                        spec,
                        format.as_deref(),
                        Some(&options.formats),
                    )
                    .map_err(|err| attach_usage_hint(err, spec, &cli.subcommand_cli_names))?,
                    code: exit::OK,
                });
            }
            MetaAction::Completions { shell } => {
                return Ok(Outcome::Exit {
                    stdout: render_completions(spec, shell)
                        .map_err(|err| attach_usage_hint(err, spec, &cli.subcommand_cli_names))?,
                    code: exit::OK,
                });
            }
            MetaAction::PrintConfig { .. } => {}
        }
    }

    // Parse environment variables against active subcommands.
    let mut active_subcommands = cli.subcommands;
    let env_parsed = parse_env(spec, &active_subcommands, &env_vec, &cwd)?;

    // Collect config files in exact precedence order:
    // discovered -> <PREFIX>_CONFIG -> --config / -c
    let mut config_paths = Vec::new();
    if !cli.no_config && spec.discover.any() {
        let discovered = discover_files_in(
            spec,
            &options.formats,
            &cwd,
            |key| {
                env_vec
                    .iter()
                    .rev()
                    .find(|(k, _)| k.to_str() == Some(key))
                    .map(|(_, v)| v.clone())
            },
            &system_dir,
        )?;
        config_paths.extend(discovered);
    }
    for path in env_parsed.config_files.into_iter().chain(cli.config_files) {
        config_paths.push(resolve_config_path(&cwd, path));
    }

    let mut env_warnings = env_parsed.warnings;
    let cli_warnings = cli.warnings;

    // Layer files, environment, and CLI operations into one tree.
    let mut tree = Table::new();
    let mut loaded_files = Vec::with_capacity(config_paths.len());
    let has_secrets = spec.has_secrets();
    if spec.accepts_config() {
        for path in config_paths {
            let file_table = match options.formats.parse_file(&path) {
                Ok(t) => t,
                Err(err) => {
                    return Err(if has_secrets {
                        err.strip_line_snippets()
                    } else {
                        err
                    });
                }
            };
            if has_secrets {
                mark_secret_lines(&file_table, spec);
            }
            lay(&mut tree, file_table);
            loaded_files.push(path);
        }
    }
    lay(&mut tree, env_parsed.table);
    apply_cli_ops(&mut tree, cli.ops)?;
    validate_no_table_in_list(&tree)?;

    // Prompt interactively for missing values when active and permitted.
    // If prompting selects a subcommand that was not passed on the CLI,
    // re-parse env bindings for that subcommand and layer them below CLI
    // overrides before prompting its missing fields.
    prompt_missing_with_hook(
        spec,
        &mut active_subcommands,
        &mut tree,
        PromptRun {
            prompter: prompter.as_mut(),
            cli_interactive: cli.interactive,
            env_vars: &env_vec,
            cwd: &cwd,
        },
        |selected_subs, tree| {
            let sub_env = parse_env(spec, selected_subs, &env_vec, &cwd)?;
            merge_env_below_cli(tree, sub_env.table);
            env_warnings = sub_env.warnings;
            Ok(())
        },
        &mut prompt_validator,
    )
    .map_err(|err| attach_subcommand_help(err, spec, &active_subcommands))?;
    validate_no_table_in_list(&tree)?;
    check_inactive_subcommand_cli_entries(spec.subcommands, &tree, &active_subcommands)
        .map_err(|err| attach_usage_hint(err, spec, &active_subcommands))?;

    // Materialize the typed value and collect all issues in one pass.
    let mut ctx = ReadCtx::new().with_redacted_marker(spec.redacted);
    let value = ctx.with_scope_no_config(spec.no_config, |c| {
        materialize(&tree, &active_subcommands, c)
    });
    ctx.finish()
        .map_err(|err| attach_subcommand_help(err, spec, &active_subcommands))?;
    let value = value.expect("materialize returned None without recording an issue");

    if let Some(MetaAction::PrintConfig { format }) = cli.meta {
        return Ok(Outcome::Exit {
            stdout: render_print_config_with_formats(
                spec,
                &active_subcommands,
                &tree,
                &loaded_files,
                format.as_deref(),
                Some(&options.formats),
            )
            .map_err(|err| attach_usage_hint(err, spec, &active_subcommands))?,
            code: exit::OK,
        });
    }

    let mut warnings = env_warnings;
    warnings.extend(cli_warnings);
    collect_deprecation_warnings(spec, &active_subcommands, &tree, &mut warnings);

    Ok(Outcome::Run(Parsed {
        value,
        files: loaded_files,
        warnings,
    }))
}

fn collect_deprecation_warnings(
    spec: &CommandSpec,
    active_subcommands: &[String],
    tree: &Table,
    warnings: &mut Vec<Warning>,
) {
    let mut path = Vec::new();
    walk_scope_deprecations(
        spec.fields,
        spec.subcommands,
        active_subcommands,
        tree,
        &mut path,
        false,
        spec.redacted,
        warnings,
    );
}

#[allow(clippy::too_many_arguments)]
fn walk_scope_deprecations(
    fields: &[FieldSpec],
    subcommands: &[SubcommandSpec],
    active_subcommands: &[String],
    table: &Table,
    path: &mut Vec<String>,
    in_secret: bool,
    redacted: &'static str,
    warnings: &mut Vec<Warning>,
) {
    for field in fields {
        let Some(entry) = table.get(field.name) else {
            continue;
        };
        if entry.from.kind() == SourceKind::Default {
            continue;
        }
        let field_secret = in_secret || field.secret || field.type_spec.is_secret();
        path.push(field.name.to_owned());
        if let Some(note) = field.deprecated {
            warnings.push(entry.warning_maybe_secret(
                WarningKind::Deprecated,
                path.clone(),
                format_deprecated_message(&format!("field `{}`", field.name), note),
                field_secret,
            ));
        }
        walk_type_deprecations(
            entry,
            &field.type_spec,
            path,
            field_secret,
            redacted,
            warnings,
        );
        path.pop();
    }

    if let Some((head, tail)) = active_subcommands.split_first()
        && let Some(sub) = subcommands.iter().find(|s| s.config_key == head)
    {
        path.push(sub.config_key.to_owned());
        if let Some(note) = sub.deprecated {
            warnings.push(
                Warning::typed(
                    WarningKind::Deprecated,
                    format_deprecated_message(&format!("subcommand `{}`", sub.name), note),
                )
                .with_path(path.clone()),
            );
        }
        let empty = Table::new();
        let sub_table = match table.get(head) {
            Some(Entry {
                node: Node::Table(t),
                ..
            }) => t,
            _ => &empty,
        };
        walk_scope_deprecations(
            sub.fields,
            sub.subcommands,
            tail,
            sub_table,
            path,
            in_secret,
            redacted,
            warnings,
        );
        path.pop();
    }
}

fn walk_type_deprecations(
    entry: &Entry,
    ty: &TypeSpec,
    path: &mut Vec<String>,
    in_secret: bool,
    redacted: &'static str,
    warnings: &mut Vec<Warning>,
) {
    match ty {
        TypeSpec::Optional(inner) => {
            if !matches!(entry.node, Node::Scalar(Scalar::Null)) {
                walk_type_deprecations(entry, inner, path, in_secret, redacted, warnings);
            }
        }
        TypeSpec::Secret(inner) => {
            walk_type_deprecations(entry, inner, path, true, redacted, warnings);
        }
        TypeSpec::Struct(fields) => {
            if let Node::Table(map) = &entry.node {
                walk_scope_deprecations(fields, &[], &[], map, path, in_secret, redacted, warnings);
            }
        }
        TypeSpec::Map(val_ty) => {
            if let Node::Table(map) = &entry.node {
                for (key, item) in map {
                    let seg = if in_secret {
                        redacted.to_owned()
                    } else {
                        key.clone()
                    };
                    path.push(seg);
                    walk_type_deprecations(item, val_ty, path, in_secret, redacted, warnings);
                    path.pop();
                }
            }
        }
        TypeSpec::List(elem_ty) => {
            if let Node::List(items) = &entry.node {
                for (idx, item) in items.iter().enumerate() {
                    path.push(idx.to_string());
                    walk_type_deprecations(item, elem_ty, path, in_secret, redacted, warnings);
                    path.pop();
                }
            }
        }
        TypeSpec::Tuple(elems) => {
            if let Node::List(items) = &entry.node {
                for (idx, (item, elem_ty)) in items.iter().zip(elems.iter()).enumerate() {
                    path.push(idx.to_string());
                    walk_type_deprecations(item, elem_ty, path, in_secret, redacted, warnings);
                    path.pop();
                }
            }
        }
        TypeSpec::Enum(variants) => match &entry.node {
            Node::Scalar(Scalar::String(s)) | Node::Typed { value: s, .. } => {
                let lower = s.to_ascii_lowercase();
                if let Some(variant) = variants.iter().find(|v| {
                    v.payload.is_none()
                        && (v.name.eq_ignore_ascii_case(s)
                            || crate::remap::cli_seg_eq(v.name, &lower))
                }) && let Some(note) = variant.deprecated
                {
                    warnings.push(entry.warning_maybe_secret(
                        WarningKind::Deprecated,
                        path.clone(),
                        format_deprecated_message(&format!("variant `{}`", variant.name), note),
                        in_secret,
                    ));
                }
            }
            Node::Table(map) => {
                for (key, payload_entry) in map {
                    let lower = key.to_ascii_lowercase();
                    let Some(variant) = variants.iter().find(|v| {
                        v.name == key
                            || v.name.eq_ignore_ascii_case(key)
                            || crate::remap::cli_seg_eq(v.name, &lower)
                    }) else {
                        continue;
                    };
                    if let Some(note) = variant.deprecated {
                        warnings.push(payload_entry.warning_maybe_secret(
                            WarningKind::Deprecated,
                            path.clone(),
                            format_deprecated_message(&format!("variant `{}`", variant.name), note),
                            in_secret,
                        ));
                    }
                    if let Some(payload_ty) = variant.payload {
                        path.push(variant.name.to_owned());
                        walk_type_deprecations(
                            payload_entry,
                            payload_ty,
                            path,
                            in_secret,
                            redacted,
                            warnings,
                        );
                        path.pop();
                    }
                }
            }
            _ => {}
        },
        _ => {}
    }
}

fn merge_env_below_cli(dst: &mut Table, src: Table) {
    for (key, entry) in src {
        match (dst.get_mut(&key), entry.node) {
            (Some(existing), Node::Table(src_tbl)) if matches!(existing.node, Node::Table(_)) => {
                if let Node::Table(dst_tbl) = &mut existing.node {
                    merge_env_below_cli(dst_tbl, src_tbl);
                }
            }
            (Some(existing), _)
                if matches!(existing.from.kind(), SourceKind::Cli | SourceKind::Prompt) =>
            {
                // Preserve higher-precedence CLI and prompt entries.
            }
            (_, node) => {
                dst.insert(key, Entry::new(node, entry.from, entry.at));
            }
        }
    }
}

fn resolve_config_path(cwd: &Path, path: PathBuf) -> PathBuf {
    if path.is_relative() {
        cwd.join(path)
    } else {
        path
    }
}

fn attach_usage_hint(err: Error, spec: &CommandSpec, subcommands: &[String]) -> Error {
    if err.help().is_none() && err.issues().iter().any(|i| i.kind() == ErrorKind::Usage) {
        err.with_help(render_usage_hint(spec, subcommands))
    } else {
        err
    }
}

fn attach_subcommand_help(err: Error, spec: &CommandSpec, subcommands: &[String]) -> Error {
    if err.help().is_none() && err.issues().iter().any(|i| i.kind() == ErrorKind::Usage) {
        err.with_help(render_help(spec, subcommands))
    } else {
        err
    }
}
