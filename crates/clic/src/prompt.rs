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
//! Prompts write to `stderr` and read from `stdin` (or `/dev/tty` when `stdin`
//! is redirected while `stderr` is attached to a controlling terminal), keeping
//! `stdout` clean for pipelines such as
//! `tool --interactive --print-config > config.toml`. Invalid answers re-prompt
//! immediately; EOF and Ctrl-C (`SIGINT`) restore terminal state and return
//! [`ErrorKind::Cancelled`].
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
//!     fn prompt_secret(&mut self, _: &str) -> io::Result<Option<String>> { Ok(self.0.pop_front()) }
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
    CommandSpec, Constraint, FieldSpec, PromptMode, SourceRule, SubcommandSpec, TypeSpec,
    VariantSpec,
};
use crate::tree::{Entry, Node, Origin, Scalar, SourceKind, Table, set_at};

/// Shape of the value requested by an interactive prompt.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptKind {
    /// Plain text or scalar value (string, number, path, character).
    Text,
    /// Secret value that must not be echoed in plaintext.
    Secret,
    /// Boolean yes/no confirmation.
    Bool,
    /// Selection from a fixed list of choices (enum variant or subcommand).
    Choice,
    /// Comma-separated list of scalar or enum items.
    List,
}

impl PromptKind {
    /// Stable lowercase identifier used in FFI / binding payloads.
    #[doc(hidden)]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Secret => "secret",
            Self::Bool => "bool",
            Self::Choice => "choice",
            Self::List => "list",
        }
    }
}

/// Structured context passed to [`Prompter::prompt`] describing a single
/// interactive field or subcommand prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptRequest<'a> {
    prompt: &'a str,
    path: &'a [String],
    label: &'a str,
    kind: PromptKind,
    choices: &'a [&'a str],
    default: Option<&'a str>,
    required: bool,
    secret: bool,
}

impl<'a> PromptRequest<'a> {
    /// Pre-formatted line prompt text (matching what [`Prompter::prompt_line`]
    /// and [`Prompter::prompt_secret`] receive).
    pub fn prompt(&self) -> &'a str {
        self.prompt
    }

    /// Configuration key path segments for the prompted target (empty when
    /// prompting for a root subcommand).
    pub fn path(&self) -> &'a [String] {
        self.path
    }

    /// Human-readable label for the prompted field or subcommand.
    pub fn label(&self) -> &'a str {
        self.label
    }

    /// Expected shape of the prompted value.
    pub fn kind(&self) -> PromptKind {
        self.kind
    }

    /// Valid choice labels for [`PromptKind::Choice`] (and element choices for
    /// [`PromptKind::List`] of unit enums); empty otherwise.
    pub fn choices(&self) -> &'a [&'a str] {
        self.choices
    }

    /// Display text of the field's default value, if one exists and the field
    /// is not secret.
    pub fn default(&self) -> Option<&'a str> {
        self.default
    }

    /// Whether an empty input is rejected.
    pub fn is_required(&self) -> bool {
        self.required
    }

    /// Whether input must be read without echoing characters.
    pub fn is_secret(&self) -> bool {
        self.secret
    }
}

/// Abstraction for interactive line and secret prompting.
///
/// `clic` provides [`NoPrompt`] (used by [`crate::Clic::parse_from`]) and,
/// when the `interactive` feature is enabled, `TerminalPrompter` (used by
/// [`crate::Clic::parse`]). Callers can inject a custom implementation via
/// [`crate::ParseOptions::with_prompter`] for tests or third-party TUIs.
///
/// Simple prompters implement [`Prompter::prompt_line`] (and
/// [`Prompter::prompt_secret`] for non-echoing secret entry). Rich TUIs can
/// override [`Prompter::prompt`] to inspect the structured [`PromptRequest`]
/// (key path, label, kind, choices, default, required, secret).
pub trait Prompter {
    /// Whether this prompter is connected to an interactive session.
    fn is_interactive(&self) -> bool;

    /// Displays a structured [`PromptRequest`] and reads the user's answer.
    /// Returns `Ok(None)` on EOF / cancellation.
    ///
    /// Defaults to calling [`Prompter::prompt_secret`] when
    /// `request.is_secret()` is `true`, and [`Prompter::prompt_line`]
    /// otherwise.
    fn prompt(&mut self, request: &PromptRequest<'_>) -> io::Result<Option<String>> {
        if request.is_secret() {
            self.prompt_secret(request.prompt())
        } else {
            self.prompt_line(request.prompt())
        }
    }

    /// Displays `prompt` (typically to `stderr`) and reads a single line of
    /// input. Returns `Ok(None)` on EOF / cancellation.
    fn prompt_line(&mut self, prompt: &str) -> io::Result<Option<String>>;

    /// Displays `prompt` and reads a secret line without echoing characters.
    ///
    /// Fails closed by default (`io::ErrorKind::Unsupported`) so custom
    /// prompters cannot silently echo secrets in plaintext. Override this
    /// method only when the underlying input stream suppresses echo (or in
    /// non-echoing test mocks).
    fn prompt_secret(&mut self, _prompt: &str) -> io::Result<Option<String>> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "secret prompting is not supported by this prompter; \
             implement `Prompter::prompt_secret` without echo or supply the value via \
             environment variable or config file",
        ))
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

    fn prompt_secret(&mut self, _prompt: &str) -> io::Result<Option<String>> {
        Ok(None)
    }
}

/// Line-oriented terminal prompter writing prompts to `stderr` and reading
/// answers from `stdin` (falling back to `/dev/tty` when `stdin` is piped while
/// `stderr` is attached to a controlling terminal).
#[cfg(feature = "interactive")]
#[derive(Debug, Default)]
pub struct TerminalPrompter {
    _private: (),
}

#[cfg(feature = "interactive")]
impl TerminalPrompter {
    /// Creates a new line-oriented terminal prompter.
    pub fn new() -> Self {
        Self::default()
    }
}

#[cfg(feature = "interactive")]
fn open_controlling_tty() -> io::Result<std::fs::File> {
    std::fs::OpenOptions::new().read(true).open("/dev/tty")
}

