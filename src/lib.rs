#![doc = include_str!("../README.md")]

#[cfg(feature = "chain")]
mod chain;
mod placed;
#[cfg(feature = "chain")]
mod reader;

use std::collections::BTreeMap;
#[cfg(feature = "chain")]
use std::ffi::OsStr;
use std::ffi::OsString;
#[cfg(feature = "chain")]
use std::fs;
use std::io;
use std::path::{self, Path, PathBuf};

#[cfg(feature = "chain")]
use serde::de::DeserializeOwned;

pub use crate::placed::{path, written};

/// Reads the description that a chain of arguments gives.
///
/// Each argument is a TOML file or an operation, and they are applied in
/// order:
///
/// - a file is laid over what came before it: a table is merged with the
///   table of the same key, and anything else takes the place of what was
///   there;
/// - `path=value` puts a value at a path, whose keys are joined by dots;
/// - `+path=value` does the same where nothing may be yet, and
///   `~path=value` where something must be already;
/// - `-path` removes what is at a path, where something must be.
///
/// An argument is an operation when what stands before its first `=`, or
/// after its `-`, is a path of keys, and it is a file otherwise: a file
/// whose name looks like an operation is given as `./name`.
///
/// The description is read once, from what the whole chain leaves. An
/// error says what is wrong after the file or the argument that wrote it,
/// with the line of a file.
#[cfg(feature = "chain")]
pub fn described<T: DeserializeOwned>(
    arguments: impl IntoIterator<Item = impl AsRef<OsStr>>,
) -> Result<T, String> {
    reader::read(chain::tree(arguments)?).map_err(reader::Wrong::said)
}

/// The chain of a command that has one verb: the arguments that follow
/// `verb`, as in `greet say base.toml word=hello`. `arguments` are those of
/// the command, without its own name.
///
/// Anything else is an error, which says how the command is used.
pub fn chain(
    name: &str,
    verb: &str,
    arguments: impl IntoIterator<Item = OsString>,
) -> Result<Vec<OsString>, String> {
    let mut arguments = arguments.into_iter();
    match arguments.next() {
        Some(asked) if asked == verb => Ok(arguments.collect()),
        _ => Err(format!("usage: {name} {verb} [<file> | <operation>]...")),
    }
}

/// The files of a chain, in its order: the arguments that are not
/// operations. A command that goes on after it has read its description
/// finds there what to watch for a change.
#[cfg(feature = "chain")]
pub fn files(arguments: impl IntoIterator<Item = impl AsRef<OsStr>>) -> Vec<PathBuf> {
    let files = arguments
        .into_iter()
        .filter(|one| chain::is_file(one.as_ref()));
    files.map(|file| file.as_ref().into()).collect()
}

/// The things of a table in the order that a list of their names gives, for
/// a description whose order matters: a table has none. A thing that the
/// list does not name is left out.
///
/// Without a list, a table of one thing gives it, and a table of several is
/// an error: their order has to be said.
pub fn ordered<T>(
    mut named: BTreeMap<String, T>,
    order: Option<Vec<String>>,
) -> Result<Vec<T>, String> {
    let Some(order) = order else {
        if named.len() > 1 {
            let names: Vec<&str> = named.keys().map(String::as_str).collect();
            let names = names.join("`, `");
            return Err(format!(
                "`{names}` are several, and nothing says their order"
            ));
        }
        return Ok(named.into_values().collect());
    };
    let mut things = Vec::with_capacity(order.len());
    for (place, name) in order.iter().enumerate() {
        match named.remove(name) {
            Some(thing) => things.push(thing),
            None if order[..place].contains(name) => {
                return Err(format!("`{name}` is in the order twice"));
            }
            None => {
                return Err(format!(
                    "`{name}` is in the order, and nothing has that name"
                ));
            }
        }
    }
    Ok(things)
}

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
/// `verb`, as in `greet say greeting.toml`. `arguments` are those of the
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

/// The folder that holds a file, from the root. A path that a description
/// gives without a root starts there, so that a file can be moved with
/// what it names.
pub fn folder(file: &Path) -> io::Result<PathBuf> {
    let file = path::absolute(file)?;
    Ok(file.parent().unwrap_or(&file).into())
}

/// Reads the description that a TOML file holds.
///
/// An error starts with the name of the file, then says what is wrong: the
/// file cannot be read, or one of its lines is not what the description
/// takes, and that line is shown.
#[cfg(feature = "chain")]
pub fn read<T: DeserializeOwned>(file: &Path) -> Result<T, String> {
    let wrong = |why: &dyn ToString| format!("{}: {}", file.display(), why.to_string().trim_end());
    let text = fs::read_to_string(file).map_err(|error| wrong(&error))?;
    toml::from_str(&text).map_err(|error| wrong(&error))
}
