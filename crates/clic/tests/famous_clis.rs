//! Integration test suite covering 20 famous CLI models with orthogonal
//! `clic` feature combinations.

#![cfg(all(feature = "derive", feature = "toml", feature = "json"))]

#[path = "famous_clis/mod.rs"]
mod famous_clis;

use std::ffi::OsString;

use clic::{ErrorKind, Outcome};

#[test]
fn all_twenty_famous_clis_render_help_and_version() {
    assert_eq!(famous_clis::TOOLS.len(), 20);

    for &tool in famous_clis::TOOLS {
        let Outcome::Exit {
            stdout: help, code, ..
        } = famous_clis::dispatch(tool, vec![OsString::from("--help")], Vec::new())
            .unwrap_or_else(|e| panic!("{tool} --help failed: {e}"))
        else {
            panic!("{tool} --help did not return Exit");
        };
        assert_eq!(code, 0, "{tool} --help exit code");
        assert!(help.contains(&format!("Usage: {tool}")), "{tool}: {help}");

        let Outcome::Exit {
            stdout: ver, code, ..
        } = famous_clis::dispatch(tool, vec![OsString::from("--version")], Vec::new())
            .unwrap_or_else(|e| panic!("{tool} --version failed: {e}"))
        else {
            panic!("{tool} --version did not return Exit");
        };
        assert_eq!(code, 0, "{tool} --version exit code");
        assert!(ver.starts_with(&format!("{tool} ")), "{tool}: {ver}");
    }

    let err = famous_clis::dispatch("unknown-cli", Vec::new(), Vec::new()).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Usage);

    let Outcome::Run(parsed) = famous_clis::dispatch(
        "tar",
        vec![OsString::from("-czvf"), OsString::from("out.tar.gz")],
        Vec::new(),
    )
    .unwrap() else {
        panic!("expected Run");
    };
    assert!(parsed.value.contains("TarCli"), "{}", parsed.value);
    assert!(parsed.value.contains("out.tar.gz"), "{}", parsed.value);
    assert!(parsed.warnings.is_empty());
}

#[test]
fn all_twenty_famous_clis_emit_valid_json_schema_and_completions() {
    use clic::format::ConfigFormat;
    use clic::format::json::JsonFormat;
    use clic::tree::Origin;
    use std::path::PathBuf;

    let prefixed = ["curl", "docker", "kubectl", "rsync"];
    let no_config_tools = ["tar", "dd", "find"];
    #[cfg(feature = "completions")]
    let have_bash = std::process::Command::new("bash")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    #[cfg(feature = "completions")]
    let have_zsh = std::process::Command::new("zsh")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    #[cfg(feature = "completions")]
    let have_fish = std::process::Command::new("fish")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    for &tool in famous_clis::TOOLS {
        let schema_flag = if prefixed.contains(&tool) {
            "--clic-print-schema"
        } else {
            "--print-schema"
        };
        if no_config_tools.contains(&tool) {
            for disabled in [schema_flag, "--print-config", "--print-config-diff"] {
                let err = famous_clis::dispatch(tool, vec![OsString::from(disabled)], Vec::new())
                    .unwrap_err();
                assert_eq!(
                    err.kind(),
                    ErrorKind::Usage,
                    "{tool} should disable {disabled}"
                );
            }
        } else {
            let Outcome::Exit {
                stdout: schema,
                code,
                ..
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
                let Outcome::Exit {
                    stdout: script,
                    code,
                    ..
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

                let check_shell = match shell {
                    "bash" if have_bash => Some("bash"),
                    "zsh" if have_zsh => Some("zsh"),
                    "fish" if have_fish => Some("fish"),
                    _ => None,
                };
                if let Some(bin) = check_shell {
                    use std::io::Write;
                    use std::process::{Command, Stdio};

                    let mut child = Command::new(bin)
                        .arg("-n")
                        .stdin(Stdio::piped())
                        .stdout(Stdio::piped())
                        .stderr(Stdio::piped())
                        .spawn()
                        .unwrap_or_else(|e| panic!("failed to spawn {bin} -n: {e}"));
                    child
                        .stdin
                        .take()
                        .unwrap()
                        .write_all(script.as_bytes())
                        .unwrap();
                    let out = child.wait_with_output().unwrap();
                    assert!(
                        out.status.success(),
                        "{tool} {shell} completion failed `{bin} -n`: {}",
                        String::from_utf8_lossy(&out.stderr)
                    );
                }
            }
        }
    }
}
