//! TTY-safe interactive prompting ([`Prompter`] trait, [`NoPrompt`],
//! `TerminalPrompter`, and schema-guided missing-field prompt orchestration).
//!
//! # Activation and safety rules
//!
//! Prompting runs only when **both** of the following hold:
//! 1. Prompting is requested via `#[clic(interactive)]` on the root struct,
//!    `#[clic(prompt)]` / `#[clic(prompt = "Label")]` on a field, or the
//!    `--interactive` CLI flag.
//! 2. The session is interactive: [`Prompter::is_interactive`] is `true`
//!    (`TerminalPrompter` checks `std::io::IsTerminal` on both `stdin` and
//!    `stderr`), the `CI` environment variable is unset/empty, and
//!    `--no-interactive` was not passed.
//!
//! Prompts write to `stderr` and read from `stdin`, keeping `stdout` clean for
//! pipelines such as `tool --interactive --print-config > config.toml`. Invalid
//! answers re-prompt immediately; EOF returns [`ErrorKind::Cancelled`].
//!
//! # Example terminal session
//!
//! ```text
//! $ login --interactive --print-config > login.toml
//! username: alice
//! password:
//! # `stdout` (redirected to `login.toml`) receives only clean TOML:
//! #   username = "alice"  # from prompt
//! #   password = "<redacted>"  # from prompt
//! ```
//!
//! ```rust
//! # #[cfg(feature = "derive")]
//! # fn main() {
//! use std::collections::VecDeque;
//! use std::io;
//! use clic::{Clic, Outcome, ParseOptions, Prompter, Secret};
//!
//! #[derive(Debug, PartialEq, Clic)]
//! #[clic(name = "login", interactive)]
//! struct Login {
//!     username: String,
//!     password: Secret<String>,
//! }
//!
//! struct Mock(VecDeque<String>);
//! impl Prompter for Mock {
//!     fn is_interactive(&self) -> bool { true }
//!     fn prompt_line(&mut self, _: &str) -> io::Result<Option<String>> { Ok(self.0.pop_front()) }
//! }
//!
//! let Outcome::Run(parsed) = Login::parse_with(
//!     Vec::<&str>::new(),
//!     Vec::<(&str, &str)>::new(),
//!     ParseOptions::new().with_prompter(Mock(["alice".into(), "s3cr3t".into()].into())),
//! )
//! .unwrap()
//! else {
//!     panic!("expected Run");
//! };
//! assert_eq!(parsed.value.username, "alice");
//! assert_eq!(parsed.value.password.expose(), "s3cr3t");
//! # }
//! # #[cfg(not(feature = "derive"))]
//! # fn main() {}
//! ```

use std::ffi::OsString;
use std::io;
use std::path::Path;

use crate::error::{Error, ErrorKind, Issue};
use crate::schema::{
    CommandSpec, Constraint, FieldSpec, PromptMode, SubcommandSpec, TypeSpec, VariantSpec,
};
use crate::tree::{Entry, Node, Origin, Scalar, SourceKind, Table, set_at};

/// Abstraction for interactive line and secret prompting.
///
/// `clic` provides [`NoPrompt`] (used by [`crate::Clic::parse_from`]) and,
/// when the `interactive` feature is enabled, [`TerminalPrompter`] (used by
/// [`crate::Clic::parse`]). Callers can inject a custom implementation via
/// [`crate::ParseOptions::with_prompter`] for tests or third-party TUIs.
pub trait Prompter {
    /// Whether this prompter is connected to an interactive session.
    fn is_interactive(&self) -> bool;

    /// Displays `prompt` (typically to `stderr`) and reads a single line of
    /// input. Returns `Ok(None)` on EOF / cancellation.
    fn prompt_line(&mut self, prompt: &str) -> io::Result<Option<String>>;

    /// Displays `prompt` and reads a secret line without echoing characters.
    /// Defaults to [`Self::prompt_line`].
    fn prompt_secret(&mut self, prompt: &str) -> io::Result<Option<String>> {
        self.prompt_line(prompt)
    }

    /// Displays a validation or parse error before re-prompting.
    fn report_error(&mut self, message: &str) {
        let _ = message;
    }
}

/// Non-interactive prompter that never prompts.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoPrompt;

impl Prompter for NoPrompt {
    fn is_interactive(&self) -> bool {
        false
    }

    fn prompt_line(&mut self, _prompt: &str) -> io::Result<Option<String>> {
        Ok(None)
    }
}