#[cfg(feature = "interactive")]
impl Prompter for TerminalPrompter {
    fn is_interactive(&self) -> bool {
        use std::io::IsTerminal;
        io::stderr().is_terminal() && (io::stdin().is_terminal() || open_controlling_tty().is_ok())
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

pub(crate) fn wipe_vec(buf: &mut Vec<u8>) {
    let cap = buf.capacity();
    let ptr = buf.as_mut_ptr();
    // SAFETY: `0..cap` is within the owned allocation of `buf`; volatile writes
    // prevent dead-store elimination before drop/clear.
    unsafe {
        for i in 0..cap {
            std::ptr::write_volatile(ptr.add(i), 0);
        }
    }
    buf.clear();
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
}

pub(crate) fn wipe_string(s: &mut String) {
    // SAFETY: Clearing after volatile-zeroing the owned allocation leaves `s`
    // as a valid empty UTF-8 `String`.
    unsafe {
        wipe_vec(s.as_mut_vec());
    }
}

#[cfg(feature = "interactive")]
fn wipe_spare_capacity(s: &mut String) {
    let len = s.len();
    let cap = s.capacity();
    if cap > len {
        // SAFETY: `len..cap` lies within `s`'s owned allocation and outside its
        // initialized UTF-8 prefix.
        unsafe {
            let ptr = s.as_mut_vec().as_mut_ptr();
            for i in len..cap {
                std::ptr::write_volatile(ptr.add(i), 0);
            }
        }
        std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
    }
}

/// Guarded prompt line that volatile-zeros its owned buffer on drop when
/// `secret` is true (on normal success, re-prompt, and error exits alike).
struct PromptLine {
    raw: String,
    secret: bool,
}

impl PromptLine {
    fn as_str(&self) -> &str {
        &self.raw
    }
}

impl Drop for PromptLine {
    fn drop(&mut self) {
        if self.secret {
            wipe_string(&mut self.raw);
        }
    }
}

fn wipe_secret_node(node: &mut Node) {
    match node {
        Node::Scalar(Scalar::String(s)) | Node::Typed { value: s, .. } => wipe_string(s),
        Node::List(items) => {
            for item in items {
                wipe_secret_node(&mut item.node);
            }
        }
        Node::Table(map) => {
            for item in map.values_mut() {
                wipe_secret_node(&mut item.node);
            }
        }
        _ => {}
    }
}

#[cfg(feature = "interactive")]
mod terminal {
    use super::wipe_spare_capacity;

    fn trim_line_end_in_place(line: &mut String, secret: bool) {
        while line.ends_with(['\r', '\n']) {
            line.pop();
        }
        if secret {
            wipe_spare_capacity(line);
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
        use std::io::{self, IsTerminal, Write};
        use std::mem::{self, MaybeUninit};
        use std::os::fd::AsRawFd;
        use std::ptr;
        use std::sync::atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering};
        use std::sync::{Mutex, MutexGuard};

        use super::trim_line_end_in_place;
        use crate::prompt::{open_controlling_tty, wipe_vec};

        const STDIN_FILENO: c_int = 0;
        const TCSANOW: c_int = 0;
        const SIGHUP: c_int = 1;
        const SIGINT: c_int = 2;
        const SIGTERM: c_int = 15;
        #[cfg(target_os = "linux")]
        const SIGTSTP: c_int = 20;
        #[cfg(target_os = "linux")]
        const SIGCONT: c_int = 18;
        #[cfg(target_os = "macos")]
        const SIGTSTP: c_int = 18;
        #[cfg(target_os = "macos")]
        const SIGCONT: c_int = 19;
        const SIG_DFL: usize = 0;
        const SIG_IGN: usize = 1;
        const WAKE_SIGINT: u8 = 1;
        const WAKE_SIGCONT: u8 = 2;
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
            fn raise(sig: c_int) -> c_int;
            fn pipe(fds: *mut c_int) -> c_int;
            fn poll(fds: *mut PollFd, nfds: Nfds, timeout: c_int) -> c_int;
            fn read(fd: c_int, buf: *mut c_void, count: usize) -> isize;
            fn write(fd: c_int, buf: *const c_void, count: usize) -> isize;
            fn close(fd: c_int) -> c_int;
        }

        struct SyncCell<T>(UnsafeCell<T>);
        // SAFETY: Writes are serialized under `PROMPT_LOCK` while the
        // corresponding `HAS_*` atomic flag is `false`; signal handlers only
        // read after observing `HAS_* == true` with `Acquire` ordering.
        unsafe impl<T> Sync for SyncCell<T> {}

        static PROMPT_LOCK: Mutex<()> = Mutex::new(());
        static ACTIVE_HANDLERS: AtomicUsize = AtomicUsize::new(0);
        static GOT_SIGINT: AtomicBool = AtomicBool::new(false);
        static GOT_SIGTSTP: AtomicBool = AtomicBool::new(false);
        static HAS_SAVED_TERMIOS: AtomicBool = AtomicBool::new(false);
        static HAS_OLD_SIGTERM: AtomicBool = AtomicBool::new(false);
        static HAS_OLD_SIGHUP: AtomicBool = AtomicBool::new(false);
        static SIGINT_WAKE_FD: AtomicI32 = AtomicI32::new(-1);
        static SAVED_TTY_FD: AtomicI32 = AtomicI32::new(STDIN_FILENO);
        static SAVED_TERMIOS: SyncCell<MaybeUninit<Termios>> =
            SyncCell(UnsafeCell::new(MaybeUninit::uninit()));
        static OLD_SIGTERM: SyncCell<MaybeUninit<SigAction>> =
            SyncCell(UnsafeCell::new(MaybeUninit::uninit()));
        static OLD_SIGHUP: SyncCell<MaybeUninit<SigAction>> =
            SyncCell(UnsafeCell::new(MaybeUninit::uninit()));

        fn restore_saved_termios_signal_safe() {
            if HAS_SAVED_TERMIOS.load(Ordering::Acquire) {
                // SAFETY: `SAVED_TERMIOS` and `SAVED_TTY_FD` were initialized
                // before `HAS_SAVED_TERMIOS` became `true` with `Release`
                // ordering and remain immutable until after signal handlers are
                // restored. `tcsetattr` is POSIX async-signal-safe.
                unsafe {
                    let fd = SAVED_TTY_FD.load(Ordering::Acquire);
                    let ptr = (*SAVED_TERMIOS.0.get()).as_ptr();
                    let _ = tcsetattr(fd, TCSANOW, ptr);
                }
            }
        }

        fn make_sigaction(handler: usize) -> SigAction {
            // SAFETY: Zeroed `SigAction` has an empty signal mask and zero
            // flags (`SA_RESTART` unset).
            unsafe {
                let mut sa: SigAction = mem::zeroed();
                sa.sa_handler = handler;
                sa
            }
        }

        extern "C" fn handle_sigint(_sig: c_int) {
            ACTIVE_HANDLERS.fetch_add(1, Ordering::AcqRel);
            GOT_SIGINT.store(true, Ordering::SeqCst);
            restore_saved_termios_signal_safe();
            let wake_fd = SIGINT_WAKE_FD.load(Ordering::Acquire);
            if wake_fd >= 0 {
                // Wake `poll` even in multi-threaded processes where `SIGINT`
                // was delivered to a different thread. `write` is POSIX
                // async-signal-safe.
                let byte = WAKE_SIGINT;
                unsafe {
                    let _ = write(wake_fd, (&byte as *const u8).cast::<c_void>(), 1);
                }
            }
            ACTIVE_HANDLERS.fetch_sub(1, Ordering::Release);
        }

        extern "C" fn handle_sigtstp(_sig: c_int) {
            ACTIVE_HANDLERS.fetch_add(1, Ordering::AcqRel);
            restore_saved_termios_signal_safe();
            GOT_SIGTSTP.store(true, Ordering::SeqCst);
            let dfl = make_sigaction(SIG_DFL);
            // SAFETY: `sigaction` and `raise` are POSIX async-signal-safe.
            // Because `SIGTSTP` is masked while this handler executes,
            // `raise(SIGTSTP)` leaves it pending and suspends the process with
            // default disposition as soon as the handler returns.
            unsafe {
                let _ = sigaction(SIGTSTP, &dfl, ptr::null_mut());
            }
            ACTIVE_HANDLERS.fetch_sub(1, Ordering::Release);
            unsafe {
                let _ = raise(SIGTSTP);
            }
        }

        extern "C" fn handle_sigcont(_sig: c_int) {
            ACTIVE_HANDLERS.fetch_add(1, Ordering::AcqRel);
            let wake_fd = SIGINT_WAKE_FD.load(Ordering::Acquire);
            if wake_fd >= 0 {
                // Wake `poll` on the prompting thread immediately after resume
                // so `ECHO` is re-disabled even in multi-threaded processes.
                let byte = WAKE_SIGCONT;
                unsafe {
                    let _ = write(wake_fd, (&byte as *const u8).cast::<c_void>(), 1);
                }
            }
            ACTIVE_HANDLERS.fetch_sub(1, Ordering::Release);
        }

        extern "C" fn handle_fatal_sig(sig: c_int) {
            ACTIVE_HANDLERS.fetch_add(1, Ordering::AcqRel);
            restore_saved_termios_signal_safe();
            let dfl = make_sigaction(SIG_DFL);
            // SAFETY: `OLD_SIGTERM` / `OLD_SIGHUP` are initialized before their
            // `HAS_*` flags become `true` with `Release` ordering. `sigaction`
            // and `raise` are POSIX async-signal-safe.
            unsafe {
                let restore_ptr = if sig == SIGTERM && HAS_OLD_SIGTERM.load(Ordering::Acquire) {
                    (*OLD_SIGTERM.0.get()).as_ptr()
                } else if sig == SIGHUP && HAS_OLD_SIGHUP.load(Ordering::Acquire) {
                    (*OLD_SIGHUP.0.get()).as_ptr()
                } else {
                    &dfl as *const SigAction
                };
                let _ = sigaction(sig, restore_ptr, ptr::null_mut());
            }
            ACTIVE_HANDLERS.fetch_sub(1, Ordering::Release);
            unsafe {
                let _ = raise(sig);
            }
        }

        /// Installs `handler` on `sig` unless the current disposition is
        /// `SIG_IGN` (preserving ignored signals such as `nohup` `SIGHUP`).
        fn install_if_not_ignored(sig: c_int, handler: extern "C" fn(c_int)) -> Option<SigAction> {
            let new_action = make_sigaction(handler as *const () as usize);
            let mut old_action = MaybeUninit::<SigAction>::uninit();
            // SAFETY: Both pointers are valid and properly aligned.
            let rc = unsafe { sigaction(sig, &new_action, old_action.as_mut_ptr()) };
            if rc != 0 {
                return None;
            }
            // SAFETY: `sigaction` succeeded and initialized `old_action`.
            let old = unsafe { old_action.assume_init() };
            if old.sa_handler == SIG_IGN {
                // SAFETY: Restore `SIG_IGN` immediately.
                unsafe {
                    let _ = sigaction(sig, &old, ptr::null_mut());
                }
                return None;
            }
            Some(old)
        }

        struct PromptGuard<'a> {
            _lock: MutexGuard<'a, ()>,
            tty_fd: c_int,
            old_sigint: Option<SigAction>,
            old_sigtstp: Option<SigAction>,
            old_sigcont: Option<SigAction>,
            old_sigterm: Option<SigAction>,
            old_sighup: Option<SigAction>,
            orig_termios: Option<Termios>,
            wake_pipe: Option<(c_int, c_int)>,
        }

        impl<'a> PromptGuard<'a> {
            fn enter(tty_fd: c_int, secret: bool) -> io::Result<Self> {
                let lock = PROMPT_LOCK
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                GOT_SIGINT.store(false, Ordering::SeqCst);
                GOT_SIGTSTP.store(false, Ordering::SeqCst);
                HAS_SAVED_TERMIOS.store(false, Ordering::SeqCst);
                HAS_OLD_SIGTERM.store(false, Ordering::SeqCst);
                HAS_OLD_SIGHUP.store(false, Ordering::SeqCst);
                SIGINT_WAKE_FD.store(-1, Ordering::SeqCst);
                SAVED_TTY_FD.store(tty_fd, Ordering::SeqCst);

                let orig_termios = if secret {
                    let mut orig = MaybeUninit::<Termios>::uninit();
                    // SAFETY: `orig` is a valid aligned pointer to `Termios`.
                    let rc = unsafe { tcgetattr(tty_fd, orig.as_mut_ptr()) };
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
                let new_sigint = make_sigaction(handle_sigint as *const () as usize);
                let mut old_action = MaybeUninit::<SigAction>::uninit();
                // SAFETY: Both pointers are valid and properly aligned.
                let sig_rc = unsafe { sigaction(SIGINT, &new_sigint, old_action.as_mut_ptr()) };
                let old_sigint = if sig_rc == 0 {
                    // SAFETY: `sigaction` succeeded and initialized `old_action`.
                    Some(unsafe { old_action.assume_init() })
                } else {
                    None
                };

                let mut guard = Self {
                    _lock: lock,
                    tty_fd,
                    old_sigint,
                    old_sigtstp: None,
                    old_sigcont: None,
                    old_sigterm: None,
                    old_sighup: None,
                    orig_termios: None,
                    wake_pipe,
                };

                if let Some(orig) = orig_termios {
                    HAS_SAVED_TERMIOS.store(true, Ordering::Release);
                    guard.old_sigtstp = install_if_not_ignored(SIGTSTP, handle_sigtstp);
                    if guard.old_sigtstp.is_some() {
                        let new_sigcont = make_sigaction(handle_sigcont as *const () as usize);
                        let mut old_cont = MaybeUninit::<SigAction>::uninit();
                        // SAFETY: Both pointers are valid and properly aligned.
                        if unsafe { sigaction(SIGCONT, &new_sigcont, old_cont.as_mut_ptr()) } == 0 {
                            // SAFETY: `sigaction` succeeded and initialized `old_cont`.
                            guard.old_sigcont = Some(unsafe { old_cont.assume_init() });
                        }
                    }
                    if let Some(old) = install_if_not_ignored(SIGTERM, handle_fatal_sig) {
                        // SAFETY: `PROMPT_LOCK` is held and `HAS_OLD_SIGTERM` is `false`.
                        unsafe {
                            (*OLD_SIGTERM.0.get()).write(old);
                        }
                        HAS_OLD_SIGTERM.store(true, Ordering::Release);
                        guard.old_sigterm = Some(old);
                    }
                    if let Some(old) = install_if_not_ignored(SIGHUP, handle_fatal_sig) {
                        // SAFETY: `PROMPT_LOCK` is held and `HAS_OLD_SIGHUP` is `false`.
                        unsafe {
                            (*OLD_SIGHUP.0.get()).write(old);
                        }
                        HAS_OLD_SIGHUP.store(true, Ordering::Release);
                        guard.old_sighup = Some(old);
                    }

                    let mut no_echo = orig;
                    no_echo.c_lflag &= !ECHO;
                    // SAFETY: `no_echo` is a valid initialized `Termios`.
                    let rc = unsafe { tcsetattr(tty_fd, TCSANOW, &no_echo) };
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

            fn resume_after_sigtstp(&self) -> io::Result<()> {
                if self.old_sigtstp.is_some() {
                    let act = make_sigaction(handle_sigtstp as *const () as usize);
                    // SAFETY: `act` is a valid `SigAction`.
                    unsafe {
                        let _ = sigaction(SIGTSTP, &act, ptr::null_mut());
                    }
                }
                if let Some(orig) = &self.orig_termios {
                    let mut no_echo = *orig;
                    no_echo.c_lflag &= !ECHO;
                    // SAFETY: `no_echo` is a valid initialized `Termios`.
                    let rc = unsafe { tcsetattr(self.tty_fd, TCSANOW, &no_echo) };
                    if rc != 0 {
                        let err = io::Error::last_os_error();
                        return Err(io::Error::new(
                            err.kind(),
                            format!(
                                "cannot re-disable terminal echo after resume ({err}); \
                                 supply this value via environment variable or config file"
                            ),
                        ));
                    }
                }
                Ok(())
            }

            fn wake_read_fd(&self) -> Option<c_int> {
                self.wake_pipe.map(|(r, _)| r)
            }
        }

        impl Drop for PromptGuard<'_> {
            fn drop(&mut self) {
                if let Some(orig) = &self.orig_termios {
                    // SAFETY: `orig` is the valid `Termios` captured before
                    // disabling echo; restoring it is idempotent even if a
                    // signal handler already restored it.
                    unsafe {
                        let _ = tcsetattr(self.tty_fd, TCSANOW, orig);
                    }
                }
                if let Some(old) = &self.old_sigcont {
                    unsafe {
                        let _ = sigaction(SIGCONT, old, ptr::null_mut());
                    }
                }
                if let Some(old) = &self.old_sigtstp {
                    unsafe {
                        let _ = sigaction(SIGTSTP, old, ptr::null_mut());
                    }
                }
                if let Some(old) = &self.old_sigterm {
                    unsafe {
                        let _ = sigaction(SIGTERM, old, ptr::null_mut());
                    }
                }
                if let Some(old) = &self.old_sighup {
                    unsafe {
                        let _ = sigaction(SIGHUP, old, ptr::null_mut());
                    }
                }
                if let Some(old) = &self.old_sigint {
                    unsafe {
                        let _ = sigaction(SIGINT, old, ptr::null_mut());
                    }
                }
                HAS_SAVED_TERMIOS.store(false, Ordering::Release);
                SAVED_TTY_FD.store(STDIN_FILENO, Ordering::Release);
                HAS_OLD_SIGTERM.store(false, Ordering::Release);
                HAS_OLD_SIGHUP.store(false, Ordering::Release);
                GOT_SIGTSTP.store(false, Ordering::Release);
                SIGINT_WAKE_FD.store(-1, Ordering::Release);
                // Wait for any signal handler already executing on another
                // thread to finish reading shared cells or writing the wake
                // pipe before closing descriptors or releasing `PROMPT_LOCK`.
                while ACTIVE_HANDLERS.load(Ordering::Acquire) != 0 {
                    std::hint::spin_loop();
                }
                if let Some((r, w)) = self.wake_pipe.take() {
                    // SAFETY: Both descriptors were created by `pipe` and no
                    // handler remains installed or in flight.
                    unsafe {
                        let _ = close(r);
                        let _ = close(w);
                    }
                }
            }
        }

        fn push_byte(buf: &mut Vec<u8>, byte: u8, secret: bool) {
            if secret && buf.len() == buf.capacity() {
                let next_cap = buf.capacity().saturating_mul(2).max(256);
                let mut grown = Vec::with_capacity(next_cap);
                grown.extend_from_slice(buf);
                wipe_vec(buf);
                *buf = grown;
            }
            buf.push(byte);
        }

        pub fn read_line(prompt: &str, secret: bool) -> io::Result<Option<String>> {
            // Keep `tty_file` declared before `guard` so `PromptGuard::drop`
            // restores terminal attributes before the `/dev/tty` descriptor closes.
            let tty_file = if io::stdin().is_terminal() {
                None
            } else {
                Some(open_controlling_tty()?)
            };
            let input_fd = tty_file.as_ref().map_or(STDIN_FILENO, |f| f.as_raw_fd());
            let guard = PromptGuard::enter(input_fd, secret)?;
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
            let mut buf = Vec::with_capacity(if secret { 256 } else { 64 });
            let mut cancelled = false;
            loop {
                if GOT_SIGINT.load(Ordering::SeqCst) {
                    cancelled = true;
                    break;
                }
                if GOT_SIGTSTP.swap(false, Ordering::SeqCst)
                    && let Err(err) = guard.resume_after_sigtstp()
                {
                    if secret {
                        wipe_vec(&mut buf);
                    }
                    drop(guard);
                    let _ = writeln!(io::stderr());
                    return Err(err);
                }
                if let Some(rfd) = wake_r {
                    let mut pfds = [
                        PollFd {
                            fd: input_fd,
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
                            if GOT_SIGTSTP.swap(false, Ordering::SeqCst)
                                && let Err(resume_err) = guard.resume_after_sigtstp()
                            {
                                if secret {
                                    wipe_vec(&mut buf);
                                }
                                drop(guard);
                                let _ = writeln!(io::stderr());
                                return Err(resume_err);
                            }
                            continue;
                        }
                        wipe_vec(&mut buf);
                        drop(guard);
                        if secret {
                            let _ = writeln!(io::stderr());
                        }
                        return Err(err);
                    }
                    if GOT_SIGINT.load(Ordering::SeqCst) {
                        cancelled = true;
                        break;
                    }
                    if pfds[1].revents != 0 {
                        let mut tag = 0u8;
                        // SAFETY: `&mut tag` points to 1 writable byte.
                        let _ = unsafe { read(rfd, (&mut tag as *mut u8).cast::<c_void>(), 1) };
                        if tag == WAKE_SIGINT || GOT_SIGINT.load(Ordering::SeqCst) {
                            cancelled = true;
                            break;
                        }
                        let got_tstp = GOT_SIGTSTP.swap(false, Ordering::SeqCst);
                        if (tag == WAKE_SIGCONT || got_tstp)
                            && let Err(resume_err) = guard.resume_after_sigtstp()
                        {
                            if secret {
                                wipe_vec(&mut buf);
                            }
                            drop(guard);
                            let _ = writeln!(io::stderr());
                            return Err(resume_err);
                        }
                        continue;
                    }
                }

                let mut byte = 0u8;
                // SAFETY: `&mut byte` points to 1 writable byte.
                let n = unsafe { read(input_fd, (&mut byte as *mut u8).cast::<c_void>(), 1) };
                if n > 0 {
                    push_byte(&mut buf, byte, secret);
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
                        if GOT_SIGTSTP.swap(false, Ordering::SeqCst)
                            && let Err(resume_err) = guard.resume_after_sigtstp()
                        {
                            if secret {
                                wipe_vec(&mut buf);
                            }
                            drop(guard);
                            let _ = writeln!(io::stderr());
                            return Err(resume_err);
                        }
                        continue;
                    }
                    wipe_vec(&mut buf);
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
                wipe_vec(&mut buf);
                return Ok(None);
            }

            let mut line = String::from_utf8(buf).map_err(|err| {
                let mut bytes = err.into_bytes();
                wipe_vec(&mut bytes);
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "stream did not contain valid UTF-8",
                )
            })?;
            trim_line_end_in_place(&mut line, secret);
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
        use crate::prompt::{open_controlling_tty, wipe_string};
        use std::io::{self, BufRead, IsTerminal, Write};
        let tty_file = if io::stdin().is_terminal() {
            None
        } else {
            Some(open_controlling_tty()?)
        };
        let stty_stdin = |tty: &Option<std::fs::File>| -> io::Result<std::process::Stdio> {
            match tty {
                Some(f) => Ok(std::process::Stdio::from(f.try_clone()?)),
                None => Ok(std::process::Stdio::inherit()),
            }
        };
        struct SttyGuard {
            saved_state: Option<String>,
            tty: Option<std::fs::File>,
        }
        impl Drop for SttyGuard {
            fn drop(&mut self) {
                let restore_arg = self.saved_state.as_deref().unwrap_or("echo");
                let stdin = self
                    .tty
                    .as_ref()
                    .and_then(|f| f.try_clone().ok())
                    .map_or_else(std::process::Stdio::inherit, std::process::Stdio::from);
                let _ = std::process::Command::new("stty")
                    .arg(restore_arg)
                    .stdin(stdin)
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status();
            }
        }

        let _guard = if secret {
            let saved_state = std::process::Command::new("stty")
                .arg("-g")
                .stdin(stty_stdin(&tty_file)?)
                .stderr(std::process::Stdio::null())
                .output()
                .ok()
                .filter(|out| out.status.success())
                .and_then(|out| String::from_utf8(out.stdout).ok())
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty());

            let status = std::process::Command::new("stty")
                .arg("-echo")
                .stdin(stty_stdin(&tty_file)?)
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
            Some(SttyGuard {
                saved_state,
                tty: tty_file.as_ref().and_then(|f| f.try_clone().ok()),
            })
        } else {
            None
        };

        let mut stderr = io::stderr().lock();
        stderr.write_all(prompt.as_bytes())?;
        stderr.flush()?;
        drop(stderr);

        let mut line = String::with_capacity(if secret { 256 } else { 64 });
        let bytes = match &tty_file {
            Some(tty) => match io::BufReader::new(tty).read_line(&mut line) {
                Ok(n) => n,
                Err(err) => {
                    if secret {
                        wipe_string(&mut line);
                    }
                    return Err(err);
                }
            },
            None => match io::stdin().read_line(&mut line) {
                Ok(n) => n,
                Err(err) => {
                    if secret {
                        wipe_string(&mut line);
                    }
                    return Err(err);
                }
            },
        };
        drop(_guard);
        if secret {
            let _ = writeln!(io::stderr());
        }
        if bytes == 0 {
            if secret {
                wipe_string(&mut line);
            }
            return Ok(None);
        }
        trim_line_end_in_place(&mut line, secret);
        Ok(Some(line))
    }
}

/// Dynamic field validator hook invoked during interactive prompting.
type FieldValidator<'a> = dyn FnMut(&[String], &Entry) -> Result<(), String> + 'a;

/// Inputs describing whether and how an interactive prompting run executes.
pub(crate) struct PromptRun<'a> {
    pub prompter: &'a mut dyn Prompter,
    pub cli_interactive: Option<bool>,
    pub env_vars: &'a [(OsString, OsString)],
    pub cwd: &'a Path,
    pub printing_config: bool,
}

