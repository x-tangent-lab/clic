//! Root [`Clic`] trait, [`ParseOptions`], and the unified layering pipeline
//! combining auto-discovered config files, explicit config files, environment
//! variables, and CLI arguments.

use std::env;
use std::ffi::OsString;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process;

use crate::cli::{MetaAction, apply_cli_ops, parse_args};
use crate::env::parse_env;
use crate::error::{Error, ErrorKind, Issue, exit};
use crate::format::{ConfigFormat, FormatRegistry, discover_files_in};
use crate::schema::CommandSpec;
use crate::tree::{Table, lay, validate_no_table_in_list};
use crate::value::ReadCtx;
use crate::{Outcome, Parsed};

/// Options controlling pure parsing via [`Clic::parse_with`].
pub struct ParseOptions {
    /// Registered configuration file formats (defaults to enabled built-ins).
    pub formats: FormatRegistry,
    /// Working directory used to resolve relative paths and local discovery.
    /// When `None`, falls back to [`std::env::current_dir`].
    pub cwd: Option<PathBuf>,
    /// System configuration directory root (defaults to `/etc`).
    pub system_config_dir: Option<PathBuf>,
}

impl Default for ParseOptions {
    fn default() -> Self {
        Self {
            formats: FormatRegistry::defaults(),
            cwd: None,
            system_config_dir: None,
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
}

/// Root command interface implemented by `#[derive(Clic)]` structs.
///
/// Provides zero-boilerplate process entrypoints ([`Clic::parse`],
/// [`Clic::parse_details`]) alongside pure, testable library entrypoints
/// ([`Clic::parse_from`], [`Clic::parse_with`]).
pub trait Clic: Sized {
    /// Complete validated static command specification.
    const SPEC: CommandSpec;

    /// Materializes `Self` from the final merged `table` and `active_subcommands`.
    fn from_merged(table: &Table, active_subcommands: &[String], ctx: &mut ReadCtx)
    -> Option<Self>;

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
        let args: Vec<OsString> = env::args_os().skip(1).collect();
        let vars: Vec<(OsString, OsString)> = env::vars_os().collect();
        match Self::parse_with(args, vars, ParseOptions::default()) {
            Ok(Outcome::Run(parsed)) => {
                let mut stderr = io::stderr().lock();
                for warning in &parsed.warnings {
                    let _ = writeln!(stderr, "warning: {warning}");
                }
                parsed
            }
            Ok(Outcome::Exit { stdout, code }) => {
                let mut out = io::stdout().lock();
                let _ = out.write_all(stdout.as_bytes());
                let _ = out.flush();
                process::exit(i32::from(code));
            }
            Err(error) => {
                let mut stderr = io::stderr().lock();
                let _ = writeln!(stderr, "error: {error}");
                process::exit(i32::from(error.exit_code()));
            }
        }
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
            })?,
        };
        let system_dir = options
            .system_config_dir
            .unwrap_or_else(|| PathBuf::from("/etc"));

        let spec = &Self::SPEC;
        let cli = parse_args(spec, &args_vec, &cwd)?;

        // Early meta-actions that do not depend on merged config values.
        if let Some(meta) = &cli.meta {
            match meta {
                MetaAction::Version => {
                    let ver = spec.version.unwrap_or_default();
                    return Ok(Outcome::Exit {
                        stdout: format!("{} {ver}\n", spec.name),
                        code: exit::OK,
                    });
                }
                MetaAction::Help { subcommand_path } => {
                    return Ok(Outcome::Exit {
                        stdout: basic_help(spec, subcommand_path),
                        code: exit::OK,
                    });
                }
                MetaAction::PrintDefaultConfig { .. } | MetaAction::Completions { .. } => {
                    return Ok(Outcome::Exit {
                        stdout: String::new(),
                        code: exit::OK,
                    });
                }
                MetaAction::PrintConfig { .. } => {}
            }
        }

        // Parse environment variables against active subcommands.
        let env_parsed = parse_env(spec, &cli.subcommands, &env_vec, &cwd)?;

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

        // Layer files, environment, and CLI operations into one tree.
        let mut tree = Table::new();
        let mut loaded_files = Vec::with_capacity(config_paths.len());
        for path in config_paths {
            let file_table = options.formats.parse_file(&path)?;
            lay(&mut tree, file_table);
            loaded_files.push(path);
        }
        lay(&mut tree, env_parsed.table);
        apply_cli_ops(&mut tree, cli.ops)?;
        validate_no_table_in_list(&tree)?;

        // Materialize the typed struct and collect all issues in one pass.
        let mut ctx = ReadCtx::new();
        let value = Self::from_merged(&tree, &cli.subcommands, &mut ctx);
        ctx.finish()?;
        let value = value.expect("Clic::from_merged returned None without recording an issue");

        if let Some(MetaAction::PrintConfig { .. }) = cli.meta {
            return Ok(Outcome::Exit {
                stdout: String::new(),
                code: exit::OK,
            });
        }

        Ok(Outcome::Run(Parsed {
            value,
            files: loaded_files,
            warnings: env_parsed.warnings,
        }))
    }
}

fn resolve_config_path(cwd: &Path, path: PathBuf) -> PathBuf {
    if path.is_relative() {
        cwd.join(path)
    } else {
        path
    }
}

fn basic_help(spec: &CommandSpec, subcommand_path: &[String]) -> String {
    let mut out = String::new();
    out.push_str(spec.name);
    for seg in subcommand_path {
        out.push(' ');
        out.push_str(seg);
    }
    if let Some(ver) = spec.version
        && subcommand_path.is_empty()
    {
        out.push(' ');
        out.push_str(ver);
    }
    out.push('\n');
    if !spec.about.is_empty() && subcommand_path.is_empty() {
        out.push_str(spec.about);
        out.push('\n');
    }
    out
}
