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
//! answers re-prompt immediately; EOF and Ctrl-C (`SIGINT`) restore terminal
//! state and return [`ErrorKind::Cancelled`].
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
        terminal::read_line(prompt, false)
    }

    fn prompt_secret(&mut self, prompt: &str) -> io::Result<Option<String>> {
        terminal::read_line(prompt, true)
    }

    fn report_error(&mut self, message: &str) {
        use std::io::Write;
        let _ = writeln!(io::stderr(), "  ! {message}");
    }
}

#[cfg(feature = "interactive")]
mod terminal {
    fn trim_line_end_in_place(line: &mut String) {
        while line.ends_with(['\r', '\n']) {
            line.pop();
        }
    }

    #[cfg(any(
        all(
            target_os = "linux",
            any(target_env = "gnu", target_env = "musl"),
            any(
                target_arch = "x86_64",
                target_arch = "aarch64",
                target_arch = "x86",
                target_arch = "arm",
                target_arch = "riscv64",
                target_arch = "riscv32",
                target_arch = "loongarch64",
            )
        ),
        target_os = "macos"
    ))]
    mod native {
        use std::cell::UnsafeCell;
        use std::ffi::{c_int, c_short, c_void};
        use std::io::{self, Write};
        use std::mem::{self, MaybeUninit};
        use std::ptr;
        use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
        use std::sync::{Mutex, MutexGuard};

        use super::trim_line_end_in_place;

        const STDIN_FILENO: c_int = 0;
        const TCSANOW: c_int = 0;
        const SIGINT: c_int = 2;
        const POLLIN: c_short = 0x0001;

        #[cfg(target_os = "linux")]
        const ECHO: u32 = 0x0008;
        #[cfg(target_os = "macos")]
        const ECHO: usize = 0x0008;

        #[cfg(target_os = "linux")]
        type Nfds = usize;
        #[cfg(target_os = "macos")]
        type Nfds = u32;

        #[repr(C)]
        #[derive(Clone, Copy)]
        struct PollFd {
            fd: c_int,
            events: c_short,
            revents: c_short,
        }

        #[cfg(target_os = "linux")]
        #[repr(C)]
        #[derive(Clone, Copy)]
        struct Termios {
            c_iflag: u32,
            c_oflag: u32,
            c_cflag: u32,
            c_lflag: u32,
            c_line: u8,
            c_cc: [u8; 32],
            c_ispeed: u32,
            c_ospeed: u32,
        }

        #[cfg(target_os = "macos")]
        #[repr(C)]
        #[derive(Clone, Copy)]
        struct Termios {
            c_iflag: usize,
            c_oflag: usize,
            c_cflag: usize,
            c_lflag: usize,
            c_cc: [u8; 20],
            c_ispeed: usize,
            c_ospeed: usize,
        }

        #[cfg(target_os = "linux")]
        type SigSet = [usize; 128 / mem::size_of::<usize>()];
        #[cfg(target_os = "macos")]
        type SigSet = u32;

        #[cfg(target_os = "linux")]
        #[repr(C)]
        #[derive(Clone, Copy)]
        struct SigAction {
            sa_handler: usize,
            sa_mask: SigSet,
            sa_flags: c_int,
            sa_restorer: usize,
        }

        #[cfg(target_os = "macos")]
        #[repr(C)]
        #[derive(Clone, Copy)]
        struct SigAction {
            sa_handler: usize,
            sa_mask: SigSet,
            sa_flags: c_int,
        }

        unsafe extern "C" {
            fn tcgetattr(fd: c_int, termios_p: *mut Termios) -> c_int;
            fn tcsetattr(fd: c_int, optional_actions: c_int, termios_p: *const Termios) -> c_int;
            fn sigaction(signum: c_int, act: *const SigAction, oldact: *mut SigAction) -> c_int;
            fn pipe(fds: *mut c_int) -> c_int;
            fn poll(fds: *mut PollFd, nfds: Nfds, timeout: c_int) -> c_int;
            fn read(fd: c_int, buf: *mut c_void, count: usize) -> isize;
            fn write(fd: c_int, buf: *const c_void, count: usize) -> isize;
            fn close(fd: c_int) -> c_int;
        }

        struct SyncCell<T>(UnsafeCell<T>);
        // SAFETY: Writes are serialized under `PROMPT_LOCK` while
        // `HAS_SAVED_TERMIOS` is `false`; the `SIGINT` handler only reads
        // `SAVED_TERMIOS` after observing `HAS_SAVED_TERMIOS == true` with
        // `Acquire` ordering.
        unsafe impl<T> Sync for SyncCell<T> {}

        static PROMPT_LOCK: Mutex<()> = Mutex::new(());
        static GOT_SIGINT: AtomicBool = AtomicBool::new(false);
        static HAS_SAVED_TERMIOS: AtomicBool = AtomicBool::new(false);
        static SIGINT_WAKE_FD: AtomicI32 = AtomicI32::new(-1);
        static SAVED_TERMIOS: SyncCell<MaybeUninit<Termios>> =
            SyncCell(UnsafeCell::new(MaybeUninit::uninit()));

        extern "C" fn handle_sigint(_sig: c_int) {
            GOT_SIGINT.store(true, Ordering::SeqCst);
            if HAS_SAVED_TERMIOS.load(Ordering::Acquire) {
                // SAFETY: `SAVED_TERMIOS` was initialized before
                // `HAS_SAVED_TERMIOS` became `true` with `Release` ordering and
                // remains immutable until after the `SIGINT` handler is
                // restored. `tcsetattr` is POSIX async-signal-safe.
                unsafe {
                    let ptr = (*SAVED_TERMIOS.0.get()).as_ptr();
                    let _ = tcsetattr(STDIN_FILENO, TCSANOW, ptr);
                }
            }
            let wake_fd = SIGINT_WAKE_FD.load(Ordering::Acquire);
            if wake_fd >= 0 {
                // Wake `poll` even in multi-threaded processes where `SIGINT`
                // was delivered to a different thread. `write` is POSIX
                // async-signal-safe.
                let byte = 1u8;
                unsafe {
                    let _ = write(wake_fd, (&byte as *const u8).cast::<c_void>(), 1);
                }
            }
        }

        struct PromptGuard<'a> {
            _lock: MutexGuard<'a, ()>,
            old_sigint: Option<SigAction>,
            orig_termios: Option<Termios>,
            wake_pipe: Option<(c_int, c_int)>,
        }

        impl<'a> PromptGuard<'a> {
            fn enter(secret: bool) -> io::Result<Self> {
                let lock = PROMPT_LOCK
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                GOT_SIGINT.store(false, Ordering::SeqCst);
                HAS_SAVED_TERMIOS.store(false, Ordering::SeqCst);
                SIGINT_WAKE_FD.store(-1, Ordering::SeqCst);

                let orig_termios = if secret {
                    let mut orig = MaybeUninit::<Termios>::uninit();
                    // SAFETY: `orig` is a valid aligned pointer to `Termios`.
                    let rc = unsafe { tcgetattr(STDIN_FILENO, orig.as_mut_ptr()) };
                    if rc != 0 {
                        let err = io::Error::last_os_error();
                        return Err(io::Error::new(
                            err.kind(),
                            format!(
                                "cannot disable terminal echo for secret prompt ({err}); \
                                 supply this value via environment variable or config file"
                            ),
                        ));
                    }
                    // SAFETY: `tcgetattr` succeeded and initialized `orig`.
                    let orig = unsafe { orig.assume_init() };
                    // SAFETY: We hold `PROMPT_LOCK` and `HAS_SAVED_TERMIOS` is
                    // `false`, so no signal handler reads `SAVED_TERMIOS`.
                    unsafe {
                        (*SAVED_TERMIOS.0.get()).write(orig);
                    }
                    Some(orig)
                } else {
                    None
                };

                let mut fds = [-1 as c_int; 2];
                // SAFETY: `fds` points to 2 writable `c_int` elements.
                let wake_pipe = if unsafe { pipe(fds.as_mut_ptr()) } == 0 {
                    SIGINT_WAKE_FD.store(fds[1], Ordering::Release);
                    Some((fds[0], fds[1]))
                } else {
                    None
                };

                // Install `SIGINT` without `SA_RESTART` so blocking syscalls
                // return `EINTR` immediately on Ctrl-C.
                // SAFETY: Zeroed `SigAction` has an empty signal mask and zero
                // flags (`SA_RESTART` unset); `handle_sigint` has C ABI.
                let new_action = unsafe {
                    let mut sa: SigAction = mem::zeroed();
                    sa.sa_handler = handle_sigint as *const () as usize;
                    sa
                };
                let mut old_action = MaybeUninit::<SigAction>::uninit();
                // SAFETY: Both pointers are valid and properly aligned.
                let sig_rc = unsafe { sigaction(SIGINT, &new_action, old_action.as_mut_ptr()) };
                let old_sigint = if sig_rc == 0 {
                    // SAFETY: `sigaction` succeeded and initialized `old_action`.
                    Some(unsafe { old_action.assume_init() })
                } else {
                    None
                };

                let mut guard = Self {
                    _lock: lock,
                    old_sigint,
                    orig_termios: None,
                    wake_pipe,
                };

                if let Some(orig) = orig_termios {
                    HAS_SAVED_TERMIOS.store(true, Ordering::Release);
                    let mut no_echo = orig;
                    no_echo.c_lflag &= !ECHO;
                    // SAFETY: `no_echo` is a valid initialized `Termios`.
                    let rc = unsafe { tcsetattr(STDIN_FILENO, TCSANOW, &no_echo) };
                    if rc != 0 {
                        let err = io::Error::last_os_error();
                        HAS_SAVED_TERMIOS.store(false, Ordering::Release);
                        return Err(io::Error::new(
                            err.kind(),
                            format!(
                                "cannot disable terminal echo for secret prompt ({err}); \
                                 supply this value via environment variable or config file"
                            ),
                        ));
                    }
                    guard.orig_termios = Some(orig);
                }

                Ok(guard)
            }

            fn wake_read_fd(&self) -> Option<c_int> {
                self.wake_pipe.map(|(r, _)| r)
            }
        }

        impl Drop for PromptGuard<'_> {
            fn drop(&mut self) {
                if let Some(orig) = &self.orig_termios {
                    // SAFETY: `orig` is the valid `Termios` captured before
                    // disabling echo; restoring it is idempotent even if the
                    // signal handler already restored it.
                    unsafe {
                        let _ = tcsetattr(STDIN_FILENO, TCSANOW, orig);
                    }
                }
                if let Some(old) = &self.old_sigint {
                    // SAFETY: `old` is the prior `SigAction` returned by
                    // `sigaction`.
                    unsafe {
                        let _ = sigaction(SIGINT, old, ptr::null_mut());
                    }
                }
                HAS_SAVED_TERMIOS.store(false, Ordering::Release);
                SIGINT_WAKE_FD.store(-1, Ordering::Release);
                if let Some((r, w)) = self.wake_pipe.take() {
                    // SAFETY: Both descriptors were created by `pipe` and
                    // `handle_sigint` is no longer installed.
                    unsafe {
                        let _ = close(r);
                        let _ = close(w);
                    }
                }
            }
        }

        pub fn read_line(prompt: &str, secret: bool) -> io::Result<Option<String>> {
            let guard = PromptGuard::enter(secret)?;
            if GOT_SIGINT.load(Ordering::SeqCst) {
                drop(guard);
                let _ = writeln!(io::stderr());
                return Ok(None);
            }

            {
                let mut stderr = io::stderr().lock();
                stderr.write_all(prompt.as_bytes())?;
                stderr.flush()?;
            }

            let wake_r = guard.wake_read_fd();
            let mut buf = Vec::new();
            let mut cancelled = false;
            loop {
                if GOT_SIGINT.load(Ordering::SeqCst) {
                    cancelled = true;
                    break;
                }
                if let Some(rfd) = wake_r {
                    let mut pfds = [
                        PollFd {
                            fd: STDIN_FILENO,
                            events: POLLIN,
                            revents: 0,
                        },
                        PollFd {
                            fd: rfd,
                            events: POLLIN,
                            revents: 0,
                        },
                    ];
                    // SAFETY: `pfds` holds 2 initialized `PollFd` entries.
                    let ready = unsafe { poll(pfds.as_mut_ptr(), 2 as Nfds, -1) };
                    if ready < 0 {
                        let err = io::Error::last_os_error();
                        if err.kind() == io::ErrorKind::Interrupted {
                            if GOT_SIGINT.load(Ordering::SeqCst) {
                                cancelled = true;
                                break;
                            }
                            continue;
                        }
                        buf.fill(0);
                        drop(guard);
                        if secret {
                            let _ = writeln!(io::stderr());
                        }
                        return Err(err);
                    }
                    if GOT_SIGINT.load(Ordering::SeqCst) || pfds[1].revents != 0 {
                        cancelled = true;
                        break;
                    }
                }

                let mut byte = 0u8;
                // SAFETY: `&mut byte` points to 1 writable byte.
                let n = unsafe { read(STDIN_FILENO, (&mut byte as *mut u8).cast::<c_void>(), 1) };
                if n > 0 {
                    buf.push(byte);
                    if byte == b'\n' {
                        break;
                    }
                } else if n == 0 {
                    break;
                } else {
                    let err = io::Error::last_os_error();
                    if err.kind() == io::ErrorKind::Interrupted {
                        if GOT_SIGINT.load(Ordering::SeqCst) {
                            cancelled = true;
                            break;
                        }
                        continue;
                    }
                    buf.fill(0);
                    drop(guard);
                    if secret {
                        let _ = writeln!(io::stderr());
                    }
                    return Err(err);
                }
            }

            drop(guard);
            if secret || cancelled {
                let _ = writeln!(io::stderr());
            }

            if cancelled || buf.is_empty() {
                buf.fill(0);
                return Ok(None);
            }

            let mut line = String::from_utf8(buf).map_err(|err| {
                let mut bytes = err.into_bytes();
                bytes.fill(0);
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "stream did not contain valid UTF-8",
                )
            })?;
            trim_line_end_in_place(&mut line);
            Ok(Some(line))
        }
    }

    #[cfg(any(
        all(
            target_os = "linux",
            any(target_env = "gnu", target_env = "musl"),
            any(
                target_arch = "x86_64",
                target_arch = "aarch64",
                target_arch = "x86",
                target_arch = "arm",
                target_arch = "riscv64",
                target_arch = "riscv32",
                target_arch = "loongarch64",
            )
        ),
        target_os = "macos"
    ))]
    pub(super) use native::read_line;

    #[cfg(all(
        unix,
        not(any(
            all(
                target_os = "linux",
                any(target_env = "gnu", target_env = "musl"),
                any(
                    target_arch = "x86_64",
                    target_arch = "aarch64",
                    target_arch = "x86",
                    target_arch = "arm",
                    target_arch = "riscv64",
                    target_arch = "riscv32",
                    target_arch = "loongarch64",
                )
            ),
            target_os = "macos"
        ))
    ))]
    pub(super) fn read_line(prompt: &str, secret: bool) -> std::io::Result<Option<String>> {
        use std::io::{self, Write};
        struct SttyGuard;
        impl Drop for SttyGuard {
            fn drop(&mut self) {
                let _ = std::process::Command::new("stty")
                    .arg("echo")
                    .stdin(std::process::Stdio::inherit())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status();
            }
        }

        let _guard = if secret {
            let status = std::process::Command::new("stty")
                .arg("-echo")
                .stdin(std::process::Stdio::inherit())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .map_err(|err| {
                    io::Error::new(
                        err.kind(),
                        format!(
                            "cannot disable terminal echo via `stty -echo` for secret prompt ({err}); \
                             supply this value via environment variable or config file"
                        ),
                    )
                })?;
            if !status.success() {
                return Err(io::Error::other(
                    "cannot disable terminal echo via `stty -echo` for secret prompt; \
                     supply this value via environment variable or config file",
                ));
            }
            Some(SttyGuard)
        } else {
            None
        };

        let mut stderr = io::stderr().lock();
        stderr.write_all(prompt.as_bytes())?;
        stderr.flush()?;
        drop(stderr);

        let mut line = String::new();
        let bytes = io::stdin().read_line(&mut line)?;
        drop(_guard);
        if secret {
            let _ = writeln!(io::stderr());
        }
        if bytes == 0 {
            return Ok(None);
        }
        trim_line_end_in_place(&mut line);
        Ok(Some(line))
    }
}