/// Shared state threaded through one interactive prompting run.
struct PromptSession<'a> {
    prompter: &'a mut dyn Prompter,
    cwd: &'a Path,
    redacted: &'static str,
    forced: bool,
    global_active: bool,
    printing_config: bool,
    path: Vec<String>,
    validate_field: &'a mut FieldValidator<'a>,
}

const fn skipped_for_print_config(field: &FieldSpec, printing_config: bool) -> bool {
    printing_config && field.positional && matches!(field.source, SourceRule::CliOnly)
}

/// Runs interactive prompting for missing fields (and missing required
/// subcommands) when prompting is active and permitted by TTY / `CI` /
/// `--no-interactive` rules, invoking `on_subcommand_selected` whenever
/// prompting selects a subcommand so the caller can load its environment
/// bindings before prompting its missing fields, and `validate_field` for
/// dynamic host-language field validators.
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
    // required field (or holds a redacted placeholder) that cannot be prompted
    // interactively.
    if should_precheck_scope(
        spec,
        active_subcommands,
        tree,
        forced,
        global_active,
        run.printing_config,
    ) {
        let mut issues = Vec::new();
        let mut path = Vec::new();
        collect_unpromptable_missing_fields(
            spec.fields,
            tree,
            forced,
            global_active,
            false,
            run.printing_config,
            spec.redacted,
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
            run.printing_config,
            spec.redacted,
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
        printing_config: run.printing_config,
        path: Vec::new(),
        validate_field,
    };

    prompt_fields_into(
        spec.fields,
        tree,
        0,
        forced,
        global_active,
        false,
        &mut session,
    )?;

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
    type_is_promptable_inner(ty, 0)
}

