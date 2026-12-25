//! Stress and adversarial fuzz tests for `clic-ffi`: bounded `SchemaArena`
//! memory under thousands of distinct valid and rejected schemas, and panic-free
//! / secret-safe handling of mutated JSON requests and hostile host callbacks.

#![cfg(all(
    feature = "toml",
    feature = "json",
    feature = "yaml",
    feature = "interactive",
    feature = "completions"
))]

use std::ffi::{CStr, CString, c_char, c_void};
use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

use clic_ffi::{
    ClicHooks, ClicSchema, ClicWriteResult, clic_compile_schema, clic_free, clic_free_schema,
    clic_run, clic_run_compiled, clic_run_with_hooks, clic_validate_compiled,
};

fn run_raw(req: &CString) -> String {
    let ptr = unsafe { clic_run(req.as_ptr()) };
    assert!(!ptr.is_null(), "clic_run returned null pointer");
    let out = unsafe { CStr::from_ptr(ptr) }
        .to_str()
        .expect("clic_run must always return valid UTF-8 JSON")
        .to_owned();
    unsafe { clic_free(ptr) };
    out
}

#[cfg(target_os = "linux")]
fn resident_kib() -> Option<u64> {
    let statm = std::fs::read_to_string("/proc/self/statm").ok()?;
    let pages: u64 = statm.split_whitespace().nth(1)?.parse().ok()?;
    // Linux default page size is 4 KiB on x86_64; approximate KiB is sufficient
    // for detecting multi-megabyte unbounded arena leaks.
    Some(pages * 4)
}

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn range(&mut self, upper: usize) -> usize {
        (self.next() as usize) % upper
    }
}

unsafe extern "C" fn hostile_callback(
    user_data: *mut c_void,
    _req_ptr: *const c_char,
    write_res: ClicWriteResult,
    rust_ctx: *mut c_void,
) {
    let mode = user_data as usize;
    match mode % 4 {
        0 => {
            // Write nothing (simulates host crash / exception).
        }
        1 => {
            let bad = b"{not valid json";
            unsafe { write_res(rust_ctx, bad.as_ptr().cast::<c_char>(), bad.len()) };
        }
        2 => {
            let empty = b"";
            unsafe { write_res(rust_ctx, empty.as_ptr().cast::<c_char>(), empty.len()) };
        }
        _ => {
            let ok = b"{\"ok\":false,\"error\":\"rejected by hostile hook\"}";
            unsafe { write_res(rust_ctx, ok.as_ptr().cast::<c_char>(), ok.len()) };
        }
    }
}

