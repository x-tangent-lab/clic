//! Integration tests for `clic-ffi`: Rust JSON API (`run_json`,
//! `validate_json`) and raw C-ABI symbols (`clic_run`, `clic_validate`,
//! `clic_free`).

#![cfg(feature = "json")]

use std::ffi::{CStr, CString};
#[cfg(feature = "toml")]
use std::fs;
use std::path::PathBuf;
#[cfg(feature = "toml")]
use std::time::{SystemTime, UNIX_EPOCH};

use clic::format::ConfigFormat;
use clic::format::json::JsonFormat;
use clic::tree::{Node, Origin, Scalar, Table};
#[cfg(feature = "toml")]
use clic_ffi::run_json;
use clic_ffi::{clic_free, clic_run, clic_validate, validate_json};

#[cfg(feature = "toml")]
fn temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("clic-ffi-{label}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn parse_json(text: &str) -> Table {
    let origin = Origin::file("<resp>", PathBuf::new(), text.to_owned());
    JsonFormat.parse(&origin, text).unwrap()
}

fn str_field<'a>(t: &'a Table, k: &str) -> &'a str {
    match &t[k].node {
        Node::Scalar(Scalar::String(s)) => s.as_str(),
        other => panic!("expected string at `{k}`, got {other:?}"),
    }
}

#[cfg(feature = "toml")]
const SVC_SCHEMA: &str = r#"{
    "name": "svc",
    "version": "1.0.0",
    "about": "FFI test service.",
    "discover": { "local": true },
    "meta": { "prefix": "clic", "unset": "clear" },
    "fields": [
        { "name": "verbosity", "pack": "verbosity" },
        { "name": "color", "pack": "color" },
        {
            "name": "token",
            "type": { "kind": "secret", "inner": { "kind": "string" } },
            "env": { "mode": "custom", "value": "API_TOKEN" },
            "doc": "API access token"
        },
        {
            "name": "unset",
            "type": { "kind": "optional", "inner": { "kind": "string" } },
            "doc": "User field freed by meta.unset rename"
        }
    ],
    "subcommands": [
        {
            "name": "serve",
            "about": "Run server",
            "fields": [
                {
                    "name": "port",
                    "short": "p",
                    "type": { "kind": "int", "bits": "u16" },
                    "has_default": true,
                    "default_value": 8080,
                    "constraints": [
                        { "kind": "min_int", "value": 1 },
                        { "kind": "max_int", "value": 65535 }
                    ]
                },
                {
                    "name": "routes",
                    "type": {
                        "kind": "map",
                        "inner": {
                            "kind": "struct",
                            "fields": [
                                { "name": "target", "type": { "kind": "string" }, "constraints": [{ "kind": "non_empty" }] },
                                { "name": "tls", "type": { "kind": "bool" } }
                            ]
                        }
                    },
                    "has_default": true,
                    "default_value": {}
                }
            ]
        },
        { "name": "status", "about": "Check status" }
    ],
    "subcommand_required": true
}"#;

#[cfg(feature = "toml")]
#[test]
fn ffi_runs_full_pipeline_packs_secrets_meta_renames_and_print_config() {
    {
        let dir = temp_dir("full");
        fs::write(
            dir.join("svc.toml"),
            "[serve]\nport = 7000\n[serve.routes.web]\ntarget = \"127.0.0.1:80\"\n[serve.routes.old]\ntarget = \"127.0.0.1:1\"\n",
        )
        .unwrap();

        let req = format!(
            r#"{{
                "schema": {SVC_SCHEMA},
                "args": ["-vv", "--color", "always", "--unset", "draft", "serve", "--routes.web.tls=true", "--clear", "routes.old"],
                "env": [["API_TOKEN", "top-secret"], ["SVC_SERVE__ROUTES__API__TARGET", "127.0.0.1:9000"], ["SVC_SERVE__PROT", "1"]],
                "cwd": {:?}
            }}"#,
            dir.to_string_lossy()
        );
        let resp = parse_json(&run_json(&req));
        assert_eq!(str_field(&resp, "status"), "run");

        let Node::Table(values) = &resp["values"].node else {
            panic!("expected values object");
        };
        assert_eq!(str_field(values, "verbosity"), "debug");
        assert_eq!(str_field(values, "color"), "always");
        assert_eq!(str_field(values, "token"), "top-secret");
        assert_eq!(str_field(values, "unset"), "draft");

        let Node::Table(serve) = &values["serve"].node else {
            panic!("expected serve object");
        };
        assert_eq!(serve["port"].node, Node::Scalar(Scalar::Int(7000)));
        let Node::Table(routes) = &serve["routes"].node else {
            panic!("expected routes object");
        };
        assert!(!routes.contains_key("old"));
        assert!(routes.contains_key("api"));
        let Node::Table(web) = &routes["web"].node else {
            panic!("expected web route");
        };
        assert_eq!(web["tls"].node, Node::Scalar(Scalar::Bool(true)));

        let Node::List(warnings) = &resp["warnings"].node else {
            panic!("expected warnings list");
        };
        assert_eq!(warnings.len(), 1);

        // `--clic-print-config` exits cleanly with redacted secret.
        let print_req = format!(
            r#"{{
                "schema": {SVC_SCHEMA},
                "args": ["--clic-print-config", "serve"],
                "env": [["API_TOKEN", "top-secret"]],
                "cwd": {:?}
            }}"#,
            dir.to_string_lossy()
        );
        let print_resp = parse_json(&run_json(&print_req));
        assert_eq!(str_field(&print_resp, "status"), "exit");
        assert_eq!(print_resp["code"].node, Node::Scalar(Scalar::Int(0)));
        let stdout = str_field(&print_resp, "stdout");
        assert!(stdout.contains("token = \"<redacted>\""), "{stdout}");
        assert!(!stdout.contains("top-secret"), "{stdout}");

        // Secret passed via CLI is refused and does not leak in diagnostics.
        let bad_secret = format!(
            r#"{{
                "schema": {SVC_SCHEMA},
                "args": ["--token=LEAKED_SECRET", "status"],
                "env": [],
                "cwd": {:?}
            }}"#,
            dir.to_string_lossy()
        );
        let err = parse_json(&run_json(&bad_secret));
        assert_eq!(str_field(&err, "status"), "error");
        assert_eq!(str_field(&err, "kind"), "operation");
        assert!(!str_field(&err, "message").contains("LEAKED_SECRET"));

        let _ = fs::remove_dir_all(&dir);
    }
}