fn type_is_promptable_inner(ty: &TypeSpec, depth: usize) -> bool {
    if depth > crate::tree::MAX_TREE_DEPTH {
        return false;
    }
    match ty.unwrap_wrappers() {
        TypeSpec::Map(_) => false,
        TypeSpec::Struct(fields) => fields.iter().all(|f| {
            !f.required
                || (f.prompt != PromptMode::Never
                    && f.source.allows(SourceKind::Prompt)
                    && type_is_promptable_inner(&f.type_spec, depth + 1))
        }),
        TypeSpec::Tuple(elems) => {
            !elems.is_empty()
                && elems.iter().all(|e| {
                    !matches!(e.unwrap_wrappers(), TypeSpec::Struct(_) | TypeSpec::Map(_))
                        && type_is_promptable_inner(e, depth + 1)
                })
        }
        TypeSpec::Enum(variants) => {
            !variants.is_empty()
                && variants.iter().all(|v| match v.payload {
                    None => true,
                    Some(payload) => type_is_promptable_inner(payload, depth + 1),
                })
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

fn field_will_prompt(
    field: &FieldSpec,
    forced: bool,
    global_active: bool,
    is_redacted: bool,
) -> bool {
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
                forced || (global_active && (field.required || is_redacted))
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn fields_have_pending_prompt(
    fields: &[FieldSpec],
    tree: &Table,
    forced: bool,
    global_active: bool,
    printing_config: bool,
    redacted: &str,
    path: &mut Vec<String>,
) -> bool {
    for field in fields {
        if field.prompt == PromptMode::Never
            || !field.source.allows(SourceKind::Prompt)
            || skipped_for_print_config(field, printing_config)
        {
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
                    printing_config,
                    redacted,
                    path,
                )
            {
                path.pop();
                return true;
            }
            path.pop();
            continue;
        }
        let is_redacted = entry_is_redacted_placeholder(tree, path, field, redacted);
        if (!path_present(tree, path) || is_redacted)
            && field_will_prompt(field, forced, global_active, is_redacted)
        {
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
    printing_config: bool,
) -> bool {
    let mut path = Vec::new();
    if fields_have_pending_prompt(
        spec.fields,
        tree,
        forced,
        global_active,
        printing_config,
        spec.redacted,
        &mut path,
    ) {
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
        printing_config,
        spec.redacted,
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
    printing_config: bool,
    redacted: &str,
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
    let pending = fields_have_pending_prompt(
        sub.fields,
        tree,
        forced,
        global_active,
        printing_config,
        redacted,
        path,
    ) || subs_have_pending_prompt(
        sub.subcommands,
        sub.subcommand_required,
        active_subcommands,
        depth + 1,
        tree,
        forced,
        global_active,
        printing_config,
        redacted,
        path,
    );
    path.pop();
    pending
}

#[allow(clippy::too_many_arguments)]
fn collect_unpromptable_missing_fields(
    fields: &[FieldSpec],
    tree: &Table,
    forced: bool,
    global_active: bool,
    blocked_by_parent: bool,
    printing_config: bool,
    redacted: &str,
    path: &mut Vec<String>,
    issues: &mut Vec<Issue>,
) {
    for field in fields {
        if skipped_for_print_config(field, printing_config) {
            continue;
        }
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
                    printing_config,
                    redacted,
                    path,
                    issues,
                );
            }
            path.pop();
            continue;
        }

        let is_redacted = entry_is_redacted_placeholder(tree, path, field, redacted);
        let needs_value = (field.required && !path_present(tree, path)) || is_redacted;
        if needs_value
            && (blocked_by_parent || !field_will_prompt(field, forced, global_active, is_redacted))
        {
            let msg = if is_redacted {
                format!(
                    "secret field `{}` contains the redaction placeholder `{redacted}` and cannot be prompted interactively",
                    field.name
                )
            } else if !type_is_promptable(&field.type_spec) {
                format!(
                    "missing field `{}` (cannot be prompted interactively)",
                    field.name
                )
            } else {
                format!("missing field `{}`", field.name)
            };
            issues.push(
                Issue::new(
                    if is_redacted {
                        ErrorKind::Operation
                    } else {
                        ErrorKind::Deserialize
                    },
                    msg,
                )
                .with_path(path.clone()),
            );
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
    printing_config: bool,
    redacted: &str,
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
        printing_config,
        redacted,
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
        printing_config,
        redacted,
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
        prompt_subcommand_choice(
            &session.path,
            subcommands,
            subcommand_required,
            session.prompter,
        )?
        .inspect(|sub| {
            active_subcommands.push(sub.config_key.to_owned());
            newly_selected = true;
        })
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
                session.printing_config,
                session.redacted,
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
                session.printing_config,
                session.redacted,
                &mut session.path,
                &mut issues,
            );
            if let Some(err) = Error::from_issues(issues) {
                session.path.pop();
                return Err(err);
            }
        }
        prompt_fields_into(
            sub.fields,
            tree,
            0,
            session.forced,
            session.global_active,
            false,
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
    path: &[String],
    subcommands: &'a [SubcommandSpec],
    required: bool,
    prompter: &mut dyn Prompter,
) -> Result<Option<&'a SubcommandSpec>, Error> {
    let all_named: Vec<&'a SubcommandSpec> =
        subcommands.iter().filter(|s| !s.is_external).collect();
    let visible: Vec<&'a SubcommandSpec> =
        all_named.iter().copied().filter(|s| !s.hidden).collect();
    let menu = if visible.is_empty() {
        &all_named
    } else {
        &visible
    };
    if menu.is_empty() {
        return Ok(None);
    }
    let choices: Vec<String> = menu
        .iter()
        .enumerate()
        .map(|(i, s)| format!("{}) {}", i + 1, s.name))
        .collect();
    let choice_names: Vec<&str> = menu.iter().map(|s| s.name).collect();
    let suffix = if required { "" } else { " (blank for none)" };
    let prompt = format!("Command [{}]{suffix}: ", choices.join(", "));
    let request = PromptRequest {
        prompt: &prompt,
        path,
        label: "Command",
        kind: PromptKind::Choice,
        choices: &choice_names,
        default: None,
        required,
        secret: false,
    };

    loop {
        let raw = read_prompt_or_cancel(prompter, &request)?;
        let trimmed = raw.as_str().trim();
        if trimmed.is_empty() {
            if !required {
                return Ok(None);
            }
            prompter.report_error("please select a command");
            continue;
        }
        if let Ok(num) = trimmed.parse::<usize>()
            && (1..=menu.len()).contains(&num)
        {
            return Ok(Some(menu[num - 1]));
        }
        if let Some(sub) = all_named.iter().find(|s| {
            s.name.eq_ignore_ascii_case(trimmed)
                || s.config_key.eq_ignore_ascii_case(trimmed)
                || s.aliases.iter().any(|a| a.eq_ignore_ascii_case(trimmed))
                || s.hidden_aliases
                    .iter()
                    .any(|a| a.eq_ignore_ascii_case(trimmed))
        }) {
            return Ok(Some(sub));
        }
        prompter.report_error(&format!(
            "unknown command `{trimmed}`; enter a number 1..={} or a command name",
            menu.len()
        ));
    }
}

fn prompt_fields_into(
    fields: &[FieldSpec],
    tree: &mut Table,
    tree_rel_start: usize,
    forced: bool,
    global_active: bool,
    parent_secret: bool,
    session: &mut PromptSession<'_>,
) -> Result<(), Error> {
    for field in fields {
        if field.prompt == PromptMode::Never
            || skipped_for_print_config(field, session.printing_config)
        {
            continue;
        }
        if !field.source.allows(SourceKind::Prompt) {
            continue;
        }
        if matches!(field.type_spec.unwrap_wrappers(), TypeSpec::Map(_)) {
            continue;
        }

        session.path.push(field.name.to_owned());
        let rel_path = session.path[tree_rel_start..].to_vec();
        let field_secret = parent_secret || field.secret || field.type_spec.contains_secret();

        if let TypeSpec::Struct(nested) = field.type_spec.unwrap_wrappers() {
            let child_forced = forced || matches!(field.prompt, PromptMode::Always(_));
            let should_descend = if field.type_spec.is_optional() {
                path_present(tree, &rel_path) || matches!(field.prompt, PromptMode::Always(_))
            } else {
                true
            };
            if should_descend {
                prompt_fields_into(
                    nested,
                    tree,
                    tree_rel_start,
                    child_forced,
                    global_active || child_forced,
                    field_secret,
                    session,
                )?;
            }
            session.path.pop();
            continue;
        }

        let is_redacted = entry_is_redacted_placeholder(tree, &rel_path, field, session.redacted);
        if path_present(tree, &rel_path) && !is_redacted {
            session.path.pop();
            continue;
        }

        if field_will_prompt(field, forced, global_active, is_redacted) {
            match prompt_single_field(field, field_secret, session)? {
                Some(node) => {
                    let origin = Origin::prompt(session.cwd.to_path_buf());
                    set_at(tree, &rel_path, Entry::new(node, origin, None))
                        .map_err(Error::from_issue)?;
                }
                None if is_redacted => {
                    remove_at(tree, &rel_path);
                }
                None => {}
            }
        }

        session.path.pop();
    }
    Ok(())
}

/// Compile-time field validator callback stored on [`FieldSpec::validator`].
type StaticValidator = fn(&Entry) -> Result<(), String>;

/// Unified descriptor for prompting either a top-level/struct [`FieldSpec`] or
/// an inner tuple element / enum variant payload.
struct PromptTarget<'a> {
    path: &'a [String],
    label: &'a str,
    ty: &'a TypeSpec,
    constraints: &'a [Constraint],
    validator: Option<StaticValidator>,
    validate_host: bool,
    default_shown: Option<String>,
    default_bool: Option<bool>,
    required: bool,
    secret: bool,
    confirm: bool,
}

fn prompt_single_field(
    field: &FieldSpec,
    secret: bool,
    session: &mut PromptSession<'_>,
) -> Result<Option<Node>, Error> {
    if !type_is_promptable(&field.type_spec) {
        return Ok(None);
    }
    let label = field_prompt_label(field);
    let path = session.path.clone();
    let default_bool = if field.type_spec.is_bool() {
        Some(
            field
                .default_value
                .and_then(|eval| eval())
                .map_or(field.default_display == Some("true"), |node| {
                    matches!(node, Node::Scalar(Scalar::Bool(true)))
                }),
        )
    } else {
        None
    };
    let target = PromptTarget {
        path: &path,
        label: &label,
        ty: &field.type_spec,
        constraints: field.constraints,
        validator: field.validator,
        validate_host: true,
        default_shown: crate::render::resolve_default_help_text(field, session.redacted),
        default_bool,
        required: field.required,
        secret,
        confirm: field.prompt_confirm,
    };
    prompt_target(&target, session)
}

fn prompt_target(
    target: &PromptTarget<'_>,
    session: &mut PromptSession<'_>,
) -> Result<Option<Node>, Error> {
    match target.ty.unwrap_wrappers() {
        TypeSpec::Bool => prompt_bool(target, session),
        TypeSpec::Enum(variants) => prompt_enum(target, variants, session),
        TypeSpec::List(elem) => prompt_list(target, elem, session),
        TypeSpec::Tuple(elems) => prompt_tuple(target, elems, session),
        TypeSpec::Map(_) | TypeSpec::Struct(_) => Ok(None),
        scalar_ty => prompt_scalar(target, scalar_ty, session),
    }
}

fn parse_bool_answer(trimmed: &str) -> Option<bool> {
    match trimmed.to_ascii_lowercase().as_str() {
        "y" | "yes" | "true" | "1" => Some(true),
        "n" | "no" | "false" | "0" => Some(false),
        _ => None,
    }
}

fn prompt_bool(
    target: &PromptTarget<'_>,
    session: &mut PromptSession<'_>,
) -> Result<Option<Node>, Error> {
    let default_true = target.default_bool.unwrap_or(false);
    let hint = if target.secret {
        "[y/n]"
    } else if target.default_bool.is_none() {
        if target.required {
            "[y/n]"
        } else {
            "[y/n, optional]"
        }
    } else if default_true {
        "[Y/n]"
    } else {
        "[y/N]"
    };
    let prompt = format!("{} {hint}: ", target.label);
    let default_str = if target.secret {
        None
    } else {
        target
            .default_bool
            .map(|b| if b { "true" } else { "false" })
    };
    let request = PromptRequest {
        prompt: &prompt,
        path: target.path,
        label: target.label,
        kind: PromptKind::Bool,
        choices: &[],
        default: default_str,
        required: target.required,
        secret: target.secret,
    };
    loop {
        let raw = read_prompt_or_cancel(session.prompter, &request)?;
        let trimmed = raw.as_str().trim();
        if trimmed.is_empty() {
            if !target.required {
                return Ok(None);
            }
            session.prompter.report_error("a value is required");
            continue;
        }
        let Some(val) = parse_bool_answer(trimmed) else {
            session.prompter.report_error("enter `y` or `n`");
            continue;
        };
        let node = Node::Scalar(Scalar::Bool(val));
        let entry = Entry::new(node, Origin::prompt(session.cwd.to_path_buf()), None);
        if let Some(validator) = target.validator
            && let Err(msg) = validator(&entry)
        {
            session.prompter.report_error(&msg);
            continue;
        }
        if target.validate_host
            && let Err(msg) = (session.validate_field)(target.path, &entry)
        {
            session.prompter.report_error(&msg);
            continue;
        }
        if target.confirm {
            let confirm_label = format!("Confirm {}", target.label);
            let confirm_prompt = format!("{confirm_label} [y/n]: ");
            let confirm_req = PromptRequest {
                prompt: &confirm_prompt,
                path: target.path,
                label: &confirm_label,
                kind: PromptKind::Bool,
                choices: &[],
                default: None,
                required: true,
                secret: target.secret,
            };
            let confirm_raw = read_prompt_or_cancel(session.prompter, &confirm_req)?;
            let confirm_val = parse_bool_answer(confirm_raw.as_str().trim());
            if confirm_val != Some(val) {
                session
                    .prompter
                    .report_error("values do not match; please try again");
                continue;
            }
        }
        return Ok(Some(entry.node));
    }
}

fn match_enum_variant<'a>(trimmed: &str, variants: &'a [VariantSpec]) -> Option<&'a VariantSpec> {
    if let Ok(num) = trimmed.parse::<usize>()
        && (1..=variants.len()).contains(&num)
    {
        return Some(&variants[num - 1]);
    }
    variants
        .iter()
        .find(|v| v.name.eq_ignore_ascii_case(trimmed))
}

