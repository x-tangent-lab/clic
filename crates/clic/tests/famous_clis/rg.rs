//! Famous CLI example 3: `rg` (`ripgrep` 14.1.0).
//! Exercises the full ~100-flag `ripgrep` surface, punctuation short flag `-.`,
//! explicit `negate_short` / `negate_long` pairs (`-n`/`-N`, `-H`/`-I`,
//! `--heading`/`--no-heading`, `--ignore`/`--no-ignore`), `discover(user,
//! walk_up, local, stop_at = [".git"])`, multi-stem `config_name`,
//! `env_prefix`, `count` (`-uuu`), `delimiter = ','`, `Color` pack,
//! container-level validation, and `meta(short_config = false)`.

use clic::{Clic, Color};

#[derive(Debug, Default, PartialEq, Clic)]
pub enum RgEngine {
    #[default]
    Default,
    Pcre2,
    Auto,
}

#[derive(Debug, PartialEq, Clic)]
pub enum RgSortBy {
    None,
    Path,
    Modified,
    Accessed,
    Created,
}

#[derive(Debug, PartialEq, Clic)]
pub enum RgGenerate {
    Man,
    CompleteBash,
    CompleteZsh,
    CompleteFish,
    CompletePowershell,
}

fn require_pattern_or_mode(cli: &RgCli) -> Result<(), String> {
    if cli.pattern.is_none()
        && cli.regexp.is_empty()
        && cli.file.is_empty()
        && !cli.files
        && !cli.type_list
        && !cli.pcre2_version
        && cli.generate.is_none()
    {
        return Err(
            "a search pattern is required unless -e/--regexp, -f/--file, --files, --type-list, --pcre2-version, or --generate is given"
                .to_owned(),
        );
    }
    Ok(())
}

/// Recursive regex search CLI modeled after `rg` 14.1.0.
#[derive(Debug, PartialEq, Clic)]
#[clic(
    name = "rg",
    version = "14.1.0",
    env_prefix = "RIPGREP",
    discover(user, walk_up, local, stop_at = [".git"]),
    config_name = [".ripgreprc", "rg"],
    meta(short_config = false),
    validate = require_pattern_or_mode
)]
pub struct RgCli {
    #[clic(flatten)]
    pub color: Color,

