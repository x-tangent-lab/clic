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

use clic_ffi::{ClicHooks, ClicWriteResult, clic_free, clic_run, clic_run_with_hooks};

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

    // 1. Warm up allocator + schema cache with 200 distinct valid + rejected schemas.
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

    // 2. Churn 2,000 distinct valid schemas + 2,000 distinct rejected schemas.
    //    Unbounded `Box::leak` would retain ~37+ MiB here; bounded `SchemaArena` stays flat.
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

    // 3. 3,000 mutated JSON FFI requests + hostile host callbacks: zero panics, zero secret leaks.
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
                // Truncate at a UTF-8 char boundary.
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
