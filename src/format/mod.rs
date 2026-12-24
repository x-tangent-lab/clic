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
use std::env;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::MetadataExt;
use std::path::{self, Path, PathBuf};
use std::rc::Rc;

use crate::error::{Error, ErrorKind, Issue};
use crate::prompt::wipe_string;
use crate::schema::{CommandSpec, TypeSpec};
use crate::tree::{
    Entry, Node, Origin, Scalar, Table, validate_no_table_in_list, validate_node_no_table_in_list,
};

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
    default_format: Option<String>,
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

    /// Sets the fallback format extension used when loading stdin (`-c -`) or
    /// extensionless config files (such as `/dev/fd/N` or `.myapprc`).
    pub fn set_default_format(&mut self, extension: impl Into<String>) {
        self.default_format = Some(extension.into());
    }

    /// Explicit default format extension if set, otherwise the first
    /// registered format extension.
    pub fn default_format_name(&self) -> Option<&str> {
        self.default_format.as_deref().or_else(|| {
            self.formats
                .first()
                .and_then(|f| f.extensions().first().copied())
        })
    }

    /// Finds the default [`ConfigFormat`] used for stdin and extensionless files.
    pub fn default_format(&self) -> Option<&dyn ConfigFormat> {
        match self.default_format.as_deref() {
            Some(ext) => self.for_extension(ext),
            None => self.formats.first().map(Box::as_ref),
        }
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

    fn resolve_format(
        &self,
        explicit_format: Option<&str>,
        path_extension: Option<&str>,
        origin_name: &str,
    ) -> Result<&dyn ConfigFormat, Error> {
        let unsupported = |label: &str, ext: &str| {
            let supported = self.extensions().join(", ");
            let message = if supported.is_empty() {
                format!("unsupported {label} `{ext}` (no formats enabled)")
            } else {
                format!("unsupported {label} `{ext}` (expected one of: {supported})")
            };
            Err(Error::from_issue(
                Issue::new(ErrorKind::Usage, message).with_origin(origin_name.to_owned()),
            ))
        };

        if let Some(ext) = explicit_format {
            return match self.for_extension(ext) {
                Some(fmt) => Ok(fmt),
                None => unsupported("config format", ext),
            };
        }
        if let Some(ext) = path_extension
            && !ext.is_empty()
        {
            return match self.for_extension(ext) {
                Some(fmt) => Ok(fmt),
                None => unsupported("config extension", ext),
            };
        }
        if let Some(def_ext) = self.default_format.as_deref() {
            return match self.for_extension(def_ext) {
                Some(fmt) => Ok(fmt),
                None => unsupported("default config format", def_ext),
            };
        }
        self.formats.first().map(Box::as_ref).ok_or_else(|| {
            Error::from_issue(
                Issue::new(
                    ErrorKind::Usage,
                    "cannot parse extensionless config: no config formats enabled",
                )
                .with_origin(origin_name.to_owned()),
            )
        })
    }

    /// Parses in-memory config text using the format registered for `format_ext`.
    pub fn parse_str(
        &self,
        format_ext: &str,
        origin_name: &str,
        folder: PathBuf,
        text: &str,
    ) -> Result<Table, Error> {
        let format = self.resolve_format(Some(format_ext), None, origin_name)?;
        parse_with_format(format, origin_name.to_owned(), folder, text.to_owned())
    }

    /// Reads, parses, and validates a config file at `path`.
    ///
    /// Extensionless files (such as `/dev/fd/N` or `.myapprc`) fall back to
    /// [`FormatRegistry::default_format`]; unknown explicit extensions are
    /// rejected.
    pub fn parse_file(&self, path: &Path) -> Result<Table, Error> {
        let fallback_cwd = env::current_dir().unwrap_or_default();
        self.parse_file_with_options(path, None, &fallback_cwd)
    }

    pub(crate) fn parse_file_with_options(
        &self,
        path: &Path,
        explicit_format: Option<&str>,
        cwd: &Path,
    ) -> Result<Table, Error> {
        let origin_name = path.display().to_string();
        let io_err = |error: std::io::Error| {
            Error::from_issue(
                Issue::new(ErrorKind::Io, error.to_string().trim_end())
                    .with_origin(origin_name.clone()),
            )
            .with_source(error)
        };
        let path_ext = path.extension().and_then(|e| e.to_str());
        let format = self.resolve_format(explicit_format, path_ext, &origin_name)?;
        let text = fs::read_to_string(path).map_err(&io_err)?;
        let folder = if is_fd_or_non_regular(path) {
            cwd.to_path_buf()
        } else {
            let whole = path::absolute(path).map_err(&io_err)?;
            whole.parent().unwrap_or(&whole).to_path_buf()
        };
        parse_with_format(format, origin_name, folder, text)
    }

    pub(crate) fn parse_stdin(
        &self,
        explicit_format: Option<&str>,
        cwd: &Path,
        text: String,
    ) -> Result<Table, Error> {
        let format = self.resolve_format(explicit_format, None, "<stdin>")?;
        parse_with_format(format, "<stdin>".to_owned(), cwd.to_path_buf(), text)
    }

    /// Splits an optional `<fmt>:<path>` prefix (such as `toml:-`,
    /// `json:/dev/fd/63`, or `yaml:./myapprc`) whenever `<fmt>` matches a
    /// registered format, contains no `/`, and does not shadow an existing
    /// literal file on disk.
    pub(crate) fn split_format_specifier(
        &self,
        raw: &OsStr,
        cwd: &Path,
    ) -> (Option<String>, PathBuf) {
        let bytes = raw.as_bytes();
        if let Some(colon) = bytes.iter().position(|&b| b == b':')
            && colon > 0
            && colon + 1 < bytes.len()
            && let Ok(prefix) = std::str::from_utf8(&bytes[..colon])
            && !prefix.contains('/')
            && self.for_extension(prefix).is_some()
        {
            let rest = &bytes[colon + 1..];
            let literal_exists = if rest == b"-" {
                false
            } else {
                let raw_path = Path::new(raw);
                let resolved = if raw_path.is_absolute() {
                    raw_path.to_path_buf()
                } else {
                    cwd.join(raw_path)
                };
                resolved.exists()
            };
            if !literal_exists {
                return (
                    Some(prefix.to_owned()),
                    PathBuf::from(OsString::from_vec(rest.to_vec())),
                );
            }
        }
        (None, PathBuf::from(raw))
    }

    /// Splits a `:`-separated config path list (from `<PREFIX>_CONFIG`) while
    /// recognizing `<fmt>:<path>` hints such as `json:/tmp/myrc:toml:-`.
    pub(crate) fn split_config_env_list(
        &self,
        raw: &OsStr,
        cwd: &Path,
    ) -> Vec<(Option<String>, PathBuf)> {
        let parts: Vec<&[u8]> = raw
            .as_bytes()
            .split(|&b| b == b':')
            .filter(|p| !p.is_empty())
            .collect();
        let mut out = Vec::new();
        let mut i = 0;
        while i < parts.len() {
            let part = parts[i];
            if i + 1 < parts.len()
                && let Ok(prefix) = std::str::from_utf8(part)
                && !prefix.contains('/')
                && self.for_extension(prefix).is_some()
            {
                let literal_path = cwd.join(prefix);
                if !literal_path.exists() {
                    let target = PathBuf::from(OsString::from_vec(parts[i + 1].to_vec()));
                    out.push((Some(prefix.to_owned()), target));
                    i += 2;
                    continue;
                }
            }
            out.push((None, PathBuf::from(OsString::from_vec(part.to_vec()))));
            i += 1;
        }
        out
    }
}