#[test]
fn ffi_supports_bare_overrides_mock_prompts_validate_and_raw_c_abi() {
    let bare_schema = r#"{
        "name": "kv",
        "overrides": "bare",
        "interactive": true,
        "fields": [
            {
                "name": "port",
                "type": { "kind": "int", "bits": "u16" },
                "constraints": [{ "kind": "min_int", "value": 1 }, { "kind": "max_int", "value": 65535 }]
            },
            {
                "name": "unset",
                "type": { "kind": "optional", "inner": { "kind": "string" } }
            },
            {
                "name": "alpha",
                "type": { "kind": "optional", "inner": { "kind": "string" } },
                "conflicts_with": ["beta"]
            },
            {
                "name": "beta",
                "type": { "kind": "optional", "inner": { "kind": "string" } }
            }
        ]
    }"#;

    // 1. Bare mode + mock prompt re-prompting on out-of-range value.
    let run_req = format!(
        r#"{{
            "schema": {bare_schema},
            "args": ["unset=kept"],
            "env": [],
            "mock_prompts": ["0", "8080"]
        }}"#
    );
    let c_in = CString::new(run_req).unwrap();
    let c_out = unsafe { clic_run(c_in.as_ptr()) };
    let text = unsafe { CStr::from_ptr(c_out) }
        .to_str()
        .unwrap()
        .to_owned();
    unsafe { clic_free(c_out) };

    let resp = parse_json(&text);
    assert_eq!(str_field(&resp, "status"), "run", "{text}");
    let Node::Table(values) = &resp["values"].node else {
        panic!("expected values");
    };
    assert_eq!(values["port"].node, Node::Scalar(Scalar::Int(8080)));
    assert_eq!(str_field(values, "unset"), "kept");

    // 2. Direct `clic_validate` collects constraint and conflict errors.
    let val_req = format!(
        r#"{{
            "schema": {bare_schema},
            "values": {{ "port": 0, "unset": null, "alpha": "a", "beta": "b" }}
        }}"#
    );
    let c_val_in = CString::new(val_req).unwrap();
    let c_val_out = unsafe { clic_validate(c_val_in.as_ptr()) };
    let val_text = unsafe { CStr::from_ptr(c_val_out) }
        .to_str()
        .unwrap()
        .to_owned();
    unsafe { clic_free(c_val_out) };

    let val_resp = parse_json(&val_text);
    assert_eq!(str_field(&val_resp, "status"), "error", "{val_text}");
    assert_eq!(str_field(&val_resp, "kind"), "validation");
    let msg = str_field(&val_resp, "message");
    assert!(msg.contains("at least 1"), "{msg}");
    assert!(
        msg.contains("`alpha` cannot be used together with `beta`"),
        "{msg}"
    );

    // 3. Valid direct payload passes `validate_json`.
    let ok_req = format!(
        r#"{{
            "schema": {bare_schema},
            "values": {{ "port": 8080, "unset": null, "alpha": "a", "beta": null }}
        }}"#
    );
    let ok_resp = parse_json(&validate_json(&ok_req));
    assert_eq!(str_field(&ok_resp, "status"), "ok");
}
