//! Config file format registry, pluggable [`ConfigFormat`] trait, inline
//! structured value parsing, and opt-in config file auto-discovery.
//!
//! # Supported formats
//!
//! - **TOML** (`.toml`, feature `toml`, enabled by default) — exact key/value
//!   line spans (`file.toml:line`).
//! - **JSON** (`.json`, feature `json`, enabled by default) — built-in
//!   zero-dependency RFC 8259 parser with exact line spans; `null` unsets an
//!   inherited key from lower layers.
//! - **YAML** (`.yaml` / `.yml`, feature `yaml`, opt-in) — YAML 1.2 with
//!   anchors/aliases and `null` unsetting.
//! - **Custom formats** — implement [`ConfigFormat`] and register it on a
//!   [`FormatRegistry`] or [`crate::ParseOptions::with_format`].
//!
//! # Auto-discovery
//!
//! Opt in via `#[clic(discover(system, user, walk_up, local))]`. Missing files
//! are skipped silently; if two enabled formats share the same stem in the same
//! directory (for example `app.toml` and `app.json`), discovery fails
//! explicitly rather than guessing.
//!
//! # Custom format example
//!
//! ```rust
//! use std::rc::Rc;
//! use clic::tree::{Entry, Node, Origin, Scalar, Table};
//! use clic::{ConfigFormat, Error, FormatRegistry};
//!
//! struct KvFormat;
//!
//! impl ConfigFormat for KvFormat {
//!     fn extensions(&self) -> &[&str] {
//!         &["kv"]
//!     }
//!
//!     fn parse(&self, origin: &Rc<Origin>, text: &str) -> Result<Table, Error> {
//!         let mut table = Table::new();
//!         for line in text.lines().filter(|l| !l.trim().is_empty()) {
//!             if let Some((k, v)) = line.split_once('=') {
//!                 table.insert(
//!                     k.trim().to_owned(),
//!                     Entry::new(Node::Scalar(Scalar::String(v.trim().to_owned())), Rc::clone(origin), None),
//!                 );
//!             }
//!         }
//!         Ok(table)
//!     }
//! }
//!
//! let mut registry = FormatRegistry::defaults();
//! registry.register(Box::new(KvFormat));
//! assert!(registry.for_extension("kv").is_some());
//! ```

#[cfg(feature = "json")]
pub mod json;
#[cfg(feature = "toml")]
pub mod toml;
#[cfg(feature = "yaml")]
pub mod yaml;

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{self, Path, PathBuf};
use std::rc::Rc;

use crate::error::{Error, ErrorKind, Issue};
use crate::schema::CommandSpec;
use crate::tree::{Node, Origin, Table, validate_no_table_in_list, validate_node_no_table_in_list};

/// A pluggable parser (and optional serializer) for a configuration file format
/// (such as TOML, JSON, YAML, or a user-defined format).
pub trait ConfigFormat: Send + Sync {
    /// Lowercase file extensions handled by this format without leading dots
    /// (such as `&["toml"]` or `&["yaml", "yml"]`).
    fn extensions(&self) -> &[&str];

    /// Parses `text` (whose origin is `origin`) into a format-agnostic
    /// [`Table`].
    fn parse(&self, origin: &Rc<Origin>, text: &str) -> Result<Table, Error>;

    /// Optionally serializes a format-agnostic [`Table`] back into text for
    /// `--print-config <ext>` and `--print-default-config <ext>`.
    ///
    /// Returns `None` by default so read-only formats only need to implement
    /// [`ConfigFormat::extensions`] and [`ConfigFormat::parse`].
    fn serialize(&self, _table: &Table) -> Option<Result<String, Error>> {
        None
    }
}

/// Collection of enabled [`ConfigFormat`] parsers used to load files by
/// extension and to search directories during auto-discovery.
#[derive(Default)]
pub struct FormatRegistry {
    formats: Vec<Box<dyn ConfigFormat>>,
}

impl FormatRegistry {
    /// Creates an empty registry with no formats registered.
    pub fn empty() -> Self {
        Self::default()
    }

    /// Creates a registry populated with all formats enabled via Cargo features.
    pub fn defaults() -> Self {
        #[allow(unused_mut)]
        let mut registry = Self::empty();
        #[cfg(feature = "toml")]
        registry.register(Box::new(toml::TomlFormat));
        #[cfg(feature = "json")]
        registry.register(Box::new(json::JsonFormat));
        #[cfg(feature = "yaml")]
        registry.register(Box::new(yaml::YamlFormat));
        registry
    }