/// Runs interactive prompting for missing fields (and missing required
/// subcommands) when prompting is active and permitted by TTY / `CI` /
/// `--no-interactive` rules.
#[doc(hidden)]
pub fn prompt_missing(
    spec: &CommandSpec,
    active_subcommands: &mut Vec<String>,
    tree: &mut Table,
    prompter: &mut dyn Prompter,
    cli_interactive: Option<bool>,
    env_vars: &[(OsString, OsString)],
    cwd: &Path,
) -> Result<(), Error> {
    prompt_missing_with_hook(
        spec,
        active_subcommands,
        tree,
        PromptRun {
            prompter,
            cli_interactive,
            env_vars,
            cwd,
        },
        |_, _| Ok(()),
        &mut |_, _| Ok(()),
    )
}

/// Dynamic field validator hook invoked during interactive prompting.
type FieldValidator<'a> = dyn FnMut(&[String], &Entry) -> Result<(), String> + 'a;

/// Inputs describing whether and how an interactive prompting run executes.
pub(crate) struct PromptRun<'a> {
    pub prompter: &'a mut dyn Prompter,
    pub cli_interactive: Option<bool>,
    pub env_vars: &'a [(OsString, OsString)],
    pub cwd: &'a Path,
}

/// Shared state threaded through one interactive prompting run.
struct PromptSession<'a> {
    prompter: &'a mut dyn Prompter,
    cwd: &'a Path,
    redacted: &'static str,
    forced: bool,
    global_active: bool,
    path: Vec<String>,
    validate_field: &'a mut FieldValidator<'a>,
}