fn prompt_enum(
    target: &PromptTarget<'_>,
    variants: &[VariantSpec],
    session: &mut PromptSession<'_>,
) -> Result<Option<Node>, Error> {
    let choices: Vec<String> = variants
        .iter()
        .enumerate()
        .map(|(i, v)| format!("{}) {}", i + 1, v.name))
        .collect();
    let choice_names: Vec<&str> = variants.iter().map(|v| v.name).collect();
    let def = target
        .default_shown
        .as_deref()
        .map(|shown| {
            if target.secret {
                " [default set]".to_owned()
            } else {
                format!(" [default: {shown}]")
            }
        })
        .unwrap_or_default();
    let prompt = format!("{} ({}){def}: ", target.label, choices.join(", "));
    let request = PromptRequest {
        prompt: &prompt,
        path: target.path,
        label: target.label,
        kind: PromptKind::Choice,
        choices: &choice_names,
        default: if target.secret {
            None
        } else {
            target.default_shown.as_deref()
        },
        required: target.required,
        secret: target.secret,
    };
    loop {
        let raw = read_prompt_or_cancel(session.prompter, &request)?;
        let trimmed = raw.as_str().trim();
        if trimmed.is_empty() {
            if !target.required {
                return Ok(None);
            }
            session.prompter.report_error("a value is required");
            continue;
        }
        if target.secret && trimmed == session.redacted {
            session.prompter.report_error(&format!(
                "secret value cannot be the redaction placeholder `{}`",
                session.redacted
            ));
            continue;
        }
        let Some(chosen) = match_enum_variant(trimmed, variants) else {
            if target.secret {
                session.prompter.report_error(&format!(
                    "invalid choice; pick 1..={} or one of: {}",
                    variants.len(),
                    choice_names.join(", ")
                ));
            } else {
                session.prompter.report_error(&format!(
                    "invalid choice `{trimmed}`; pick 1..={} or one of: {}",
                    variants.len(),
                    choice_names.join(", ")
                ));
            }
            continue;
        };

        let variant_secret = target.secret || chosen.payload.is_some_and(TypeSpec::contains_secret);
        let origin = Origin::prompt(session.cwd.to_path_buf());
        let node = match chosen.payload {
            None => {
                if target.confirm {
                    let confirm_label = format!("Confirm {}", target.label);
                    let confirm_prompt = format!("{confirm_label} ({}): ", choices.join(", "));
                    let confirm_req = PromptRequest {
                        prompt: &confirm_prompt,
                        path: target.path,
                        label: &confirm_label,
                        kind: PromptKind::Choice,
                        choices: &choice_names,
                        default: None,
                        required: true,
                        secret: target.secret,
                    };
                    let confirm_raw = read_prompt_or_cancel(session.prompter, &confirm_req)?;
                    let confirm_chosen = match_enum_variant(confirm_raw.as_str().trim(), variants);
                    if confirm_chosen.map(|v| v.name) != Some(chosen.name) {
                        session
                            .prompter
                            .report_error("values do not match; please try again");
                        continue;
                    }
                }
                Node::typed(chosen.name)
            }
            Some(payload_ty) => {
                let mut variant_path = target.path.to_vec();
                variant_path.push(chosen.name.to_owned());
                let payload_node = match payload_ty.unwrap_wrappers() {
                    TypeSpec::Struct(vfields) => {
                        let saved_path = std::mem::replace(&mut session.path, variant_path);
                        let rel_start = session.path.len();
                        let mut vtable = Table::new();
                        let res = prompt_fields_into(
                            vfields,
                            &mut vtable,
                            rel_start,
                            session.forced,
                            true,
                            variant_secret,
                            session,
                        );
                        session.path = saved_path;
                        match res {
                            Ok(()) => Node::Table(vtable),
                            Err(err) => {
                                if variant_secret {
                                    let mut n = Node::Table(vtable);
                                    wipe_secret_node(&mut n);
                                }
                                return Err(err);
                            }
                        }
                    }
                    _ => {
                        let variant_label = format!("{} ({})", target.label, chosen.name);
                        let sub_target = PromptTarget {
                            path: &variant_path,
                            label: &variant_label,
                            ty: payload_ty,
                            constraints: &[],
                            validator: None,
                            validate_host: false,
                            default_shown: None,
                            default_bool: None,
                            required: !payload_ty.is_optional(),
                            secret: variant_secret,
                            confirm: target.confirm
                                && !matches!(payload_ty.unwrap_wrappers(), TypeSpec::Tuple(_)),
                        };
                        match prompt_target(&sub_target, session)? {
                            Some(n) => n,
                            None => Node::Scalar(Scalar::Null),
                        }
                    }
                };
                let mut tagged = Table::new();
                tagged.insert(
                    chosen.name.to_owned(),
                    Entry::new(payload_node, origin.clone(), None),
                );
                Node::Table(tagged)
            }
        };

        let mut entry = Entry::new(node, origin, None);
        if let Some(validator) = target.validator
            && let Err(msg) = validator(&entry)
        {
            if variant_secret {
                wipe_secret_node(&mut entry.node);
            }
            session.prompter.report_error(&msg);
            continue;
        }
        if target.validate_host
            && let Err(msg) = (session.validate_field)(target.path, &entry)
        {
            if variant_secret {
                wipe_secret_node(&mut entry.node);
            }
            session.prompter.report_error(&msg);
            continue;
        }
        return Ok(Some(entry.node));
    }
}

