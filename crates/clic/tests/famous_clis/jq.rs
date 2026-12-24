//! Famous CLI example 15: `jq`.
//! Exercises root `no_config` with selective per-field `#[clic(config)]`
//! opt-in, `meta(short_config = false)` (freeing `-c` for `--compact-output`),
//! `default_missing_value`, `#[clic(from_str)]` custom leaf type, stdin config
//! (`-c json:-`), and `before_help` / `after_help`.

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

/// JSON stream processor modeled after `jq`.
#[derive(Debug, PartialEq, Clic)]
#[clic(
    name = "jq",
    version = "1.7.1",
    no_config,
    meta(short_config = false),
    before_help = "JSON stream filter and formatter.",
    after_help = "Examples:\n  jq -c '.items[]' data.json"
)]
pub struct JqCli {
    #[clic(short = 'c', config)]
    pub compact_output: bool,
    #[clic(short = 'r')]
    pub raw_output: bool,
    #[clic(short = 'S', config)]
    pub sort_keys: bool,
    #[clic(config, default_missing_value = "2", min = 0, max = 8)]
    pub indent: Option<u8>,
    #[clic(from_str)]
    pub pointer: Option<JsonPointer>,
    #[clic(positional, non_empty)]
    pub filter: String,
    #[clic(positional, default, value_hint = "path")]
    pub files: Vec<PathBuf>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use clic::{ErrorKind, Outcome, ParseOptions};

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
            ParseOptions::new().with_stdin(r#"{"sort_keys": true, "indent": 4}"#),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert!(parsed.value.compact_output);
        assert!(parsed.value.sort_keys);
        assert_eq!(parsed.value.indent, Some(2));
        assert_eq!(
            parsed.value.pointer,
            Some(JsonPointer(vec!["items".into(), "0".into(), "name".into()]))
        );
        assert_eq!(parsed.value.filter, ".items[]");
        assert_eq!(parsed.value.files, [PathBuf::from("a.json")]);

        let help = clic::render_help::<JqCli>();
        assert!(
            help.starts_with("JSON stream filter and formatter."),
            "{help}"
        );
        assert!(help.contains("jq -c '.items[]' data.json"), "{help}");
    }

    #[test]
    fn jq_rejects_non_config_field_in_stdin_and_bad_json_pointer() {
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
    }
}