/// Like [`prompt_missing`], invoking `on_subcommand_selected` whenever
/// interactive prompting selects a subcommand that was not given on the CLI so
/// the caller can load that subcommand's environment bindings before prompting
/// its missing fields, and `validate_field` for dynamic host-language field
/// validators.
pub(crate) fn prompt_missing_with_hook<F>(
    spec: &CommandSpec,
    active_subcommands: &mut Vec<String>,
    tree: &mut Table,
    run: PromptRun<'_>,
    mut on_subcommand_selected: F,
    validate_field: &mut FieldValidator<'_>,
) -> Result<(), Error>
where
    F: FnMut(&[String], &mut Table) -> Result<(), Error>,
{
    if run.cli_interactive == Some(false) {
        return Ok(());
    }
    if is_ci_env(run.env_vars) {
        return Ok(());
    }
    if !run.prompter.is_interactive() {
        return Ok(());
    }

    let forced = run.cli_interactive == Some(true);
    let global_active = forced || spec.interactive;

    // Fail before issuing any prompt when an active scope is already missing a
    // required field that cannot be prompted interactively.
    if should_precheck_scope(spec, active_subcommands, tree, forced, global_active) {
        let mut issues = Vec::new();
        let mut path = Vec::new();
        collect_unpromptable_missing_fields(
            spec.fields,
            tree,
            forced,
            global_active,
            false,
            &mut path,
            &mut issues,
        );
        collect_unpromptable_active_subs(
            spec.subcommands,
            spec.subcommand_required,
            active_subcommands,
            0,
            tree,
            forced,
            global_active,
            &mut path,
            &mut issues,
        );
        if let Some(err) = Error::from_issues(issues) {
            return Err(err);
        }
    }

    let mut session = PromptSession {
        prompter: run.prompter,
        cwd: run.cwd,
        redacted: spec.redacted,
        forced,
        global_active,
        path: Vec::new(),
        validate_field,
    };

    prompt_fields(spec.fields, tree, forced, global_active, &mut session)?;

    prompt_subcommand_chain(
        spec.subcommands,
        spec.subcommand_required,
        active_subcommands,
        0,
        tree,
        &mut on_subcommand_selected,
        &mut session,
    )
}