fn is_fd_or_non_regular(path: &Path) -> bool {
    if path.starts_with("/dev/fd") || path.starts_with("/proc/self/fd") {
        return true;
    }
    match fs::metadata(path) {
        Ok(meta) => !meta.is_file(),
        Err(_) => false,
    }
}

fn parse_with_format(
    format: &dyn ConfigFormat,
    origin_name: String,
    folder: PathBuf,
    text: String,
) -> Result<Table, Error> {
    let origin = Origin::file(origin_name, folder, text);
    let text = origin.text().unwrap_or_default();
    let table = format.parse(&origin, text)?;
    validate_no_table_in_list(&table)?;
    Ok(table)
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
        #[cfg(all(not(feature = "toml"), not(feature = "json"), feature = "yaml"))]
        {
            yaml::parse_inline_value(value, origin)?
        }
        #[cfg(all(not(feature = "toml"), not(feature = "json"), not(feature = "yaml")))]
        {
            Node::typed(value)
        }
    };
    validate_node_no_table_in_list(&node, origin)?;
    Ok(node)
}

/// Reads a file-backed secret from `raw_path` (resolved relative to `cwd`),
/// strips at most one trailing newline (`\n` or `\r\n`), and parses it into a
/// [`Node`] without ever echoing secret bytes in error diagnostics.
pub(crate) fn read_secret_file_node(
    raw_path: &Path,
    cwd: &Path,
    target_ty: Option<&TypeSpec>,
    delimiter: Option<char>,
    origin: &Rc<Origin>,
) -> Result<Node, Issue> {
    let resolved = if raw_path.is_absolute() {
        raw_path.to_path_buf()
    } else {
        cwd.join(raw_path)
    };
    let mut bytes = fs::read(&resolved).map_err(|err| {
        Issue::new(
            ErrorKind::Io,
            format!(
                "failed to read secret file `{}`: {}",
                raw_path.display(),
                err.to_string().trim_end()
            ),
        )
        .with_origin(origin.name().to_owned())
    })?;
    if bytes.last() == Some(&b'\n') {
        bytes.pop();
        if bytes.last() == Some(&b'\r') {
            bytes.pop();
        }
    }
    let sanitize_err = || {
        Issue::new(
            ErrorKind::Syntax,
            format!(
                "invalid structured value in secret file `{}`",
                raw_path.display()
            ),
        )
        .with_origin(origin.name().to_owned())
    };
    let node = match String::from_utf8(bytes) {
        Ok(mut text) => {
            let inner = target_ty.map(TypeSpec::unwrap_wrappers);
            if let Some(TypeSpec::List(elem)) = inner
                && let Some(delim) = delimiter
                && !text.starts_with('[')
            {
                let res = if text.is_empty() {
                    Ok(Node::List(Vec::new()))
                } else {
                    let mut entries = Vec::new();
                    let mut parse_res = Ok(());
                    for part in text.split(delim) {
                        let item = if elem.expects_structured_inline() {
                            match parse_inline_value(part, origin) {
                                Ok(n) => n,
                                Err(_) => {
                                    parse_res = Err(sanitize_err());
                                    break;
                                }
                            }
                        } else {
                            Node::typed(part)
                        };
                        entries.push(Entry::new(item, Rc::clone(origin), None));
                    }
                    parse_res.map(|()| Node::List(entries))
                };
                wipe_string(&mut text);
                res?
            } else if target_ty.is_some_and(TypeSpec::expects_structured_inline) {
                let res = parse_inline_value(&text, origin).map_err(|_| sanitize_err());
                wipe_string(&mut text);
                res?
            } else {
                Node::typed(text)
            }
        }
        Err(err) => Node::Scalar(Scalar::OsString(OsString::from_vec(err.into_bytes()))),
    };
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

    // 1. System: `<system_root>/<name>/config.<ext>`, followed by any absolute
    //    `$XDG_CONFIG_DIRS` entries ordered from lowest to highest XDG precedence.
    if discover.system {
        if let Some(path) =
            find_single_stems(&system_root.join(spec.name), &["config"], &extensions)?
        {
            push_unique(path);
        }
        if let Some(raw_xdg) = env_lookup("XDG_CONFIG_DIRS")
            && !raw_xdg.is_empty()
        {
            let xdg_dirs: Vec<PathBuf> = env::split_paths(&raw_xdg)
                .filter(|p| !p.as_os_str().is_empty() && p.is_absolute())
                .collect();
            for dir in xdg_dirs.into_iter().rev() {
                if let Some(path) =
                    find_single_stems(&dir.join(spec.name), &["config"], &extensions)?
                {
                    push_unique(path);
                }
            }
        }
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
            && let Some(path) = find_single_stems(&dir.join(spec.name), &["config"], &extensions)?
        {
            push_unique(path);
        }
    }

    let stems = spec.config_stems();

    // 3. Walk-up: ancestor directories from top down to cwd's parent (or cwd if `local` is off),
    //    stopping at filesystem (`st_dev`), owner-UID (`st_uid`), or `stop_at` boundaries.
    if discover.walk_up {
        let abs_cwd = path::absolute(cwd).unwrap_or_else(|_| cwd.to_path_buf());
        for dir in walk_up_ancestors(
            &abs_cwd,
            |p| fs::metadata(p).ok().map(|m| (m.dev(), m.uid())),
            |p| {
                discover
                    .stop_at
                    .iter()
                    .any(|marker| fs::symlink_metadata(p.join(marker)).is_ok())
            },
        ) {
            if dir == abs_cwd && discover.local {
                continue;
            }
            if let Some(path) = find_single_stems(dir, stems, &extensions)? {
                push_unique(path);
            }
        }
    }

    // 4. Local: `<cwd>/<stem>.<ext>` across all configured stems.
    if discover.local
        && let Some(path) = find_single_stems(cwd, stems, &extensions)?
    {
        push_unique(path);
    }

    Ok(found)
}

