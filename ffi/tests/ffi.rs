//! Integration tests for `clic-ffi`: Rust JSON API (`run_json`,
//! `validate_json`) and raw C-ABI symbols (`clic_run`, `clic_validate`,
//! `clic_free`).

#![cfg(feature = "json")]

use std::ffi::{CStr, CString, c_char, c_void};
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use clic::format::ConfigFormat;
use clic::format::json::JsonFormat;
use clic::tree::{Node, Origin, Scalar, Table};
use clic_ffi::{
    ABI_VERSION, ClicHooks, ClicSchema, ClicWriteResult, clic_abi_version, clic_compile_schema,
    clic_free, clic_free_schema, clic_run, clic_run_compiled, clic_run_with_hooks, clic_validate,
    clic_validate_compiled, clic_validate_with_hooks, run_json, validate_json,
};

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
        let Node::Table(warn_obj) = &warnings[0].node else {
            panic!("expected structured warning object");
        };
        assert_eq!(
            warn_obj["kind"].node,
            Node::Scalar(Scalar::String("unknown_env".into()))
        );
        assert_eq!(
            warn_obj["origin"].node,
            Node::Scalar(Scalar::String("env SVC_SERVE__PROT".into()))
        );
        let Node::Scalar(Scalar::String(warn_msg)) = &warn_obj["message"].node else {
            panic!("expected warning message");
        };
        assert!(warn_msg.contains("SVC_SERVE__PORT"), "{warn_msg}");
        let Node::Scalar(Scalar::String(warn_fmt)) = &warn_obj["formatted"].node else {
            panic!("expected formatted warning");
        };
        assert!(
            warn_fmt.starts_with("warning: env SVC_SERVE__PROT:"),
            "{warn_fmt}"
        );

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
    assert_eq!(clic_abi_version(), ABI_VERSION);

    // 4. Direct validation rejects invalid unit enum variants without leaking secrets.
    let enum_schema = r#"{
        "name": "e",
        "fields": [
            { "name": "pin", "type": { "kind": "secret", "inner": { "kind": "int", "bits": "i64" } }, "constraints": [{ "kind": "min_int", "value": 100 }] },
            { "name": "mode", "type": { "kind": "enum", "variants": [{ "name": "fast" }, { "name": "safe" }] } }
        ]
    }"#;
    let enum_val =
        format!(r#"{{ "schema": {enum_schema}, "values": {{ "pin": 42, "mode": "fas" }} }}"#);
    let enum_resp = parse_json(&validate_json(&enum_val));
    assert_eq!(str_field(&enum_resp, "status"), "error");
    let emsg = str_field(&enum_resp, "message");
    assert!(emsg.contains("did you mean `fast`"), "{emsg}");
    assert!(
        !emsg.contains("42"),
        "secret leaked in validate error: {emsg}"
    );
    assert!(!emsg.contains("\"schema\""), "raw FFI JSON leaked: {emsg}");

    // 5. `use_process_env: true` reads directly from the host process environment.
    if let Ok(expected_path) = std::env::var("PATH") {
        let env_req = r#"{
            "schema": {
                "name": "procenv",
                "fields": [
                    { "name": "sys_path", "type": { "kind": "string" }, "env": { "mode": "custom", "value": "PATH" } }
                ]
            },
            "args": [],
            "use_process_env": true
        }"#;
        let env_resp = parse_json(&run_json(env_req));
        assert_eq!(str_field(&env_resp, "status"), "run", "{env_resp:?}");
        let Node::Table(vals) = &env_resp["values"].node else {
            panic!("expected values");
        };
        assert_eq!(str_field(vals, "sys_path"), expected_path);
    }
}