/// Line-oriented terminal prompter writing prompts to `stderr` and reading
/// answers from `stdin`, gated strictly on `std::io::IsTerminal`.
#[cfg(feature = "interactive")]
#[derive(Debug, Default)]
pub struct TerminalPrompter;

#[cfg(feature = "interactive")]
impl Prompter for TerminalPrompter {
    fn is_interactive(&self) -> bool {
        use std::io::IsTerminal;
        io::stdin().is_terminal() && io::stderr().is_terminal()
    }

    fn prompt_line(&mut self, prompt: &str) -> io::Result<Option<String>> {
        use std::io::Write;
        let mut stderr = io::stderr().lock();
        stderr.write_all(prompt.as_bytes())?;
        stderr.flush()?;
        drop(stderr);

        let mut line = String::new();
        let bytes = io::stdin().read_line(&mut line)?;
        if bytes == 0 {
            return Ok(None);
        }
        Ok(Some(trim_line_end(&line).to_owned()))
    }

    fn prompt_secret(&mut self, prompt: &str) -> io::Result<Option<String>> {
        use std::io::Write;
        let mut stderr = io::stderr().lock();
        stderr.write_all(prompt.as_bytes())?;
        stderr.flush()?;
        drop(stderr);

        let _guard = EchoGuard::disable();
        let mut line = String::new();
        let bytes = io::stdin().read_line(&mut line)?;
        drop(_guard);
        let _ = writeln!(io::stderr());
        if bytes == 0 {
            return Ok(None);
        }
        Ok(Some(trim_line_end(&line).to_owned()))
    }

    fn report_error(&mut self, message: &str) {
        use std::io::Write;
        let _ = writeln!(io::stderr(), "  ! {message}");
    }
}

#[cfg(feature = "interactive")]
fn trim_line_end(line: &str) -> &str {
    line.trim_end_matches(['\r', '\n'])
}

#[cfg(all(feature = "interactive", unix))]
struct EchoGuard {
    disabled: bool,
}

#[cfg(all(feature = "interactive", unix))]
impl EchoGuard {
    fn disable() -> Self {
        let ok = std::process::Command::new("stty")
            .arg("-echo")
            .stdin(std::process::Stdio::inherit())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        Self { disabled: ok }
    }
}

#[cfg(all(feature = "interactive", unix))]
impl Drop for EchoGuard {
    fn drop(&mut self) {
        if self.disabled {
            let _ = std::process::Command::new("stty")
                .arg("echo")
                .stdin(std::process::Stdio::inherit())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
        }
    }
}

#[cfg(all(feature = "interactive", not(unix)))]
struct EchoGuard;

#[cfg(all(feature = "interactive", not(unix)))]
impl EchoGuard {
    fn disable() -> Self {
        Self
    }
}

/// Runs interactive prompting for missing fields (and missing required
/// subcommands) when prompting is active and permitted by TTY / `CI` /
/// `--no-interactive` rules.
#[allow(clippy::too_many_arguments)]
pub fn prompt_missing(
    spec: &CommandSpec,
    active_subcommands: &mut Vec<String>,
    tree: &mut Table,
    prompter: &mut dyn Prompter,
    cli_interactive: Option<bool>,
    env_vars: &[(OsString, OsString)],
    cwd: &Path,
) -> Result<(), Error> {
    if cli_interactive == Some(false) {
        return Ok(());
    }
    if is_ci_env(env_vars) {
        return Ok(());
    }
    if !prompter.is_interactive() {
        return Ok(());
    }

    let forced = cli_interactive == Some(true);
    let global_active = forced || spec.interactive;

    let mut path = Vec::new();
    prompt_fields(
        spec.fields,
        &mut path,
        tree,
        prompter,
        forced,
        global_active,
        cwd,
    )?;

    prompt_subcommand_chain(
        spec.subcommands,
        spec.subcommand_required,
        active_subcommands,
        0,
        &mut path,
        tree,
        prompter,
        forced,
        global_active,
        cwd,
    )
}

fn is_ci_env(env_vars: &[(OsString, OsString)]) -> bool {
    env_vars
        .iter()
        .rev()
        .find(|(k, _)| k.to_str() == Some("CI"))
        .is_some_and(|(_, v)| !v.is_empty() && v != "0" && !v.eq_ignore_ascii_case("false"))
}