/// Checks `dir/<stem>.<ext>` across all `stems` and `extensions`, returning
/// `Ok(None)` if absent, `Ok(Some(path))` if uniquely present, or `Err` if
/// multiple matching config files exist simultaneously in `dir`.
fn find_single_stems(
    dir: &Path,
    stems: &[&str],
    extensions: &[&str],
) -> Result<Option<PathBuf>, Error> {
    let mut matches = Vec::new();
    for stem in stems {
        for ext in extensions {
            let candidate = dir.join(format!("{stem}.{ext}"));
            if candidate.is_file() && !matches.contains(&candidate) {
                matches.push(candidate);
            }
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
/// (`st_dev`), is owned by a different user (`st_uid`) than `abs_cwd`, or
/// contains a configured `stop_at` marker (including the boundary directory).
fn walk_up_ancestors(
    abs_cwd: &Path,
    mut dir_identity: impl FnMut(&Path) -> Option<(u64, u32)>,
    mut is_stop_boundary: impl FnMut(&Path) -> bool,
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
        if is_stop_boundary(dir) {
            break;
        }
    }
    ancestors.reverse();
    ancestors
}

#[cfg(test)]
mod tests {
    use super::walk_up_ancestors;
    use std::path::Path;

    #[test]
    fn walk_up_stops_at_dev_uid_stop_at_and_missing_boundaries() {
        let cwd = Path::new("/home/alice/work/repo/sub");

        // Stops at UID change (`/home` owned by root).
        let uid_bounded = walk_up_ancestors(
            cwd,
            |p| match p.to_str()? {
                "/home/alice/work/repo/sub"
                | "/home/alice/work/repo"
                | "/home/alice/work"
                | "/home/alice" => Some((1, 1000)),
                "/home" | "/" => Some((1, 0)),
                _ => None,
            },
            |_| false,
        );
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
        let dev_bounded = walk_up_ancestors(
            cwd,
            |p| match p.to_str()? {
                "/home/alice/work/repo/sub" | "/home/alice/work/repo" => Some((2, 1000)),
                _ => Some((1, 1000)),
            },
            |_| false,
        );
        assert_eq!(
            dev_bounded,
            vec![
                Path::new("/home/alice/work/repo"),
                Path::new("/home/alice/work/repo/sub"),
            ]
        );

        // Stops at a `stop_at` marker (e.g. `.git` at `/home/alice/work/repo`),
        // including the repo root directory itself and excluding outer ancestors.
        let marker_bounded = walk_up_ancestors(
            cwd,
            |_| Some((1, 1000)),
            |p| p == Path::new("/home/alice/work/repo"),
        );
        assert_eq!(
            marker_bounded,
            vec![
                Path::new("/home/alice/work/repo"),
                Path::new("/home/alice/work/repo/sub"),
            ]
        );

        // Missing cwd yields no ancestors.
        assert!(walk_up_ancestors(cwd, |_| None, |_| false).is_empty());
    }
}