    /// Registers an additional (or overriding) [`ConfigFormat`]. Later
    /// registrations take precedence if extensions overlap.
    pub fn register(&mut self, format: Box<dyn ConfigFormat>) {
        self.formats.push(format);
    }

    /// All registered file extensions in registration order (case-insensitively deduplicated).
    pub fn extensions(&self) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        for format in &self.formats {
            for ext in format.extensions() {
                if !out.iter().any(|seen| seen.eq_ignore_ascii_case(ext)) {
                    out.push(*ext);
                }
            }
        }
        out
    }

    /// Finds the parser registered for `extension` (ASCII case-insensitive).
    pub fn for_extension(&self, extension: &str) -> Option<&dyn ConfigFormat> {
        self.formats
            .iter()
            .rev()
            .find(|format| {
                format
                    .extensions()
                    .iter()
                    .any(|ext| ext.eq_ignore_ascii_case(extension))
            })
            .map(Box::as_ref)
    }

    /// Reads, parses, and validates a config file at `path`.
    pub fn parse_file(&self, path: &Path) -> Result<Table, Error> {
        let io_err = |error: std::io::Error| {
            Error::from_issue(
                Issue::new(ErrorKind::Io, error.to_string().trim_end())
                    .with_origin(path.display().to_string()),
            )
            .with_source(error)
        };
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default();
        let Some(format) = self.for_extension(ext) else {
            let supported = self.extensions().join(", ");
            let message = if supported.is_empty() {
                format!("unsupported config extension `{ext}` (no formats enabled)")
            } else {
                format!("unsupported config extension `{ext}` (expected one of: {supported})")
            };
            return Err(Error::from_issue(
                Issue::new(ErrorKind::Usage, message).with_origin(path.display().to_string()),
            ));
        };
        let text = fs::read_to_string(path).map_err(&io_err)?;
        let whole = path::absolute(path).map_err(&io_err)?;
        let folder = whole.parent().unwrap_or(&whole).to_path_buf();
        let origin = Origin::file(path.display().to_string(), folder, text);
        let text = origin.text().unwrap_or_default();
        let table = format.parse(&origin, text)?;
        validate_no_table_in_list(&table)?;
        Ok(table)
    }
}

/// Parses an inline CLI or environment value that may be written as structured
/// syntax (`{...}`, `[...]`, `"..."`, `'...'`). Falls back to [`Node::Typed`]
/// (retaining any syntax error for table/list/enum targets) when parsing fails.
#[doc(hidden)]
pub fn parse_inline_value(value: &str, origin: &Rc<Origin>) -> Result<Node, Error> {
    let node = {
        #[cfg(feature = "toml")]
        {
            toml::parse_inline_value(value, origin)?
        }
        #[cfg(all(not(feature = "toml"), feature = "json"))]
        {
            json::parse_inline_value(value, origin)?
        }
        #[cfg(all(not(feature = "toml"), not(feature = "json")))]
        {
            Node::typed(value)
        }
    };
    validate_node_no_table_in_list(&node, origin)?;
    Ok(node)
}

/// Pure, testable config file auto-discovery following the precedence order
/// documented in [`crate::run`].
///
/// Missing files are skipped; if multiple registered extensions exist for the
/// same stem in one directory, returns an error rather than guessing.
#[doc(hidden)]
pub fn discover_files_in(
    spec: &CommandSpec,
    registry: &FormatRegistry,
    cwd: &Path,
    env_lookup: impl Fn(&str) -> Option<OsString>,
    system_root: &Path,
) -> Result<Vec<PathBuf>, Error> {
    let discover = spec.discover;
    if !discover.any() {
        return Ok(Vec::new());
    }
    let extensions = registry.extensions();
    if extensions.is_empty() {
        return Ok(Vec::new());
    }

    let mut found = Vec::new();
    let mut seen = BTreeSet::new();
    let mut push_unique = |path: PathBuf| {
        let key = path::absolute(&path).unwrap_or_else(|_| path.clone());
        if seen.insert(key) {
            found.push(path);
        }
    };

    // 1. System: `<system_root>/<name>/config.<ext>`
    if discover.system
        && let Some(path) = find_single(&system_root.join(spec.name), "config", &extensions)?
    {
        push_unique(path);
    }

    // 2. User (XDG):
    //    `$XDG_CONFIG_HOME/<name>/config.<ext>` (must be absolute per XDG spec)
    //    or `$HOME/.config/<name>/config.<ext>`.
    if discover.user {
        let user_dir = env_lookup("XDG_CONFIG_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| {
                env_lookup("HOME")
                    .filter(|v| !v.is_empty())
                    .map(|home| PathBuf::from(home).join(".config"))
            });
        if let Some(dir) = user_dir
            && let Some(path) = find_single(&dir.join(spec.name), "config", &extensions)?
        {
            push_unique(path);
        }
    }

    let stem = spec.config_stem();

    // 3. Walk-up: ancestor directories from top down to cwd's parent (or cwd if `local` is off),
    //    stopping at filesystem (`st_dev`) or owner-UID (`st_uid`) boundaries.
    if discover.walk_up {
        let abs_cwd = path::absolute(cwd).unwrap_or_else(|_| cwd.to_path_buf());
        for dir in walk_up_ancestors(&abs_cwd, |p| {
            fs::metadata(p).ok().map(|m| (m.dev(), m.uid()))
        }) {
            if dir == abs_cwd && discover.local {
                continue;
            }
            if let Some(path) = find_single(dir, stem, &extensions)? {
                push_unique(path);
            }
        }
    }

    // 4. Local: `<cwd>/<config_stem>.<ext>`
    if discover.local
        && let Some(path) = find_single(cwd, stem, &extensions)?
    {
        push_unique(path);
    }

    Ok(found)
}

