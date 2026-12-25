//! Famous CLI example 7: GNU `tar` 1.35.
//! Exercises pure CLI mode (`no_config`, `no_env`, freeing `-c`),
//! `meta(short_help = false, short_version = false, interactive = false)`
//! (freeing `-h`, `-V`, and `--interactive`), multi-alias options (`alias`),
//! custom `negate_long`, `default_missing_value`, punctuation short flag `-?`,
//! clustered short flags (`-czvvf`), mutually exclusive mode and compressor
//! flags (`conflicts_with`), literal `PathBuf`, and lossless non-UTF-8
//! `OsString` Unix paths.

use std::ffi::OsString;
use std::path::PathBuf;

use clic::Clic;

#[derive(Debug, PartialEq, Clic)]
pub enum TarFormat {
    Gnu,
    Oldgnu,
    Pax,
    Posix,
    Ustar,
    V7,
}

#[derive(Debug, PartialEq, Clic)]
pub enum HoleDetection {
    Raw,
    Seek,
}

#[derive(Debug, PartialEq, Clic)]
pub enum AtimePreserve {
    Replace,
    System,
}

#[derive(Debug, PartialEq, Clic)]
pub enum TarSortOrder {
    None,
    Name,
    Inode,
}

#[derive(Debug, PartialEq, Clic)]
pub enum QuotingStyle {
    Literal,
    Shell,
    ShellAlways,
    ShellEscape,
    ShellEscapeAlways,
    C,
    CMaybe,
    Escape,
    Locale,
    Clocale,
}

