#![doc = include_str!("../README.md")]

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;

/// The status of a command that could not do what it was asked, which is
/// the one `timeout` and `env` have for that.
pub const FAILED: u8 = 125;

/// The status of a command whose program ended by itself with this code.
pub fn exited(code: i32) -> u8 {
    u8::try_from(code).unwrap_or(u8::MAX)
}

/// The status of a command whose program was ended by this signal, as a
/// shell says it.
pub fn signaled(signal: i32) -> u8 {
    /// What a shell adds to the number of the signal.
    const SIGNALED: i32 = 128;
    exited(SIGNALED.saturating_add(signal))
}

/// The file that a command was started on: the one argument that follows
/// `verb`, as in `relay serve relay.toml`. `arguments` are those of the
/// command, without its own name.
///
/// Anything else is an error, which says how the command is used.
pub fn file(
    name: &str,
    verb: &str,
    arguments: impl IntoIterator<Item = OsString>,
) -> Result<PathBuf, String> {
    let arguments: Vec<OsString> = arguments.into_iter().collect();
    match arguments.as_slice() {
        [asked, file] if asked == verb => Ok(file.into()),
        _ => Err(format!("usage: {name} {verb} <file>")),
    }
}

/// Reads the description that a TOML file holds.
///
/// An error starts with the name of the file, then says what is wrong: the
/// file cannot be read, or one of its lines is not what the description
/// takes, and that line is shown.
pub fn read<T: DeserializeOwned>(file: &Path) -> Result<T, String> {
    let wrong = |why: &dyn ToString| format!("{}: {}", file.display(), why.to_string().trim_end());
    let text = fs::read_to_string(file).map_err(|error| wrong(&error))?;
    toml::from_str(&text).map_err(|error| wrong(&error))
}