/// Checks `dir/<stem>.<ext>` across all `extensions`, returning `Ok(None)` if
/// absent, `Ok(Some(path))` if uniquely present, or `Err` if multiple formats
/// exist simultaneously in `dir`.
fn find_single(dir: &Path, stem: &str, extensions: &[&str]) -> Result<Option<PathBuf>, Error> {
    let mut matches = Vec::new();
    for ext in extensions {
        let candidate = dir.join(format!("{stem}.{ext}"));
        if candidate.is_file() {
            matches.push(candidate);
        }
    }
    match matches.len() {
        0 => Ok(None),
        1 => Ok(matches.into_iter().next()),
        _ => {
            let names: Vec<String> = matches
                .iter()
                .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
                .collect();
            Err(Error::from_issue(Issue::new(
                ErrorKind::Usage,
                format!(
                    "multiple config files found in `{}`: {}; keep only one or pass `--config` explicitly",
                    dir.display(),
                    names.join(", ")
                ),
            )))
        }
    }
}

/// Returns ancestor directories of `abs_cwd` ordered top-down (outermost to
/// `abs_cwd`), stopping as soon as an ancestor lives on a different filesystem
/// (`st_dev`) or is owned by a different user (`st_uid`) than `abs_cwd`.
fn walk_up_ancestors(
    abs_cwd: &Path,
    mut dir_identity: impl FnMut(&Path) -> Option<(u64, u32)>,
) -> Vec<&Path> {
    let Some(base) = dir_identity(abs_cwd) else {
        return Vec::new();
    };
    let mut ancestors = Vec::new();
    for dir in abs_cwd.ancestors() {
        if dir != abs_cwd && dir_identity(dir) != Some(base) {
            break;
        }
        ancestors.push(dir);
    }
    ancestors.reverse();
    ancestors
}

#[cfg(test)]
mod tests {
    use super::walk_up_ancestors;
    use std::path::Path;

    #[test]
    fn walk_up_stops_at_dev_uid_and_missing_boundaries() {
        let cwd = Path::new("/home/alice/work/repo/sub");

        // Stops at UID change (`/home` owned by root).
        let uid_bounded = walk_up_ancestors(cwd, |p| match p.to_str()? {
            "/home/alice/work/repo/sub"
            | "/home/alice/work/repo"
            | "/home/alice/work"
            | "/home/alice" => Some((1, 1000)),
            "/home" | "/" => Some((1, 0)),
            _ => None,
        });
        assert_eq!(
            uid_bounded,
            vec![
                Path::new("/home/alice"),
                Path::new("/home/alice/work"),
                Path::new("/home/alice/work/repo"),
                Path::new("/home/alice/work/repo/sub"),
            ]
        );

        // Stops at filesystem device boundary (`/home/alice/work` on another mount).
        let dev_bounded = walk_up_ancestors(cwd, |p| match p.to_str()? {
            "/home/alice/work/repo/sub" | "/home/alice/work/repo" => Some((2, 1000)),
            _ => Some((1, 1000)),
        });
        assert_eq!(
            dev_bounded,
            vec![
                Path::new("/home/alice/work/repo"),
                Path::new("/home/alice/work/repo/sub"),
            ]
        );

        // Missing cwd yields no ancestors.
        assert!(walk_up_ancestors(cwd, |_| None).is_empty());
    }
}