#[allow(clippy::too_many_arguments)]
fn prompt_subcommand_chain(
    subcommands: &[SubcommandSpec],
    subcommand_required: bool,
    active_subcommands: &mut Vec<String>,
    depth: usize,
    path: &mut Vec<String>,
    tree: &mut Table,
    prompter: &mut dyn Prompter,
    forced: bool,
    global_active: bool,
    cwd: &Path,
) -> Result<(), Error> {
    if subcommands.is_empty() {
        return Ok(());
    }

    let selected: Option<&SubcommandSpec> = if let Some(key) = active_subcommands.get(depth) {
        subcommands.iter().find(|s| s.config_key == key)
    } else if (subcommand_required && global_active) || forced {
        prompt_subcommand_choice(subcommands, subcommand_required, prompter)?.inspect(|sub| {
            active_subcommands.push(sub.config_key.to_owned());
        })
    } else {
        None
    };

    if let Some(sub) = selected {
        path.push(sub.config_key.to_owned());
        prompt_fields(sub.fields, path, tree, prompter, forced, global_active, cwd)?;
        prompt_subcommand_chain(
            sub.subcommands,
            sub.subcommand_required,
            active_subcommands,
            depth + 1,
            path,
            tree,
            prompter,
            forced,
            global_active,
            cwd,
        )?;
        path.pop();
    }

    Ok(())
}

fn prompt_subcommand_choice<'a>(
    subcommands: &'a [SubcommandSpec],
    required: bool,
    prompter: &mut dyn Prompter,
) -> Result<Option<&'a SubcommandSpec>, Error> {
    let choices: Vec<String> = subcommands
        .iter()
        .enumerate()
        .map(|(i, s)| format!("{}) {}", i + 1, s.name))
        .collect();
    let suffix = if required { "" } else { " (blank for none)" };
    let label = format!("Command [{}]{suffix}: ", choices.join(", "));

    loop {
        let raw = read_line_or_cancel(prompter, &label, false)?;
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            if !required {
                return Ok(None);
            }
            prompter.report_error("please select a command");
            continue;
        }
        if let Ok(num) = trimmed.parse::<usize>()
            && (1..=subcommands.len()).contains(&num)
        {
            return Ok(Some(&subcommands[num - 1]));
        }
        if let Some(sub) = subcommands.iter().find(|s| {
            s.name.eq_ignore_ascii_case(trimmed) || s.config_key.eq_ignore_ascii_case(trimmed)
        }) {
            return Ok(Some(sub));
        }
        prompter.report_error(&format!(
            "unknown command `{trimmed}`; enter a number 1..={} or a command name",
            subcommands.len()
        ));
    }
}

#[allow(clippy::too_many_arguments)]
fn prompt_fields(
    fields: &[FieldSpec],
    path: &mut Vec<String>,
    tree: &mut Table,
    prompter: &mut dyn Prompter,
    forced: bool,
    global_active: bool,
    cwd: &Path,
) -> Result<(), Error> {
    for field in fields {
        if field.prompt == PromptMode::Never {
            continue;
        }
        if !field.source.allows(SourceKind::Prompt) {
            continue;
        }
        if matches!(unwrap_secret(&field.type_spec), TypeSpec::Map(_)) {
            continue;
        }

        path.push(field.name.to_owned());

        // Recurse into nested structs when not already fully populated as a leaf.
        if let TypeSpec::Struct(nested) = unwrap_secret(&field.type_spec) {
            let child_forced = forced || matches!(field.prompt, PromptMode::Always(_));
            prompt_fields(
                nested,
                path,
                tree,
                prompter,
                child_forced,
                global_active || child_forced,
                cwd,
            )?;
            path.pop();
            continue;
        }

        if path_present(tree, path) {
            path.pop();
            continue;
        }

        let should_prompt = match field.prompt {
            PromptMode::Always(_) => true,
            PromptMode::Never => false,
            PromptMode::Inherit => {
                if field.hidden {
                    false
                } else {
                    forced || (global_active && field.required)
                }
            }
        };

        if should_prompt && let Some(node) = prompt_single_field(field, prompter, cwd)? {
            let origin = Origin::prompt(cwd.to_path_buf());
            set_at(tree, path, Entry::new(node, origin, None)).map_err(Error::from_issue)?;
        }

        path.pop();
    }
    Ok(())
}

fn prompt_single_field(
    field: &FieldSpec,
    prompter: &mut dyn Prompter,
    cwd: &Path,
) -> Result<Option<Node>, Error> {
    let label = field_prompt_label(field);
    let secret = field.secret || field.type_spec.is_secret();
    let ty = unwrap_secret(&field.type_spec);

    match ty {
        TypeSpec::Bool => prompt_bool(&label, field, prompter),
        TypeSpec::Enum(variants) => prompt_enum(&label, field, variants, prompter),
        TypeSpec::List(elem) => prompt_list(&label, field, elem, prompter, cwd),
        TypeSpec::Tuple(_) | TypeSpec::Map(_) | TypeSpec::Struct(_) => Ok(None),
        _ => prompt_scalar(&label, field, ty, secret, prompter),
    }
}