#[test]
fn ffi_hooks_support_custom_format_custom_prompter_and_live_validators() {
    struct HookState {
        answers: std::collections::VecDeque<String>,
        reported_errors: Vec<String>,
    }

    unsafe extern "C" fn prompt_cb(
        user_data: *mut c_void,
        req_json: *const c_char,
        write_res: ClicWriteResult,
        rust_ctx: *mut c_void,
    ) {
        let state = unsafe { &mut *(user_data as *mut HookState) };
        let req = parse_json(unsafe { CStr::from_ptr(req_json) }.to_str().unwrap());
        let resp = match str_field(&req, "op") {
            "is_interactive" => r#"{"ok":true}"#.to_owned(),
            "prompt_line" | "prompt_secret" => match state.answers.pop_front() {
                Some(ans) => format!(r#"{{"ok":{ans:?}}}"#),
                None => r#"{"ok":null}"#.to_owned(),
            },
            "report_error" => {
                state
                    .reported_errors
                    .push(str_field(&req, "message").to_owned());
                "{}".to_owned()
            }
            _ => "{}".to_owned(),
        };
        unsafe { write_res(rust_ctx, resp.as_ptr().cast::<c_char>(), resp.len()) };
    }

    unsafe extern "C" fn format_cb(
        _user_data: *mut c_void,
        req_json: *const c_char,
        write_res: ClicWriteResult,
        rust_ctx: *mut c_void,
    ) {
        let req = parse_json(unsafe { CStr::from_ptr(req_json) }.to_str().unwrap());
        let text = str_field(&req, "text");
        let mut entries = Vec::new();
        for line in text.lines().filter(|l| !l.trim().is_empty()) {
            if let Some((k, v)) = line.split_once('=') {
                entries.push(format!("{:?}:{:?}", k.trim(), v.trim()));
            }
        }
        let resp = format!(r#"{{"ok":{{{}}}}}"#, entries.join(","));
        unsafe { write_res(rust_ctx, resp.as_ptr().cast::<c_char>(), resp.len()) };
    }

    unsafe extern "C" fn validate_cb(
        _user_data: *mut c_void,
        req_json: *const c_char,
        write_res: ClicWriteResult,
        rust_ctx: *mut c_void,
    ) {
        let req = parse_json(unsafe { CStr::from_ptr(req_json) }.to_str().unwrap());
        let resp = match (str_field(&req, "id"), &req["value"].node) {
            ("even", Node::Scalar(Scalar::Int(n))) if n % 2 != 0 => {
                format!(r#"{{"err":"{n} must be even"}}"#)
            }
            _ => r#"{"ok":true}"#.to_owned(),
        };
        unsafe { write_res(rust_ctx, resp.as_ptr().cast::<c_char>(), resp.len()) };
    }

    let dir = temp_dir("hooks");
    let sub = dir.join("cfg");
    fs::create_dir_all(&sub).unwrap();
    fs::write(sub.join("app.kv"), "root = public\n").unwrap();

    let schema = r#"{
        "name": "hooked",
        "interactive": true,
        "fields": [
            { "name": "root", "type": { "kind": "path" } },
            {
                "name": "workers",
                "type": { "kind": "int", "bits": "i64" },
                "constraints": [{ "kind": "min_int", "value": 2 }, { "kind": "max_int", "value": 16 }],
                "validator": "even"
            },
            { "name": "token", "type": { "kind": "secret", "inner": { "kind": "string" } } }
        ]
    }"#;

    let mut state = HookState {
        answers: ["99", "5", "4", "s3cr3t"]
            .into_iter()
            .map(str::to_owned)
            .collect(),
        reported_errors: Vec::new(),
    };
    let hooks = ClicHooks {
        user_data: (&mut state as *mut HookState).cast::<c_void>(),
        prompt_cb: Some(prompt_cb),
        format_cb: Some(format_cb),
        validate_cb: Some(validate_cb),
        ..ClicHooks::new()
    };

    let req = format!(
        r#"{{
            "schema": {schema},
            "args": ["-c", "cfg/app.kv"],
            "env": [],
            "cwd": {:?},
            "custom_formats": [{{ "id": "kv", "extensions": ["kv"] }}],
            "custom_prompter": true
        }}"#,
        dir.to_string_lossy()
    );
    let c_in = CString::new(req).unwrap();
    let c_out = unsafe { clic_run_with_hooks(c_in.as_ptr(), &hooks) };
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
    assert_eq!(
        str_field(values, "root"),
        sub.join("public").to_string_lossy()
    );
    assert_eq!(values["workers"].node, Node::Scalar(Scalar::Int(4)));
    assert_eq!(str_field(values, "token"), "s3cr3t");
    assert_eq!(state.reported_errors.len(), 2);
    assert!(state.reported_errors[0].contains("at most 16"));
    assert!(state.reported_errors[1].contains("5 must be even"));

    // Direct `clic_validate_with_hooks` also invokes the host validator callback.
    let val_req = format!(
        r#"{{ "schema": {schema}, "values": {{ "root": "/tmp", "workers": 7, "token": "ok" }} }}"#
    );
    let c_val = CString::new(val_req).unwrap();
    let c_val_out = unsafe { clic_validate_with_hooks(c_val.as_ptr(), &hooks) };
    let val_text = unsafe { CStr::from_ptr(c_val_out) }
        .to_str()
        .unwrap()
        .to_owned();
    unsafe { clic_free(c_val_out) };

    let val_resp = parse_json(&val_text);
    assert_eq!(str_field(&val_resp, "status"), "error", "{val_text}");
    assert!(str_field(&val_resp, "message").contains("7 must be even"));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn ffi_supports_source_controls_remaps_and_collision_validation() {
    let dir = temp_dir("source_remap");
    fs::write(
        dir.join("cfg.json"),
        r#"{"allowed": "from-file", "blocked": "nope"}"#,
    )
    .unwrap();

    // 1. Global `no_config` without opt-ins frees `-c` / `--config` for user fields.
    let free_cfg_schema = r#"{
        "name": "nocfg",
        "no_config": true,
        "fields": [
            { "name": "config", "short": "c", "type": { "kind": "string" }, "has_default": true, "default_value": "d" }
        ]
    }"#;
    let resp = parse_json(&run_json(&format!(
        r#"{{ "schema": {free_cfg_schema}, "args": ["-c", "user-val"], "env": [] }}"#
    )));
    assert_eq!(str_field(&resp, "status"), "run");
    let Node::Table(vals) = &resp["values"].node else {
        panic!("expected values");
    };
    assert_eq!(str_field(vals, "config"), "user-val");

    // 2. Global `no_config` + `no_cli` with opt-ins & combined source mask object.
    let opt_schema = r#"{
        "name": "optapp",
        "no_cli": true,
        "no_config": true,
        "fields": [
            { "name": "allowed", "type": { "kind": "string" }, "config": true, "has_default": true, "default_value": "a" },
            { "name": "blocked", "type": { "kind": "string" }, "cli": true, "has_default": true, "default_value": "b" },
            { "name": "combo", "type": { "kind": "string" }, "source": { "cli": false, "config": false, "env": true, "prompt": false }, "has_default": true, "default_value": "c" }
        ]
    }"#;
    let err_cfg = parse_json(&run_json(&format!(
        r#"{{ "schema": {opt_schema}, "args": ["-c", "cfg.json"], "env": [], "cwd": {:?} }}"#,
        dir.to_string_lossy()
    )));
    assert_eq!(str_field(&err_cfg, "status"), "error");
    assert_eq!(str_field(&err_cfg, "kind"), "operation");
    assert!(str_field(&err_cfg, "message").contains("blocked"));

    // 3. Remaps: concrete leaf + short + exclusive, and `{1}.{2}` => `other.{2}.{1}`.
    let remap_schema = r#"{
        "name": "proxy",
        "remaps": [
            { "from": "forwards.web.to", "to": "to", "short": "t", "exclusive": true },
            { "from": "forwards.{1}.{2}", "to": "other.{2}.{1}" }
        ],
        "fields": [
            {
                "name": "forwards",
                "type": {
                    "kind": "map",
                    "inner": {
                        "kind": "struct",
                        "fields": [
                            { "name": "listen", "type": { "kind": "string" }, "has_default": true, "default_value": "0.0.0.0:0" },
                            { "name": "to", "type": { "kind": "string" }, "has_default": true, "default_value": "127.0.0.1:80" }
                        ]
                    }
                },
                "has_default": true,
                "default_value": {}
            },
            {
                "name": "other",
                "type": {
                    "kind": "struct",
                    "fields": [
                        { "name": "host", "type": { "kind": "string" }, "has_default": true, "default_value": "localhost" }
                    ]
                }
            }
        ]
    }"#;
    let ok = parse_json(&run_json(&format!(
        r#"{{ "schema": {remap_schema}, "args": ["-t", "10.0.0.1:80", "--other.listen.api", "0.0.0.0:9000", "--other.host", "edge"], "env": [] }}"#
    )));
    assert_eq!(str_field(&ok, "status"), "run");
    let Node::Table(vals) = &ok["values"].node else {
        panic!("expected values");
    };
    let Node::Table(fwds) = &vals["forwards"].node else {
        panic!("expected forwards map");
    };
    let Node::Table(web) = &fwds["web"].node else {
        panic!("expected web");
    };
    assert_eq!(str_field(web, "to"), "10.0.0.1:80");
    let Node::Table(api) = &fwds["api"].node else {
        panic!("expected api");
    };
    assert_eq!(str_field(api, "listen"), "0.0.0.0:9000");

    // Exclusive canonical path rejected with hint to `--to`.
    let excl = parse_json(&run_json(&format!(
        r#"{{ "schema": {remap_schema}, "args": ["--forwards.web.to", "bad"], "env": [] }}"#
    )));
    assert_eq!(str_field(&excl, "status"), "error");
    assert_eq!(str_field(&excl, "kind"), "usage");
    assert!(str_field(&excl, "message").contains("--to"));

    // Schema collision: leading dynamic wildcard `forwards.* => *` fails validation.
    let bad_remap = r#"{
        "name": "bad",
        "remaps": [{ "from": "forwards.*", "to": "*" }],
        "fields": [
            { "name": "forwards", "type": { "kind": "map", "inner": { "kind": "string" } }, "has_default": true, "default_value": {} }
        ]
    }"#;
    let bad_resp = parse_json(&run_json(&format!(
        r#"{{ "schema": {bad_remap}, "args": [], "env": [] }}"#
    )));
    assert_eq!(str_field(&bad_resp, "status"), "error");
    assert_eq!(str_field(&bad_resp, "kind"), "usage");
    assert!(str_field(&bad_resp, "message").contains("dynamic"));

    // 4. Dotted value on plain `--flag=val.with.dot`, quoted map key with escaped quote,
    //    and `--print-config json` expanding defaulted nested struct as a table and round-tripping.
    let dot_ok = parse_json(&run_json(&format!(
        r#"{{ "schema": {remap_schema}, "args": ["--to=10.0.0.1:80", "--forwards.\"a\\\"b.c\".to=10.0.0.9:80"], "env": [] }}"#
    )));
    assert_eq!(str_field(&dot_ok, "status"), "run");
    let Node::Table(dot_vals) = &dot_ok["values"].node else {
        panic!("expected values");
    };
    let Node::Table(dot_fwds) = &dot_vals["forwards"].node else {
        panic!("expected forwards");
    };
    let Node::Table(dot_quoted) = &dot_fwds["a\"b.c"].node else {
        panic!("expected escaped-quote key");
    };
    assert_eq!(str_field(dot_quoted, "to"), "10.0.0.9:80");

    let printed = parse_json(&run_json(&format!(
        r#"{{ "schema": {remap_schema}, "args": ["--to=10.0.0.1:80", "--print-config", "json"], "env": [] }}"#
    )));
    assert_eq!(str_field(&printed, "status"), "exit");
    let printed_json = str_field(&printed, "stdout");
    assert!(!printed_json.contains(": \"default\""), "{printed_json}");
    assert!(
        printed_json.contains("\"host\": \"localhost\""),
        "{printed_json}"
    );
    let rt_path = dir.join("rt.json");
    fs::write(&rt_path, printed_json).unwrap();
    let rt_resp = parse_json(&run_json(&format!(
        r#"{{ "schema": {remap_schema}, "args": ["-c", {:?}], "env": [] }}"#,
        rt_path.to_str().unwrap()
    )));
    assert_eq!(str_field(&rt_resp, "status"), "run");
    let Node::Table(rt_vals) = &rt_resp["values"].node else {
        panic!("expected roundtrip values");
    };
    let Node::Table(rt_other) = &rt_vals["other"].node else {
        panic!("expected roundtrip nested struct table");
    };
    assert_eq!(str_field(rt_other, "host"), "localhost");

    // 5. Configurable `redacted` sentinel, omitting config-restricted fields from
    //    `--print-config`, placeholder rejection on load vs env override, and empty-marker rejection.
    let bad_redacted = parse_json(&run_json(
        r#"{
            "schema": {
                "name": "badred",
                "redacted": "",
                "fields": [{ "name": "host", "type": { "kind": "string" }, "has_default": true, "default_value": "a" }]
            },
            "args": [],
            "env": []
        }"#,
    ));
    assert_eq!(str_field(&bad_redacted, "status"), "error");
    assert_eq!(str_field(&bad_redacted, "kind"), "usage");
    assert!(str_field(&bad_redacted, "message").contains("redacted"));

    let redacted_schema = r#"{
        "name": "secffi",
        "redacted": "__MASK__",
        "fields": [
            { "name": "verbosity", "pack": "verbosity" },
            { "name": "ephemeral", "type": { "kind": "optional", "inner": { "kind": "string" } }, "source": "no_config" },
            { "name": "token", "type": { "kind": "secret", "inner": { "kind": "string" } }, "env": { "mode": "custom", "value": "SECFFI_TOKEN" } },
            { "name": "raw_secret", "type": { "kind": "string" }, "secret": true, "env": { "mode": "custom", "value": "SECFFI_RAW" }, "has_default": true, "default_value": "init" }
        ]
    }"#;
    let sec_print = parse_json(&run_json(&format!(
        r#"{{ "schema": {redacted_schema}, "args": ["-vv", "--ephemeral=tmp", "--print-config", "json"], "env": [["SECFFI_TOKEN", "<redacted>"], ["SECFFI_RAW", "raw-val"]] }}"#
    )));
    assert_eq!(str_field(&sec_print, "status"), "exit");
    let sec_json = str_field(&sec_print, "stdout");
    assert!(!sec_json.contains("\"verbose\""), "{sec_json}");
    assert!(!sec_json.contains("\"ephemeral\""), "{sec_json}");
    assert!(sec_json.contains("\"__MASK__\""), "{sec_json}");
    assert!(!sec_json.contains("<redacted>"), "{sec_json}");
    assert!(!sec_json.contains("raw-val"), "{sec_json}");

    let sec_path = dir.join("sec.json");
    fs::write(&sec_path, sec_json).unwrap();

    // Reloading without env must reject both `token` and `raw_secret` placeholders.
    let sec_fail = parse_json(&run_json(&format!(
        r#"{{ "schema": {redacted_schema}, "args": ["-c", {:?}], "env": [] }}"#,
        sec_path.to_str().unwrap()
    )));
    assert_eq!(str_field(&sec_fail, "status"), "error");
    assert_eq!(str_field(&sec_fail, "kind"), "validation");
    assert!(str_field(&sec_fail, "message").contains("__MASK__"));

    // Overriding via env succeeds, including a real secret literally equal to `"<redacted>"`.
    let sec_ok = parse_json(&run_json(&format!(
        r#"{{ "schema": {redacted_schema}, "args": ["-c", {:?}], "env": [["SECFFI_TOKEN", "<redacted>"], ["SECFFI_RAW", "fresh-raw"]] }}"#,
        sec_path.to_str().unwrap()
    )));
    assert_eq!(str_field(&sec_ok, "status"), "run");
    let Node::Table(sec_vals) = &sec_ok["values"].node else {
        panic!("expected values");
    };
    assert_eq!(str_field(sec_vals, "token"), "<redacted>");
    assert_eq!(str_field(sec_vals, "raw_secret"), "fresh-raw");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn ffi_schema_cache_eviction_rejected_schemas_and_fail_closed_validator() {
    // 1. Repeatedly compiling rejected schemas must drop their arenas cleanly.
    for i in 0..120 {
        let bad = parse_json(&run_json(&format!(
            r#"{{
                "schema": {{
                    "name": "bad-{i}",
                    "fields": [
                        {{ "name": "a", "type": {{ "kind": "int", "bits": "u16" }} }},
                        {{ "name": "b", "long": "a", "type": {{ "kind": "int", "bits": "u16" }} }}
                    ]
                }},
                "args": [],
                "env": []
            }}"#
        )));
        assert_eq!(str_field(&bad, "status"), "error");
        assert_eq!(str_field(&bad, "kind"), "usage");
    }

    // 2. Compiling >64 distinct valid schemas exercises bounded cache eviction and
    //    subsequent re-compilation of evicted schemas cleanly.
    for i in 0..100 {
        let ok = parse_json(&run_json(&format!(
            r#"{{
                "schema": {{
                    "name": "evict-{i}",
                    "fields": [
                        {{ "name": "port", "type": {{ "kind": "int", "bits": "u16" }}, "has_default": true, "default_value": {port} }}
                    ]
                }},
                "args": [],
                "env": []
            }}"#,
            port = 1000 + i
        )));
        assert_eq!(str_field(&ok, "status"), "run");
    }
    let recompiled = parse_json(&run_json(
        r#"{
            "schema": {
                "name": "evict-0",
                "fields": [
                    { "name": "port", "type": { "kind": "int", "bits": "u16" }, "has_default": true, "default_value": 1000 }
                ]
            },
            "args": ["--port", "2025"],
            "env": []
        }"#,
    ));
    assert_eq!(str_field(&recompiled, "status"), "run");
    let Node::Table(vals) = &recompiled["values"].node else {
        panic!("expected values");
    };
    assert_eq!(vals["port"].node, Node::Scalar(Scalar::Int(2025)));

    // 3. A validator callback returning an empty response must fail closed.
    unsafe extern "C" fn silent_validator(
        _user_data: *mut std::ffi::c_void,
        _req_ptr: *const std::ffi::c_char,
        _write_res: ClicWriteResult,
        _rust_ctx: *mut std::ffi::c_void,
    ) {
        // Deliberately write nothing (simulating a host callback crash / BaseException).
    }

    let hooks = clic_ffi::ClicHooks {
        user_data: std::ptr::null_mut(),
        prompt_cb: None,
        format_cb: None,
        validate_cb: Some(silent_validator),
        ..clic_ffi::ClicHooks::new()
    };
    let req = CString::new(
        r#"{
            "schema": {
                "name": "silent-val",
                "fields": [
                    { "name": "n", "type": { "kind": "int", "bits": "i64" }, "validator": "v0" }
                ]
            },
            "args": ["--n", "42"],
            "env": []
        }"#,
    )
    .unwrap();
    let ptr = unsafe { clic_ffi::clic_run_with_hooks(req.as_ptr(), &hooks) };
    let out = unsafe { CStr::from_ptr(ptr) }.to_str().unwrap().to_owned();
    unsafe { clic_ffi::clic_free(ptr) };
    let resp = parse_json(&out);
    assert_eq!(str_field(&resp, "status"), "error");
    assert_eq!(str_field(&resp, "kind"), "validation");
    assert!(str_field(&resp, "message").contains("no response"), "{out}");

    // 4. Custom pack defaults, per-field `default_no_cli`, and strict default type checks.
    let pack_def_resp = parse_json(&run_json(
        r#"{
            "schema": {
                "name": "packdef",
                "fields": [
                    { "name": "verbosity", "pack": "verbosity", "default_value": "debug" },
                    { "name": "color", "pack": "color", "default_value": "always" },
                    { "name": "fmt", "pack": "format", "default_value": "json" },
                    { "name": "hidden_cli", "type": { "kind": "string" }, "has_default": true, "default_value": "ok", "default_no_cli": true }
                ]
            },
            "args": [],
            "env": []
        }"#,
    ));
    assert_eq!(str_field(&pack_def_resp, "status"), "run");
    let Node::Table(pvals) = &pack_def_resp["values"].node else {
        panic!("expected values");
    };
    assert_eq!(str_field(pvals, "verbosity"), "debug");
    assert_eq!(str_field(pvals, "color"), "always");
    assert_eq!(str_field(pvals, "fmt"), "json");
    assert_eq!(str_field(pvals, "hidden_cli"), "ok");

    let no_cli_err = parse_json(&run_json(
        r#"{
            "schema": {
                "name": "packdef",
                "fields": [
                    { "name": "hidden_cli", "type": { "kind": "string" }, "has_default": true, "default_value": "ok", "default_no_cli": true }
                ]
            },
            "args": ["--hidden-cli", "nope"],
            "env": []
        }"#,
    ));
    assert_eq!(str_field(&no_cli_err, "status"), "error");
    assert_eq!(str_field(&no_cli_err, "kind"), "usage");
    assert!(
        str_field(&no_cli_err, "help").contains("For more information, try 'packdef --help'."),
        "{no_cli_err:?}"
    );

    // Validation errors omit `help`; missing/unknown subcommands include full level help.
    assert!(!resp.contains_key("help"), "{resp:?}");
    let missing_sub = parse_json(&run_json(
        r#"{
            "schema": {
                "name": "grp",
                "subcommand_required": true,
                "subcommands": [
                    { "name": "add", "about": "Add item", "fields": [] },
                    { "name": "list", "about": "List items", "fields": [] }
                ]
            },
            "args": [],
            "env": []
        }"#,
    ));
    assert_eq!(str_field(&missing_sub, "status"), "error");
    assert_eq!(str_field(&missing_sub, "kind"), "usage");
    assert!(!str_field(&missing_sub, "message").contains("Usage:"));
    let sub_help = str_field(&missing_sub, "help");
    assert!(
        sub_help.contains("Usage: grp [OPTIONS] <COMMAND>"),
        "{sub_help}"
    );
    assert!(sub_help.contains("Commands:"), "{sub_help}");
    assert!(sub_help.contains("Add item"), "{sub_help}");

    for bad_def in [
        r#"{ "name": "p", "type": { "kind": "int", "bits": "u16" }, "has_default": true, "default_value": "8080" }"#,
        r#"{ "name": "p", "type": { "kind": "int", "bits": "u16" }, "has_default": true, "default_value": 70000 }"#,
        r#"{ "name": "s", "type": { "kind": "string" }, "has_default": true, "default_value": null }"#,
    ] {
        let err = parse_json(&run_json(&format!(
            r#"{{ "schema": {{ "name": "baddef", "fields": [{bad_def}] }}, "args": [], "env": [] }}"#
        )));
        assert_eq!(str_field(&err, "status"), "error", "{bad_def}");
        assert_eq!(str_field(&err, "kind"), "usage", "{bad_def}");
        assert!(!err.contains_key("help"), "{bad_def}: {err:?}");
    }

    // 5. `no_negate`, dotted bools, inline table merge, inactive subcommand CLI rejection,
    //    non-bool `"false"` conflicts, and nested-struct `remaps` rejection.
    let pr12_schema = r#"{
        "name": "pr12ffi",
        "fields": [
            { "name": "proxy", "type": { "kind": "bool" }, "no_negate": true },
            { "name": "no_proxy", "type": { "kind": "optional", "inner": { "kind": "string" } } },
            { "name": "tag", "type": { "kind": "optional", "inner": { "kind": "string" } }, "conflicts_with": ["other"] },
            { "name": "other", "type": { "kind": "optional", "inner": { "kind": "string" } } },
            {
                "name": "nested",
                "type": {
                    "kind": "struct",
                    "fields": [
                        { "name": "host", "type": { "kind": "string" }, "has_default": true, "default_value": "localhost" },
                        { "name": "tls", "type": { "kind": "bool" } }
                    ]
                }
            }
        ],
        "subcommands": [
            { "name": "serve", "fields": [{ "name": "port", "type": { "kind": "int", "bits": "u16" }, "has_default": true, "default_value": 8080 }] },
            { "name": "status", "fields": [] }
        ]
    }"#;
    let nested_tls_arg = if cfg!(feature = "toml") {
        "--nested={ tls = true }"
    } else if cfg!(feature = "json") {
        r#"--nested={"tls": true}"#
    } else {
        "--nested.tls"
    };
    let ok = parse_json(&run_json(&format!(
        r#"{{ "schema": {pr12_schema}, "args": ["--proxy", "--no-proxy=local", "--nested.host=db", {nested_tls_arg:?}, "status"], "env": [] }}"#
    )));
    assert_eq!(str_field(&ok, "status"), "run", "{ok:?}");
    let Node::Table(vals) = &ok["values"].node else {
        panic!("expected values");
    };
    assert_eq!(vals["proxy"].node, Node::Scalar(Scalar::Bool(true)));
    assert_eq!(str_field(vals, "no_proxy"), "local");
    let Node::Table(nested) = &vals["nested"].node else {
        panic!("expected nested");
    };
    assert_eq!(str_field(nested, "host"), "db");
    assert_eq!(nested["tls"].node, Node::Scalar(Scalar::Bool(true)));

    let str_false_conflict = parse_json(&run_json(&format!(
        r#"{{ "schema": {pr12_schema}, "args": ["--tag", "false", "--other", "x"], "env": [] }}"#
    )));
    assert_eq!(str_field(&str_false_conflict, "status"), "error");
    assert_eq!(str_field(&str_false_conflict, "kind"), "validation");

    let inactive_sub = parse_json(&run_json(&format!(
        r#"{{ "schema": {pr12_schema}, "args": ["--serve.port=9000", "status"], "env": [] }}"#
    )));
    assert_eq!(str_field(&inactive_sub, "status"), "error");
    assert_eq!(str_field(&inactive_sub, "kind"), "usage");

    let nested_remap_err = parse_json(&run_json(
        r#"{
            "schema": {
                "name": "badnestedremap",
                "fields": [{
                    "name": "inner",
                    "type": {
                        "kind": "struct",
                        "remaps": [{ "from": "port", "to": "p" }],
                        "fields": [{ "name": "port", "type": { "kind": "int", "bits": "u16" }, "has_default": true, "default_value": 8080 }]
                    }
                }]
            },
            "args": [],
            "env": []
        }"#,
    ));
    assert_eq!(str_field(&nested_remap_err, "status"), "error");
    assert_eq!(str_field(&nested_remap_err, "kind"), "usage");
}