fn type_is_promptable(ty: &TypeSpec) -> bool {
    match ty.unwrap_wrappers() {
        TypeSpec::Map(_) | TypeSpec::Tuple(_) | TypeSpec::Struct(_) => false,
        TypeSpec::Enum(variants) => {
            !variants.is_empty() && variants.iter().all(|v| v.payload.is_none())
        }
        TypeSpec::List(elem) => match elem.unwrap_wrappers() {
            TypeSpec::Struct(_) | TypeSpec::Map(_) | TypeSpec::List(_) | TypeSpec::Tuple(_) => {
                false
            }
            TypeSpec::Enum(variants) => {
                !variants.is_empty() && variants.iter().all(|v| v.payload.is_none())
            }
            _ => true,
        },
        _ => true,
    }
}

fn field_will_prompt(field: &FieldSpec, forced: bool, global_active: bool) -> bool {
    if field.prompt == PromptMode::Never || !field.source.allows(SourceKind::Prompt) {
        return false;
    }
    if !type_is_promptable(&field.type_spec) {
        return false;
    }
    match field.prompt {
        PromptMode::Always(_) => true,
        PromptMode::Never => false,
        PromptMode::Inherit => {
            if field.hidden {
                false
            } else {
                forced || (global_active && field.required)
            }
        }
    }
}