    // Pattern and search options
    #[clic(short = 'e', default, help_heading = "Search")]
    pub regexp: Vec<String>,
    #[clic(short = 'f', default, value_hint = "path", help_heading = "Search")]
    pub file: Vec<clic::Path>,
    #[clic(
        short = 'i',
        conflicts_with = "case_sensitive",
        help_heading = "Search"
    )]
    pub ignore_case: bool,
    #[clic(short = 's', help_heading = "Search")]
    pub case_sensitive: bool,
    #[clic(short = 'S', help_heading = "Search")]
    pub smart_case: bool,
    #[clic(short = 'F', help_heading = "Search")]
    pub fixed_strings: bool,
    #[clic(short = 'w', help_heading = "Search")]
    pub word_regexp: bool,
    #[clic(short = 'x', help_heading = "Search")]
    pub line_regexp: bool,
    #[clic(short = 'z', help_heading = "Search")]
    pub search_zip: bool,
    #[clic(short = 'P', help_heading = "Search")]
    pub pcre2: bool,
    #[clic(default = RgEngine::Default, help_heading = "Search")]
    pub engine: RgEngine,
    #[clic(help_heading = "Search")]
    pub auto_hybrid_regex: bool,
    #[clic(short = 'v', help_heading = "Search")]
    pub invert_match: bool,
    #[clic(short = 'U', help_heading = "Search")]
    pub multiline: bool,
    #[clic(help_heading = "Search")]
    pub multiline_dotall: bool,
    #[clic(help_heading = "Search")]
    pub crlf: bool,
    #[clic(short = 'E', help_heading = "Search")]
    pub encoding: Option<String>,
    #[clic(help_heading = "Search")]
    pub dfa_size_limit: Option<String>,
    #[clic(help_heading = "Search")]
    pub regex_size_limit: Option<String>,
    #[clic(help_heading = "Search")]
    pub null_data: bool,
    #[clic(help_heading = "Search")]
    pub stop_on_nonmatch: bool,
    #[clic(default = true, help_heading = "Search")]
    pub unicode: bool,

    // Filter options
    #[clic(short = '.', help_heading = "Filter")]
    pub hidden: bool,
    #[clic(short = 'u', count, help_heading = "Filter")]
    pub unrestricted: u8,
    #[clic(short = 'g', delimiter = ',', default, help_heading = "Filter")]
    pub glob: Vec<String>,
    #[clic(default, help_heading = "Filter")]
    pub iglob: Vec<String>,
    #[clic(help_heading = "Filter")]
    pub glob_case_insensitive: bool,
    #[clic(
        short = 't',
        long = "type",
        delimiter = ',',
        default,
        help_heading = "Filter"
    )]
    pub types: Vec<String>,
    #[clic(short = 'T', delimiter = ',', default, help_heading = "Filter")]
    pub type_not: Vec<String>,
    #[clic(default, help_heading = "Filter")]
    pub type_add: Vec<String>,
    #[clic(default, help_heading = "Filter")]
    pub type_clear: Vec<String>,
    #[clic(help_heading = "Filter")]
    pub type_list: bool,
    #[clic(short = 'L', help_heading = "Filter")]
    pub follow: bool,
    #[clic(help_heading = "Filter")]
    pub max_depth: Option<usize>,
    #[clic(help_heading = "Filter")]
    pub max_filesize: Option<String>,
    #[clic(help_heading = "Filter")]
    pub one_file_system: bool,
    #[clic(negate_long = "no-ignore", default = true, help_heading = "Filter")]
    pub ignore: bool,
    #[clic(default = true, help_heading = "Filter")]
    pub ignore_dot: bool,
    #[clic(default = true, help_heading = "Filter")]
    pub ignore_exclude: bool,
    #[clic(default = true, help_heading = "Filter")]
    pub ignore_files: bool,
    #[clic(default = true, help_heading = "Filter")]
    pub ignore_global: bool,
    #[clic(default = true, help_heading = "Filter")]
    pub ignore_messages: bool,
    #[clic(default = true, help_heading = "Filter")]
    pub ignore_parent: bool,
    #[clic(default = true, help_heading = "Filter")]
    pub ignore_vcs: bool,
    #[clic(default, value_hint = "path", help_heading = "Filter")]
    pub ignore_file: Vec<clic::Path>,
    #[clic(help_heading = "Filter")]
    pub ignore_file_case_insensitive: bool,
    #[clic(default = true, help_heading = "Filter")]
    pub require_git: bool,
    #[clic(help_heading = "Filter")]
    pub binary: bool,
    #[clic(short = 'a', help_heading = "Filter")]
    pub text: bool,
    #[clic(value_hint = "command", help_heading = "Filter")]
    pub pre: Option<String>,
    #[clic(default, help_heading = "Filter")]
    pub pre_glob: Vec<String>,

    // Output options
    #[clic(
        short = 'c',
        conflicts_with = "files_with_matches",
        help_heading = "Output"
    )]
    pub count: bool,
    #[clic(help_heading = "Output")]
    pub count_matches: bool,
    #[clic(
        short = 'l',
        conflicts_with = "files_without_match",
        help_heading = "Output"
    )]
    pub files_with_matches: bool,
    #[clic(help_heading = "Output")]
    pub files_without_match: bool,
    #[clic(help_heading = "Output")]
    pub files: bool,
    #[clic(short = 'm', help_heading = "Output")]
    pub max_count: Option<u64>,
    #[clic(short = 'M', help_heading = "Output")]
    pub max_columns: Option<usize>,
    #[clic(help_heading = "Output")]
    pub max_columns_preview: bool,
    #[clic(short = 'o', help_heading = "Output")]
    pub only_matching: bool,
    #[clic(short = 'r', help_heading = "Output")]
    pub replace: Option<String>,
    #[clic(help_heading = "Output")]
    pub json: bool,
    #[clic(help_heading = "Output")]
    pub vimgrep: bool,
    #[clic(
        short = 'n',
        negate_short = 'N',
        negate_long = "no-line-number",
        help_heading = "Output"
    )]
    pub line_number: bool,
    #[clic(
        short = 'H',
        negate_short = 'I',
        negate_long = "no-filename",
        help_heading = "Output"
    )]
    pub with_filename: bool,
    #[clic(negate_long = "no-heading", default = true, help_heading = "Output")]
    pub heading: bool,
    #[clic(help_heading = "Output")]
    pub column: bool,
    #[clic(short = 'b', help_heading = "Output")]
    pub byte_offset: bool,
    #[clic(short = 'A', help_heading = "Output")]
    pub after_context: Option<usize>,
    #[clic(short = 'B', help_heading = "Output")]
    pub before_context: Option<usize>,
    #[clic(short = 'C', help_heading = "Output")]
    pub context: Option<usize>,
    #[clic(help_heading = "Output")]
    pub context_separator: Option<String>,
    #[clic(no_negate, help_heading = "Output")]
    pub no_context_separator: bool,
    #[clic(help_heading = "Output")]
    pub field_context_separator: Option<String>,
    #[clic(help_heading = "Output")]
    pub field_match_separator: Option<String>,
    #[clic(help_heading = "Output")]
    pub include_zero: bool,
    #[clic(help_heading = "Output")]
    pub line_buffered: bool,
    #[clic(help_heading = "Output")]
    pub block_buffered: bool,
    #[clic(short = '0', help_heading = "Output")]
    pub null: bool,
    #[clic(alias = "passthrough", help_heading = "Output")]
    pub passthru: bool,
    #[clic(help_heading = "Output")]
    pub path_separator: Option<String>,
    #[clic(short = 'p', help_heading = "Output")]
    pub pretty: bool,
    #[clic(short = 'q', help_heading = "Output")]
    pub quiet: bool,
    #[clic(default = true, help_heading = "Output")]
    pub messages: bool,
    #[clic(help_heading = "Output")]
    pub sort: Option<RgSortBy>,
    #[clic(help_heading = "Output")]
    pub sortr: Option<RgSortBy>,
    #[clic(help_heading = "Output")]
    pub stats: bool,
    #[clic(help_heading = "Output")]
    pub trim: bool,
    #[clic(default, help_heading = "Output")]
    pub colors: Vec<String>,
    #[clic(help_heading = "Output")]
    pub hyperlink_format: Option<String>,
    #[clic(value_hint = "command", help_heading = "Output")]
    pub hostname_bin: Option<String>,

    // Performance and diagnostics
    #[clic(help_heading = "Performance")]
    pub mmap: bool,
    #[clic(short = 'j', min = 1, max = 256, help_heading = "Performance")]
    pub threads: Option<u16>,
    #[clic(help_heading = "Diagnostics")]
    pub debug: bool,
    #[clic(help_heading = "Diagnostics")]
    pub trace: bool,
    #[clic(help_heading = "Diagnostics")]
    pub generate: Option<RgGenerate>,
    #[clic(help_heading = "Diagnostics")]
    pub pcre2_version: bool,

    // Positionals
    #[clic(positional)]
    pub pattern: Option<String>,
    #[clic(positional, default, value_hint = "path")]
    pub paths: Vec<clic::Path>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::famous_clis::support::TempDir;
    use clic::{ErrorKind, Outcome, ParseOptions};

    #[test]
    fn rg_walk_up_stop_at_git_delimiter_count_and_color() {
        let tmp = TempDir::new("rg-walk");
        tmp.write("rg.toml", "threads = 99\n");
        tmp.write("repo/.git/HEAD", "ref: refs/heads/main\n");
        tmp.write("repo/.ripgreprc.toml", "threads = 8\nheading = false\n");
        let sub = tmp.path().join("repo/crates/app");
        std::fs::create_dir_all(&sub).unwrap();

        let Outcome::Run(parsed) = RgCli::parse_with(
            ["-uuuc", "--color=always", "TODO", "src"],
            [("RIPGREP_TYPES", "rust,toml")],
            ParseOptions::new().with_cwd(&sub),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(parsed.value.threads, Some(8));
        assert!(!parsed.value.heading);
        assert_eq!(parsed.value.unrestricted, 3);
        assert!(parsed.value.count);
        assert_eq!(parsed.value.color, Color::Always);
        assert_eq!(parsed.value.types, ["rust", "toml"]);
        assert_eq!(parsed.value.pattern.as_deref(), Some("TODO"));
        assert_eq!(parsed.value.paths.len(), 1);
    }

    #[test]
    fn rg_punctuation_short_negation_pairs_and_patternless_modes() {
        let Outcome::Run(parsed) = RgCli::parse_from(
            [
                "--no-config",
                "-.",
                "-n",
                "-N",
                "-H",
                "-I",
                "--no-ignore",
                "--no-ignore-vcs",
                "-e",
                "foo",
                "-e",
                "bar",
                "-C",
                "3",
                "--passthrough",
                "crates",
            ],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert!(parsed.value.hidden);
        assert!(!parsed.value.line_number);
        assert!(!parsed.value.with_filename);
        assert!(!parsed.value.ignore);
        assert!(!parsed.value.ignore_vcs);
        assert_eq!(parsed.value.regexp, ["foo", "bar"]);
        assert_eq!(parsed.value.context, Some(3));
        assert!(parsed.value.passthru);
        assert_eq!(parsed.value.pattern.as_deref(), Some("crates"));

        let Outcome::Run(files_only) =
            RgCli::parse_from(["--no-config", "--files"], Vec::<(&str, &str)>::new()).unwrap()
        else {
            panic!("expected Run");
        };
        assert!(files_only.value.files);
        assert_eq!(files_only.value.pattern, None);

        let missing_pattern =
            RgCli::parse_from(["--no-config"], Vec::<(&str, &str)>::new()).unwrap_err();
        assert_eq!(missing_pattern.kind(), ErrorKind::Validation);
    }

    #[test]
    fn rg_rejects_ambiguous_stems_and_conflicting_flags() {
        let tmp = TempDir::new("rg-ambig");
        tmp.write(".ripgreprc.toml", "threads = 2\n");
        tmp.write("rg.toml", "threads = 4\n");

        let ambig = RgCli::parse_with(
            ["needle"],
            Vec::<(&str, &str)>::new(),
            ParseOptions::new().with_cwd(tmp.path()),
        )
        .unwrap_err();
        assert_eq!(ambig.kind(), ErrorKind::Usage);

        let conflict = RgCli::parse_from(
            ["--no-config", "-c", "-l", "needle"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap_err();
        assert_eq!(conflict.kind(), ErrorKind::Validation);
    }
}