/// Tape archiver CLI modeled after GNU `tar` 1.35.
#[derive(Debug, PartialEq, Clic)]
#[clic(
    name = "tar",
    version = "1.35",
    no_config,
    no_env,
    meta(short_help = false, short_version = false, interactive = false)
)]
pub struct TarCli {
    // Main operation mode
    #[clic(
        short = 'A',
        alias = "concatenate",
        conflicts_with = "create",
        conflicts_with = "delete",
        conflicts_with = "diff",
        conflicts_with = "append",
        conflicts_with = "test_label",
        conflicts_with = "list",
        conflicts_with = "update",
        conflicts_with = "extract",
        help_heading = "Main operation mode"
    )]
    pub catenate: bool,
    #[clic(
        short = 'c',
        conflicts_with = "delete",
        conflicts_with = "diff",
        conflicts_with = "append",
        conflicts_with = "test_label",
        conflicts_with = "list",
        conflicts_with = "update",
        conflicts_with = "extract",
        help_heading = "Main operation mode"
    )]
    pub create: bool,
    #[clic(
        conflicts_with = "diff",
        conflicts_with = "append",
        conflicts_with = "test_label",
        conflicts_with = "list",
        conflicts_with = "update",
        conflicts_with = "extract",
        help_heading = "Main operation mode"
    )]
    pub delete: bool,
    #[clic(
        short = 'd',
        alias = "compare",
        conflicts_with = "append",
        conflicts_with = "test_label",
        conflicts_with = "list",
        conflicts_with = "update",
        conflicts_with = "extract",
        help_heading = "Main operation mode"
    )]
    pub diff: bool,
    #[clic(
        short = 'r',
        conflicts_with = "test_label",
        conflicts_with = "list",
        conflicts_with = "update",
        conflicts_with = "extract",
        help_heading = "Main operation mode"
    )]
    pub append: bool,
    #[clic(
        conflicts_with = "list",
        conflicts_with = "update",
        conflicts_with = "extract",
        help_heading = "Main operation mode"
    )]
    pub test_label: bool,
    #[clic(
        short = 't',
        conflicts_with = "update",
        conflicts_with = "extract",
        help_heading = "Main operation mode"
    )]
    pub list: bool,
    #[clic(
        short = 'u',
        conflicts_with = "extract",
        help_heading = "Main operation mode"
    )]
    pub update: bool,
    #[clic(short = 'x', alias = "get", help_heading = "Main operation mode")]
    pub extract: bool,

    // Operation modifiers
    #[clic(default = true, help_heading = "Operation modifiers")]
    pub check_device: bool,
    #[clic(short = 'g', value_hint = "path", help_heading = "Operation modifiers")]
    pub listed_incremental: Option<PathBuf>,
    #[clic(short = 'G', help_heading = "Operation modifiers")]
    pub incremental: bool,
    #[clic(help_heading = "Operation modifiers")]
    pub hole_detection: Option<HoleDetection>,
    #[clic(help_heading = "Operation modifiers")]
    pub ignore_failed_read: bool,
    #[clic(help_heading = "Operation modifiers")]
    pub level: Option<u32>,
    #[clic(short = 'n', help_heading = "Operation modifiers")]
    pub seek: bool,
    #[clic(default_missing_value = "1", help_heading = "Operation modifiers")]
    pub occurrence: Option<u64>,
    #[clic(help_heading = "Operation modifiers")]
    pub sparse_version: Option<String>,
    #[clic(short = 'S', help_heading = "Operation modifiers")]
    pub sparse: bool,

    // Local file name selection
    #[clic(
        default,
        value_hint = "path",
        help_heading = "Local file name selection"
    )]
    pub add_file: Vec<PathBuf>,
    #[clic(
        short = 'C',
        value_hint = "dir",
        help_heading = "Local file name selection"
    )]
    pub directory: Option<PathBuf>,
    #[clic(default, help_heading = "Local file name selection")]
    pub exclude: Vec<String>,
    #[clic(help_heading = "Local file name selection")]
    pub exclude_backups: bool,
    #[clic(help_heading = "Local file name selection")]
    pub exclude_caches: bool,
    #[clic(help_heading = "Local file name selection")]
    pub exclude_caches_all: bool,
    #[clic(help_heading = "Local file name selection")]
    pub exclude_caches_under: bool,
    #[clic(
        default,
        value_hint = "path",
        help_heading = "Local file name selection"
    )]
    pub exclude_ignore: Vec<PathBuf>,
    #[clic(
        default,
        value_hint = "path",
        help_heading = "Local file name selection"
    )]
    pub exclude_ignore_recursive: Vec<PathBuf>,
    #[clic(
        default,
        value_hint = "path",
        help_heading = "Local file name selection"
    )]
    pub exclude_tag: Vec<PathBuf>,
    #[clic(
        default,
        value_hint = "path",
        help_heading = "Local file name selection"
    )]
    pub exclude_tag_all: Vec<PathBuf>,
    #[clic(
        default,
        value_hint = "path",
        help_heading = "Local file name selection"
    )]
    pub exclude_tag_under: Vec<PathBuf>,
    #[clic(help_heading = "Local file name selection")]
    pub exclude_vcs: bool,
    #[clic(help_heading = "Local file name selection")]
    pub exclude_vcs_ignores: bool,
    #[clic(help_heading = "Local file name selection")]
    pub null: bool,
    #[clic(default = true, help_heading = "Local file name selection")]
    pub recursion: bool,
    #[clic(
        short = 'T',
        default,
        value_hint = "path",
        help_heading = "Local file name selection"
    )]
    pub files_from: Vec<PathBuf>,
    #[clic(default = true, help_heading = "Local file name selection")]
    pub unquote: bool,
    #[clic(help_heading = "Local file name selection")]
    pub verbatim_files_from: bool,
    #[clic(
        short = 'X',
        default,
        value_hint = "path",
        help_heading = "Local file name selection"
    )]
    pub exclude_from: Vec<PathBuf>,

    // File name matching
    #[clic(help_heading = "File name matching")]
    pub anchored: bool,
    #[clic(help_heading = "File name matching")]
    pub ignore_case: bool,
    #[clic(help_heading = "File name matching")]
    pub wildcards: bool,
    #[clic(help_heading = "File name matching")]
    pub wildcards_match_slash: bool,

    // Overwrite control
    #[clic(help_heading = "Overwrite control")]
    pub keep_directory_symlink: bool,
    #[clic(help_heading = "Overwrite control")]
    pub keep_newer_files: bool,
    #[clic(short = 'k', help_heading = "Overwrite control")]
    pub keep_old_files: bool,
    #[clic(default_missing_value = "", help_heading = "Overwrite control")]
    pub one_top_level: Option<String>,
    #[clic(help_heading = "Overwrite control")]
    pub overwrite: bool,
    #[clic(default = true, help_heading = "Overwrite control")]
    pub overwrite_dir: bool,
    #[clic(help_heading = "Overwrite control")]
    pub recursive_unlink: bool,
    #[clic(help_heading = "Overwrite control")]
    pub remove_files: bool,
    #[clic(help_heading = "Overwrite control")]
    pub skip_old_files: bool,
    #[clic(short = 'U', help_heading = "Overwrite control")]
    pub unlink_first: bool,
    #[clic(short = 'W', help_heading = "Overwrite control")]
    pub verify: bool,

    // Output stream
    #[clic(help_heading = "Output stream")]
    pub ignore_command_error: bool,
    #[clic(short = 'O', help_heading = "Output stream")]
    pub to_stdout: bool,
    #[clic(value_hint = "command", help_heading = "Output stream")]
    pub to_command: Option<String>,

    // File attributes
    #[clic(default_missing_value = "replace", help_heading = "File attributes")]
    pub atime_preserve: Option<AtimePreserve>,
    #[clic(help_heading = "File attributes")]
    pub clamp_mtime: bool,
    #[clic(help_heading = "File attributes")]
    pub delay_directory_restore: bool,
    #[clic(help_heading = "File attributes")]
    pub group: Option<String>,
    #[clic(value_hint = "path", help_heading = "File attributes")]
    pub group_map: Option<PathBuf>,
    #[clic(help_heading = "File attributes")]
    pub mode: Option<String>,
    #[clic(help_heading = "File attributes")]
    pub mtime: Option<String>,
    #[clic(short = 'm', help_heading = "File attributes")]
    pub touch: bool,
    #[clic(help_heading = "File attributes")]
    pub numeric_owner: bool,
    #[clic(help_heading = "File attributes")]
    pub owner: Option<String>,
    #[clic(value_hint = "path", help_heading = "File attributes")]
    pub owner_map: Option<PathBuf>,
    #[clic(
        short = 'p',
        alias = "same-permissions",
        negate_long = "no-same-permissions",
        help_heading = "File attributes"
    )]
    pub preserve_permissions: bool,
    #[clic(help_heading = "File attributes")]
    pub same_owner: bool,
    #[clic(help_heading = "File attributes")]
    pub sort: Option<TarSortOrder>,
    #[clic(short = 's', alias = "same-order", help_heading = "File attributes")]
    pub preserve_order: bool,
    #[clic(help_heading = "File attributes")]
    pub acls: bool,
    #[clic(help_heading = "File attributes")]
    pub selinux: bool,
    #[clic(help_heading = "File attributes")]
    pub xattrs: bool,
    #[clic(default, help_heading = "File attributes")]
    pub xattrs_exclude: Vec<String>,
    #[clic(default, help_heading = "File attributes")]
    pub xattrs_include: Vec<String>,

    // Device selection and blocking
    #[clic(help_heading = "Device selection")]
    pub force_local: bool,
    #[clic(short = 'f', value_hint = "path", help_heading = "Device selection")]
    pub file: Option<PathBuf>,
    #[clic(
        short = 'F',
        alias = "new-volume-script",
        value_hint = "command",
        help_heading = "Device selection"
    )]
    pub info_script: Option<String>,
    #[clic(short = 'L', help_heading = "Device selection")]
    pub tape_length: Option<u64>,
    #[clic(short = 'M', help_heading = "Device selection")]
    pub multi_volume: bool,
    #[clic(value_hint = "command", help_heading = "Device selection")]
    pub rmt_command: Option<String>,
    #[clic(value_hint = "command", help_heading = "Device selection")]
    pub rsh_command: Option<String>,
    #[clic(value_hint = "path", help_heading = "Device selection")]
    pub volno_file: Option<PathBuf>,
    #[clic(short = 'b', help_heading = "Device selection")]
    pub blocking_factor: Option<u32>,
    #[clic(short = 'B', help_heading = "Device selection")]
    pub read_full_records: bool,
    #[clic(short = 'i', help_heading = "Device selection")]
    pub ignore_zeros: bool,
    #[clic(help_heading = "Device selection")]
    pub record_size: Option<u64>,

    // Archive format
    #[clic(short = 'H', help_heading = "Archive format")]
    pub format: Option<TarFormat>,
    #[clic(alias = "portability", help_heading = "Archive format")]
    pub old_archive: bool,
    #[clic(default, help_heading = "Archive format")]
    pub pax_option: Vec<String>,
    #[clic(help_heading = "Archive format")]
    pub posix: bool,
    #[clic(short = 'V', help_heading = "Archive format")]
    pub label: Option<String>,

    // Compression
    #[clic(short = 'a', help_heading = "Compression")]
    pub auto_compress: bool,
    #[clic(short = 'I', value_hint = "command", help_heading = "Compression")]
    pub use_compress_program: Option<String>,
    #[clic(
        short = 'j',
        conflicts_with = "xz",
        conflicts_with = "lzip",
        conflicts_with = "lzma",
        conflicts_with = "lzop",
        conflicts_with = "zstd",
        conflicts_with = "gzip",
        conflicts_with = "compress",
        help_heading = "Compression"
    )]
    pub bzip2: bool,
    #[clic(
        short = 'J',
        conflicts_with = "lzip",
        conflicts_with = "lzma",
        conflicts_with = "lzop",
        conflicts_with = "zstd",
        conflicts_with = "gzip",
        conflicts_with = "compress",
        help_heading = "Compression"
    )]
    pub xz: bool,
    #[clic(
        conflicts_with = "lzma",
        conflicts_with = "lzop",
        conflicts_with = "zstd",
        conflicts_with = "gzip",
        conflicts_with = "compress",
        help_heading = "Compression"
    )]
    pub lzip: bool,
    #[clic(
        conflicts_with = "lzop",
        conflicts_with = "zstd",
        conflicts_with = "gzip",
        conflicts_with = "compress",
        help_heading = "Compression"
    )]
    pub lzma: bool,
    #[clic(
        conflicts_with = "zstd",
        conflicts_with = "gzip",
        conflicts_with = "compress",
        help_heading = "Compression"
    )]
    pub lzop: bool,
    #[clic(
        conflicts_with = "gzip",
        conflicts_with = "compress",
        help_heading = "Compression"
    )]
    pub zstd: bool,
    #[clic(
        short = 'z',
        alias = "gunzip",
        alias = "ungzip",
        conflicts_with = "compress",
        help_heading = "Compression"
    )]
    pub gzip: bool,
    #[clic(short = 'Z', alias = "uncompress", help_heading = "Compression")]
    pub compress: bool,

    // Local file selection
    #[clic(
        default_missing_value = "existing",
        help_heading = "Local file selection"
    )]
    pub backup: Option<String>,
    #[clic(help_heading = "Local file selection")]
    pub hard_dereference: bool,
    #[clic(short = 'h', help_heading = "Local file selection")]
    pub dereference: bool,
    #[clic(short = 'K', help_heading = "Local file selection")]
    pub starting_file: Option<String>,
    #[clic(help_heading = "Local file selection")]
    pub newer_mtime: Option<String>,
    #[clic(
        short = 'N',
        alias = "after-date",
        help_heading = "Local file selection"
    )]
    pub newer: Option<String>,
    #[clic(help_heading = "Local file selection")]
    pub one_file_system: bool,
    #[clic(short = 'P', help_heading = "Local file selection")]
    pub absolute_names: bool,
    #[clic(help_heading = "Local file selection")]
    pub suffix: Option<String>,

    // File name transformations
    #[clic(help_heading = "File name transformations")]
    pub strip_components: Option<u32>,
    #[clic(alias = "xform", default, help_heading = "File name transformations")]
    pub transform: Vec<String>,

    // Informative output
    #[clic(default_missing_value = "10", help_heading = "Informative output")]
    pub checkpoint: Option<u64>,
    #[clic(default, help_heading = "Informative output")]
    pub checkpoint_action: Vec<String>,
    #[clic(help_heading = "Informative output")]
    pub full_time: bool,
    #[clic(value_hint = "path", help_heading = "Informative output")]
    pub index_file: Option<PathBuf>,
    #[clic(short = 'l', help_heading = "Informative output")]
    pub check_links: bool,
    #[clic(help_heading = "Informative output")]
    pub no_quote_chars: Option<String>,
    #[clic(help_heading = "Informative output")]
    pub quote_chars: Option<String>,
    #[clic(help_heading = "Informative output")]
    pub quoting_style: Option<QuotingStyle>,
    #[clic(short = 'R', help_heading = "Informative output")]
    pub block_number: bool,
    #[clic(help_heading = "Informative output")]
    pub show_defaults: bool,
    #[clic(help_heading = "Informative output")]
    pub show_omitted_dirs: bool,
    #[clic(help_heading = "Informative output")]
    pub show_snapshot_field_ranges: bool,
    #[clic(alias = "show-stored-names", help_heading = "Informative output")]
    pub show_transformed_names: bool,
    #[clic(default_missing_value = "", help_heading = "Informative output")]
    pub totals: Option<String>,
    #[clic(help_heading = "Informative output")]
    pub utc: bool,
    #[clic(short = 'v', count, help_heading = "Informative output")]
    pub verbose: u8,
    #[clic(default, help_heading = "Informative output")]
    pub warning: Vec<String>,
    #[clic(
        short = 'w',
        alias = "confirmation",
        help_heading = "Informative output"
    )]
    pub interactive: bool,

    // Compatibility and other options
    #[clic(short = 'o', help_heading = "Compatibility")]
    pub old_v7_compat: bool,
    #[clic(short = '?', long = "usage", help_heading = "Other")]
    pub usage_summary: bool,
    #[clic(help_heading = "Other")]
    pub restrict: bool,

    // Positional members
    #[clic(positional, default)]
    pub members: Vec<OsString>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use clic::{ErrorKind, Outcome, ParseOptions};
    use std::os::unix::ffi::OsStringExt;

    #[test]
    fn tar_clustered_flags_literal_pathbuf_and_non_utf8_members() {
        let non_utf8 = OsString::from_vec(b"raw-\xff-entry.bin".to_vec());
        let args = vec![
            OsString::from("-czvvf"),
            OsString::from("rel/archive.tar.gz"),
            OsString::from("-C"),
            OsString::from("out"),
            OsString::from("src"),
            non_utf8.clone(),
        ];

        let Outcome::Run(parsed) = TarCli::parse_with(
            args,
            [("TAR_CREATE", "false"), ("TAR_VERBOSE", "9")],
            ParseOptions::new().with_cwd("/unrelated/cwd"),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert!(parsed.value.create);
        assert!(parsed.value.gzip);
        assert_eq!(parsed.value.verbose, 2);
        assert_eq!(parsed.value.file, Some(PathBuf::from("rel/archive.tar.gz")));
        assert_eq!(parsed.value.directory, Some(PathBuf::from("out")));
        assert_eq!(parsed.value.members, [OsString::from("src"), non_utf8]);
        assert!(parsed.value.recursion);
        assert!(parsed.value.check_device);
        assert!(parsed.warnings.is_empty());
    }

    #[test]
    fn tar_aliases_freed_shorts_negations_and_optional_values() {
        let Outcome::Run(parsed) = TarCli::parse_from(
            [
                "--get",
                "--gunzip",
                "--xform",
                "s,^,prefix/,",
                "-h",
                "-V",
                "backup-vol",
                "--no-recursion",
                "--no-same-permissions",
                "--occurrence",
                "--checkpoint",
                "--atime-preserve",
                "-H",
                "pax",
                "-?",
                "-f",
                "archive.tar.gz",
            ],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };

        assert!(parsed.value.extract);
        assert!(parsed.value.gzip);
        assert_eq!(parsed.value.transform, ["s,^,prefix/,"]);
        assert!(parsed.value.dereference);
        assert_eq!(parsed.value.label.as_deref(), Some("backup-vol"));
        assert!(!parsed.value.recursion);
        assert!(!parsed.value.preserve_permissions);
        assert_eq!(parsed.value.occurrence, Some(1));
        assert_eq!(parsed.value.checkpoint, Some(10));
        assert_eq!(parsed.value.atime_preserve, Some(AtimePreserve::Replace));
        assert_eq!(parsed.value.format, Some(TarFormat::Pax));
        assert!(parsed.value.usage_summary);
        assert_eq!(parsed.value.file, Some(PathBuf::from("archive.tar.gz")));
    }

    #[test]
    fn tar_rejects_conflicting_modes_compressors_and_disabled_config_flag() {
        let mode_err = TarCli::parse_from(["-c", "-x"], Vec::<(&str, &str)>::new()).unwrap_err();
        assert_eq!(mode_err.kind(), ErrorKind::Validation);

        let alias_mode_err =
            TarCli::parse_from(["--concatenate", "--compare"], Vec::<(&str, &str)>::new())
                .unwrap_err();
        assert_eq!(alias_mode_err.kind(), ErrorKind::Validation);

        let comp_err =
            TarCli::parse_from(["-c", "-z", "-j"], Vec::<(&str, &str)>::new()).unwrap_err();
        assert_eq!(comp_err.kind(), ErrorKind::Validation);

        let zstd_xz_err =
            TarCli::parse_from(["-c", "--zstd", "-J"], Vec::<(&str, &str)>::new()).unwrap_err();
        assert_eq!(zstd_xz_err.kind(), ErrorKind::Validation);

        let cfg_err =
            TarCli::parse_from(["--config", "a.toml"], Vec::<(&str, &str)>::new()).unwrap_err();
        assert_eq!(cfg_err.kind(), ErrorKind::Usage);
    }
}