fn fields_have_pending_prompt(
    fields: &[FieldSpec],
    tree: &Table,
    forced: bool,
    global_active: bool,
    path: &mut Vec<String>,
) -> bool {
    for field in fields {
        if field.prompt == PromptMode::Never || !field.source.allows(SourceKind::Prompt) {
            continue;
        }
        path.push(field.name.to_owned());
        if let TypeSpec::Struct(nested) = field.type_spec.unwrap_wrappers() {
            let child_forced = forced || matches!(field.prompt, PromptMode::Always(_));
            let should_descend = if field.type_spec.is_optional() {
                path_present(tree, path) || matches!(field.prompt, PromptMode::Always(_))
            } else {
                true
            };
            if should_descend
                && fields_have_pending_prompt(
                    nested,
                    tree,
                    child_forced,
                    global_active || child_forced,
                    path,
                )
            {
                path.pop();
                return true;
            }
            path.pop();
            continue;
        }
        if !path_present(tree, path) && field_will_prompt(field, forced, global_active) {
            path.pop();
            return true;
        }
        path.pop();
    }
    false
}

fn should_precheck_scope(
    spec: &CommandSpec,
    active_subcommands: &[String],
    tree: &Table,
    forced: bool,
    global_active: bool,
) -> bool {
    let mut path = Vec::new();
    if fields_have_pending_prompt(spec.fields, tree, forced, global_active, &mut path) {
        return true;
    }
    subs_have_pending_prompt(
        spec.subcommands,
        spec.subcommand_required,
        active_subcommands,
        0,
        tree,
        forced,
        global_active,
        &mut path,
    )
}

#[allow(clippy::too_many_arguments)]
fn subs_have_pending_prompt(
    subcommands: &[SubcommandSpec],
    subcommand_required: bool,
    active_subcommands: &[String],
    depth: usize,
    tree: &Table,
    forced: bool,
    global_active: bool,
    path: &mut Vec<String>,
) -> bool {
    if subcommands.is_empty() {
        return false;
    }
    let Some(key) = active_subcommands.get(depth) else {
        return (subcommand_required && global_active) || forced;
    };
    let Some(sub) = subcommands.iter().find(|s| s.config_key == key) else {
        return false;
    };
    path.push(sub.config_key.to_owned());
    let pending = fields_have_pending_prompt(sub.fields, tree, forced, global_active, path)
        || subs_have_pending_prompt(
            sub.subcommands,
            sub.subcommand_required,
            active_subcommands,
            depth + 1,
            tree,
            forced,
            global_active,
            path,
        );
    path.pop();
    pending
}

fn collect_unpromptable_missing_fields(
    fields: &[FieldSpec],
    tree: &Table,
    forced: bool,
    global_active: bool,
    blocked_by_parent: bool,
    path: &mut Vec<String>,
    issues: &mut Vec<Issue>,
) {
    for field in fields {
        path.push(field.name.to_owned());
        if let TypeSpec::Struct(nested) = field.type_spec.unwrap_wrappers() {
            let present = path_present(tree, path);
            let must_populate = if field.type_spec.is_optional() {
                present || matches!(field.prompt, PromptMode::Always(_))
            } else {
                field.required || present
            };
            if must_populate {
                let child_blocked = blocked_by_parent
                    || field.prompt == PromptMode::Never
                    || !field.source.allows(SourceKind::Prompt);
                let child_forced =
                    !child_blocked && (forced || matches!(field.prompt, PromptMode::Always(_)));
                let child_global = !child_blocked && (global_active || child_forced);
                collect_unpromptable_missing_fields(
                    nested,
                    tree,
                    child_forced,
                    child_global,
                    child_blocked,
                    path,
                    issues,
                );
            }
            path.pop();
            continue;
        }

        if field.required
            && !path_present(tree, path)
            && (blocked_by_parent || !field_will_prompt(field, forced, global_active))
        {
            let msg = if !type_is_promptable(&field.type_spec) {
                format!(
                    "missing field `{}` (cannot be prompted interactively)",
                    field.name
                )
            } else {
                format!("missing field `{}`", field.name)
            };
            issues.push(Issue::new(ErrorKind::Deserialize, msg).with_path(path.clone()));
        }
        path.pop();
    }
}

