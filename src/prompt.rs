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
/// answers from `stdin`, gated strictly on `std::io::IsTerminal`.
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

fn wipe_vec(buf: &mut Vec<u8>) {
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

fn wipe_string(s: &mut String) {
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
        use std::io::{self, Write};
        use std::mem::{self, MaybeUninit};
        use std::ptr;
        use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
        use std::sync::{Mutex, MutexGuard};

        use super::trim_line_end_in_place;
        use crate::prompt::wipe_vec;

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
        static GOT_SIGINT: AtomicBool = AtomicBool::new(false);
        static GOT_SIGTSTP: AtomicBool = AtomicBool::new(false);
        static HAS_SAVED_TERMIOS: AtomicBool = AtomicBool::new(false);
        static HAS_OLD_SIGTERM: AtomicBool = AtomicBool::new(false);
        static HAS_OLD_SIGHUP: AtomicBool = AtomicBool::new(false);
        static SIGINT_WAKE_FD: AtomicI32 = AtomicI32::new(-1);
        static SAVED_TERMIOS: SyncCell<MaybeUninit<Termios>> =
            SyncCell(UnsafeCell::new(MaybeUninit::uninit()));
        static OLD_SIGTERM: SyncCell<MaybeUninit<SigAction>> =
            SyncCell(UnsafeCell::new(MaybeUninit::uninit()));
        static OLD_SIGHUP: SyncCell<MaybeUninit<SigAction>> =
            SyncCell(UnsafeCell::new(MaybeUninit::uninit()));

        fn restore_saved_termios_signal_safe() {
            if HAS_SAVED_TERMIOS.load(Ordering::Acquire) {
                // SAFETY: `SAVED_TERMIOS` was initialized before
                // `HAS_SAVED_TERMIOS` became `true` with `Release` ordering and
                // remains immutable until after signal handlers are restored.
                // `tcsetattr` is POSIX async-signal-safe.
                unsafe {
                    let ptr = (*SAVED_TERMIOS.0.get()).as_ptr();
                    let _ = tcsetattr(STDIN_FILENO, TCSANOW, ptr);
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
        }

        extern "C" fn handle_sigtstp(_sig: c_int) {
            restore_saved_termios_signal_safe();
            GOT_SIGTSTP.store(true, Ordering::SeqCst);
            let dfl = make_sigaction(SIG_DFL);
            // SAFETY: `sigaction` and `raise` are POSIX async-signal-safe.
            // Because `SIGTSTP` is masked while this handler executes,
            // `raise(SIGTSTP)` leaves it pending and suspends the process with
            // default disposition as soon as the handler returns.
            unsafe {
                let _ = sigaction(SIGTSTP, &dfl, ptr::null_mut());
                let _ = raise(SIGTSTP);
            }
        }

        extern "C" fn handle_sigcont(_sig: c_int) {
            let wake_fd = SIGINT_WAKE_FD.load(Ordering::Acquire);
            if wake_fd >= 0 {
                // Wake `poll` on the prompting thread immediately after resume
                // so `ECHO` is re-disabled even in multi-threaded processes.
                let byte = WAKE_SIGCONT;
                unsafe {
                    let _ = write(wake_fd, (&byte as *const u8).cast::<c_void>(), 1);
                }
            }
        }

        extern "C" fn handle_fatal_sig(sig: c_int) {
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
            old_sigint: Option<SigAction>,
            old_sigtstp: Option<SigAction>,
            old_sigcont: Option<SigAction>,
            old_sigterm: Option<SigAction>,
            old_sighup: Option<SigAction>,
            orig_termios: Option<Termios>,
            wake_pipe: Option<(c_int, c_int)>,
        }

        impl<'a> PromptGuard<'a> {
            fn enter(secret: bool) -> io::Result<Self> {
                let lock = PROMPT_LOCK
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                GOT_SIGINT.store(false, Ordering::SeqCst);
                GOT_SIGTSTP.store(false, Ordering::SeqCst);
                HAS_SAVED_TERMIOS.store(false, Ordering::SeqCst);
                HAS_OLD_SIGTERM.store(false, Ordering::SeqCst);
                HAS_OLD_SIGHUP.store(false, Ordering::SeqCst);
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
                    let rc = unsafe { tcsetattr(STDIN_FILENO, TCSANOW, &no_echo) };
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
                        let _ = tcsetattr(STDIN_FILENO, TCSANOW, orig);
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
                HAS_OLD_SIGTERM.store(false, Ordering::Release);
                HAS_OLD_SIGHUP.store(false, Ordering::Release);
                GOT_SIGTSTP.store(false, Ordering::Release);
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
                let n = unsafe { read(STDIN_FILENO, (&mut byte as *mut u8).cast::<c_void>(), 1) };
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
        use crate::prompt::wipe_string;
        use std::io::{self, Write};
        struct SttyGuard {
            saved_state: Option<String>,
        }
        impl Drop for SttyGuard {
            fn drop(&mut self) {
                let restore_arg = self.saved_state.as_deref().unwrap_or("echo");
                let _ = std::process::Command::new("stty")
                    .arg(restore_arg)
                    .stdin(std::process::Stdio::inherit())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status();
            }
        }

        let _guard = if secret {
            let saved_state = std::process::Command::new("stty")
                .arg("-g")
                .stdin(std::process::Stdio::inherit())
                .stderr(std::process::Stdio::null())
                .output()
                .ok()
                .filter(|out| out.status.success())
                .and_then(|out| String::from_utf8(out.stdout).ok())
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty());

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
            Some(SttyGuard { saved_state })
        } else {
            None
        };

        let mut stderr = io::stderr().lock();
        stderr.write_all(prompt.as_bytes())?;
        stderr.flush()?;
        drop(stderr);

        let mut line = String::with_capacity(if secret { 256 } else { 64 });
        let bytes = match io::stdin().read_line(&mut line) {
            Ok(n) => n,
            Err(err) => {
                if secret {
                    wipe_string(&mut line);
                }
                return Err(err);
            }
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
    // required field that cannot be prompted interactively.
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
    printing_config: bool,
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
    printing_config: bool,
) -> bool {
    let mut path = Vec::new();
    if fields_have_pending_prompt(
        spec.fields,
        tree,
        forced,
        global_active,
        printing_config,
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
    printing_config: bool,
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

fn prompt_fields(
    fields: &[FieldSpec],
    tree: &mut Table,
    forced: bool,
    global_active: bool,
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
        TypeSpec::Bool => prompt_bool(&path, &label, field, secret, session),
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
    secret: bool,
    session: &mut PromptSession<'_>,
) -> Result<Option<Node>, Error> {
    let default_true = field
        .default_value
        .and_then(|eval| eval())
        .map_or(field.default_display == Some("true"), |node| {
            matches!(node, Node::Scalar(Scalar::Bool(true)))
        });
    let hint = if secret {
        "[y/n]"
    } else if default_true {
        "[Y/n]"
    } else {
        "[y/N]"
    };
    let prompt = format!("{label} {hint}: ");
    let default_str = if secret {
        None
    } else if default_true {
        Some("true")
    } else {
        Some("false")
    };
    let request = PromptRequest {
        prompt: &prompt,
        path,
        label,
        kind: PromptKind::Bool,
        choices: &[],
        default: default_str,
        required: field.required,
        secret,
    };
    loop {
        let raw = read_prompt_or_cancel(session.prompter, &request)?;
        let trimmed = raw.as_str().trim();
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
    let choice_names: Vec<&str> = variants.iter().map(|v| v.name).collect();
    let default_shown = crate::render::resolve_default_help_text(field, session.redacted);
    let def = default_shown
        .as_deref()
        .map(|shown| {
            if secret {
                " [default set]".to_owned()
            } else {
                format!(" [default: {shown}]")
            }
        })
        .unwrap_or_default();
    let prompt = format!("{label} ({}){def}: ", choices.join(", "));
    let request = PromptRequest {
        prompt: &prompt,
        path,
        label,
        kind: PromptKind::Choice,
        choices: &choice_names,
        default: if secret {
            None
        } else {
            default_shown.as_deref()
        },
        required: field.required,
        secret,
    };
    loop {
        let raw = read_prompt_or_cancel(session.prompter, &request)?;
        let trimmed = raw.as_str().trim();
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
        let mut entry = Entry::new(node, Origin::prompt(session.cwd.to_path_buf()), None);
        if let Some(validator) = field.validator
            && let Err(msg) = validator(&entry)
        {
            if secret {
                wipe_secret_node(&mut entry.node);
            }
            session.prompter.report_error(&msg);
            continue;
        }
        if let Err(msg) = (session.validate_field)(path, &entry) {
            if secret {
                wipe_secret_node(&mut entry.node);
            }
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
    let default_shown = crate::render::resolve_default_help_text(field, session.redacted);
    let hint = match default_shown.as_deref() {
        Some(_) if secret => " (comma-separated) [default set]".to_owned(),
        Some(shown) => format!(" (comma-separated) [default: {shown}]"),
        None if !field.required => " (comma-separated, optional)".to_owned(),
        None => " (comma-separated)".to_owned(),
    };
    let choice_names: Vec<&str> = match elem_ty.unwrap_wrappers() {
        TypeSpec::Enum(variants) => variants.iter().map(|v| v.name).collect(),
        _ => Vec::new(),
    };
    let prompt = format!("{label}{hint}: ");
    let request = PromptRequest {
        prompt: &prompt,
        path,
        label,
        kind: PromptKind::List,
        choices: &choice_names,
        default: if secret {
            None
        } else {
            default_shown.as_deref()
        },
        required: field.required || field.constraints.contains(&Constraint::NonEmpty),
        secret,
    };
    loop {
        let raw = read_prompt_or_cancel(session.prompter, &request)?;
        let trimmed = raw.as_str().trim();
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
        let mut list_entry = Entry::new(node, origin, None);
        if let Some(validator) = field.validator {
            if let Err(msg) = validator(&list_entry) {
                if secret {
                    wipe_secret_node(&mut list_entry.node);
                }
                session.prompter.report_error(&msg);
                continue;
            }
            if let Err(msg) = (session.validate_field)(path, &list_entry) {
                if secret {
                    wipe_secret_node(&mut list_entry.node);
                }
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
            if secret {
                wipe_secret_node(&mut list_entry.node);
            }
            session.prompter.report_error(&msg);
            continue;
        }
        if let Err(msg) = (session.validate_field)(path, &list_entry) {
            if secret {
                wipe_secret_node(&mut list_entry.node);
            }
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
    let default_shown = crate::render::resolve_default_help_text(field, session.redacted);
    let suffix = match default_shown.as_deref() {
        Some(_) if secret => " [default set]".to_owned(),
        Some(shown) => format!(" [default: {shown}]"),
        None if !field.required => " (optional)".to_owned(),
        None => String::new(),
    };
    let prompt = format!("{label}{suffix}: ");
    let request = PromptRequest {
        prompt: &prompt,
        path,
        label,
        kind: if secret {
            PromptKind::Secret
        } else {
            PromptKind::Text
        },
        choices: &[],
        default: if secret {
            None
        } else {
            default_shown.as_deref()
        },
        required: field.required,
        secret,
    };
    loop {
        let raw = read_prompt_or_cancel(session.prompter, &request)?;
        let trimmed = if secret {
            raw.as_str()
        } else {
            raw.as_str().trim()
        };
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
        let mut entry = Entry::new(node, Origin::prompt(session.cwd.to_path_buf()), None);
        if let Some(validator) = field.validator {
            if let Err(msg) = validator(&entry) {
                if secret {
                    wipe_secret_node(&mut entry.node);
                }
                session.prompter.report_error(&msg);
                continue;
            }
            if let Err(msg) = (session.validate_field)(path, &entry) {
                if secret {
                    wipe_secret_node(&mut entry.node);
                }
                session.prompter.report_error(&msg);
                continue;
            }
            return Ok(Some(entry.node));
        }
        if let Err(msg) = validate_scalar_text(trimmed, ty, field.constraints, secret) {
            if secret {
                wipe_secret_node(&mut entry.node);
            }
            session.prompter.report_error(&msg);
            continue;
        }
        if let Err(msg) = (session.validate_field)(path, &entry) {
            if secret {
                wipe_secret_node(&mut entry.node);
            }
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
