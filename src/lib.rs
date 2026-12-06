#![doc = include_str!("../README.md")]

pub mod cli;
pub mod env;
pub mod error;
pub mod format;
pub mod packs;
pub mod schema;
pub mod tree;
pub mod value;

use std::collections::BTreeMap;
use std::path::PathBuf;

pub use crate::error::{Error, ErrorKind, Issue, Warning, exit, suggest};
pub use crate::format::{ConfigFormat, FormatRegistry};
pub use crate::packs::{Color, Format, LogLevel, Verbosity};
pub use crate::value::{Path, Secret, Value, Written};

/// Result of parsing a command's configuration: the typed value, loaded config
/// files (in load order), and any non-fatal warnings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parsed<T> {
    pub value: T,
    pub files: Vec<PathBuf>,
    pub warnings: Vec<Warning>,
}

/// Pure parsing outcome returned by non-exiting entrypoints (`parse_from`,
/// `parse_with`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome<T> {
    /// Parsing succeeded and the application should run with this value.
    Run(Parsed<T>),
    /// A built-in meta-action (`--help`, `--version`, `--print-config`,
    /// `--print-default-config`, `--completions`) produced output and should
    /// exit with `code`.
    Exit { stdout: String, code: u8 },
}

/// Orders entries from a `BTreeMap` according to an optional list of names.
/// Entries not named in `order` are omitted.
///
/// Without `order`, maps of zero or one entry succeed and maps with multiple
/// entries return [`ErrorKind::Order`].
pub fn ordered<T>(
    mut named: BTreeMap<String, T>,
    order: Option<Vec<String>>,
) -> Result<Vec<T>, Error> {
    let Some(order) = order else {
        if named.len() > 1 {
            let names: Vec<&str> = named.keys().map(String::as_str).collect();
            let names = names.join("`, `");
            return Err(Error::new(
                ErrorKind::Order,
                format!("`{names}` are several, and nothing says their order"),
            ));
        }
        return Ok(named.into_values().collect());
    };
    let mut things = Vec::with_capacity(order.len());
    for (place, name) in order.iter().enumerate() {
        match named.remove(name) {
            Some(thing) => things.push(thing),
            None if order[..place].contains(name) => {
                return Err(Error::new(
                    ErrorKind::Order,
                    format!("`{name}` is in the order twice"),
                ));
            }
            None => {
                return Err(Error::new(
                    ErrorKind::Order,
                    format!("`{name}` is in the order, and nothing has that name"),
                ));
            }
        }
    }
    Ok(things)
}