#[allow(clippy::too_many_arguments)]
fn collect_unpromptable_active_subs(
    subcommands: &[SubcommandSpec],
    subcommand_required: bool,
    active_subcommands: &[String],
    depth: usize,
    tree: &Table,
    forced: bool,
    global_active: bool,
    path: &mut Vec<String>,
    issues: &mut Vec<Issue>,
) {
    if subcommands.is_empty() {
        return;
    }
    let Some(key) = active_subcommands.get(depth) else {
        if subcommand_required && !global_active && !forced {
            issues.push(
                Issue::new(ErrorKind::Usage, "a subcommand is required").with_path(path.clone()),
            );
        }
        return;
    };
    let Some(sub) = subcommands.iter().find(|s| s.config_key == key) else {
        return;
    };
    path.push(sub.config_key.to_owned());
    collect_unpromptable_missing_fields(
        sub.fields,
        tree,
        forced,
        global_active,
        false,
        path,
        issues,
    );
    collect_unpromptable_active_subs(
        sub.subcommands,
        sub.subcommand_required,
        active_subcommands,
        depth + 1,
        tree,
        forced,
        global_active,
        path,
        issues,
    );
    path.pop();
}

fn is_ci_env(env_vars: &[(OsString, OsString)]) -> bool {
    env_vars
        .iter()
        .rev()
        .find(|(k, _)| k.to_str() == Some("CI"))
        .is_some_and(|(_, v)| !v.is_empty() && v != "0" && !v.eq_ignore_ascii_case("false"))
}

