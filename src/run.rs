//! Root [`Clic`] trait, [`ParseOptions`], and the unified layering pipeline
//! combining auto-discovered config files, explicit config files, environment
//! variables, CLI arguments, and optional interactive prompts.
//!
//! # Layer precedence (lowest -> highest)
//!
//! 1. Schema defaults (`#[clic(default)]`, `#[clic(default = ...)]`, and
//!    implicit defaults on `Option<T>`, `bool`, and standard option packs)
//! 2. Auto-discovered config files (opt-in via `#[clic(discover(...))]`,
//!    skipped when `--no-config` is passed): `system` -> `user` -> `walk_up` ->
//!    `local`
//! 3. Explicit config files: `<PREFIX>_CONFIG` environment variable, then
//!    `-c` / `--config` CLI flags in order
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
//!
//! ```rust
//! # #[cfg(feature = "derive")]
//! # fn main() {
//! use clic::{Clic, Outcome, ParseOptions};
//!
//! #[derive(Debug, PartialEq, Clic)]
//! #[clic(name = "app", version = "1.0.0")]
//! struct App {
//!     #[clic(short = 'p', default = 8080)]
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
//! // Meta-actions return `Outcome::Exit` instead of terminating the process.
//! let Outcome::Exit { stdout, code } =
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

use crate::cli::{MetaAction, apply_cli_ops, parse_args};
use crate::env::parse_env;
use crate::error::{Error, ErrorKind, Issue, exit};
use crate::format::{ConfigFormat, FormatRegistry, discover_files_in};
use crate::prompt::{NoPrompt, Prompter, prompt_missing};
use crate::render::{
    render_completions, render_help, render_print_config, render_print_default_config,
    render_version,
};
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
    /// Interactive prompter (defaults to [`NoPrompt`] in pure entrypoints).
    pub prompter: Box<dyn Prompter>,
}

impl Default for ParseOptions {
    fn default() -> Self {
        Self {
            formats: FormatRegistry::defaults(),
            cwd: None,
            system_config_dir: None,
            prompter: Box::new(NoPrompt),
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
        self.prompter = Box::new(prompter);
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
        #[cfg(feature = "interactive")]
        let options = ParseOptions::default().with_prompter(crate::prompt::TerminalPrompter);
        #[cfg(not(feature = "interactive"))]
        let options = ParseOptions::default();

        match Self::parse_with(args, vars, options) {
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

        let mut prompter = options.prompter;
        let spec = &Self::SPEC;
        let cli = parse_args(spec, &args_vec, &cwd)?;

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
                        stdout: render_print_default_config(spec, format.as_deref())?,
                        code: exit::OK,
                    });
                }
                MetaAction::Completions { shell } => {
                    return Ok(Outcome::Exit {
                        stdout: render_completions(spec, shell)?,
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

        // Prompt interactively for missing values when active and permitted.
        prompt_missing(
            spec,
            &mut active_subcommands,
            &mut tree,
            prompter.as_mut(),
            cli.interactive,
            &env_vec,
            &cwd,
        )?;

        // Materialize the typed struct and collect all issues in one pass.
        let mut ctx = ReadCtx::new();
        let value = Self::from_merged(&tree, &active_subcommands, &mut ctx);
        ctx.finish()?;
        let value = value.expect("Clic::from_merged returned None without recording an issue");

        if let Some(MetaAction::PrintConfig { format }) = cli.meta {
            return Ok(Outcome::Exit {
                stdout: render_print_config(
                    spec,
                    &active_subcommands,
                    &tree,
                    &loaded_files,
                    format.as_deref(),
                )?,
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
