//! Integration test suite covering 20 famous CLI models with orthogonal
//! `clic` feature combinations.

#![cfg(all(feature = "derive", feature = "toml", feature = "json"))]

#[path = "famous_clis/mod.rs"]
mod famous_clis;

use std::ffi::OsString;

use clic::ErrorKind;
use famous_clis::RunResult;

#[test]
fn all_twenty_famous_clis_render_help_and_version() {
    assert_eq!(famous_clis::TOOLS.len(), 20);

    for &tool in famous_clis::TOOLS {
        let RunResult::Exit { stdout: help, code } =
            famous_clis::dispatch(tool, vec![OsString::from("--help")], Vec::new())
                .unwrap_or_else(|e| panic!("{tool} --help failed: {e}"))
        else {
            panic!("{tool} --help did not return Exit");
        };
        assert_eq!(code, 0, "{tool} --help exit code");
        assert!(help.contains(&format!("Usage: {tool}")), "{tool}: {help}");

        let RunResult::Exit { stdout: ver, code } =
            famous_clis::dispatch(tool, vec![OsString::from("--version")], Vec::new())
                .unwrap_or_else(|e| panic!("{tool} --version failed: {e}"))
        else {
            panic!("{tool} --version did not return Exit");
        };
        assert_eq!(code, 0, "{tool} --version exit code");
        assert!(ver.starts_with(&format!("{tool} ")), "{tool}: {ver}");
    }

    let err = famous_clis::dispatch("unknown-cli", Vec::new(), Vec::new()).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Usage);

    let RunResult::Run { debug, warnings } = famous_clis::dispatch(
        "tar",
        vec![OsString::from("-czvf"), OsString::from("out.tar.gz")],
        Vec::new(),
    )
    .unwrap() else {
        panic!("expected Run");
    };
    assert!(debug.contains("TarCli"), "{debug}");
    assert!(debug.contains("out.tar.gz"), "{debug}");
    assert!(warnings.is_empty());
}

#[test]
fn all_twenty_famous_clis_emit_valid_json_schema_and_completions() {
    use clic::format::ConfigFormat;
    use clic::format::json::JsonFormat;
    use clic::tree::Origin;
    use std::path::PathBuf;

    let prefixed = ["kubectl", "rsync"];
    let no_config_tools = ["tar", "dd", "find"];
    for &tool in famous_clis::TOOLS {
        let schema_flag = if prefixed.contains(&tool) {
            "--clic-print-schema"
        } else {
            "--print-schema"
        };
        if no_config_tools.contains(&tool) {
            let err = famous_clis::dispatch(tool, vec![OsString::from(schema_flag)], Vec::new())
                .unwrap_err();
            assert_eq!(
                err.kind(),
                ErrorKind::Usage,
                "{tool} should disable {schema_flag}"
            );
        } else {
            let RunResult::Exit {
                stdout: schema,
                code,
            } = famous_clis::dispatch(tool, vec![OsString::from(schema_flag)], Vec::new())
                .unwrap_or_else(|e| panic!("{tool} {schema_flag} failed: {e}"))
            else {
                panic!("{tool} {schema_flag} did not return Exit");
            };
            assert_eq!(code, 0, "{tool} schema exit code");
            let origin = Origin::file(
                format!("{tool}.schema.json"),
                PathBuf::from("."),
                schema.clone(),
            );
            let parsed = JsonFormat
                .parse(&origin, &schema)
                .unwrap_or_else(|e| panic!("{tool} emitted invalid JSON Schema: {e}\n{schema}"));
            assert!(parsed.contains_key("$schema"), "{tool} missing $schema");
        }

        #[cfg(feature = "completions")]
        {
            let comp_flag = if prefixed.contains(&tool) {
                "--clic-completions"
            } else {
                "--completions"
            };
            for shell in ["bash", "zsh", "fish"] {
                let RunResult::Exit {
                    stdout: script,
                    code,
                } = famous_clis::dispatch(
                    tool,
                    vec![OsString::from(comp_flag), OsString::from(shell)],
                    Vec::new(),
                )
                .unwrap_or_else(|e| panic!("{tool} {comp_flag} {shell} failed: {e}"))
                else {
                    panic!("{tool} {comp_flag} {shell} did not return Exit");
                };
                assert_eq!(code, 0, "{tool} {shell} completion exit code");
                assert!(!script.is_empty(), "{tool} {shell} completion empty");
            }
        }
    }
}