fn prompt_subcommand_chain<F>(
    subcommands: &[SubcommandSpec],
    subcommand_required: bool,
    active_subcommands: &mut Vec<String>,
    depth: usize,
    tree: &mut Table,
    on_subcommand_selected: &mut F,
    session: &mut PromptSession<'_>,
) -> Result<(), Error>
where
    F: FnMut(&[String], &mut Table) -> Result<(), Error>,
{
    if subcommands.is_empty() {
        return Ok(());
    }

    let mut newly_selected = false;
    let selected: Option<&SubcommandSpec> = if let Some(key) = active_subcommands.get(depth) {
        subcommands.iter().find(|s| s.config_key == key)
    } else if (subcommand_required && session.global_active) || session.forced {
        prompt_subcommand_choice(subcommands, subcommand_required, session.prompter)?.inspect(
            |sub| {
                active_subcommands.push(sub.config_key.to_owned());
                newly_selected = true;
            },
        )
    } else {
        None
    };

    if let Some(sub) = selected {
        if newly_selected {
            on_subcommand_selected(active_subcommands, tree)?;
        }
        session.path.push(sub.config_key.to_owned());
        if newly_selected
            && fields_have_pending_prompt(
                sub.fields,
                tree,
                session.forced,
                session.global_active,
                &mut session.path,
            )
        {
            let mut issues = Vec::new();
            collect_unpromptable_missing_fields(
                sub.fields,
                tree,
                session.forced,
                session.global_active,
                false,
                &mut session.path,
                &mut issues,
            );
            if let Some(err) = Error::from_issues(issues) {
                session.path.pop();
                return Err(err);
            }
        }
        prompt_fields(
            sub.fields,
            tree,
            session.forced,
            session.global_active,
            session,
        )?;
        prompt_subcommand_chain(
            sub.subcommands,
            sub.subcommand_required,
            active_subcommands,
            depth + 1,
            tree,
            on_subcommand_selected,
            session,
        )?;
        session.path.pop();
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

fn prompt_fields(
    fields: &[FieldSpec],
    tree: &mut Table,
    forced: bool,
    global_active: bool,
    session: &mut PromptSession<'_>,
) -> Result<(), Error> {
    for field in fields {
        if field.prompt == PromptMode::Never {
            continue;
        }
        if !field.source.allows(SourceKind::Prompt) {
            continue;
        }
        if matches!(field.type_spec.unwrap_wrappers(), TypeSpec::Map(_)) {
            continue;
        }

        session.path.push(field.name.to_owned());

        // Recurse into nested structs when applicable; skip absent `Option<Struct>`
        // unless explicitly marked `PromptMode::Always` or partially populated.
        if let TypeSpec::Struct(nested) = field.type_spec.unwrap_wrappers() {
            let child_forced = forced || matches!(field.prompt, PromptMode::Always(_));
            let should_descend = if field.type_spec.is_optional() {
                path_present(tree, &session.path) || matches!(field.prompt, PromptMode::Always(_))
            } else {
                true
            };
            if should_descend {
                prompt_fields(
                    nested,
                    tree,
                    child_forced,
                    global_active || child_forced,
                    session,
                )?;
            }
            session.path.pop();
            continue;
        }

        if path_present(tree, &session.path) {
            session.path.pop();
            continue;
        }

        if field_will_prompt(field, forced, global_active)
            && let Some(node) = prompt_single_field(field, session)?
        {
            let origin = Origin::prompt(session.cwd.to_path_buf());
            set_at(tree, &session.path, Entry::new(node, origin, None))
                .map_err(Error::from_issue)?;
        }

        session.path.pop();
    }
    Ok(())
}

fn prompt_single_field(
    field: &FieldSpec,
    session: &mut PromptSession<'_>,
) -> Result<Option<Node>, Error> {
    if !type_is_promptable(&field.type_spec) {
        return Ok(None);
    }
    let label = field_prompt_label(field);
    let secret = field.secret || field.type_spec.contains_secret();
    let ty = field.type_spec.unwrap_wrappers();
    let path = session.path.clone();

    match ty {
        TypeSpec::Bool => prompt_bool(&path, &label, field, session),
        TypeSpec::Enum(variants) => prompt_enum(&path, &label, field, variants, secret, session),
        TypeSpec::List(elem) => prompt_list(&path, &label, field, elem, secret, session),
        TypeSpec::Tuple(_) | TypeSpec::Map(_) | TypeSpec::Struct(_) => Ok(None),
        _ => prompt_scalar(&path, &label, field, ty, secret, session),
    }
}

fn prompt_bool(
    path: &[String],
    label: &str,
    field: &FieldSpec,
    session: &mut PromptSession<'_>,
) -> Result<Option<Node>, Error> {
    let default_true = field
        .default_value
        .and_then(|eval| eval())
        .map_or(field.default_display == Some("true"), |node| {
            matches!(node, Node::Scalar(Scalar::Bool(true)))
        });
    let hint = if default_true { "[Y/n]" } else { "[y/N]" };
    let prompt = format!("{label} {hint}: ");
    loop {
        let raw = read_line_or_cancel(session.prompter, &prompt, false)?;
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        let parsed = match trimmed.to_ascii_lowercase().as_str() {
            "y" | "yes" | "true" | "1" => Some(Node::Scalar(Scalar::Bool(true))),
            "n" | "no" | "false" | "0" => Some(Node::Scalar(Scalar::Bool(false))),
            _ => None,
        };
        let Some(node) = parsed else {
            session.prompter.report_error("enter `y` or `n`");
            continue;
        };
        let entry = Entry::new(node, Origin::prompt(session.cwd.to_path_buf()), None);
        if let Err(msg) = (session.validate_field)(path, &entry) {
            session.prompter.report_error(&msg);
            continue;
        }
        return Ok(Some(entry.node));
    }
}

fn prompt_enum(
    path: &[String],
    label: &str,
    field: &FieldSpec,
    variants: &[VariantSpec],
    secret: bool,
    session: &mut PromptSession<'_>,
) -> Result<Option<Node>, Error> {
    let choices: Vec<String> = variants
        .iter()
        .enumerate()
        .map(|(i, v)| format!("{}) {}", i + 1, v.name))
        .collect();
    let def = crate::render::resolve_default_help_text(field, session.redacted)
        .map(|shown| {
            if secret {
                " [default set]".to_owned()
            } else {
                format!(" [default: {shown}]")
            }
        })
        .unwrap_or_default();
    let prompt = format!("{label} ({}){def}: ", choices.join(", "));
    loop {
        let raw = read_line_or_cancel(session.prompter, &prompt, secret)?;
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            if !field.required {
                return Ok(None);
            }
            session.prompter.report_error("a value is required");
            continue;
        }
        if secret && trimmed == session.redacted {
            session.prompter.report_error(&format!(
                "secret value cannot be the redaction placeholder `{}`",
                session.redacted
            ));
            continue;
        }
        let chosen = if let Ok(num) = trimmed.parse::<usize>()
            && (1..=variants.len()).contains(&num)
        {
            Some(variants[num - 1].name)
        } else {
            variants
                .iter()
                .find(|v| v.name.eq_ignore_ascii_case(trimmed))
                .map(|v| v.name)
        };
        let Some(name) = chosen else {
            if secret {
                session.prompter.report_error(&format!(
                    "invalid choice; pick 1..={} or one of: {}",
                    variants.len(),
                    variants
                        .iter()
                        .map(|v| v.name)
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            } else {
                session.prompter.report_error(&format!(
                    "invalid choice `{trimmed}`; pick 1..={} or one of: {}",
                    variants.len(),
                    variants
                        .iter()
                        .map(|v| v.name)
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
            continue;
        };
        let node = Node::typed(name);
        let entry = Entry::new(node, Origin::prompt(session.cwd.to_path_buf()), None);
        if let Some(validator) = field.validator
            && let Err(msg) = validator(&entry)
        {
            session.prompter.report_error(&msg);
            continue;
        }
        if let Err(msg) = (session.validate_field)(path, &entry) {
            session.prompter.report_error(&msg);
            continue;
        }
        return Ok(Some(entry.node));
    }
}

fn prompt_list(
    path: &[String],
    label: &str,
    field: &FieldSpec,
    elem_ty: &TypeSpec,
    secret: bool,
    session: &mut PromptSession<'_>,
) -> Result<Option<Node>, Error> {
    let hint = match crate::render::resolve_default_help_text(field, session.redacted) {
        Some(_) if secret => " (comma-separated) [default set]".to_owned(),
        Some(shown) => format!(" (comma-separated) [default: {shown}]"),
        None if !field.required => " (comma-separated, optional)".to_owned(),
        None => " (comma-separated)".to_owned(),
    };
    let prompt = format!("{label}{hint}: ");
    loop {
        let raw = read_line_or_cancel(session.prompter, &prompt, secret)?;
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            if !field.required && !field.constraints.contains(&Constraint::NonEmpty) {
                return Ok(None);
            }
            session
                .prompter
                .report_error("at least one item is required");
            continue;
        }
        let parts: Vec<&str> = trimmed
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        if parts.is_empty() && field.constraints.contains(&Constraint::NonEmpty) {
            session.prompter.report_error("value must not be empty");
            continue;
        }
        if secret && parts.contains(&session.redacted) {
            session.prompter.report_error(&format!(
                "secret value cannot be the redaction placeholder `{}`",
                session.redacted
            ));
            continue;
        }
        let origin = Origin::prompt(session.cwd.to_path_buf());
        let entries: Vec<Entry> = parts
            .iter()
            .map(|p| Entry::new(Node::typed(*p), origin.clone(), None))
            .collect();
        let node = Node::List(entries);
        let list_entry = Entry::new(node, origin, None);
        if let Some(validator) = field.validator {
            if let Err(msg) = validator(&list_entry) {
                session.prompter.report_error(&msg);
                continue;
            }
            if let Err(msg) = (session.validate_field)(path, &list_entry) {
                session.prompter.report_error(&msg);
                continue;
            }
            return Ok(Some(list_entry.node));
        }
        let mut invalid: Option<String> = None;
        for item in &parts {
            if let Err(msg) = validate_scalar_text(item, elem_ty.unwrap_wrappers(), &[], secret) {
                invalid = Some(msg);
                break;
            }
        }
        if let Some(msg) = invalid {
            session.prompter.report_error(&msg);
            continue;
        }
        if let Err(msg) = (session.validate_field)(path, &list_entry) {
            session.prompter.report_error(&msg);
            continue;
        }
        return Ok(Some(list_entry.node));
    }
}

fn prompt_scalar(
    path: &[String],
    label: &str,
    field: &FieldSpec,
    ty: &TypeSpec,
    secret: bool,
    session: &mut PromptSession<'_>,
) -> Result<Option<Node>, Error> {
    let suffix = match crate::render::resolve_default_help_text(field, session.redacted) {
        Some(_) if secret => " [default set]".to_owned(),
        Some(shown) => format!(" [default: {shown}]"),
        None if !field.required => " (optional)".to_owned(),
        None => String::new(),
    };
    let prompt = format!("{label}{suffix}: ");
    loop {
        let raw = read_line_or_cancel(session.prompter, &prompt, secret)?;
        let trimmed = if secret { raw.as_str() } else { raw.trim() };
        if trimmed.is_empty() {
            if !field.required {
                return Ok(None);
            }
            session.prompter.report_error("a value is required");
            continue;
        }
        if secret && trimmed == session.redacted {
            session.prompter.report_error(&format!(
                "secret value cannot be the redaction placeholder `{}`",
                session.redacted
            ));
            continue;
        }
        let node = Node::typed(trimmed);
        let entry = Entry::new(node, Origin::prompt(session.cwd.to_path_buf()), None);
        if let Some(validator) = field.validator {
            if let Err(msg) = validator(&entry) {
                session.prompter.report_error(&msg);
                continue;
            }
            if let Err(msg) = (session.validate_field)(path, &entry) {
                session.prompter.report_error(&msg);
                continue;
            }
            return Ok(Some(entry.node));
        }
        if let Err(msg) = validate_scalar_text(trimmed, ty, field.constraints, secret) {
            session.prompter.report_error(&msg);
            continue;
        }
        if let Err(msg) = (session.validate_field)(path, &entry) {
            session.prompter.report_error(&msg);
            continue;
        }
        return Ok(Some(entry.node));
    }
}

fn validate_scalar_text(
    text: &str,
    ty: &TypeSpec,
    constraints: &[Constraint],
    secret: bool,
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
                            return Err(if secret {
                                format!("value must be at least {min}")
                            } else {
                                format!("value {v} must be at least {min}")
                            });
                        }
                        Constraint::MaxI128(max) if v > max => {
                            return Err(if secret {
                                format!("value must be at most {max}")
                            } else {
                                format!("value {v} must be at most {max}")
                            });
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
                            return Err(if secret {
                                format!("value must be at least {min}")
                            } else {
                                format!("value {v} must be at least {min}")
                            });
                        }
                        Constraint::MaxI128(max) if max < 0 || v > max as u128 => {
                            return Err(if secret {
                                format!("value must be at most {max}")
                            } else {
                                format!("value {v} must be at most {max}")
                            });
                        }
                        _ => {}
                    }
                }
                Ok(())
            } else {
                Err(if secret {
                    format!("invalid {kind}")
                } else {
                    format!("invalid {kind} `{text}`")
                })
            }
        }
        TypeSpec::Float(kind) => {
            let v = text.parse::<f64>().map_err(|_| {
                if secret {
                    format!("invalid {kind}")
                } else {
                    format!("invalid {kind} `{text}`")
                }
            })?;
            for c in constraints {
                match *c {
                    Constraint::MinF64(min) if v.is_nan() || v < min => {
                        return Err(format!("value must be at least {min}"));
                    }
                    Constraint::MaxF64(max) if v.is_nan() || v > max => {
                        return Err(format!("value must be at most {max}"));
                    }
                    Constraint::MinI128(min) if v.is_nan() || v < min as f64 => {
                        return Err(format!("value must be at least {min}"));
                    }
                    Constraint::MaxI128(max) if v.is_nan() || v > max as f64 => {
                        return Err(format!("value must be at most {max}"));
                    }
                    _ => {}
                }
            }
            Ok(())
        }
        TypeSpec::Char => {
            text.parse::<char>().map_err(|_| {
                if secret {
                    "expected a single character".to_owned()
                } else {
                    format!("expected a single character, got `{text}`")
                }
            })?;
            Ok(())
        }
        TypeSpec::Bool => {
            text.parse::<bool>().map_err(|_| {
                if secret {
                    "expected `true` or `false`".to_owned()
                } else {
                    format!("expected `true` or `false`, got `{text}`")
                }
            })?;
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
