//! Famous CLI example 15: `jq` 1.7.1.
//! Exercises root `no_config` with selective per-field `#[clic(config)]`
//! opt-in, `meta(short_config = false)` (freeing `-c` for `--compact-output`),
//! `negate_short` / `negate_long` (`-C`/`-M`), `num_args = 2` on `BTreeMap`
//! bindings (`--arg`, `--argjson`, `--slurpfile`, `--rawfile`, deprecated
//! `--argfile`), `default_missing_value`, `#[clic(from_str)]` custom leaf type,
//! container-level `validate`, stdin JSON config, and `before_help` /
//! `after_help`.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::str::FromStr;

use clic::Clic;

#[derive(Debug, PartialEq, Eq)]
pub struct JsonPointer(pub Vec<String>);

impl FromStr for JsonPointer {
    type Err = String;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        if raw.is_empty() {
            return Ok(Self(Vec::new()));
        }
        let Some(rest) = raw.strip_prefix('/') else {
            return Err("JSON pointer must be empty or start with `/`".to_owned());
        };
        Ok(Self(rest.split('/').map(str::to_owned).collect()))
    }
}

fn validate_jq(cli: &JqCli) -> Result<(), String> {
    if cli.from_file.is_some()
        || cli.build_configuration
        || cli.run_tests.is_some()
        || cli.filter.as_deref().is_some_and(|s| !s.is_empty())
    {
        return Ok(());
    }
    Err("a jq filter expression or `--from-file` is required".to_owned())
}