fn prompt_tuple(
    target: &PromptTarget<'_>,
    elems: &[TypeSpec],
    session: &mut PromptSession<'_>,
) -> Result<Option<Node>, Error> {
    let total = elems.len();
    loop {
        let origin = Origin::prompt(session.cwd.to_path_buf());
        let mut entries = Vec::with_capacity(total);
        let mut skipped_whole = false;
        for (i, elem_ty) in elems.iter().enumerate() {
            let mut elem_path = target.path.to_vec();
            elem_path.push(i.to_string());
            let elem_label = format!("{} [{}/{}]", target.label, i + 1, total);
            let elem_secret = target.secret || elem_ty.contains_secret();
            let elem_default = if i == 0 {
                target.default_shown.clone()
            } else {
                None
            };
            let elem_required = if i == 0 {
                target.required
            } else {
                !elem_ty.is_optional()
            };
            let sub_target = PromptTarget {
                path: &elem_path,
                label: &elem_label,
                ty: elem_ty,
                constraints: &[],
                validator: None,
                validate_host: false,
                default_shown: elem_default,
                default_bool: None,
                required: elem_required,
                secret: elem_secret,
                confirm: false,
            };
            match prompt_target(&sub_target, session)? {
                Some(node) => entries.push(Entry::new(node, origin.clone(), None)),
                None if i == 0 && !target.required => {
                    skipped_whole = true;
                    break;
                }
                None => entries.push(Entry::new(Node::Scalar(Scalar::Null), origin.clone(), None)),
            }
        }
        if skipped_whole {
            return Ok(None);
        }
        let mut entry = Entry::new(Node::List(entries), origin, None);
        if let Some(validator) = target.validator
            && let Err(msg) = validator(&entry)
        {
            if target.secret {
                wipe_secret_node(&mut entry.node);
            }
            session.prompter.report_error(&msg);
            continue;
        }
        if target.validate_host
            && let Err(msg) = (session.validate_field)(target.path, &entry)
        {
            if target.secret {
                wipe_secret_node(&mut entry.node);
            }
            session.prompter.report_error(&msg);
            continue;
        }
        return Ok(Some(entry.node));
    }
}