#[test]
#[ignore = "stress scenario; run with -- --ignored"]
fn ffi_arena_eviction_and_mutated_request_fuzz_stress() {
    const CANARY: &str = "FFI_SECRET_CANARY_424242";

    // Warm up allocator and schema cache before recording baseline RSS.
    for i in 0..200usize {
        let valid = CString::new(format!(
            r#"{{"schema":{{"name":"warm-{i}","fields":[{{"name":"port","type":{{"kind":"int","bits":"u16"}},"has_default":true,"default_value":{}}},{{"name":"token","type":{{"kind":"secret","inner":{{"kind":"string"}}}},"has_default":false}}]}},"args":["--port","8080"],"env":[["WARM_{i}_TOKEN","{CANARY}"]]}}"#,
            1000 + (i % 500)
        ))
        .unwrap();
        let out = run_raw(&valid);
        assert!(out.contains("\"status\":\"run\""), "{out}");
        assert!(
            out.contains(CANARY),
            "run values must carry decoded secret for host Secret<T>: {out}"
        );

        let rejected = CString::new(format!(
            r#"{{"schema":{{"name":"bad-warm-{i}","fields":[{{"name":"config","type":{{"kind":"string"}}}}]}},"args":[],"env":[]}}"#
        ))
        .unwrap();
        let err = run_raw(&rejected);
        assert!(err.contains("\"status\":\"error\""), "{err}");
    }

    #[cfg(target_os = "linux")]
    let rss_before = resident_kib();

    for i in 0..2_000usize {
        let valid = CString::new(format!(
            r#"{{"schema":{{"name":"churn-{i}","fields":[{{"name":"port","type":{{"kind":"int","bits":"u16"}},"has_default":true,"default_value":{}}},{{"name":"host","type":{{"kind":"string"}},"has_default":true,"default_value":"host-{i}"}},{{"name":"secret","type":{{"kind":"secret","inner":{{"kind":"string"}}}},"has_default":false}}]}},"args":["--print-config","json"],"env":[["CHURN_{i}_SECRET","{CANARY}"]]}}"#,
            2000 + (i % 1000)
        ))
        .unwrap();
        let out = run_raw(&valid);
        assert!(out.contains("\"status\":\"exit\""), "{out}");
        assert!(!out.contains(CANARY), "secret leaked at churn {i}: {out}");

        let rejected = CString::new(format!(
            r#"{{"schema":{{"name":"bad-churn-{i}","fields":[{{"name":"a","type":{{"kind":"string"}},"constraints":[{{"kind":"min_int","value":3}}]}}]}},"args":[],"env":[]}}"#
        ))
        .unwrap();
        let err = run_raw(&rejected);
        assert!(err.contains("\"status\":\"error\""), "{err}");
    }

    #[cfg(target_os = "linux")]
    if let (Some(before), Some(after)) = (rss_before, resident_kib()) {
        let growth_kib = after.saturating_sub(before);
        assert!(
            growth_kib < 16 * 1024,
            "FFI RSS grew by {growth_kib} KiB across 4,000 schemas (before={before}, after={after})"
        );
    }

    let mut rng = Rng::new(0xFF1_57EE_2026_0001);
    let seeds = [
        format!(
            r#"{{"schema":{{"name":"f","fields":[{{"name":"s","type":{{"kind":"secret","inner":{{"kind":"string"}}}}}}]}},"args":["--s={CANARY}"],"env":[]}}"#
        ),
        format!(
            r#"{{"schema":{{"name":"f","fields":[{{"name":"n","type":{{"kind":"int","bits":"u16"}},"validator":"v0"}},{{"name":"s","type":{{"kind":"secret","inner":{{"kind":"string"}}}}}}]}},"args":["--n","10"],"env":[["F_S","{CANARY}"]]}}"#
        ),
        r#"{"schema":{"name":"f","fields":[{"name":"x","type":{"kind":"unknown"}}]},"args":[],"env":[]}"#.to_owned(),
        r#"{"schema":null,"args":123,"env":"bad"}"#.to_owned(),
        format!(r#"{{"schema":{{"name":"f","redacted":"","fields":[]}},"args":["{CANARY}"],"env":[]}}"#),
    ];

    for i in 0..3_000usize {
        let base = &seeds[rng.range(seeds.len())];
        let payload = match i % 5 {
            0 => base.clone(),
            1 => {
                let chars: Vec<char> = base.chars().collect();
                let cut = rng.range(chars.len().max(1));
                chars[..cut].iter().collect()
            }
            2 => {
                // Deeply nested JSON object (> MAX_TREE_DEPTH = 128).
                let depth = 132 + rng.range(30);
                format!(
                    "{}{{\"secret\":\"{CANARY}\"}}{}",
                    "{\"a\":".repeat(depth),
                    "}".repeat(depth)
                )
            }
            3 => {
                // Non-UTF-8 C string bytes (no interior NUL).
                let mut bytes = base.as_bytes().to_vec();
                bytes.push(0xff);
                bytes.push(0xfe);
                let cstr = CString::new(bytes).unwrap();
                let out = run_raw(&cstr);
                assert!(out.starts_with('{') && out.ends_with('}'), "{out}");
                assert!(
                    !out.contains(CANARY),
                    "secret leaked in raw bytes {i}: {out}"
                );
                continue;
            }
            _ => {
                let mut mutated = base.clone();
                mutated.push_str(match rng.range(4) {
                    0 => "}",
                    1 => "\"",
                    2 => ",\"extra\":999999999999999999999999999999}",
                    _ => "]",
                });
                mutated
            }
        };

        let cstr = CString::new(payload).unwrap();
        let out = if i % 3 == 0 {
            let hooks = ClicHooks {
                user_data: i as *mut c_void,
                prompt_cb: Some(hostile_callback),
                format_cb: Some(hostile_callback),
                validate_cb: Some(hostile_callback),
                ..ClicHooks::new()
            };
            let ptr = unsafe { clic_run_with_hooks(cstr.as_ptr(), &hooks) };
            assert!(!ptr.is_null());
            let s = unsafe { CStr::from_ptr(ptr) }
                .to_str()
                .expect("valid UTF-8 JSON")
                .to_owned();
            unsafe { clic_free(ptr) };
            s
        } else {
            run_raw(&cstr)
        };
        assert!(
            out.starts_with('{') && out.ends_with('}'),
            "not JSON: {out}"
        );
        if !out.contains("\"status\":\"run\"") {
            assert!(
                !out.contains(CANARY),
                "FFI fuzz case {i} leaked secret:\n{out}"
            );
        }
    }
}

unsafe extern "C" fn counting_validator(
    user_data: *mut c_void,
    req_ptr: *const c_char,
    write_res: ClicWriteResult,
    rust_ctx: *mut c_void,
) {
    if !user_data.is_null() {
        let counter = unsafe { &*(user_data as *const AtomicUsize) };
        counter.fetch_add(1, Ordering::Relaxed);
    }
    let req = unsafe { CStr::from_ptr(req_ptr) }.to_str().unwrap_or("");
    let resp: &[u8] = if req.contains("bad-value") {
        b"{\"err\":\"rejected by counting validator\"}"
    } else {
        b"{\"ok\":true}"
    };
    unsafe { write_res(rust_ctx, resp.as_ptr().cast::<c_char>(), resp.len()) };
}

fn compile_checked(schema_json: &str) -> *mut ClicSchema {
    let c_schema = CString::new(schema_json).unwrap();
    let mut handle: *mut ClicSchema = std::ptr::null_mut();
    let ptr = unsafe { clic_compile_schema(c_schema.as_ptr(), &mut handle) };
    assert!(!ptr.is_null(), "clic_compile_schema returned null");
    let out = unsafe { CStr::from_ptr(ptr) }.to_str().unwrap().to_owned();
    unsafe { clic_free(ptr) };
    assert!(
        out.contains("\"status\":\"ok\"") && !handle.is_null(),
        "schema compilation failed: {out}"
    );
    handle
}

fn run_compiled_raw(handle: *const ClicSchema, req: &CString, hooks: Option<&ClicHooks>) -> String {
    let hooks_ptr = hooks.map_or(std::ptr::null(), |h| h as *const ClicHooks);
    let ptr = unsafe { clic_run_compiled(handle, req.as_ptr(), hooks_ptr) };
    assert!(!ptr.is_null(), "clic_run_compiled returned null");
    let out = unsafe { CStr::from_ptr(ptr) }
        .to_str()
        .expect("clic_run_compiled must return valid UTF-8 JSON")
        .to_owned();
    unsafe { clic_free(ptr) };
    out
}

fn validate_compiled_raw(
    handle: *const ClicSchema,
    req: &CString,
    hooks: Option<&ClicHooks>,
) -> String {
    let hooks_ptr = hooks.map_or(std::ptr::null(), |h| h as *const ClicHooks);
    let ptr = unsafe { clic_validate_compiled(handle, req.as_ptr(), hooks_ptr) };
    assert!(!ptr.is_null(), "clic_validate_compiled returned null");
    let out = unsafe { CStr::from_ptr(ptr) }
        .to_str()
        .expect("clic_validate_compiled must return valid UTF-8 JSON")
        .to_owned();
    unsafe { clic_free(ptr) };
    out
}

#[test]
#[ignore = "stress scenario; run with -- --ignored"]
fn ffi_multithreaded_compiled_handles_and_callbacks_stress() {
    const CANARY: &str = "MT_FFI_CANARY_778899";
    let shared_schema = r#"{
        "name": "mtapp",
        "version": "1.0.0",
        "no_config": true,
        "fields": [
            {"name": "dir", "type": {"kind": "optional", "inner": {"kind": "string"}}, "short": "C", "local": true},
            {"name": "pager", "type": {"kind": "bool"}, "short": "p", "negate_short": "P", "negate_long": "no-pager", "has_default": true, "default_value": true},
            {"name": "tag", "type": {"kind": "string"}, "validator": "v_tag", "has_default": true, "default_value": "ok"},
            {"name": "token", "type": {"kind": "secret", "inner": {"kind": "string"}}, "env": {"mode": "custom", "value": "MT_SECRET"}}
        ],
        "subcommands": [
            {
                "name": "run",
                "fields": [
                    {"name": "commit", "type": {"kind": "optional", "inner": {"kind": "string"}}, "short": "C"}
                ]
            }
        ]
    }"#;

    let shared_handle = compile_checked(shared_schema);
    let shared_addr = shared_handle as usize;

    #[cfg(target_os = "linux")]
    let rss_before = resident_kib();

    let threads: Vec<_> = (0..12usize)
        .map(|tid| {
            std::thread::spawn(move || {
                let handle = shared_addr as *const ClicSchema;
                let counter = AtomicUsize::new(0);
                let hooks = ClicHooks {
                    user_data: (&counter as *const AtomicUsize as *mut AtomicUsize).cast::<c_void>(),
                    validate_cb: Some(counting_validator),
                    ..ClicHooks::new()
                };

                for iter in 0..250usize {
                    let tag = if iter % 5 == 0 {
                        "bad-value".to_owned()
                    } else {
                        format!("ok-t{tid}-{iter}")
                    };
                    let req = CString::new(format!(
                        r#"{{"args":["-C","/dir/{tid}","-P","--tag","{tag}","run","-C","rev-{tid}"],"env":[["MT_SECRET","{CANARY}"]]}}"#
                    ))
                    .unwrap();
                    let out = run_compiled_raw(handle, &req, Some(&hooks));
                    if iter % 5 == 0 {
                        assert!(out.contains("\"status\":\"error\""), "{out}");
                        assert!(!out.contains(CANARY), "secret leaked in MT error: {out}");
                    } else {
                        assert!(out.contains("\"status\":\"run\""), "{out}");
                        assert!(out.contains(&format!("rev-{tid}")), "{out}");
                    }

                    // Exercise concurrent `clic_validate_compiled` on the same shared handle.
                    let val_req = CString::new(format!(
                        r#"{{"subcommands":["run"],"values":{{"dir":"/dir/{tid}","pager":false,"tag":"{tag}","token":"{CANARY}","run":{{"commit":"rev-{tid}"}}}}}}"#
                    ))
                    .unwrap();
                    let vout = validate_compiled_raw(handle, &val_req, Some(&hooks));
                    if iter % 5 == 0 {
                        assert!(vout.contains("\"status\":\"error\""), "{vout}");
                        assert!(!vout.contains(CANARY), "secret leaked in validate: {vout}");
                    } else {
                        assert!(vout.contains("\"status\":\"ok\""), "{vout}");
                    }

                    // Exercise per-thread compile/run/free lifecycle and shared cache eviction.
                    if iter % 10 == 0 {
                        let eph_schema = format!(
                            r#"{{"name":"eph-{tid}-{iter}","no_config":true,"fields":[{{"name":"n","type":{{"kind":"int","bits":"u16"}},"has_default":true,"default_value":{}}}]}}"#,
                            tid + iter
                        );
                        let eph = compile_checked(&eph_schema);
                        let eph_req = CString::new(r#"{"args":["--n","77"],"env":[]}"#).unwrap();
                        let eph_out = run_compiled_raw(eph, &eph_req, None);
                        assert!(eph_out.contains("\"n\":77"), "{eph_out}");
                        unsafe { clic_free_schema(eph) };

                        let uncached = CString::new(format!(
                            r#"{{"schema":{eph_schema},"args":["--help"],"env":[]}}"#
                        ))
                        .unwrap();
                        let hout = run_raw(&uncached);
                        assert!(hout.contains("\"status\":\"exit\""), "{hout}");
                    }
                }
                assert_eq!(counter.load(Ordering::Relaxed), 500);
            })
        })
        .collect();

    for t in threads {
        t.join().unwrap();
    }
    unsafe { clic_free_schema(shared_handle) };

    #[cfg(target_os = "linux")]
    if let (Some(before), Some(after)) = (rss_before, resident_kib()) {
        let growth_kib = after.saturating_sub(before);
        assert!(
            growth_kib < 24 * 1024,
            "MT FFI RSS grew by {growth_kib} KiB (before={before}, after={after})"
        );
    }
}

#[test]
#[ignore = "stress scenario; run with -- --ignored"]
fn ffi_large_schema_and_grammar_extensions_fuzz() {
    const CANARY: &str = "LARGE_FFI_SECRET_112233";

    let mut flat_fields = Vec::new();
    for i in 0..260usize {
        flat_fields.push(format!(
            r#"{{"name":"flag_{i}","type":{{"kind":"bool"}},"has_default":true,"default_value":false}}"#
        ));
    }
    flat_fields.push(
        r#"{"name":"pager","type":{"kind":"bool"},"short":"p","negate_short":"P","negate_long":"no-pager","has_default":true,"default_value":true}"#.to_owned(),
    );
    flat_fields.push(
        r#"{"name":"extract","type":{"kind":"bool"},"short":"x","short_aliases":["e"],"aliases":["get"],"hidden_aliases":["legacy-get"],"has_default":true,"default_value":false}"#.to_owned(),
    );
    for (name, ch) in [
        ("progress", "#"),
        ("usage_flag", "?"),
        ("dot_files", "."),
        ("at_mode", "@"),
        ("dollar_mode", "$"),
        ("semi_mode", ";"),
    ] {
        flat_fields.push(format!(
            r#"{{"name":"{name}","type":{{"kind":"bool"}},"short":"{ch}","has_default":true,"default_value":false}}"#
        ));
    }
    flat_fields.push(
        r#"{"name":"http10","long":"http1.0","type":{"kind":"bool"},"has_default":true,"default_value":false}"#.to_owned(),
    );
    flat_fields.push(
        r#"{"name":"vars","long":"arg","type":{"kind":"map","inner":{"kind":"string"}},"num_args":2,"has_default":true,"default_value":{}}"#.to_owned(),
    );
    flat_fields.push(
        r#"{"name":"token","type":{"kind":"secret","inner":{"kind":"string"}},"env":{"mode":"custom","value":"LARGE_TOKEN"}}"#.to_owned(),
    );

    let flat_schema = format!(
        r#"{{"name":"largeflat","version":"1.0.0","meta":{{"short_help":false}},"fields":[{}]}}"#,
        flat_fields.join(",")
    );
    let flat_handle = compile_checked(&flat_schema);

    let ok_req = CString::new(format!(
        r#"{{"args":["--flag-0","--flag-259","-P","--get","-#","-?","-.","-@","-$","-;","--http1.0","--arg","env","prod"],"env":[["LARGE_TOKEN","{CANARY}"]]}}"#
    ))
    .unwrap();
    let ok_out = run_compiled_raw(flat_handle, &ok_req, None);
    assert!(ok_out.contains("\"status\":\"run\""), "{ok_out}");
    assert!(ok_out.contains("\"flag_0\":true"), "{ok_out}");
    assert!(ok_out.contains("\"flag_259\":true"), "{ok_out}");
    assert!(ok_out.contains("\"pager\":false"), "{ok_out}");
    assert!(ok_out.contains("\"http10\":true"), "{ok_out}");
    assert!(ok_out.contains("\"env\":\"prod\""), "{ok_out}");

    // Validate generated bash and zsh completions on the 270-flag FFI schema.
    for shell in ["bash", "zsh"] {
        let comp_req = CString::new(format!(
            r#"{{"args":["--completions","{shell}"],"env":[["LARGE_TOKEN","{CANARY}"]]}}"#
        ))
        .unwrap();
        let comp_out = run_compiled_raw(flat_handle, &comp_req, None);
        assert!(comp_out.contains("\"status\":\"exit\""), "{comp_out}");
        assert!(!comp_out.contains(CANARY), "secret leaked in {shell}");
        assert!(
            !comp_out.contains("legacy-get"),
            "hidden alias leaked in {shell}"
        );
        // Extract the JSON-escaped stdout string via `clic::format::json`.
        let origin = clic::tree::Origin::file("", std::path::PathBuf::new(), String::new());
        let parsed =
            clic::format::ConfigFormat::parse(&clic::format::json::JsonFormat, &origin, &comp_out)
                .unwrap();
        let clic::tree::Node::Scalar(clic::tree::Scalar::String(script)) = &parsed["stdout"].node
        else {
            panic!("expected stdout string");
        };
        if Command::new(shell).arg("--version").output().is_ok() {
            let mut child = Command::new(shell)
                .arg("-n")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            child
                .stdin
                .as_mut()
                .unwrap()
                .write_all(script.as_bytes())
                .unwrap();
            let out = child.wait_with_output().unwrap();
            assert!(
                out.status.success(),
                "`{shell} -n` failed on 270-flag FFI completions:\n{}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
    }

    // Also compile and test a 60-subcommand schema with a `local` parent flag reused by every child.
    let mut subs = Vec::new();
    for i in 0..60usize {
        subs.push(format!(
            r#"{{"name":"cmd-{i}","fields":[{{"name":"child_dir","type":{{"kind":"optional","inner":{{"kind":"string"}}}},"short":"C"}}]}}"#
        ));
    }
    let sub_schema = format!(
        r#"{{"name":"largesubs","version":"1.0.0","no_config":true,"fields":[{{"name":"root_dir","type":{{"kind":"optional","inner":{{"kind":"string"}}}},"short":"C","local":true}}],"subcommands":[{}]}}"#,
        subs.join(",")
    );
    let sub_handle = compile_checked(&sub_schema);
    let sub_req =
        CString::new(r#"{"args":["-C","/root","cmd-59","-C","/child"],"env":[]}"#).unwrap();
    let sub_out = run_compiled_raw(sub_handle, &sub_req, None);
    assert!(sub_out.contains("\"root_dir\":\"/root\""), "{sub_out}");
    assert!(sub_out.contains("\"child_dir\":\"/child\""), "{sub_out}");
    unsafe { clic_free_schema(sub_handle) };

    // Adversarial fuzzing against the compiled 270-flag handle (including bad hooks & null pointers).
    let null_out_ptr =
        unsafe { clic_run_compiled(std::ptr::null(), ok_req.as_ptr(), std::ptr::null()) };
    assert!(!null_out_ptr.is_null());
    let null_out = unsafe { CStr::from_ptr(null_out_ptr) }
        .to_str()
        .unwrap()
        .to_owned();
    unsafe { clic_free(null_out_ptr) };
    assert!(null_out.contains("null schema handle"), "{null_out}");

    let bad_hooks = ClicHooks {
        struct_size: 4,
        ..ClicHooks::new()
    };
    let bad_h_out = run_compiled_raw(flat_handle, &ok_req, Some(&bad_hooks));
    assert!(
        bad_h_out.contains("invalid ClicHooks.struct_size"),
        "{bad_h_out}"
    );

    let mut rng = Rng::new(0x01A6_EFF1_2026_4321);
    let toks = [
        "--flag-0",
        "--flag-259",
        "--no-flag-12",
        "-P",
        "-p",
        "--no-pager",
        "-e",
        "--get",
        "--legacy-get",
        "-#",
        "-?",
        "-.",
        "-@",
        "-$",
        "-;",
        "--http1.0",
        "--arg",
        "--arg=k=v",
        "k",
        "v",
        "--print-config",
        "json",
        "--print-schema",
        "--",
        "-pP#?.@$;",
    ];
    for i in 0..1_500usize {
        let mut args = Vec::new();
        if i % 15 == 0 {
            args.push(format!("\"--token={CANARY}\""));
        }
        let n = rng.range(10);
        for _ in 0..n {
            let t = toks[rng.range(toks.len())];
            args.push(format!("\"{t}\""));
        }
        let req = CString::new(format!(
            r#"{{"args":[{}],"env":[["LARGE_TOKEN","{CANARY}"]]}}"#,
            args.join(",")
        ))
        .unwrap();
        let out = run_compiled_raw(flat_handle, &req, None);
        assert!(out.starts_with('{') && out.ends_with('}'), "{out}");
        if !out.contains("\"status\":\"run\"") {
            assert!(
                !out.contains(CANARY),
                "large FFI fuzz {i} leaked secret:\n{out}"
            );
        }
    }

    unsafe { clic_free_schema(flat_handle) };
}