/// JSON stream processor modeled after `jq` 1.7.1.
#[derive(Debug, PartialEq, Clic)]
#[clic(
    name = "jq",
    version = "1.7.1",
    no_config,
    meta(short_config = false),
    before_help = "JSON stream filter and formatter.",
    after_help = "Examples:\n  jq -c '.items[]' data.json",
    validate = validate_jq
)]
pub struct JqCli {
    /// Use `null` as the single input value
    #[clic(short = 'n')]
    pub null_input: bool,
    /// Read each line as a string instead of JSON
    #[clic(short = 'R')]
    pub raw_input: bool,
    /// Read all inputs into an array and use it as the single input value
    #[clic(short = 's')]
    pub slurp: bool,
    /// Compact instead of pretty-printed output
    #[clic(short = 'c', config)]
    pub compact_output: bool,
    /// Output strings without escapes and quotes
    #[clic(short = 'r')]
    pub raw_output: bool,
    /// Implies -r and outputs NUL after each output
    pub raw_output0: bool,
    /// Implies -r and outputs without newline after each output
    #[clic(short = 'j')]
    pub join_output: bool,
    /// Output strings using only ASCII characters with escape sequences
    #[clic(short = 'a')]
    pub ascii_output: bool,
    /// Sort keys of each object on output
    #[clic(short = 'S', config)]
    pub sort_keys: bool,
    /// Colorize JSON output
    #[clic(
        short = 'C',
        negate_short = 'M',
        negate_long = "monochrome-output",
        config
    )]
    pub color_output: bool,
    /// Use tabs for indentation
    #[clic(config)]
    pub tab: bool,
    /// Use n spaces for indentation (0..=7)
    #[clic(config, default_missing_value = "2", min = 0, max = 7)]
    pub indent: Option<u8>,
    /// Flush output stream after each output
    pub unbuffered: bool,
    /// Parse the input value in streaming fashion
    pub stream: bool,
    /// Implies --stream and reports parse errors as arrays
    pub stream_errors: bool,
    /// Parse input/output as application/json-seq
    pub seq: bool,
    /// Load filter from file
    #[clic(short = 'f', value_hint = "path")]
    pub from_file: Option<PathBuf>,
    /// Search modules from directory
    #[clic(short = 'L', default, value_hint = "dir")]
    pub library_path: Vec<PathBuf>,
    /// Bind `$name` to string `value`
    #[clic(num_args = 2, value_name = "NAME VALUE", default)]
    pub arg: BTreeMap<String, String>,
    /// Bind `$name` to JSON `value`
    #[clic(num_args = 2, value_name = "NAME VALUE", default)]
    pub argjson: BTreeMap<String, String>,
    /// Bind `$name` to an array of JSON values read from `file`
    #[clic(num_args = 2, value_name = "NAME FILE", default)]
    pub slurpfile: BTreeMap<String, PathBuf>,
    /// Bind `$name` to raw string contents of `file`
    #[clic(num_args = 2, value_name = "NAME FILE", default)]
    pub rawfile: BTreeMap<String, PathBuf>,
    /// Deprecated synonym for --slurpfile
    #[clic(
        deprecated = "use --slurpfile instead",
        num_args = 2,
        value_name = "NAME FILE",
        default
    )]
    pub argfile: BTreeMap<String, PathBuf>,
    /// Consume remaining arguments as positional string values
    #[clic(conflicts_with = "jsonargs")]
    pub args: bool,
    /// Consume remaining arguments as positional JSON values
    pub jsonargs: bool,
    /// Set exit status code based on output
    #[clic(short = 'e')]
    pub exit_status: bool,
    /// Use binary mode for line endings
    #[clic(short = 'b')]
    pub binary: bool,
    /// Show jq's build configuration
    pub build_configuration: bool,
    /// Run tests from file (or stdin when omitted)
    #[clic(default_missing_value = "-", value_hint = "path")]
    pub run_tests: Option<PathBuf>,
    /// Optional RFC 6901 JSON Pointer extraction path
    #[clic(from_str)]
    pub pointer: Option<JsonPointer>,
    /// jq filter expression
    #[clic(positional)]
    pub filter: Option<String>,
    /// Input JSON files (or positional values under --args / --jsonargs)
    #[clic(positional, default, value_hint = "path")]
    pub files: Vec<PathBuf>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use clic::{ErrorKind, Outcome, ParseOptions, WarningKind};

    #[test]
    fn jq_selective_config_opt_in_stdin_json_from_str_and_help_blocks() {
        let Outcome::Run(parsed) = JqCli::parse_with(
            [
                "--config",
                "json:-",
                "-c",
                "--indent",
                "--pointer",
                "/items/0/name",
                ".items[]",
                "a.json",
            ],
            Vec::<(&str, &str)>::new(),
            ParseOptions::new().with_stdin(
                r#"{"sort_keys": true, "indent": 4, "color_output": true, "tab": true}"#,
            ),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert!(parsed.value.compact_output);
        assert!(parsed.value.sort_keys);
        assert!(parsed.value.color_output);
        assert!(parsed.value.tab);
        assert_eq!(parsed.value.indent, Some(2));
        assert_eq!(
            parsed.value.pointer,
            Some(JsonPointer(vec!["items".into(), "0".into(), "name".into()]))
        );
        assert_eq!(parsed.value.filter.as_deref(), Some(".items[]"));
        assert_eq!(parsed.value.files, [PathBuf::from("a.json")]);

        let help = clic::render_help::<JqCli>();
        assert!(
            help.starts_with("JSON stream filter and formatter."),
            "{help}"
        );
        assert!(help.contains("jq -c '.items[]' data.json"), "{help}");
        assert!(help.contains("-M, --monochrome-output"), "{help}");
        assert!(help.contains("--arg <NAME> <VALUE>"), "{help}");
    }

    #[test]
    fn jq_color_negation_last_flag_wins_two_arg_bindings_and_from_file() {
        let Outcome::Run(mono) = JqCli::parse_from(
            [
                "-nRsrjae",
                "--raw-output0",
                "--unbuffered",
                "--stream",
                "--stream-errors",
                "--seq",
                "-C",
                "-M",
                "-L",
                "mods/a",
                "-L",
                "mods/b",
                "--arg",
                "env",
                "prod",
                "--arg",
                "region",
                "eu",
                "--argjson",
                "limit",
                "42",
                "--slurpfile",
                "cfg",
                "cfg.json",
                "--rawfile",
                "tpl",
                "body.txt",
                "--argfile",
                "legacy",
                "old.json",
                "-f",
                "program.jq",
            ],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        let v = mono.value;
        assert!(v.null_input && v.raw_input && v.slurp && v.raw_output && v.join_output);
        assert!(v.ascii_output && v.exit_status && v.raw_output0 && v.unbuffered);
        assert!(v.stream && v.stream_errors && v.seq);
        assert!(!v.color_output);
        assert_eq!(
            v.library_path,
            [PathBuf::from("mods/a"), PathBuf::from("mods/b")]
        );
        assert_eq!(v.arg["env"], "prod");
        assert_eq!(v.arg["region"], "eu");
        assert_eq!(v.argjson["limit"], "42");
        assert_eq!(v.slurpfile["cfg"], PathBuf::from("cfg.json"));
        assert_eq!(v.rawfile["tpl"], PathBuf::from("body.txt"));
        assert_eq!(v.argfile["legacy"], PathBuf::from("old.json"));
        assert_eq!(v.from_file, Some(PathBuf::from("program.jq")));
        assert_eq!(v.filter, None);
        assert!(
            mono.warnings
                .iter()
                .any(|w| w.kind() == WarningKind::Deprecated
                    && w.to_string().contains("--slurpfile")),
            "{:?}",
            mono.warnings
        );

        let Outcome::Run(color) = JqCli::parse_from(
            [
                "--monochrome-output",
                "--color-output",
                "--build-configuration",
            ],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert!(color.value.color_output);
        assert!(color.value.build_configuration);
        assert_eq!(color.value.filter, None);

        let Outcome::Run(color_short) =
            JqCli::parse_from(["-MC", "."], Vec::<(&str, &str)>::new()).unwrap()
        else {
            panic!("expected Run");
        };
        assert!(color_short.value.color_output);
    }

    #[test]
    fn jq_rejects_disallowed_config_bad_pointer_missing_filter_conflicts_and_bad_pairs() {
        let disallowed_cfg = JqCli::parse_with(
            ["--config", "json:-", "."],
            Vec::<(&str, &str)>::new(),
            ParseOptions::new().with_stdin(r#"{"raw_output": true}"#),
        )
        .unwrap_err();
        assert_eq!(disallowed_cfg.kind(), ErrorKind::Operation);

        let bad_ptr = JqCli::parse_from(
            ["--pointer", "no-leading-slash", "."],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap_err();
        assert_eq!(bad_ptr.kind(), ErrorKind::Deserialize);

        let missing_filter = JqCli::parse_from(["-c"], Vec::<(&str, &str)>::new()).unwrap_err();
        assert_eq!(missing_filter.kind(), ErrorKind::Validation);

        let empty_filter = JqCli::parse_from([""], Vec::<(&str, &str)>::new()).unwrap_err();
        assert_eq!(empty_filter.kind(), ErrorKind::Validation);

        let conflict = JqCli::parse_from(["--args", "--jsonargs", "."], Vec::<(&str, &str)>::new())
            .unwrap_err();
        assert_eq!(conflict.kind(), ErrorKind::Validation);

        let bad_indent =
            JqCli::parse_from(["--indent=8", "."], Vec::<(&str, &str)>::new()).unwrap_err();
        assert_eq!(bad_indent.kind(), ErrorKind::Validation);

        let short_pair =
            JqCli::parse_from(["--arg", "only-name"], Vec::<(&str, &str)>::new()).unwrap_err();
        assert_eq!(short_pair.kind(), ErrorKind::Usage);

        let inline_pair =
            JqCli::parse_from(["--arg=k=v", "."], Vec::<(&str, &str)>::new()).unwrap_err();
        assert_eq!(inline_pair.kind(), ErrorKind::Usage);
    }
}