fn prompt_list(
    target: &PromptTarget<'_>,
    elem_ty: &TypeSpec,
    session: &mut PromptSession<'_>,
) -> Result<Option<Node>, Error> {
    let hint = match target.default_shown.as_deref() {
        Some(_) if target.secret => " (comma-separated) [default set]".to_owned(),
        Some(shown) => format!(" (comma-separated) [default: {shown}]"),
        None if !target.required => " (comma-separated, optional)".to_owned(),
        None => " (comma-separated)".to_owned(),
    };
    let choice_names: Vec<&str> = match elem_ty.unwrap_wrappers() {
        TypeSpec::Enum(variants) => variants.iter().map(|v| v.name).collect(),
        _ => Vec::new(),
    };
    let prompt = format!("{}{hint}: ", target.label);
    let non_empty_required = target.constraints.contains(&Constraint::NonEmpty);
    let request = PromptRequest {
        prompt: &prompt,
        path: target.path,
        label: target.label,
        kind: PromptKind::List,
        choices: &choice_names,
        default: if target.secret {
            None
        } else {
            target.default_shown.as_deref()
        },
        required: target.required || non_empty_required,
        secret: target.secret,
    };
    loop {
        let raw = read_prompt_or_cancel(session.prompter, &request)?;
        let trimmed = raw.as_str().trim();
        if trimmed.is_empty() {
            if !target.required && !non_empty_required {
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
        if parts.is_empty() && non_empty_required {
            session.prompter.report_error("value must not be empty");
            continue;
        }
        if target.secret && parts.contains(&session.redacted) {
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
        let mut list_entry = Entry::new(node, origin, None);
        if let Some(validator) = target.validator {
            if let Err(msg) = validator(&list_entry) {
                if target.secret {
                    wipe_secret_node(&mut list_entry.node);
                }
                session.prompter.report_error(&msg);
                continue;
            }
        } else {
            if let Err(msg) = validate_list_constraints(&parts, target.constraints) {
                if target.secret {
                    wipe_secret_node(&mut list_entry.node);
                }
                session.prompter.report_error(&msg);
                continue;
            }
            let mut invalid: Option<String> = None;
            for item in &parts {
                if let Err(msg) =
                    validate_scalar_text(item, elem_ty.unwrap_wrappers(), &[], target.secret)
                {
                    invalid = Some(msg);
                    break;
                }
            }
            if let Some(msg) = invalid {
                if target.secret {
                    wipe_secret_node(&mut list_entry.node);
                }
                session.prompter.report_error(&msg);
                continue;
            }
        }
        if target.validate_host
            && let Err(msg) = (session.validate_field)(target.path, &list_entry)
        {
            if target.secret {
                wipe_secret_node(&mut list_entry.node);
            }
            session.prompter.report_error(&msg);
            continue;
        }
        if target.confirm {
            let confirm_label = format!("Confirm {}", target.label);
            let confirm_prompt = format!("{confirm_label} (comma-separated): ");
            let confirm_req = PromptRequest {
                prompt: &confirm_prompt,
                path: target.path,
                label: &confirm_label,
                kind: PromptKind::List,
                choices: &choice_names,
                default: None,
                required: true,
                secret: target.secret,
            };
            let confirm_raw = read_prompt_or_cancel(session.prompter, &confirm_req)?;
            let confirm_parts: Vec<&str> = confirm_raw
                .as_str()
                .trim()
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect();
            if confirm_parts != parts {
                if target.secret {
                    wipe_secret_node(&mut list_entry.node);
                }
                session
                    .prompter
                    .report_error("values do not match; please try again");
                continue;
            }
        }
        return Ok(Some(list_entry.node));
    }
}

fn validate_list_constraints(parts: &[&str], constraints: &[Constraint]) -> Result<(), String> {
    for c in constraints {
        match *c {
            Constraint::NonEmpty if parts.is_empty() => {
                return Err("value must not be empty".to_owned());
            }
            Constraint::MinLen(min) if parts.len() < min => {
                return Err(format!("must contain at least {min} item(s)"));
            }
            Constraint::MaxLen(max) if parts.len() > max => {
                return Err(format!("must contain at most {max} item(s)"));
            }
            Constraint::Unique => {
                for (i, item) in parts.iter().enumerate() {
                    if parts[..i].contains(item) {
                        return Err("list items must be unique".to_owned());
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn prompt_scalar(
    target: &PromptTarget<'_>,
    ty: &TypeSpec,
    session: &mut PromptSession<'_>,
) -> Result<Option<Node>, Error> {
    let suffix = match target.default_shown.as_deref() {
        Some(_) if target.secret => " [default set]".to_owned(),
        Some(shown) => format!(" [default: {shown}]"),
        None if !target.required => " (optional)".to_owned(),
        None => String::new(),
    };
    let prompt = format!("{}{suffix}: ", target.label);
    let request = PromptRequest {
        prompt: &prompt,
        path: target.path,
        label: target.label,
        kind: if target.secret {
            PromptKind::Secret
        } else {
            PromptKind::Text
        },
        choices: &[],
        default: if target.secret {
            None
        } else {
            target.default_shown.as_deref()
        },
        required: target.required,
        secret: target.secret,
    };
    loop {
        let raw = read_prompt_or_cancel(session.prompter, &request)?;
        let trimmed = if target.secret {
            raw.as_str()
        } else {
            raw.as_str().trim()
        };
        if trimmed.is_empty() {
            if !target.required {
                return Ok(None);
            }
            session.prompter.report_error("a value is required");
            continue;
        }
        if target.secret && trimmed == session.redacted {
            session.prompter.report_error(&format!(
                "secret value cannot be the redaction placeholder `{}`",
                session.redacted
            ));
            continue;
        }
        let node = Node::typed(trimmed);
        let mut entry = Entry::new(node, Origin::prompt(session.cwd.to_path_buf()), None);
        if let Some(validator) = target.validator {
            if let Err(msg) = validator(&entry) {
                if target.secret {
                    wipe_secret_node(&mut entry.node);
                }
                session.prompter.report_error(&msg);
                continue;
            }
        } else if let Err(msg) =
            validate_scalar_text(trimmed, ty, target.constraints, target.secret)
        {
            if target.secret {
                wipe_secret_node(&mut entry.node);
            }
            session.prompter.report_error(&msg);
            continue;
        }
        if target.validate_host
            && let Err(msg) = (session.validate_field)(target.path, &entry)
        {
            if target.secret {
                wipe_secret_node(&mut entry.node);
            }
            session.prompter.report_error(&msg);
            continue;
        }
        if target.confirm {
            let confirm_label = format!("Confirm {}", target.label);
            let confirm_prompt = format!("{confirm_label}: ");
            let confirm_req = PromptRequest {
                prompt: &confirm_prompt,
                path: target.path,
                label: &confirm_label,
                kind: request.kind,
                choices: &[],
                default: None,
                required: true,
                secret: target.secret,
            };
            let confirm_raw = read_prompt_or_cancel(session.prompter, &confirm_req)?;
            let confirm_trimmed = if target.secret {
                confirm_raw.as_str()
            } else {
                confirm_raw.as_str().trim()
            };
            if confirm_trimmed != trimmed {
                if target.secret {
                    wipe_secret_node(&mut entry.node);
                }
                session
                    .prompter
                    .report_error("values do not match; please try again");
                continue;
            }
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
        TypeSpec::String | TypeSpec::Path | TypeSpec::Written | TypeSpec::Custom(_) => {
            let len = text.chars().count();
            for c in constraints {
                match *c {
                    Constraint::MinLen(min) if len < min => {
                        return Err(format!("length must be at least {min}"));
                    }
                    Constraint::MaxLen(max) if len > max => {
                        return Err(format!("length must be at most {max}"));
                    }
                    _ => {}
                }
            }
            Ok(())
        }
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
                        Constraint::GtI128(gt) if v <= gt => {
                            return Err(if secret {
                                format!("value must be greater than {gt}")
                            } else {
                                format!("value {v} must be greater than {gt}")
                            });
                        }
                        Constraint::LtI128(lt) if v >= lt => {
                            return Err(if secret {
                                format!("value must be less than {lt}")
                            } else {
                                format!("value {v} must be less than {lt}")
                            });
                        }
                        Constraint::MinU128(min) if v < 0 || (v as u128) < min => {
                            return Err(if secret {
                                format!("value must be at least {min}")
                            } else {
                                format!("value {v} must be at least {min}")
                            });
                        }
                        Constraint::MaxU128(max) if v >= 0 && (v as u128) > max => {
                            return Err(if secret {
                                format!("value must be at most {max}")
                            } else {
                                format!("value {v} must be at most {max}")
                            });
                        }
                        Constraint::GtU128(gt) if v < 0 || (v as u128) <= gt => {
                            return Err(if secret {
                                format!("value must be greater than {gt}")
                            } else {
                                format!("value {v} must be greater than {gt}")
                            });
                        }
                        Constraint::LtU128(lt) if v >= 0 && (v as u128) >= lt => {
                            return Err(if secret {
                                format!("value must be less than {lt}")
                            } else {
                                format!("value {v} must be less than {lt}")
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
                        Constraint::GtI128(gt) if gt >= 0 && v <= gt as u128 => {
                            return Err(if secret {
                                format!("value must be greater than {gt}")
                            } else {
                                format!("value {v} must be greater than {gt}")
                            });
                        }
                        Constraint::LtI128(lt) if lt <= 0 || v >= lt as u128 => {
                            return Err(if secret {
                                format!("value must be less than {lt}")
                            } else {
                                format!("value {v} must be less than {lt}")
                            });
                        }
                        Constraint::MinU128(min) if v < min => {
                            return Err(if secret {
                                format!("value must be at least {min}")
                            } else {
                                format!("value {v} must be at least {min}")
                            });
                        }
                        Constraint::MaxU128(max) if v > max => {
                            return Err(if secret {
                                format!("value must be at most {max}")
                            } else {
                                format!("value {v} must be at most {max}")
                            });
                        }
                        Constraint::GtU128(gt) if v <= gt => {
                            return Err(if secret {
                                format!("value must be greater than {gt}")
                            } else {
                                format!("value {v} must be greater than {gt}")
                            });
                        }
                        Constraint::LtU128(lt) if v >= lt => {
                            return Err(if secret {
                                format!("value must be less than {lt}")
                            } else {
                                format!("value {v} must be less than {lt}")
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
                    Constraint::GtF64(gt) if v.is_nan() || v <= gt => {
                        return Err(format!("value must be greater than {gt}"));
                    }
                    Constraint::LtF64(lt) if v.is_nan() || v >= lt => {
                        return Err(format!("value must be less than {lt}"));
                    }
                    Constraint::MinI128(min) if v.is_nan() || v < min as f64 => {
                        return Err(format!("value must be at least {min}"));
                    }
                    Constraint::MaxI128(max) if v.is_nan() || v > max as f64 => {
                        return Err(format!("value must be at most {max}"));
                    }
                    Constraint::GtI128(gt) if v.is_nan() || v <= gt as f64 => {
                        return Err(format!("value must be greater than {gt}"));
                    }
                    Constraint::LtI128(lt) if v.is_nan() || v >= lt as f64 => {
                        return Err(format!("value must be less than {lt}"));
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
        TypeSpec::Enum(variants) => {
            if variants.iter().any(|v| v.name.eq_ignore_ascii_case(text)) {
                Ok(())
            } else {
                let names: Vec<&str> = variants.iter().map(|v| v.name).collect();
                Err(if secret {
                    format!("invalid choice; expected one of: {}", names.join(", "))
                } else {
                    format!(
                        "invalid choice `{text}`; expected one of: {}",
                        names.join(", ")
                    )
                })
            }
        }
        _ => Ok(()),
    }
}

fn read_prompt_or_cancel(
    prompter: &mut dyn Prompter,
    request: &PromptRequest<'_>,
) -> Result<PromptLine, Error> {
    match prompter.prompt(request) {
        Ok(Some(raw)) => Ok(PromptLine {
            raw,
            secret: request.is_secret(),
        }),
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

fn entry_at<'a>(tree: &'a Table, path: &[String]) -> Option<&'a Entry> {
    let (last, around) = path.split_last()?;
    let mut table = tree;
    for seg in around {
        match &table.get(seg)?.node {
            Node::Table(next) => table = next,
            _ => return None,
        }
    }
    table.get(last)
}

fn node_is_redacted_placeholder(node: &Node, redacted: &str) -> bool {
    match node {
        Node::Scalar(Scalar::String(s)) | Node::Typed { value: s, .. } => s == redacted,
        Node::Scalar(Scalar::OsString(s)) => s.to_str() == Some(redacted),
        Node::List(items) => items
            .iter()
            .any(|e| node_is_redacted_placeholder(&e.node, redacted)),
        Node::Table(map) => map
            .values()
            .any(|e| node_is_redacted_placeholder(&e.node, redacted)),
        _ => false,
    }
}

fn entry_is_redacted_placeholder(
    tree: &Table,
    path: &[String],
    field: &FieldSpec,
    redacted: &str,
) -> bool {
    if !(field.secret || field.type_spec.contains_secret()) {
        return false;
    }
    entry_at(tree, path).is_some_and(|e| node_is_redacted_placeholder(&e.node, redacted))
}

fn remove_at(tree: &mut Table, path: &[String]) {
    let Some((last, around)) = path.split_last() else {
        return;
    };
    let mut table = tree;
    for seg in around {
        match table.get_mut(seg).map(|e| &mut e.node) {
            Some(Node::Table(next)) => table = next,
            _ => return,
        }
    }
    table.remove(last);
}

fn path_present(tree: &Table, path: &[String]) -> bool {
    entry_at(tree, path).is_some()
}