fn prompt_bool(
    label: &str,
    field: &FieldSpec,
    prompter: &mut dyn Prompter,
) -> Result<Option<Node>, Error> {
    let default_true = field.default_display == Some("true");
    let hint = if default_true { "[Y/n]" } else { "[y/N]" };
    let prompt = format!("{label} {hint}: ");
    loop {
        let raw = read_line_or_cancel(prompter, &prompt, false)?;
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        match trimmed.to_ascii_lowercase().as_str() {
            "y" | "yes" | "true" | "1" => return Ok(Some(Node::Scalar(Scalar::Bool(true)))),
            "n" | "no" | "false" | "0" => return Ok(Some(Node::Scalar(Scalar::Bool(false)))),
            _ => prompter.report_error("enter `y` or `n`"),
        }
    }
}

fn prompt_enum(
    label: &str,
    field: &FieldSpec,
    variants: &[VariantSpec],
    prompter: &mut dyn Prompter,
) -> Result<Option<Node>, Error> {
    // Only prompt unit-only enums interactively; complex payload enums stay config/CLI.
    if variants.is_empty() || variants.iter().any(|v| v.payload.is_some()) {
        return Ok(None);
    }
    let choices: Vec<String> = variants
        .iter()
        .enumerate()
        .map(|(i, v)| format!("{}) {}", i + 1, v.name))
        .collect();
    let def = field
        .default_display
        .map(|d| format!(" [default: {d}]"))
        .unwrap_or_default();
    let prompt = format!("{label} ({}){def}: ", choices.join(", "));
    loop {
        let raw = read_line_or_cancel(prompter, &prompt, false)?;
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            if !field.required {
                return Ok(None);
            }
            prompter.report_error("a value is required");
            continue;
        }
        if let Ok(num) = trimmed.parse::<usize>()
            && (1..=variants.len()).contains(&num)
        {
            return Ok(Some(Node::typed(variants[num - 1].name)));
        }
        if let Some(v) = variants
            .iter()
            .find(|v| v.name.eq_ignore_ascii_case(trimmed))
        {
            return Ok(Some(Node::typed(v.name)));
        }
        prompter.report_error(&format!(
            "invalid choice `{trimmed}`; pick 1..={} or one of: {}",
            variants.len(),
            variants
                .iter()
                .map(|v| v.name)
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
}

fn prompt_list(
    label: &str,
    field: &FieldSpec,
    elem_ty: &TypeSpec,
    prompter: &mut dyn Prompter,
    cwd: &Path,
) -> Result<Option<Node>, Error> {
    if matches!(
        unwrap_secret(elem_ty),
        TypeSpec::Struct(_) | TypeSpec::Map(_) | TypeSpec::List(_) | TypeSpec::Tuple(_)
    ) {
        return Ok(None);
    }
    let hint = match field.default_display {
        Some(d) => format!(" (comma-separated) [default: {d}]"),
        None if !field.required => " (comma-separated, optional)".to_owned(),
        None => " (comma-separated)".to_owned(),
    };
    let prompt = format!("{label}{hint}: ");
    loop {
        let raw = read_line_or_cancel(prompter, &prompt, false)?;
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            if !field.required && !field.constraints.contains(&Constraint::NonEmpty) {
                return Ok(None);
            }
            prompter.report_error("at least one item is required");
            continue;
        }
        let parts: Vec<&str> = trimmed
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        if parts.is_empty() && field.constraints.contains(&Constraint::NonEmpty) {
            prompter.report_error("value must not be empty");
            continue;
        }
        let mut invalid: Option<String> = None;
        for item in &parts {
            if let Err(msg) = validate_scalar_text(item, unwrap_secret(elem_ty), &[]) {
                invalid = Some(msg);
                break;
            }
        }
        if let Some(msg) = invalid {
            prompter.report_error(&msg);
            continue;
        }
        let origin = Origin::prompt(cwd.to_path_buf());
        let entries = parts
            .into_iter()
            .map(|p| Entry::new(Node::typed(p), origin.clone(), None))
            .collect();
        return Ok(Some(Node::List(entries)));
    }
}

fn prompt_scalar(
    label: &str,
    field: &FieldSpec,
    ty: &TypeSpec,
    secret: bool,
    prompter: &mut dyn Prompter,
) -> Result<Option<Node>, Error> {
    let suffix = match field.default_display {
        Some(_) if secret => " [default set]".to_owned(),
        Some(d) => format!(" [default: {d}]"),
        None if !field.required => " (optional)".to_owned(),
        None => String::new(),
    };
    let prompt = format!("{label}{suffix}: ");
    loop {
        let raw = read_line_or_cancel(prompter, &prompt, secret)?;
        let trimmed = if secret { raw.as_str() } else { raw.trim() };
        if trimmed.is_empty() {
            if !field.required {
                return Ok(None);
            }
            prompter.report_error("a value is required");
            continue;
        }
        if let Err(msg) = validate_scalar_text(trimmed, ty, field.constraints) {
            prompter.report_error(&msg);
            continue;
        }
        return Ok(Some(Node::typed(trimmed)));
    }
}

fn validate_scalar_text(
    text: &str,
    ty: &TypeSpec,
    constraints: &[Constraint],
) -> Result<(), String> {
    if constraints.contains(&Constraint::NonEmpty) && text.is_empty() {
        return Err("value must not be empty".to_owned());
    }
    match ty {
        TypeSpec::Integer(kind) => {
            if let Ok(v) = text.parse::<i128>() {
                for c in constraints {
                    match *c {
                        Constraint::MinI128(min) if v < min => {
                            return Err(format!("value {v} must be at least {min}"));
                        }
                        Constraint::MaxI128(max) if v > max => {
                            return Err(format!("value {v} must be at most {max}"));
                        }
                        _ => {}
                    }
                }
                if kind.starts_with("non-zero") && v == 0 {
                    return Err(format!("value must be non-zero for {kind}"));
                }
                Ok(())
            } else if let Ok(v) = text.parse::<u128>() {
                for c in constraints {
                    match *c {
                        Constraint::MinI128(min) if min > 0 && v < min as u128 => {
                            return Err(format!("value {v} must be at least {min}"));
                        }
                        Constraint::MaxI128(max) if max < 0 || v > max as u128 => {
                            return Err(format!("value {v} must be at most {max}"));
                        }
                        _ => {}
                    }
                }
                Ok(())
            } else {
                Err(format!("invalid {kind} `{text}`"))
            }
        }
        TypeSpec::Float(kind) => {
            let v = text
                .parse::<f64>()
                .map_err(|_| format!("invalid {kind} `{text}`"))?;
            for c in constraints {
                match *c {
                    Constraint::MinF64(min) if v < min => {
                        return Err(format!("value {v} must be at least {min}"));
                    }
                    Constraint::MaxF64(max) if v > max => {
                        return Err(format!("value {v} must be at most {max}"));
                    }
                    _ => {}
                }
            }
            Ok(())
        }
        TypeSpec::Char => {
            text.parse::<char>()
                .map_err(|_| format!("expected a single character, got `{text}`"))?;
            Ok(())
        }
        TypeSpec::Bool => {
            text.parse::<bool>()
                .map_err(|_| format!("expected `true` or `false`, got `{text}`"))?;
            Ok(())
        }
        _ => Ok(()),
    }
}

fn read_line_or_cancel(
    prompter: &mut dyn Prompter,
    prompt: &str,
    secret: bool,
) -> Result<String, Error> {
    let result = if secret {
        prompter.prompt_secret(prompt)
    } else {
        prompter.prompt_line(prompt)
    };
    match result {
        Ok(Some(line)) => Ok(line),
        Ok(None) => Err(Error::from_issue(Issue::new(
            ErrorKind::Cancelled,
            "interactive prompt cancelled",
        ))),
        Err(err) => Err(Error::from_issue(Issue::new(
            ErrorKind::Io,
            format!("failed reading interactive prompt: {err}"),
        ))),
    }
}

fn field_prompt_label(field: &FieldSpec) -> String {
    if let PromptMode::Always(Some(custom)) = field.prompt {
        return custom.to_owned();
    }
    let doc_line = field.doc.lines().next().unwrap_or("").trim();
    if !doc_line.is_empty() {
        doc_line.to_owned()
    } else {
        field.name.replace('_', " ")
    }
}

fn path_present(tree: &Table, path: &[String]) -> bool {
    let Some((last, around)) = path.split_last() else {
        return false;
    };
    let mut table = tree;
    for seg in around {
        let Some(entry) = table.get(seg) else {
            return false;
        };
        match &entry.node {
            Node::Table(next) => table = next,
            _ => return false,
        }
    }
    table.contains_key(last)
}

fn unwrap_secret(mut ty: &TypeSpec) -> &TypeSpec {
    while let TypeSpec::Secret(inner) = ty {
        ty = inner;
    }
    ty
}