#[test]
fn ffi_abi_v2_compiled_schema_floats_defaults_no_config_and_prompting() {
    // 1. ABI v3 version check & `ClicHooks.struct_size` guard.
    assert_eq!(ABI_VERSION, 3);
    assert_eq!(clic_abi_version(), 3);

    let bad_hooks = ClicHooks {
        struct_size: std::mem::size_of::<ClicHooks>() + 8,
        ..ClicHooks::new()
    };
    let tiny_req =
        CString::new(r#"{"schema":{"name":"sz","fields":[]},"args":[],"env":[]}"#).unwrap();
    let ptr = unsafe { clic_run_with_hooks(tiny_req.as_ptr(), &bad_hooks) };
    let out = unsafe { CStr::from_ptr(ptr) }.to_str().unwrap().to_owned();
    unsafe { clic_free(ptr) };
    let sz_resp = parse_json(&out);
    assert_eq!(str_field(&sz_resp, "status"), "error");
    assert_eq!(str_field(&sz_resp, "kind"), "usage");
    assert!(
        str_field(&sz_resp, "message").contains("struct_size"),
        "{out}"
    );

    // 2. Custom validator fails closed when no `validate_cb` hook is supplied.
    let val_schema = r#"{
        "name": "failclosed",
        "fields": [
            { "name": "n", "type": { "kind": "int", "bits": "i64" }, "validator": "v0" }
        ]
    }"#;
    let no_hook_run = parse_json(&run_json(&format!(
        r#"{{ "schema": {val_schema}, "args": ["--n", "7"], "env": [] }}"#
    )));
    assert_eq!(str_field(&no_hook_run, "status"), "error");
    assert_eq!(str_field(&no_hook_run, "kind"), "validation");
    assert!(
        str_field(&no_hook_run, "message").contains("ClicHooks"),
        "{no_hook_run:?}"
    );

    let empty_hooks = ClicHooks::new();
    let val_req_c = CString::new(format!(
        r#"{{ "schema": {val_schema}, "args": ["--n", "7"], "env": [] }}"#
    ))
    .unwrap();
    let no_cb_ptr = unsafe { clic_run_with_hooks(val_req_c.as_ptr(), &empty_hooks) };
    let no_cb_str = unsafe { CStr::from_ptr(no_cb_ptr) }
        .to_str()
        .unwrap()
        .to_owned();
    unsafe { clic_free(no_cb_ptr) };
    let no_cb_resp = parse_json(&no_cb_str);
    assert_eq!(str_field(&no_cb_resp, "status"), "error");
    assert_eq!(str_field(&no_cb_resp, "kind"), "validation");
    assert!(
        str_field(&no_cb_resp, "message").contains("validate_cb"),
        "{no_cb_str}"
    );

    let no_hook_val = parse_json(&validate_json(&format!(
        r#"{{ "schema": {val_schema}, "values": {{ "n": 7 }} }}"#
    )));
    assert_eq!(str_field(&no_hook_val, "status"), "error");
    assert_eq!(str_field(&no_hook_val, "kind"), "validation");

    // 3. `clic_compile_schema` null / invalid schema handling + reuse across calls.
    let bad_schema_c = CString::new(r#"{"name": "bad", "fields": [{"name": "p", "type": {"kind": "int", "bits": "u16"}, "has_default": true, "default_value": 99999}]}"#).unwrap();
    let null_out_ptr = unsafe { clic_compile_schema(bad_schema_c.as_ptr(), std::ptr::null_mut()) };
    let null_out_str = unsafe { CStr::from_ptr(null_out_ptr) }
        .to_str()
        .unwrap()
        .to_owned();
    unsafe { clic_free(null_out_ptr) };
    assert_eq!(str_field(&parse_json(&null_out_str), "status"), "error");

    let mut handle: *mut ClicSchema = std::ptr::null_mut();
    let bad_comp_ptr = unsafe { clic_compile_schema(bad_schema_c.as_ptr(), &mut handle) };
    let bad_comp_str = unsafe { CStr::from_ptr(bad_comp_ptr) }
        .to_str()
        .unwrap()
        .to_owned();
    unsafe { clic_free(bad_comp_ptr) };
    assert!(handle.is_null());
    assert_eq!(str_field(&parse_json(&bad_comp_str), "status"), "error");

    // Null handle to compiled entrypoints returns an error cleanly; freeing null is a no-op.
    unsafe { clic_free_schema(std::ptr::null_mut()) };
    let empty_req = CString::new(r#"{"args":[],"env":[]}"#).unwrap();
    let null_run_ptr =
        unsafe { clic_run_compiled(std::ptr::null(), empty_req.as_ptr(), std::ptr::null()) };
    let null_run_str = unsafe { CStr::from_ptr(null_run_ptr) }
        .to_str()
        .unwrap()
        .to_owned();
    unsafe { clic_free(null_run_ptr) };
    assert_eq!(str_field(&parse_json(&null_run_str), "status"), "error");

    let empty_val = CString::new(r#"{"values":{}}"#).unwrap();
    let null_val_ptr =
        unsafe { clic_validate_compiled(std::ptr::null(), empty_val.as_ptr(), std::ptr::null()) };
    let null_val_str = unsafe { CStr::from_ptr(null_val_ptr) }
        .to_str()
        .unwrap()
        .to_owned();
    unsafe { clic_free(null_val_ptr) };
    assert_eq!(str_field(&parse_json(&null_val_str), "status"), "error");

    // 4. Compiled schema covering non-finite floats, structured defaults (with secret redaction),
    //    `default_no_config` on field and pack, and interactive prompting without custom validators.
    let dir = temp_dir("abi-v2");
    let cfg_path = dir.join("cfg.json");
    fs::write(
        &cfg_path,
        r#"{ "ephemeral": "from-file", "verbosity": "debug" }"#,
    )
    .unwrap();

    let rich_schema = r#"{
        "name": "rich",
        "fields": [
            { "name": "verbosity", "pack": "verbosity", "default_no_config": true },
            { "name": "nan_def", "type": { "kind": "float", "bits": "f64" }, "has_default": true, "default_value": "NaN" },
            { "name": "inf_def", "type": { "kind": "float", "bits": "f64" }, "has_default": true, "default_value": "Infinity" },
            { "name": "bounded", "type": { "kind": "float", "bits": "f64" }, "has_default": true, "default_value": 1.5, "constraints": [{ "kind": "min_float", "value": 0.0 }, { "kind": "max_float", "value": 10.0 }] },
            { "name": "opt_f", "type": { "kind": "optional", "inner": { "kind": "float", "bits": "f64" } }, "has_default": true, "default_value": null },
            { "name": "ephemeral", "type": { "kind": "string" }, "has_default": true, "default_value": "mem", "default_no_config": true },
            {
                "name": "endpoint",
                "type": {
                    "kind": "struct",
                    "fields": [
                        { "name": "host", "type": { "kind": "string" } },
                        { "name": "port", "type": { "kind": "int", "bits": "u16" } }
                    ]
                },
                "has_default": true,
                "default_value": { "host": "127.0.0.1", "port": 9000 }
            },
            {
                "name": "target",
                "type": {
                    "kind": "enum",
                    "variants": [
                        { "name": "local" },
                        {
                            "name": "ssh",
                            "payload": {
                                "kind": "struct",
                                "fields": [{ "name": "host", "type": { "kind": "string" } }]
                            }
                        }
                    ]
                },
                "has_default": true,
                "default_value": { "variant": "ssh", "value": { "host": "box.internal" } }
            },
            {
                "name": "creds",
                "type": {
                    "kind": "secret",
                    "inner": {
                        "kind": "struct",
                        "fields": [{ "name": "token", "type": { "kind": "string" } }]
                    }
                },
                "has_default": true,
                "default_value": { "token": "super-secret-default" }
            }
        ]
    }"#;

    let rich_c = CString::new(rich_schema).unwrap();
    let comp_ptr = unsafe { clic_compile_schema(rich_c.as_ptr(), &mut handle) };
    let comp_str = unsafe { CStr::from_ptr(comp_ptr) }
        .to_str()
        .unwrap()
        .to_owned();
    unsafe { clic_free(comp_ptr) };
    assert_eq!(
        str_field(&parse_json(&comp_str), "status"),
        "ok",
        "{comp_str}"
    );
    assert!(!handle.is_null());

    // 4a. Non-finite floats roundtrip cleanly as RFC 8259 JSON strings.
    let run1 = CString::new(
        r#"{
            "args": ["--nan-def=nan", "--inf-def=-inf", "--opt-f=inf"],
            "env": []
        }"#,
    )
    .unwrap();
    let r1_ptr = unsafe { clic_run_compiled(handle, run1.as_ptr(), std::ptr::null()) };
    let r1_str = unsafe { CStr::from_ptr(r1_ptr) }
        .to_str()
        .unwrap()
        .to_owned();
    unsafe { clic_free(r1_ptr) };
    let r1 = parse_json(&r1_str);
    assert_eq!(str_field(&r1, "status"), "run", "{r1_str}");
    let Node::Table(vals) = &r1["values"].node else {
        panic!("expected values");
    };
    assert_eq!(str_field(vals, "nan_def"), "NaN");
    assert_eq!(str_field(vals, "inf_def"), "-Infinity");
    assert_eq!(str_field(vals, "opt_f"), "Infinity");

    // 4b. `default_no_config` rejects config file entries on both field and pack.
    let run_cfg = CString::new(format!(
        r#"{{
            "args": ["-c", {:?}],
            "env": []
        }}"#,
        cfg_path.to_string_lossy()
    ))
    .unwrap();
    let rcfg_ptr = unsafe { clic_run_compiled(handle, run_cfg.as_ptr(), std::ptr::null()) };
    let rcfg_str = unsafe { CStr::from_ptr(rcfg_ptr) }
        .to_str()
        .unwrap()
        .to_owned();
    unsafe { clic_free(rcfg_ptr) };
    let rcfg = parse_json(&rcfg_str);
    assert_eq!(str_field(&rcfg, "status"), "error", "{rcfg_str}");
    assert_eq!(str_field(&rcfg, "kind"), "operation", "{rcfg_str}");
    let cfg_msg = str_field(&rcfg, "message");
    assert!(cfg_msg.contains("ephemeral"), "{cfg_msg}");
    assert!(cfg_msg.contains("verbosity"), "{cfg_msg}");

    // 4c. `--print-default-config` and `--help` render structured FFI defaults and redact secrets.
    let print_def_req = CString::new(r#"{"args":["--print-default-config"],"env":[]}"#).unwrap();
    let pdef_ptr = unsafe { clic_run_compiled(handle, print_def_req.as_ptr(), std::ptr::null()) };
    let pdef_str = unsafe { CStr::from_ptr(pdef_ptr) }
        .to_str()
        .unwrap()
        .to_owned();
    unsafe { clic_free(pdef_ptr) };
    let pdef = parse_json(&pdef_str);
    assert_eq!(str_field(&pdef, "status"), "exit", "{pdef_str}");
    let pdef_out = str_field(&pdef, "stdout");
    assert!(pdef_out.contains("127.0.0.1"), "{pdef_out}");
    assert!(pdef_out.contains("box.internal"), "{pdef_out}");
    assert!(!pdef_out.contains("super-secret-default"), "{pdef_out}");

    let help_req = CString::new(r#"{"args":["--help"],"env":[]}"#).unwrap();
    let help_ptr = unsafe { clic_run_compiled(handle, help_req.as_ptr(), std::ptr::null()) };
    let help_str = unsafe { CStr::from_ptr(help_ptr) }
        .to_str()
        .unwrap()
        .to_owned();
    unsafe { clic_free(help_ptr) };
    let help = parse_json(&help_str);
    assert_eq!(str_field(&help, "status"), "exit", "{help_str}");
    let help_out = str_field(&help, "stdout");
    assert!(help_out.contains("127.0.0.1"), "{help_out}");
    assert!(!help_out.contains("super-secret-default"), "{help_out}");

    // 4d. `clic_validate_compiled` accepts non-finite floats on unbounded fields,
    //     rejects `NaN` / `-Infinity` on bounded float fields.
    let ok_val = CString::new(
        r#"{
            "values": {
                "verbosity": "warn",
                "nan_def": "NaN",
                "inf_def": "-Infinity",
                "bounded": 5.0,
                "opt_f": "Infinity",
                "ephemeral": "ok",
                "endpoint": { "host": "h", "port": 80 },
                "target": { "variant": "local" },
                "creds": { "token": "x" }
            }
        }"#,
    )
    .unwrap();
    let v1_ptr = unsafe { clic_validate_compiled(handle, ok_val.as_ptr(), std::ptr::null()) };
    let v1_str = unsafe { CStr::from_ptr(v1_ptr) }
        .to_str()
        .unwrap()
        .to_owned();
    unsafe { clic_free(v1_ptr) };
    assert_eq!(str_field(&parse_json(&v1_str), "status"), "ok", "{v1_str}");

    let bad_val = CString::new(
        r#"{
            "values": {
                "verbosity": "warn",
                "nan_def": "NaN",
                "inf_def": "Infinity",
                "bounded": "NaN",
                "opt_f": null,
                "ephemeral": "ok",
                "endpoint": { "host": "h", "port": 80 },
                "target": { "variant": "local" },
                "creds": { "token": "x" }
            }
        }"#,
    )
    .unwrap();
    let v2_ptr = unsafe { clic_validate_compiled(handle, bad_val.as_ptr(), std::ptr::null()) };
    let v2_str = unsafe { CStr::from_ptr(v2_ptr) }
        .to_str()
        .unwrap()
        .to_owned();
    unsafe { clic_free(v2_ptr) };
    let v2 = parse_json(&v2_str);
    assert_eq!(str_field(&v2, "status"), "error", "{v2_str}");
    assert_eq!(str_field(&v2, "kind"), "validation");

    unsafe { clic_free_schema(handle) };

    // 5. Interactive re-prompting on FFI fields WITHOUT custom validators (`u16` range, `Vec<Enum>`).
    let prompt_schema = CString::new(
        r#"{
            "name": "promptcheck",
            "interactive": true,
            "fields": [
                { "name": "port", "type": { "kind": "int", "bits": "u16" }, "constraints": [{ "kind": "min_int", "value": 1 }] },
                {
                    "name": "tags",
                    "type": {
                        "kind": "list",
                        "inner": {
                            "kind": "enum",
                            "variants": [{ "name": "alpha" }, { "name": "beta" }]
                        }
                    }
                }
            ]
        }"#,
    )
    .unwrap();
    let mut prompt_handle: *mut ClicSchema = std::ptr::null_mut();
    let pc_ptr = unsafe { clic_compile_schema(prompt_schema.as_ptr(), &mut prompt_handle) };
    let pc_str = unsafe { CStr::from_ptr(pc_ptr) }
        .to_str()
        .unwrap()
        .to_owned();
    unsafe { clic_free(pc_ptr) };
    assert_eq!(str_field(&parse_json(&pc_str), "status"), "ok", "{pc_str}");

    let prompt_run = CString::new(
        r#"{
            "args": [],
            "env": [],
            "mock_prompts": ["99999", "0", "8080", "gamma", "alpha,beta"]
        }"#,
    )
    .unwrap();
    let pr_ptr = unsafe { clic_run_compiled(prompt_handle, prompt_run.as_ptr(), std::ptr::null()) };
    let pr_str = unsafe { CStr::from_ptr(pr_ptr) }
        .to_str()
        .unwrap()
        .to_owned();
    unsafe { clic_free(pr_ptr) };
    let pr = parse_json(&pr_str);
    assert_eq!(str_field(&pr, "status"), "run", "{pr_str}");
    let Node::Table(pvals) = &pr["values"].node else {
        panic!("expected values");
    };
    assert_eq!(pvals["port"].node, Node::Scalar(Scalar::Int(8080)));
    let Node::List(tags) = &pvals["tags"].node else {
        panic!("expected list for tags");
    };
    assert_eq!(tags.len(), 2);
    assert_eq!(tags[0].node, Node::Scalar(Scalar::String("alpha".into())));
    assert_eq!(tags[1].node, Node::Scalar(Scalar::String("beta".into())));

    unsafe { clic_free_schema(prompt_handle) };
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn ffi_abi_v3_custom_leaf_parser_hook() {
    unsafe extern "C" fn parse_dur_cb(
        _user_data: *mut c_void,
        req_ptr: *const c_char,
        write_res: ClicWriteResult,
        rust_ctx: *mut c_void,
    ) {
        let req_str = unsafe { CStr::from_ptr(req_ptr) }.to_str().unwrap();
        let req = parse_json(req_str);
        let id = str_field(&req, "id");
        let raw = str_field(&req, "value");
        let resp = match id {
            "p_dur" => {
                if let Some(secs) = raw.strip_suffix('s').and_then(|s| s.parse::<u64>().ok()) {
                    format!(r#"{{"ok":{secs}}}"#)
                } else {
                    format!(r#"{{"err":"invalid duration `{raw}`"}}"#)
                }
            }
            "p_pat" => format!(r#"{{"ok":{raw:?}}}"#),
            _ => r#"{"err":"unknown parser"}"#.to_owned(),
        };
        unsafe { write_res(rust_ctx, resp.as_ptr().cast::<c_char>(), resp.len()) };
    }

    let schema = r#"{
        "name": "customleaf",
        "interactive": true,
        "fields": [
            { "name": "timeout", "type": { "kind": "custom", "name": "duration", "parser": "p_dur" } },
            { "name": "windows", "type": { "kind": "list", "inner": { "kind": "custom", "name": "duration", "parser": "p_dur" } }, "has_default": true, "default_value": [] },
            { "name": "secret_dur", "type": { "kind": "optional", "inner": { "kind": "secret", "inner": { "kind": "custom", "name": "duration", "parser": "p_dur" } } } },
            { "name": "pattern", "type": { "kind": "custom", "name": "regex", "parser": "p_pat" }, "has_default": true, "default_value": ".*" }
        ]
    }"#;

    let mut handle: *mut ClicSchema = std::ptr::null_mut();
    let schema_c = CString::new(schema).unwrap();
    let cptr = unsafe { clic_compile_schema(schema_c.as_ptr(), &mut handle) };
    let cstr = unsafe { CStr::from_ptr(cptr) }.to_str().unwrap().to_owned();
    unsafe { clic_free(cptr) };
    assert_eq!(str_field(&parse_json(&cstr), "status"), "ok", "{cstr}");

    // 1. Missing `ClicHooks` or null `parse_cb` fails closed.
    let req_ok = CString::new(r#"{"args":["--timeout","30s"],"env":[]}"#).unwrap();
    let p_no_hooks = unsafe { clic_run_compiled(handle, req_ok.as_ptr(), std::ptr::null()) };
    let s_no_hooks = unsafe { CStr::from_ptr(p_no_hooks) }
        .to_str()
        .unwrap()
        .to_owned();
    unsafe { clic_free(p_no_hooks) };
    let r_no_hooks = parse_json(&s_no_hooks);
    assert_eq!(str_field(&r_no_hooks, "status"), "error", "{s_no_hooks}");
    assert_eq!(str_field(&r_no_hooks, "kind"), "deserialize");
    assert!(
        str_field(&r_no_hooks, "message").contains("ClicHooks"),
        "{s_no_hooks}"
    );

    let empty_hooks = ClicHooks::new();
    let p_null_cb = unsafe { clic_run_compiled(handle, req_ok.as_ptr(), &empty_hooks) };
    let s_null_cb = unsafe { CStr::from_ptr(p_null_cb) }
        .to_str()
        .unwrap()
        .to_owned();
    unsafe { clic_free(p_null_cb) };
    let r_null_cb = parse_json(&s_null_cb);
    assert_eq!(str_field(&r_null_cb, "status"), "error", "{s_null_cb}");
    assert!(
        str_field(&r_null_cb, "message").contains("parse_cb"),
        "{s_null_cb}"
    );

    // 2. Valid parse_cb converts custom leaves (including bracketed regex and lists).
    let hooks = ClicHooks {
        parse_cb: Some(parse_dur_cb),
        ..ClicHooks::new()
    };
    let req_full = CString::new(
        r#"{"args":["--timeout","30s","--windows","5s","--windows","15s","--pattern=[a-z]+"],"env":[["CUSTOMLEAF_SECRET_DUR","60s"]]}"#,
    )
    .unwrap();
    let p_full = unsafe { clic_run_compiled(handle, req_full.as_ptr(), &hooks) };
    let s_full = unsafe { CStr::from_ptr(p_full) }
        .to_str()
        .unwrap()
        .to_owned();
    unsafe { clic_free(p_full) };
    let r_full = parse_json(&s_full);
    assert_eq!(str_field(&r_full, "status"), "run", "{s_full}");
    let Node::Table(vals) = &r_full["values"].node else {
        panic!("expected values");
    };
    assert_eq!(vals["timeout"].node, Node::Scalar(Scalar::Int(30)));
    assert_eq!(vals["secret_dur"].node, Node::Scalar(Scalar::Int(60)));
    assert_eq!(str_field(vals, "pattern"), "[a-z]+");

    // 3. Invalid secret custom value redacts BOTH raw input and callback error text.
    let req_sec_bad = CString::new(
        r#"{"args":["--timeout","10s"],"env":[["CUSTOMLEAF_SECRET_DUR","CANARY_FFI_SECRET"]]}"#,
    )
    .unwrap();
    let p_sec = unsafe { clic_run_compiled(handle, req_sec_bad.as_ptr(), &hooks) };
    let s_sec = unsafe { CStr::from_ptr(p_sec) }
        .to_str()
        .unwrap()
        .to_owned();
    unsafe { clic_free(p_sec) };
    let r_sec = parse_json(&s_sec);
    assert_eq!(str_field(&r_sec, "status"), "error", "{s_sec}");
    assert_eq!(str_field(&r_sec, "kind"), "deserialize");
    assert!(
        !s_sec.contains("CANARY_FFI_SECRET"),
        "secret leaked: {s_sec}"
    );

    // 4. Interactive re-prompting invokes `parse_cb` and re-prompts on failure.
    let req_prompt = CString::new(r#"{"args":[],"env":[],"mock_prompts":["nope","45s"]}"#).unwrap();
    let p_pr = unsafe { clic_run_compiled(handle, req_prompt.as_ptr(), &hooks) };
    let s_pr = unsafe { CStr::from_ptr(p_pr) }.to_str().unwrap().to_owned();
    unsafe { clic_free(p_pr) };
    let r_pr = parse_json(&s_pr);
    assert_eq!(str_field(&r_pr, "status"), "run", "{s_pr}");
    let Node::Table(pvals) = &r_pr["values"].node else {
        panic!("expected values");
    };
    assert_eq!(pvals["timeout"].node, Node::Scalar(Scalar::Int(45)));

    unsafe { clic_free_schema(handle) };
}

#[test]
fn ffi_container_validators_deprecations_and_hidden_remaps() {
    extern "C" fn container_validate_cb(
        _user_data: *mut c_void,
        req_json: *const c_char,
        write_result: ClicWriteResult,
        rust_ctx: *mut c_void,
    ) {
        let raw = unsafe { CStr::from_ptr(req_json) }.to_str().unwrap();
        let doc = parse_json(raw);
        let id = str_field(&doc, "id");
        let resp = match id {
            "v_root" => {
                let Node::Table(obj) = &doc["value"].node else {
                    panic!("expected root object: {raw}");
                };
                let port = match obj["port"].node {
                    Node::Scalar(Scalar::Int(n)) => n,
                    Node::Scalar(Scalar::Uint(n)) => n as i128,
                    _ => 0,
                };
                if port == 9999 && obj.contains_key("old_serve") {
                    r#"{"err":"port 9999 forbidden with old_serve"}"#
                } else {
                    r#"{"ok":true}"#
                }
            }
            "v_range" => {
                let Node::Table(obj) = &doc["value"].node else {
                    panic!("expected range object: {raw}");
                };
                let lo = match obj["lo"].node {
                    Node::Scalar(Scalar::Int(n)) => n,
                    Node::Scalar(Scalar::Uint(n)) => n as i128,
                    _ => 0,
                };
                let hi = match obj["hi"].node {
                    Node::Scalar(Scalar::Int(n)) => n,
                    Node::Scalar(Scalar::Uint(n)) => n as i128,
                    _ => 0,
                };
                if lo > hi {
                    r#"{"err":"lo must be <= hi"}"#
                } else {
                    r#"{"ok":true}"#
                }
            }
            "v_sub" => {
                let Node::Table(obj) = &doc["value"].node else {
                    panic!("expected sub object: {raw}");
                };
                let workers = match obj["workers"].node {
                    Node::Scalar(Scalar::Int(n)) => n,
                    Node::Scalar(Scalar::Uint(n)) => n as i128,
                    _ => 0,
                };
                if workers == 13 {
                    r#"{"err":"unlucky worker count"}"#
                } else {
                    r#"{"ok":true}"#
                }
            }
            _ => r#"{"ok":true}"#,
        };
        unsafe { write_result(rust_ctx, resp.as_ptr().cast(), resp.len()) };
    }

    let schema_json = CString::new(
        r#"{
            "name": "ffipr22",
            "validators": ["v_root"],
            "remaps": [
                {"from": "port", "to": "legacy-port", "hidden": true, "deprecated": "use --port"}
            ],
            "fields": [
                {"name": "port", "type": {"kind": "int", "bits": "u16"}, "has_default": true, "default_value": 8080},
                {"name": "old_host", "type": {"kind": "optional", "inner": {"kind": "string"}}, "deprecated": "use port"},
                {"name": "old_secret", "type": {"kind": "optional", "inner": {"kind": "secret", "inner": {"kind": "string"}}}, "deprecated": true},
                {"name": "mode", "type": {"kind": "enum", "variants": [
                    {"name": "fast", "payload": null},
                    {"name": "legacy", "payload": null, "deprecated": "use fast"}
                ]}, "has_default": true, "default_value": "fast"},
                {"name": "range", "type": {"kind": "struct", "validators": ["v_range"], "fields": [
                    {"name": "lo", "type": {"kind": "int", "bits": "u16"}, "has_default": true, "default_value": 1},
                    {"name": "hi", "type": {"kind": "int", "bits": "u16"}, "has_default": true, "default_value": 10}
                ]}}
            ],
            "subcommands": [
                {
                    "name": "old-serve",
                    "config_key": "old_serve",
                    "deprecated": "use serve",
                    "validators": ["v_sub"],
                    "fields": [
                        {"name": "workers", "type": {"kind": "int", "bits": "u16"}, "has_default": true, "default_value": 2}
                    ]
                }
            ]
        }"#,
    )
    .unwrap();

    let mut handle: *mut ClicSchema = std::ptr::null_mut();
    let comp_p = unsafe { clic_compile_schema(schema_json.as_ptr(), &mut handle) };
    let comp_s = unsafe { CStr::from_ptr(comp_p) }
        .to_str()
        .unwrap()
        .to_owned();
    unsafe { clic_free(comp_p) };
    assert!(!handle.is_null(), "compile failed: {comp_s}");

    let hooks = ClicHooks {
        validate_cb: Some(container_validate_cb),
        ..ClicHooks::new()
    };

    // 1. `--help` omits hidden remap and shows `[deprecated: ...]` on deprecated fields and subcommands.
    let help_req = CString::new(r#"{"args":["--help"],"env":[]}"#).unwrap();
    let help_p = unsafe { clic_run_compiled(handle, help_req.as_ptr(), &hooks) };
    let help_s = unsafe { CStr::from_ptr(help_p) }
        .to_str()
        .unwrap()
        .to_owned();
    unsafe { clic_free(help_p) };
    let help_doc = parse_json(&help_s);
    let help_out = str_field(&help_doc, "stdout");
    assert!(!help_out.contains("legacy-port"), "{help_out}");
    assert!(help_out.contains("deprecated: use port"), "{help_out}");
    assert!(help_out.contains("deprecated: use serve"), "{help_out}");

    // 2. Hidden deprecated remap + deprecated field/secret/variant/subcommand emit structured warnings.
    let dir = std::env::temp_dir().join(format!("clic_ffi_pr22_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let cfg = dir.join("cfg.json");
    std::fs::write(
        &cfg,
        "{\n  \"old_host\": \"h\",\n  \"old_secret\": \"FFI_DEP_SECRET_CANARY\",\n  \"mode\": \"legacy\"\n}\n",
    )
    .unwrap();
    let req_ok = CString::new(format!(
        r#"{{"args":["-c","{}","--legacy-port","9000","old-serve"],"env":[]}}"#,
        cfg.display()
    ))
    .unwrap();
    let p_ok = unsafe { clic_run_compiled(handle, req_ok.as_ptr(), &hooks) };
    let s_ok = unsafe { CStr::from_ptr(p_ok) }.to_str().unwrap().to_owned();
    unsafe { clic_free(p_ok) };
    let r_ok = parse_json(&s_ok);
    assert_eq!(str_field(&r_ok, "status"), "run", "{s_ok}");
    let Node::List(warnings) = &r_ok["warnings"].node else {
        panic!("expected warnings list: {s_ok}");
    };
    assert_eq!(warnings.len(), 5, "expected 5 deprecation warnings: {s_ok}");
    let mut saw_secret_warning = false;
    for w in warnings {
        let Node::Table(wt) = &w.node else {
            panic!("expected warning object");
        };
        assert_eq!(str_field(wt, "kind"), "deprecated");
        assert!(
            !str_field(wt, "formatted").contains("FFI_DEP_SECRET_CANARY"),
            "secret leaked in warning: {s_ok}"
        );
        if str_field(wt, "message") == "field `old_secret` is deprecated" {
            assert_eq!(wt["line"].node, Node::Scalar(Scalar::Null));
            saw_secret_warning = true;
        }
    }
    assert!(
        saw_secret_warning,
        "missing old_secret deprecation warning: {s_ok}"
    );

    // 3. Container validators run on root, nested struct, and subcommand in `clic_run_compiled`.
    let req_bad = CString::new(
        r#"{"args":["--port","9999","--range.lo","20","--range.hi","5","old-serve","--workers","13"],"env":[]}"#,
    )
    .unwrap();
    let p_bad = unsafe { clic_run_compiled(handle, req_bad.as_ptr(), &hooks) };
    let s_bad = unsafe { CStr::from_ptr(p_bad) }
        .to_str()
        .unwrap()
        .to_owned();
    unsafe { clic_free(p_bad) };
    assert!(s_bad.contains("lo must be <= hi"), "{s_bad}");
    assert!(s_bad.contains("unlucky worker count"), "{s_bad}");

    let req_root_bad = CString::new(r#"{"args":["--port","9999","old-serve"],"env":[]}"#).unwrap();
    let p_rbad = unsafe { clic_run_compiled(handle, req_root_bad.as_ptr(), &hooks) };
    let s_rbad = unsafe { CStr::from_ptr(p_rbad) }
        .to_str()
        .unwrap()
        .to_owned();
    unsafe { clic_free(p_rbad) };
    assert!(
        s_rbad.contains("port 9999 forbidden with old_serve"),
        "{s_rbad}"
    );

    // 4. Direct `clic_validate_compiled` also invokes root, nested struct, and subcommand validators.
    let val_req = CString::new(
        r#"{"values":{"port":9999,"range":{"lo":10,"hi":2},"old_serve":{"workers":13}},"subcommands":["old_serve"]}"#,
    )
    .unwrap();
    let p_val = unsafe { clic_validate_compiled(handle, val_req.as_ptr(), &hooks) };
    let s_val = unsafe { CStr::from_ptr(p_val) }
        .to_str()
        .unwrap()
        .to_owned();
    unsafe { clic_free(p_val) };
    assert!(s_val.contains("lo must be <= hi"), "{s_val}");
    assert!(s_val.contains("unlucky worker count"), "{s_val}");
    assert!(
        s_val.contains("port 9999 forbidden with old_serve"),
        "{s_val}"
    );

    let _ = std::fs::remove_dir_all(&dir);
    unsafe { clic_free_schema(handle) };
}

#[test]
fn ffi_structured_prompter_custom_serialize_and_yaml_render() {
    use std::sync::Mutex;

    type SeenPrompt = (String, String, String, bool, Option<String>);

    struct State {
        seen_kinds: Mutex<Vec<SeenPrompt>>,
    }

    extern "C" fn prompt_cb(
        user_data: *mut c_void,
        req_json: *const c_char,
        write_result: ClicWriteResult,
        rust_ctx: *mut c_void,
    ) {
        let state = unsafe { &*(user_data as *const State) };
        let raw = unsafe { CStr::from_ptr(req_json) }.to_str().unwrap();
        let doc = parse_json(raw);
        let op = str_field(&doc, "op");
        let resp = match op {
            "is_interactive" => r#"{"ok":true}"#.to_owned(),
            "prompt_line" | "prompt_secret" => {
                let Node::Table(req) = &doc["request"].node else {
                    panic!("expected structured `request` in prompt_cb: {raw}");
                };
                let kind = str_field(req, "kind").to_owned();
                let label = str_field(req, "label").to_owned();
                let secret = matches!(req["secret"].node, Node::Scalar(Scalar::Bool(true)));
                let def = match &req["default"].node {
                    Node::Scalar(Scalar::String(s)) => Some(s.clone()),
                    Node::Scalar(Scalar::Null) => None,
                    other => panic!("unexpected default node: {other:?}"),
                };
                let path = match &req["path"].node {
                    Node::List(items) => items
                        .iter()
                        .map(|e| match &e.node {
                            Node::Scalar(Scalar::String(s)) => s.as_str(),
                            _ => "",
                        })
                        .collect::<Vec<_>>()
                        .join("."),
                    _ => String::new(),
                };
                state
                    .seen_kinds
                    .lock()
                    .unwrap()
                    .push((path.clone(), label, kind, secret, def));
                let ans = match path.as_str() {
                    "token" => "ffi-secret-val",
                    "mode" => "safe",
                    "" => "serve",
                    _ => "",
                };
                format!(r#"{{"ok":"{ans}"}}"#)
            }
            _ => "{}".to_owned(),
        };
        unsafe { write_result(rust_ctx, resp.as_ptr().cast(), resp.len()) };
    }

    extern "C" fn format_cb(
        _user_data: *mut c_void,
        req_json: *const c_char,
        write_result: ClicWriteResult,
        rust_ctx: *mut c_void,
    ) {
        let raw = unsafe { CStr::from_ptr(req_json) }.to_str().unwrap();
        let doc = parse_json(raw);
        let op = str_field(&doc, "op");
        let resp = if op == "serialize" {
            let Node::Table(table) = &doc["table"].node else {
                panic!("expected table object: {raw}");
            };
            let mut lines = Vec::new();
            for (k, v) in table {
                match &v.node {
                    Node::Scalar(Scalar::String(s)) => lines.push(format!("{k}={s}")),
                    Node::Scalar(Scalar::Int(n)) => lines.push(format!("{k}={n}")),
                    _ => {}
                }
            }
            let body = lines.join("\\n");
            format!(r#"{{"ok":"{body}\n"}}"#)
        } else {
            r#"{"ok":{"name":"from-kv"}}"#.to_owned()
        };
        unsafe { write_result(rust_ctx, resp.as_ptr().cast(), resp.len()) };
    }

    let schema = CString::new(
        r#"{
            "name": "ffipr23",
            "interactive": true,
            "fields": [
                { "name": "name", "type": { "kind": "string" }, "has_default": true, "default_value": "demo", "doc": "App name" },
                { "name": "token", "type": { "kind": "secret", "inner": { "kind": "string" } }, "has_default": true, "default_value": "hidden-def", "prompt": { "mode": "always", "label": "API Token" } },
                { "name": "mode", "type": { "kind": "enum", "variants": [{ "name": "fast" }, { "name": "safe" }] }, "prompt": { "mode": "always" } }
            ],
            "subcommands": [
                { "name": "serve", "fields": [{ "name": "port", "type": { "kind": "int", "bits": "u16" }, "has_default": true, "default_value": 8080 }] }
            ],
            "subcommand_required": true
        }"#,
    )
    .unwrap();

    let mut handle: *mut ClicSchema = std::ptr::null_mut();
    let compile_ptr = unsafe { clic_compile_schema(schema.as_ptr(), &mut handle) };
    let compile_str = unsafe { CStr::from_ptr(compile_ptr) }
        .to_str()
        .unwrap()
        .to_owned();
    unsafe { clic_free(compile_ptr) };
    assert!(!handle.is_null(), "{compile_str}");

    let state = State {
        seen_kinds: Mutex::new(Vec::new()),
    };
    let hooks = ClicHooks {
        user_data: (&state as *const State).cast_mut().cast(),
        prompt_cb: Some(prompt_cb),
        format_cb: Some(format_cb),
        ..ClicHooks::default()
    };

    // 1. Structured prompt metadata flows cleanly through `prompt_cb`.
    let req_prompt = CString::new(r#"{"args":[],"env":[],"custom_prompter":true}"#).unwrap();
    let p_run = unsafe { clic_run_compiled(handle, req_prompt.as_ptr(), &hooks) };
    let s_run = unsafe { CStr::from_ptr(p_run) }
        .to_str()
        .unwrap()
        .to_owned();
    unsafe { clic_free(p_run) };
    let r_run = parse_json(&s_run);
    assert_eq!(str_field(&r_run, "status"), "run", "{s_run}");
    let seen = state.seen_kinds.lock().unwrap();
    assert_eq!(seen.len(), 3, "{seen:?}");
    assert_eq!(
        seen[0],
        (
            "token".into(),
            "API Token".into(),
            "secret".into(),
            true,
            None
        )
    );
    assert_eq!(
        seen[1],
        ("mode".into(), "mode".into(), "choice".into(), false, None)
    );
    assert_eq!(
        seen[2],
        ("".into(), "Command".into(), "choice".into(), false, None)
    );

    // 2. Custom format with `can_serialize: true` handles `--print-config kv` & `--print-default-config=kv`.
    let req_kv = CString::new(
        r#"{"args":["--mode","fast","--print-config","kv","serve"],"env":[["FFIPR23_TOKEN","FFI_SER_SECRET"]],"custom_formats":[{"id":"fmt0","extensions":["kv"],"can_serialize":true},{"id":"fmt1","extensions":["ro"]}]}"#,
    )
    .unwrap();
    let p_kv = unsafe { clic_run_compiled(handle, req_kv.as_ptr(), &hooks) };
    let s_kv = unsafe { CStr::from_ptr(p_kv) }.to_str().unwrap().to_owned();
    unsafe { clic_free(p_kv) };
    let r_kv = parse_json(&s_kv);
    assert_eq!(str_field(&r_kv, "status"), "exit", "{s_kv}");
    let kv_out = str_field(&r_kv, "stdout");
    assert!(kv_out.contains("name=demo"), "{kv_out}");
    assert!(kv_out.contains("token=<redacted>"), "{kv_out}");
    assert!(!kv_out.contains("FFI_SER_SECRET"), "{kv_out}");

    // Read-only custom format fails cleanly with usage error.
    let req_ro = CString::new(
        r#"{"args":["--print-default-config=ro"],"env":[],"custom_formats":[{"id":"fmt1","extensions":["ro"]}]}"#,
    )
    .unwrap();
    let p_ro = unsafe { clic_run_compiled(handle, req_ro.as_ptr(), &hooks) };
    let s_ro = unsafe { CStr::from_ptr(p_ro) }.to_str().unwrap().to_owned();
    unsafe { clic_free(p_ro) };
    assert!(s_ro.contains("does not support serialization"), "{s_ro}");

    // 3. YAML `--print-config` & `--print-default-config` when `yaml` feature is enabled.
    #[cfg(feature = "yaml")]
    {
        let req_yaml = CString::new(
            r#"{"args":["--mode","safe","--print-config","yaml","serve"],"env":[["FFIPR23_TOKEN","FFI_YAML_SECRET"]]}"#,
        )
        .unwrap();
        let p_y = unsafe { clic_run_compiled(handle, req_yaml.as_ptr(), &hooks) };
        let s_y = unsafe { CStr::from_ptr(p_y) }.to_str().unwrap().to_owned();
        unsafe { clic_free(p_y) };
        let r_y = parse_json(&s_y);
        assert_eq!(str_field(&r_y, "status"), "exit", "{s_y}");
        let y_out = str_field(&r_y, "stdout");
        assert!(y_out.contains("token: \"<redacted>\""), "{y_out}");
        assert!(!y_out.contains("FFI_YAML_SECRET"), "{y_out}");
        assert!(y_out.contains("port: 8080"), "{y_out}");
    }

    unsafe { clic_free_schema(handle) };
}

#[test]
fn ffi_subcommand_aliases_default_external_and_cli_grammar_extensions() {
    let schema = CString::new(
        r#"{
            "name": "ffipr31",
            "fields": [
                { "name": "color_mode", "short": "C", "type": { "kind": "optional", "inner": { "kind": "string" } }, "default_missing_value": "always" },
                { "name": "headers", "short": "H", "type": { "kind": "map", "inner": { "kind": "string" } }, "has_default": true, "default_value": {} },
                { "name": "tags", "type": { "kind": "list", "inner": { "kind": "string" } }, "delimiter": ",", "has_default": true, "default_value": [] }
            ],
            "subcommands": [
                {
                    "name": "serve",
                    "aliases": ["s", "srv"],
                    "hidden_aliases": ["legacy-s"],
                    "default": true,
                    "fields": [
                        { "name": "port", "short": "p", "type": { "kind": "int", "bits": "u16" }, "has_default": true, "default_value": 8080 }
                    ]
                },
                {
                    "name": "run",
                    "fields": [
                        { "name": "files", "positional": true, "type": { "kind": "list", "inner": { "kind": "string" } }, "has_default": true, "default_value": [] },
                        { "name": "extra", "positional": true, "last": true, "type": { "kind": "list", "inner": { "kind": "string" } }, "has_default": true, "default_value": [] }
                    ]
                },
                {
                    "name": "exec",
                    "fields": [
                        { "name": "cmd", "positional": true, "trailing": true, "type": { "kind": "list", "inner": { "kind": "string" } }, "has_default": true, "default_value": [] }
                    ]
                },
                {
                    "name": "external",
                    "external": true
                }
            ],
            "subcommand_required": true
        }"#,
    )
    .unwrap();

    let mut handle: *mut ClicSchema = std::ptr::null_mut();
    let cp = unsafe { clic_compile_schema(schema.as_ptr(), &mut handle) };
    let cs = unsafe { CStr::from_ptr(cp) }.to_str().unwrap().to_owned();
    unsafe { clic_free(cp) };
    assert!(!handle.is_null(), "{cs}");

    // 1. Default subcommand + delimited env + repeated map flags + default_missing_value.
    let req1 = CString::new(
        r#"{"args":["--color-mode","-H","A=1","-H","B=2"],"env":[["FFIPR31_SERVE__PORT","7777"],["FFIPR31_TAGS","x,y"]]}"#,
    )
    .unwrap();
    let p1 = unsafe { clic_run_compiled(handle, req1.as_ptr(), std::ptr::null()) };
    let s1 = unsafe { CStr::from_ptr(p1) }.to_str().unwrap().to_owned();
    unsafe { clic_free(p1) };
    let r1 = parse_json(&s1);
    assert_eq!(str_field(&r1, "status"), "run", "{s1}");
    assert!(s1.contains(r#""subcommands":["serve"]"#), "{s1}");
    assert!(s1.contains(r#""color_mode":"always""#), "{s1}");
    assert!(s1.contains(r#""port":7777"#), "{s1}");
    assert!(s1.contains(r#""A":"1""#), "{s1}");
    assert!(s1.contains(r#""B":"2""#), "{s1}");
    assert!(s1.contains(r#""tags":["x","y"]"#), "{s1}");

    // 2. Hidden alias + `last` positional + `trailing` positional + `external` catch-all.
    let req_alias = CString::new(r#"{"args":["legacy-s","-p","9001"],"env":[]}"#).unwrap();
    let p_a = unsafe { clic_run_compiled(handle, req_alias.as_ptr(), std::ptr::null()) };
    let s_a = unsafe { CStr::from_ptr(p_a) }.to_str().unwrap().to_owned();
    unsafe { clic_free(p_a) };
    assert!(s_a.contains(r#""subcommands":["serve"]"#), "{s_a}");
    assert!(s_a.contains(r#""port":9001"#), "{s_a}");

    let req_last =
        CString::new(r#"{"args":["run","a.rs","--","--nocapture","-v"],"env":[]}"#).unwrap();
    let p_l = unsafe { clic_run_compiled(handle, req_last.as_ptr(), std::ptr::null()) };
    let s_l = unsafe { CStr::from_ptr(p_l) }.to_str().unwrap().to_owned();
    unsafe { clic_free(p_l) };
    assert!(s_l.contains(r#""files":["a.rs"]"#), "{s_l}");
    assert!(s_l.contains(r#""extra":["--nocapture","-v"]"#), "{s_l}");

    let req_trail =
        CString::new(r#"{"args":["exec","echo","--help","-H","foo"],"env":[]}"#).unwrap();
    let p_t = unsafe { clic_run_compiled(handle, req_trail.as_ptr(), std::ptr::null()) };
    let s_t = unsafe { CStr::from_ptr(p_t) }.to_str().unwrap().to_owned();
    unsafe { clic_free(p_t) };
    assert!(
        s_t.contains(r#""cmd":["echo","--help","-H","foo"]"#),
        "{s_t}"
    );

    let req_ext = CString::new(r#"{"args":["plugin-x","--help","-z"],"env":[]}"#).unwrap();
    let p_e = unsafe { clic_run_compiled(handle, req_ext.as_ptr(), std::ptr::null()) };
    let s_e = unsafe { CStr::from_ptr(p_e) }.to_str().unwrap().to_owned();
    unsafe { clic_free(p_e) };
    assert!(s_e.contains(r#""subcommands":["external"]"#), "{s_e}");
    assert!(
        s_e.contains(r#""args":["plugin-x","--help","-z"]"#),
        "{s_e}"
    );

    // 3. Schema rejects duplicate subcommand alias at compile time.
    let bad_schema = CString::new(
        r#"{
            "name": "bad31",
            "subcommands": [
                { "name": "serve", "aliases": ["run"] },
                { "name": "run" }
            ]
        }"#,
    )
    .unwrap();
    let mut bad_handle: *mut ClicSchema = std::ptr::null_mut();
    let bp = unsafe { clic_compile_schema(bad_schema.as_ptr(), &mut bad_handle) };
    let bs = unsafe { CStr::from_ptr(bp) }.to_str().unwrap().to_owned();
    unsafe { clic_free(bp) };
    assert!(bad_handle.is_null(), "{bs}");
    assert!(bs.contains("duplicate subcommand"), "{bs}");

    unsafe { clic_free_schema(handle) };
}

#[test]
fn ffi_config_layers_stdin_discovery_and_env_fallbacks() {
    let tmp = temp_dir("ffi_pr32");
    let outer = tmp.join("outer");
    let repo = outer.join("repo");
    let sub = repo.join("sub");
    fs::create_dir_all(&sub).unwrap();
    fs::create_dir_all(repo.join(".git")).unwrap();
    fs::write(outer.join(".ffipr32rc.json"), r#"{"host":"outer-ignored"}"#).unwrap();
    fs::write(
        repo.join(".ffipr32rc.json"),
        r#"{"host":"repo-host","port":7001}"#,
    )
    .unwrap();
    let extless = sub.join(".extless");
    fs::write(&extless, r#"{"layer":"from-extless"}"#).unwrap();

    let schema = CString::new(
        r#"{
            "name": "ffipr32",
            "discover": { "walk_up": true, "local": true, "stop_at": [".git"] },
            "config_names": [".ffipr32rc", "ffipr32"],
            "fields": [
                { "name": "host", "type": { "kind": "string" }, "has_default": true, "default_value": "def" },
                { "name": "port", "type": { "kind": "int", "bits": "u16" }, "has_default": true, "default_value": 8080 },
                { "name": "layer", "type": { "kind": "string" }, "has_default": true, "default_value": "def" },
                {
                    "name": "token",
                    "type": { "kind": "string" },
                    "env": { "mode": "custom", "value": ["FFI_NEW_TOK", "FFI_OLD_TOK"] },
                    "has_default": true,
                    "default_value": "none"
                }
            ]
        }"#,
    )
    .unwrap();
    let mut handle: *mut ClicSchema = std::ptr::null_mut();
    let cp = unsafe { clic_compile_schema(schema.as_ptr(), &mut handle) };
    let cs = unsafe { CStr::from_ptr(cp) }.to_str().unwrap().to_owned();
    unsafe { clic_free(cp) };
    assert!(!handle.is_null(), "{cs}");

    // Base str layer < discovered (.ffipr32rc.json beside .git, outer ignored) <
    // optional missing file < overlay str layer < stdin (`-c -`) + ordered fallback env.
    let req_json = format!(
        r#"{{
            "args": ["-c", "{}", "-c", "-"],
            "env": [["FFI_OLD_TOK", "legacy-ok"]],
            "cwd": "{}",
            "default_format": "json",
            "stdin": "{{\"port\": 7777}}",
            "config_layers": [
                {{ "kind": "str", "format": "json", "text": "{{\"host\":\"base-preset\"}}", "before_discovered": true }},
                {{ "kind": "optional_file", "path": "missing-opt.json" }},
                {{ "kind": "str", "format": "json", "text": "{{\"port\": 7002}}" }}
            ]
        }}"#,
        extless.display(),
        sub.display()
    );
    let req = CString::new(req_json).unwrap();
    let p = unsafe { clic_run_compiled(handle, req.as_ptr(), std::ptr::null()) };
    let s = unsafe { CStr::from_ptr(p) }.to_str().unwrap().to_owned();
    unsafe { clic_free(p) };
    let parsed = parse_json(&s);
    assert_eq!(str_field(&parsed, "status"), "run", "{s}");
    assert!(s.contains(r#""host":"repo-host""#), "{s}");
    assert!(s.contains(r#""port":7777"#), "{s}");
    assert!(s.contains(r#""layer":"from-extless""#), "{s}");
    assert!(s.contains(r#""token":"legacy-ok""#), "{s}");

    // Higher-priority env var wins over fallback.
    let req2 = CString::new(format!(
        r#"{{"args":[],"env":[["FFI_NEW_TOK","primary"],["FFI_OLD_TOK","legacy"]],"cwd":"{}"}}"#,
        sub.display()
    ))
    .unwrap();
    let p2 = unsafe { clic_run_compiled(handle, req2.as_ptr(), std::ptr::null()) };
    let s2 = unsafe { CStr::from_ptr(p2) }.to_str().unwrap().to_owned();
    unsafe { clic_free(p2) };
    assert!(s2.contains(r#""token":"primary""#), "{s2}");

    // Invalid `stop_at` without `walk_up` fails schema compilation.
    let bad_schema = CString::new(
        r#"{"name":"bad32","discover":{"local":true,"stop_at":[".git"]},"fields":[]}"#,
    )
    .unwrap();
    let mut bad_handle: *mut ClicSchema = std::ptr::null_mut();
    let bp = unsafe { clic_compile_schema(bad_schema.as_ptr(), &mut bad_handle) };
    let bs = unsafe { CStr::from_ptr(bp) }.to_str().unwrap().to_owned();
    unsafe { clic_free(bp) };
    assert!(bad_handle.is_null(), "{bs}");
    assert!(bs.contains("stop_at"), "{bs}");

    unsafe { clic_free_schema(handle) };
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn ffi_constraints_unique_u128_and_dotted_defaulted_relations() {
    let schema = CString::new(
        r#"{
            "name": "ffipr33",
            "fields": [
                {
                    "name": "workers",
                    "type": { "kind": "int", "bits": "u16" },
                    "has_default": true,
                    "default_value": 4,
                    "constraints": [
                        { "kind": "gt_int", "value": 0 },
                        { "kind": "lt_int", "value": 64 }
                    ]
                },
                {
                    "name": "big",
                    "type": { "kind": "int", "bits": "u128" },
                    "has_default": true,
                    "default_value": 250000000000000000000000000000000000000,
                    "constraints": [
                        { "kind": "min_int", "value": 200000000000000000000000000000000000000 },
                        { "kind": "max_int", "value": 300000000000000000000000000000000000000 }
                    ]
                },
                {
                    "name": "tags",
                    "type": { "kind": "list", "inner": { "kind": "string" } },
                    "has_default": true,
                    "default_value": ["a"],
                    "constraints": [
                        { "kind": "min_len", "value": 1 },
                        { "kind": "max_len", "value": 3 },
                        { "kind": "unique" }
                    ]
                },
                {
                    "name": "port",
                    "type": { "kind": "int", "bits": "u16" },
                    "has_default": true,
                    "default_value": 8080,
                    "requires": ["tls.key"]
                },
                {
                    "name": "unix_socket",
                    "type": { "kind": "optional", "inner": { "kind": "string" } },
                    "conflicts_with": ["port", "tls.cert"]
                },
                {
                    "name": "tls",
                    "type": {
                        "kind": "struct",
                        "fields": [
                            { "name": "cert", "type": { "kind": "optional", "inner": { "kind": "string" } } },
                            { "name": "key", "type": { "kind": "optional", "inner": { "kind": "string" } } }
                        ]
                    }
                }
            ]
        }"#,
    )
    .unwrap();
    let mut handle: *mut ClicSchema = std::ptr::null_mut();
    let cp = unsafe { clic_compile_schema(schema.as_ptr(), &mut handle) };
    let cs = unsafe { CStr::from_ptr(cp) }.to_str().unwrap().to_owned();
    unsafe { clic_free(cp) };
    assert!(!handle.is_null(), "{cs}");

    // Omitted defaulted `port` does not conflict with `--unix-socket`.
    let req_ok = CString::new(r#"{"args":["--unix-socket","/tmp/s"],"env":[]}"#).unwrap();
    let p_ok = unsafe { clic_run_compiled(handle, req_ok.as_ptr(), std::ptr::null()) };
    let s_ok = unsafe { CStr::from_ptr(p_ok) }.to_str().unwrap().to_owned();
    unsafe { clic_free(p_ok) };
    assert!(s_ok.contains(r#""status":"run""#), "{s_ok}");

    // Violations: gt/lt, u128 min, unique, explicit defaulted `port` missing `tls.key`, dotted conflict.
    let req_bad = CString::new(
        r#"{"args":["--workers","0","--big","199999999999999999999999999999999999999","--tags","x","--tags","x","--port","9090","--unix-socket","/tmp/s","--tls.cert","c.pem"],"env":[]}"#,
    )
    .unwrap();
    let p_bad = unsafe { clic_run_compiled(handle, req_bad.as_ptr(), std::ptr::null()) };
    let s_bad = unsafe { CStr::from_ptr(p_bad) }
        .to_str()
        .unwrap()
        .to_owned();
    unsafe { clic_free(p_bad) };
    assert!(s_bad.contains(r#""status":"error""#), "{s_bad}");
    assert!(s_bad.contains("greater than 0"), "{s_bad}");
    assert!(
        s_bad.contains("at least 200000000000000000000000000000000000000"),
        "{s_bad}"
    );
    assert!(s_bad.contains("duplicate item in list"), "{s_bad}");
    assert!(s_bad.contains("requires `tls.key`"), "{s_bad}");
    assert!(
        s_bad.contains("cannot be used together with `tls.cert`"),
        "{s_bad}"
    );

    // Direct `clic_validate_compiled` catches dotted conflict and `unique`, while ignoring defaulted `port`.
    let val_req = CString::new(
        r#"{"values":{"workers":4,"big":250000000000000000000000000000000000000,"tags":["a","a"],"port":8080,"unix_socket":"/tmp/s","tls":{"cert":"c.pem","key":null}},"subcommands":[]}"#,
    )
    .unwrap();
    let pv = unsafe { clic_validate_compiled(handle, val_req.as_ptr(), std::ptr::null()) };
    let sv = unsafe { CStr::from_ptr(pv) }.to_str().unwrap().to_owned();
    unsafe { clic_free(pv) };
    assert!(sv.contains("duplicate item in list"), "{sv}");
    assert!(
        sv.contains("cannot be used together with `tls.cert`"),
        "{sv}"
    );
    assert!(!sv.contains("cannot be used together with `port`"), "{sv}");

    unsafe { clic_free_schema(handle) };
}

#[test]
fn ffi_help_metadata_diff_config_scoped_defaults_schema_and_cli_only_positional() {
    let schema = CString::new(
        r#"{
            "name": "ffipr41",
            "version": "1.0.0",
            "about": "First summary line.\n\nDetailed second paragraph.",
            "before_help": "FFI before banner.",
            "after_help": "FFI after footer.",
            "fields": [
                {
                    "name": "host",
                    "doc": "Bind host\n\nSecond host line.",
                    "help_heading": "Network",
                    "value_name": "HOST",
                    "value_hint": "hostname",
                    "type": { "kind": "string" },
                    "has_default": true,
                    "default_value": "localhost"
                },
                {
                    "name": "token",
                    "type": { "kind": "secret", "inner": { "kind": "string" } },
                    "has_default": true,
                    "default_value": "FFI_SECRET_CANARY"
                }
            ],
            "subcommands": [
                {
                    "name": "serve",
                    "about": "Serve traffic",
                    "fields": [
                        {
                            "name": "port",
                            "short": "p",
                            "type": { "kind": "int", "bits": "u16" },
                            "has_default": true,
                            "default_value": 8080
                        },
                        {
                            "name": "input",
                            "positional": true,
                            "source": "cli_only",
                            "value_name": "FILE",
                            "type": { "kind": "string" }
                        }
                    ]
                },
                {
                    "name": "internal",
                    "hidden": true,
                    "fields": []
                }
            ],
            "subcommand_required": true
        }"#,
    )
    .unwrap();
    let mut handle: *mut ClicSchema = std::ptr::null_mut();
    let cp = unsafe { clic_compile_schema(schema.as_ptr(), &mut handle) };
    let cs = unsafe { CStr::from_ptr(cp) }.to_str().unwrap().to_owned();
    unsafe { clic_free(cp) };
    assert!(!handle.is_null(), "{cs}");

    let run_args = |args_json: &str| -> String {
        let req = CString::new(args_json).unwrap();
        let ptr = unsafe { clic_run_compiled(handle, req.as_ptr(), std::ptr::null()) };
        let resp = unsafe { CStr::from_ptr(ptr) }.to_str().unwrap().to_owned();
        unsafe { clic_free(ptr) };
        resp
    };

    // Compact `-h` vs detailed `help` verb.
    let compact = run_args(r#"{"args":["-h"],"env":[]}"#);
    assert!(compact.contains("FFI before banner."), "{compact}");
    assert!(compact.contains("Network:"), "{compact}");
    assert!(compact.contains("--host <HOST>"), "{compact}");
    assert!(!compact.contains("Detailed second paragraph."), "{compact}");
    assert!(!compact.contains("internal"), "{compact}");

    let detailed = run_args(r#"{"args":["help"],"env":[]}"#);
    assert!(
        detailed.contains("Detailed second paragraph."),
        "{detailed}"
    );
    assert!(detailed.contains("Second host line."), "{detailed}");
    assert!(detailed.contains("FFI after footer."), "{detailed}");

    // `--print-config` tolerates omitted required `cli_only` positional `input`, and `--print-config-diff` omits defaults.
    let pc = run_args(r#"{"args":["--print-config","serve","--port","9090"],"env":[]}"#);
    assert!(pc.contains(r#""status":"exit""#), "{pc}");
    assert!(pc.contains("port = 9090"), "{pc}");
    assert!(!pc.contains("FFI_SECRET_CANARY"), "{pc}");

    let diff =
        run_args(r#"{"args":["--print-config-diff=json","serve","--port","9090"],"env":[]}"#);
    assert!(diff.contains(r#""status":"exit""#), "{diff}");
    assert!(diff.contains("9090"), "{diff}");
    assert!(!diff.contains("localhost"), "{diff}");

    // Subcommand-scoped `--print-default-config` and `--print-schema`.
    let sub_def = run_args(r#"{"args":["serve","--print-default-config"],"env":[]}"#);
    assert!(sub_def.contains("[serve]"), "{sub_def}");
    assert!(!sub_def.contains("localhost"), "{sub_def}");

    let schema_out = run_args(r#"{"args":["--print-schema"],"env":[]}"#);
    assert!(
        schema_out.contains("https://json-schema.org/draft/2020-12/schema"),
        "{schema_out}"
    );
    assert!(schema_out.contains("writeOnly"), "{schema_out}");
    assert!(!schema_out.contains("FFI_SECRET_CANARY"), "{schema_out}");
    assert!(!schema_out.contains("internal"), "{schema_out}");

    unsafe { clic_free_schema(handle) };
}

#[test]
fn ffi_secret_file_redacted_reprompt_payload_enum_tuple_and_prompt_confirm() {
    let dir = std::env::temp_dir().join(format!("clic_ffi_pr42_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let tok_file = dir.join("token.txt");
    std::fs::write(&tok_file, "ffi-file-secret\n").unwrap();

    let schema = CString::new(
        r#"{
            "name": "ffipr42",
            "interactive": true,
            "fields": [
                {
                    "name": "token",
                    "type": { "kind": "secret", "inner": { "kind": "string" } },
                    "secret_file": true,
                    "prompt": { "mode": "always", "label": "API Token", "confirm": true }
                },
                {
                    "name": "auth",
                    "type": {
                        "kind": "enum",
                        "variants": [
                            { "name": "none", "payload": null },
                            { "name": "bearer", "payload": { "kind": "secret", "inner": { "kind": "string" } } },
                            {
                                "name": "basic",
                                "payload": {
                                    "kind": "struct",
                                    "fields": [
                                        { "name": "user", "type": { "kind": "string" }, "constraints": [{ "kind": "min_len", "value": 3 }] },
                                        { "name": "pass", "type": { "kind": "secret", "inner": { "kind": "string" } } }
                                    ]
                                }
                            }
                        ]
                    }
                },
                {
                    "name": "pair",
                    "type": { "kind": "tuple", "elems": [{ "kind": "string" }, { "kind": "int", "bits": "u16" }] }
                }
            ]
        }"#,
    )
    .unwrap();

    let mut handle: *mut ClicSchema = std::ptr::null_mut();
    let cp = unsafe { clic_compile_schema(schema.as_ptr(), &mut handle) };
    let cs = unsafe { CStr::from_ptr(cp) }.to_str().unwrap().to_owned();
    unsafe { clic_free(cp) };
    assert!(!handle.is_null(), "{cs}");

    // 1. CLI `--token-file` works without `allow_cli`; env conflict rejected.
    let cli_req = CString::new(format!(
        r#"{{"args":["--token-file","{}","--auth","none","--pair","[\"h\", 80]"],"env":[]}}"#,
        tok_file.display()
    ))
    .unwrap();
    let cli_ptr = unsafe { clic_run_compiled(handle, cli_req.as_ptr(), std::ptr::null()) };
    let cli_resp = unsafe { CStr::from_ptr(cli_ptr) }
        .to_str()
        .unwrap()
        .to_owned();
    unsafe { clic_free(cli_ptr) };
    assert!(cli_resp.contains(r#""status":"run""#), "{cli_resp}");
    assert!(cli_resp.contains("ffi-file-secret"), "{cli_resp}");

    let conflict_req = CString::new(format!(
        r#"{{"args":["--auth","none","--pair","[\"h\", 80]"],"env":[["FFIPR42_TOKEN","a"],["FFIPR42_TOKEN_FILE","{}"]]}}"#,
        tok_file.display()
    ))
    .unwrap();
    let conflict_ptr =
        unsafe { clic_run_compiled(handle, conflict_req.as_ptr(), std::ptr::null()) };
    let conflict_resp = unsafe { CStr::from_ptr(conflict_ptr) }
        .to_str()
        .unwrap()
        .to_owned();
    unsafe { clic_free(conflict_ptr) };
    assert!(
        conflict_resp.contains(r#""status":"error""#),
        "{conflict_resp}"
    );
    assert!(
        conflict_resp.contains("FFIPR42_TOKEN_FILE"),
        "{conflict_resp}"
    );

    // 2. Interactive prompting with `prompt_confirm` mismatch retry, struct variant enum with
    //    live field constraint check, and tuple prompting.
    let prompt_req = CString::new(
        r#"{
            "args": [],
            "env": [],
            "mock_prompts": ["p1", "p2", "final-tok", "final-tok", "basic", "ab", "alice", "s3cr3t", "svc.local", "bad", "8443"]
        }"#,
    )
    .unwrap();
    let p_ptr = unsafe { clic_run_compiled(handle, prompt_req.as_ptr(), std::ptr::null()) };
    let p_resp = unsafe { CStr::from_ptr(p_ptr) }
        .to_str()
        .unwrap()
        .to_owned();
    unsafe { clic_free(p_ptr) };
    assert!(p_resp.contains(r#""status":"run""#), "{p_resp}");
    assert!(p_resp.contains(r#""token":"final-tok""#), "{p_resp}");
    assert!(p_resp.contains(r#""user":"alice""#), "{p_resp}");
    assert!(p_resp.contains(r#""pass":"s3cr3t""#), "{p_resp}");
    assert!(p_resp.contains(r#""pair":["svc.local",8443]"#), "{p_resp}");

    // 3. `"<redacted>"` config layer re-prompts secret when interactive is active.
    let red_req = CString::new(
        r#"{
            "args": [],
            "env": [],
            "config_layers": [{ "kind": "str", "format": "json", "text": "{\"token\":\"<redacted>\",\"auth\":\"none\",\"pair\":[\"h\",80]}" }],
            "mock_prompts": ["reprompted-tok", "reprompted-tok"]
        }"#,
    )
    .unwrap();
    let r_ptr = unsafe { clic_run_compiled(handle, red_req.as_ptr(), std::ptr::null()) };
    let r_resp = unsafe { CStr::from_ptr(r_ptr) }
        .to_str()
        .unwrap()
        .to_owned();
    unsafe { clic_free(r_ptr) };
    assert!(r_resp.contains(r#""status":"run""#), "{r_resp}");
    assert!(r_resp.contains(r#""token":"reprompted-tok""#), "{r_resp}");

    unsafe { clic_free_schema(handle) };
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ffi_literal_paths_variant_constraints_help_width_and_validate_completeness() {
    let dir = temp_dir("pr43");
    let nested = dir.join("nested");
    fs::create_dir_all(&nested).unwrap();
    let cfg_path = nested.join("cfg.json");
    fs::write(
        &cfg_path,
        r#"{"resolved":"data/in.txt","literal":"data/in.txt","target":{"port":8080},"ratio":1.5,"run":{"port":9000}}"#,
    )
    .unwrap();

    // Unit variant with `constraints` must be rejected at schema compile time.
    let bad_schema = CString::new(
        r#"{
            "name": "badunit",
            "fields": [
                {
                    "name": "t",
                    "type": {
                        "kind": "enum",
                        "variants": [{ "name": "off", "payload": null, "constraints": [{ "kind": "non_empty" }] }]
                    }
                }
            ]
        }"#,
    )
    .unwrap();
    let mut bad_handle: *mut ClicSchema = std::ptr::null_mut();
    let bad_ptr = unsafe { clic_compile_schema(bad_schema.as_ptr(), &mut bad_handle) };
    let bad_resp = unsafe { CStr::from_ptr(bad_ptr) }
        .to_str()
        .unwrap()
        .to_owned();
    unsafe { clic_free(bad_ptr) };
    assert!(bad_handle.is_null(), "{bad_resp}");
    assert!(bad_resp.contains("constraints"), "{bad_resp}");

    let schema = CString::new(
        r#"{
            "name": "ffipr43",
            "fields": [
                {
                    "name": "resolved",
                    "type": { "kind": "path" },
                    "doc": "Resolved config-relative path with a deliberately long description for help wrapping verification"
                },
                {
                    "name": "literal",
                    "type": { "kind": "path", "resolve": false },
                    "constraints": [{ "kind": "non_empty" }],
                    "doc": "Literal non-resolved path preserving the user input without joining the config directory"
                },
                {
                    "name": "target",
                    "type": {
                        "kind": "enum",
                        "variants": [
                            { "name": "off", "payload": null },
                            {
                                "name": "port",
                                "payload": { "kind": "int", "bits": "u16" },
                                "constraints": [{ "kind": "min_int", "value": 1 }, { "kind": "max_int", "value": 65535 }]
                            }
                        ]
                    }
                },
                {
                    "name": "ratio",
                    "type": { "kind": "float", "bits": "f32" },
                    "constraints": [{ "kind": "min_float", "value": 0.0 }]
                }
            ],
            "subcommands": [
                {
                    "name": "run",
                    "fields": [
                        { "name": "port", "type": { "kind": "int", "bits": "u16" } }
                    ]
                }
            ],
            "subcommand_required": true
        }"#,
    )
    .unwrap();

    let mut handle: *mut ClicSchema = std::ptr::null_mut();
    let cp = unsafe { clic_compile_schema(schema.as_ptr(), &mut handle) };
    let cs = unsafe { CStr::from_ptr(cp) }.to_str().unwrap().to_owned();
    unsafe { clic_free(cp) };
    assert!(!handle.is_null(), "{cs}");

    // 1. Config-relative `resolved` vs literal `path` (`resolve: false`).
    let cfg_req = CString::new(format!(
        r#"{{"args":["--config","{}","run"],"env":[]}}"#,
        cfg_path.display()
    ))
    .unwrap();
    let cfg_ptr = unsafe { clic_run_compiled(handle, cfg_req.as_ptr(), std::ptr::null()) };
    let cfg_resp = unsafe { CStr::from_ptr(cfg_ptr) }
        .to_str()
        .unwrap()
        .to_owned();
    unsafe { clic_free(cfg_ptr) };
    let cfg_doc = parse_json(&cfg_resp);
    assert_eq!(str_field(&cfg_doc, "status"), "run", "{cfg_resp}");
    let Node::Table(vals) = &cfg_doc["values"].node else {
        panic!("expected values table: {cfg_resp}");
    };
    assert_eq!(
        PathBuf::from(str_field(vals, "resolved")),
        nested.join("data/in.txt")
    );
    assert_eq!(str_field(vals, "literal"), "data/in.txt");

    // 2. Payload variant constraints reject out-of-range value during parse.
    let bad_var_req = CString::new(
        r#"{"args":["--resolved","a","--literal","b","--target.port","0","--ratio","1.0","run","--port","80"],"env":[]}"#,
    )
    .unwrap();
    let bv_ptr = unsafe { clic_run_compiled(handle, bad_var_req.as_ptr(), std::ptr::null()) };
    let bv_resp = unsafe { CStr::from_ptr(bv_ptr) }
        .to_str()
        .unwrap()
        .to_owned();
    unsafe { clic_free(bv_ptr) };
    assert!(bv_resp.contains(r#""status":"error""#), "{bv_resp}");
    assert!(bv_resp.contains("at least 1"), "{bv_resp}");

    // 3. `help_width` wraps help output cleanly and preserves `<path>` placeholder.
    let narrow_req = CString::new(r#"{"args":["--help"],"env":[],"help_width":45}"#).unwrap();
    let wide_req = CString::new(r#"{"args":["--help"],"env":[],"help_width":140}"#).unwrap();
    let np = unsafe { clic_run_compiled(handle, narrow_req.as_ptr(), std::ptr::null()) };
    let wp = unsafe { clic_run_compiled(handle, wide_req.as_ptr(), std::ptr::null()) };
    let narrow_doc = parse_json(unsafe { CStr::from_ptr(np) }.to_str().unwrap());
    let wide_doc = parse_json(unsafe { CStr::from_ptr(wp) }.to_str().unwrap());
    unsafe {
        clic_free(np);
        clic_free(wp);
    }
    let narrow_help = str_field(&narrow_doc, "stdout");
    let wide_help = str_field(&wide_doc, "stdout");
    assert!(narrow_help.contains("--literal <path>"), "{narrow_help}");
    assert!(
        narrow_help.lines().count() > wide_help.lines().count(),
        "expected narrow help to wrap onto more lines:\n{narrow_help}\n---\n{wide_help}"
    );

    // 4. `clic_validate_compiled` checks variant constraints, int/f32 ranges, and subcommands.
    let validate_cases = [
        (
            r#"{"values":{"resolved":"a","literal":"b","target":{"variant":"port","value":0},"ratio":1.0,"run":{"port":80}},"subcommands":["run"]}"#,
            "at least 1",
        ),
        (
            r#"{"values":{"resolved":"a","literal":"b","target":"off","ratio":1.0,"run":{"port":70000}},"subcommands":["run"]}"#,
            "u16",
        ),
        (
            r#"{"values":{"resolved":"a","literal":"b","target":"off","ratio":1e40,"run":{"port":80}},"subcommands":["run"]}"#,
            "f32",
        ),
        (
            r#"{"values":{"resolved":"a","literal":"b","target":"off","ratio":"NaN","run":{"port":80}},"subcommands":["run"]}"#,
            "NaN",
        ),
        (
            r#"{"values":{"resolved":"a","literal":"b","target":"off","ratio":1.0},"subcommands":[]}"#,
            "missing required subcommand",
        ),
        (
            r#"{"values":{"resolved":"a","literal":"b","target":"off","ratio":1.0},"subcommands":["bogus"]}"#,
            "unknown subcommand",
        ),
    ];
    for (req_str, needle) in validate_cases {
        let req = CString::new(req_str).unwrap();
        let vp = unsafe { clic_validate_compiled(handle, req.as_ptr(), std::ptr::null()) };
        let vresp = unsafe { CStr::from_ptr(vp) }.to_str().unwrap().to_owned();
        unsafe { clic_free(vp) };
        assert!(
            vresp.contains(r#""status":"error""#) && vresp.contains(needle),
            "expected error containing `{needle}` for {req_str}, got {vresp}"
        );
    }

    let ok_val = CString::new(
        r#"{"values":{"resolved":"a","literal":"b","target":{"variant":"port","value":443},"ratio":1.5,"run":{"port":8080}},"subcommands":["run"]}"#,
    )
    .unwrap();
    let ovp = unsafe { clic_validate_compiled(handle, ok_val.as_ptr(), std::ptr::null()) };
    let oresp = unsafe { CStr::from_ptr(ovp) }.to_str().unwrap().to_owned();
    unsafe { clic_free(ovp) };
    assert!(oresp.contains(r#""status":"ok""#), "{oresp}");

    unsafe { clic_free_schema(handle) };
    let _ = fs::remove_dir_all(&dir);
}
