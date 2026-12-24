//! Robustness, OS/filesystem, shell-completion syntax, deterministic
//! adversarial fuzzing, and external downstream consumer scenarios.
//!
//! Fast OS/completion checks run with the regular integration suite; heavy
//! adversarial fuzzing and external crate build tests are `#[ignore]` so PR
//! runs stay quick while full stress runs execute them via `-- --ignored`.

#![cfg(all(
    feature = "derive",
    feature = "toml",
    feature = "json",
    feature = "yaml",
    feature = "completions",
    feature = "interactive"
))]

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::io::Write;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use clic::{Clic, Color, ErrorKind, Format, Outcome, ParseOptions, Secret, Verbosity, exit};

fn temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir =
        std::env::temp_dir().join(format!("clic-scen-{label}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn os_filesystem_permissions_symlinks_unicode_paths_and_non_utf8_env() {
    #[derive(Debug, PartialEq, Clic)]
    #[clic(name = "osapp", discover(local))]
    struct OsApp {
        #[clic(flatten)]
        color: Color,
        #[clic(default = "ok")]
        name: String,
        root: Option<clic::Path>,
        #[clic(env = "RAW_PATH")]
        raw_path: Option<clic::Path>,
    }

    let base = temp_dir("os-fs");

    // 1. Spaces and non-ASCII Unicode in cwd, config directory, and relative `clic::Path`.
    let uni_dir = base.join("café dir").join("sub 日本語");
    fs::create_dir_all(&uni_dir).unwrap();
    fs::write(
        uni_dir.join("osapp.toml"),
        "name = \"from-unicode\"\nroot = \"data file/é.txt\"\n",
    )
    .unwrap();

    let raw_bytes: Vec<u8> = b"/tmp/non-utf8-\xff\xfe-dir".to_vec();
    let unrelated_bytes: Vec<u8> = b"ignored-\x80\xff".to_vec();
    let env_vars: Vec<(OsString, OsString)> = vec![
        ("UNRELATED_BIN".into(), OsString::from_vec(unrelated_bytes)),
        ("RAW_PATH".into(), OsString::from_vec(raw_bytes.clone())),
    ];

    let Outcome::Run(parsed) = OsApp::parse_with(
        Vec::<&str>::new(),
        env_vars,
        ParseOptions::new().with_cwd(&uni_dir),
    )
    .unwrap() else {
        panic!("expected Run");
    };
    assert_eq!(parsed.value.name, "from-unicode");
    assert_eq!(
        parsed.value.root.as_ref().unwrap().as_os_str(),
        uni_dir.join("data file/é.txt").as_os_str()
    );
    assert_eq!(
        parsed.value.raw_path.as_ref().unwrap().as_os_str(),
        OsString::from_vec(raw_bytes)
    );

    // 2. Symlinked config file resolves relative paths against the config path's directory.
    let target_dir = base.join("real-cfg");
    let link_dir = base.join("link-cfg");
    fs::create_dir_all(&target_dir).unwrap();
    fs::create_dir_all(&link_dir).unwrap();
    let real_cfg = target_dir.join("real.toml");
    fs::write(&real_cfg, "name = \"via-symlink\"\nroot = \"rel.dat\"\n").unwrap();
    let link_cfg = link_dir.join("linked.toml");
    symlink(&real_cfg, &link_cfg).unwrap();

    let Outcome::Run(sym_parsed) = OsApp::parse_with(
        ["-c", link_cfg.to_str().unwrap()],
        Vec::<(&str, &str)>::new(),
        ParseOptions::new().with_cwd(&base),
    )
    .unwrap() else {
        panic!("expected Run via symlink");
    };
    assert_eq!(sym_parsed.value.name, "via-symlink");
    assert!(
        std::path::Path::new(sym_parsed.value.root.as_ref().unwrap().as_os_str())
            .ends_with("rel.dat")
    );

    // 3. Unreadable config file returns `ErrorKind::Io` cleanly (skip if running as root).
    let unreadable = base.join("locked.toml");
    fs::write(&unreadable, "name = \"secret\"\n").unwrap();
    fs::set_permissions(&unreadable, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::read_to_string(&unreadable).is_err() {
        let err = OsApp::parse_with(
            ["-c", unreadable.to_str().unwrap()],
            Vec::<(&str, &str)>::new(),
            ParseOptions::new().with_cwd(&base),
        )
        .unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Io, "{err}");
    }
    let _ = fs::set_permissions(&unreadable, fs::Permissions::from_mode(0o600));

    // 4. Terminal color environment rules (`NO_COLOR`, `CLICOLOR`, `CLICOLOR_FORCE`, `TERM=dumb`).
    let single_env = |key: &'static str, val: &'static str| {
        move |k: &str| (k == key).then(|| OsString::from(val))
    };
    assert!(!Color::Auto.use_color_with(true, single_env("NO_COLOR", "1")));
    assert!(!Color::Auto.use_color_with(true, single_env("CLICOLOR", "0")));
    assert!(Color::Auto.use_color_with(false, single_env("CLICOLOR_FORCE", "1")));
    assert!(!Color::Auto.use_color_with(true, single_env("TERM", "dumb")));
    assert!(Color::Always.use_color_with(false, single_env("NO_COLOR", "1")));
    assert!(!Color::Never.use_color_with(true, single_env("CLICOLOR_FORCE", "1")));

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn shell_completion_scripts_pass_available_shell_syntax_checkers() {
    #[derive(Debug, Clic)]
    enum Mode {
        Fast,
        SafeMode,
    }

    #[derive(Debug, Clic)]
    struct Target {
        host: String,
        #[clic(default = 443)]
        port: u16,
    }

    #[derive(Debug, Clic)]
    enum Sub {
        /// Run worker
        Serve {
            #[clic(short = 'p', default = 8080)]
            port: u16,
            #[clic(default = Mode::Fast)]
            mode: Mode,
            #[clic(default)]
            targets: BTreeMap<String, Target>,
        },
        /// Inspect state
        Status,
    }

    #[derive(Debug, Clic)]
    #[clic(
        name = "comp-tool",
        version = "2.0.0",
        discover(local),
        meta(prefix, unset = "clear"),
        remap("serve.targets.api.host" => "api-host", short = 'a')
    )]
    struct CompCli {
        #[clic(flatten)]
        verbosity: Verbosity,
        #[clic(flatten)]
        color: Color,
        #[clic(flatten)]
        format: Format,
        #[clic(hidden)]
        internal_debug: bool,
        #[clic(env = "COMP_SECRET")]
        secret_key: Secret<String>,
        #[clic(subcommand)]
        cmd: Sub,
    }

    for shell in ["bash", "zsh", "fish"] {
        let Outcome::Exit { stdout, code, .. } = CompCli::parse_from(
            ["--clic-completions", shell],
            [("COMP_SECRET", "DO_NOT_LEAK_COMP")],
        )
        .unwrap() else {
            panic!("expected completion exit for {shell}");
        };
        assert_eq!(code, exit::OK);
        assert!(!stdout.trim().is_empty(), "empty completion for {shell}");
        assert!(
            !stdout.contains("DO_NOT_LEAK_COMP"),
            "secret leaked in {shell} completions"
        );
        assert!(
            !stdout.contains("internal-debug"),
            "hidden flag leaked in {shell} completions"
        );
        assert!(
            !stdout.contains("--secret-key"),
            "non-allow_cli secret advertised in {shell} completions"
        );

        let check_available = Command::new(shell).arg("--version").output();
        if shell == "bash" {
            assert!(
                check_available.is_ok(),
                "`bash` must be available to syntax-check bash completions"
            );
        }
        if check_available.is_ok() {
            let mut child = Command::new(shell)
                .arg("-n")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap_or_else(|e| panic!("failed to spawn `{shell} -n`: {e}"));
            child
                .stdin
                .as_mut()
                .unwrap()
                .write_all(stdout.as_bytes())
                .unwrap();
            let out = child.wait_with_output().unwrap();
            assert!(
                out.status.success(),
                "`{shell} -n` rejected generated completion script:\nstderr: {}\nscript:\n{stdout}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
    }
}

/// Deterministic XorShift64 PRNG for repeatable adversarial stress tests.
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

    fn pick<'a, T>(&mut self, slice: &'a [T]) -> &'a T {
        &slice[self.range(slice.len())]
    }
}

#[test]
#[ignore = "stress scenario; run with -- --ignored"]
fn adversarial_fuzz_cli_and_env_never_panics_or_leaks_secrets() {
    const CANARY: &str = "TOP_SECRET_CANARY_987654";

    #[derive(Debug, Clic)]
    enum Mode {
        Fast,
        Safe,
    }

    #[derive(Debug, Clic)]
    struct Route {
        target: String,
        tls: bool,
        token: Option<Secret<String>>,
    }

    #[derive(Debug, Clic)]
    enum Cmd {
        Run {
            #[clic(short = 'p', default = 8080, min = 1, max = 65535)]
            port: u16,
            #[clic(default = Mode::Fast)]
            mode: Mode,
            #[clic(default)]
            routes: BTreeMap<String, Route>,
            #[clic(default)]
            tags: Vec<String>,
            #[clic(conflicts_with = "beta")]
            alpha: Option<String>,
            beta: Option<String>,
        },
        Status,
    }

    #[derive(Debug, Clic)]
    #[clic(
        name = "fuzzapp",
        version = "2.0.0",
        overrides = "both",
        remap("run.routes.web.target" => "web", short = 'w')
    )]
    struct FuzzApp {
        #[clic(flatten)]
        verbosity: Verbosity,
        #[clic(flatten)]
        color: Color,
        #[clic(env = "FUZZ_SECRET")]
        secret: Secret<String>,
        #[clic(default = 0.0)]
        ratio: f64,
        #[clic(subcommand)]
        cmd: Option<Cmd>,
    }

    let mut rng = Rng::new(0xC11C_2026_F00D_CAFE);

    let tokens: &[&str] = &[
        "",
        "-",
        "--",
        "-v",
        "-vvv",
        "-q",
        "-h",
        "-V",
        "-p",
        "-w",
        "--port",
        "--port=80",
        "--port=99999",
        "--port=-1",
        "--mode=fast",
        "--mode=bogus",
        "--color=always",
        "--ratio=inf",
        "--ratio=NaN",
        "--ratio=1e309",
        "--ratio=1e300",
        "--alpha=x",
        "--beta=y",
        "--unset",
        "routes.web",
        "--print-config",
        "toml",
        "json",
        "--print-default-config",
        "--completions",
        "bash",
        "run",
        "status",
        "web=127.0.0.1:80",
        "port=443",
        "--tags=[1, 2, 3]",
        "--routes.\"a.b\".target=1.2.3.4",
        "--routes.\"unterminated=1",
        "--routes..bad=1",
        "--a\x07\x1b\x7f\r\n=val",
        "café=日本語",
    ];

    // 5,000 mutated CLI + env vectors (including deep dotted keys & non-UTF-8 env bytes).
    for case in 0..5_000usize {
        let mut argv: Vec<OsString> = Vec::new();
        // Periodically inject secret flags in valid and invalid positions (valid flag,
        // subcommand flag, misplaced dotted flag before subcommand, mistyped flag) to
        // verify neither secret rejection nor CLI usage errors ever leak `CANARY`.
        if case % 25 == 0 {
            argv.push(OsString::from(format!("--secret={CANARY}")));
        } else if case % 25 == 1 {
            argv.push(OsString::from("run"));
            argv.push(OsString::from(format!("--routes.web.token={CANARY}")));
        } else if case % 25 == 2 {
            argv.push(OsString::from(format!("--routes.web.token={CANARY}")));
        } else if case % 25 == 3 {
            argv.push(OsString::from(format!("--secert={CANARY}")));
        }
        let argc = rng.range(10);
        for _ in 0..argc {
            match rng.range(20) {
                0 => {
                    // Deep dotted key path (up to 260 segments) testing depth guard.
                    let depth = 1 + rng.range(260);
                    let mut flag = String::from("--");
                    for d in 0..depth {
                        if d > 0 {
                            flag.push('.');
                        }
                        flag.push('a');
                    }
                    flag.push_str("=1");
                    argv.push(OsString::from(flag));
                }
                1 => {
                    // Non-UTF-8 raw argument bytes.
                    let raw = vec![b'-', b'-', b'x', 0xff, 0xfe, b'=', b'1'];
                    argv.push(OsString::from_vec(raw));
                }
                _ => argv.push(OsString::from(*rng.pick(tokens))),
            }
        }

        let mut env: Vec<(OsString, OsString)> = vec![("FUZZ_SECRET".into(), CANARY.into())];
        match rng.range(5) {
            0 => env.push(("FUZZAPP_RUN__ROUTES__API__TOKEN".into(), CANARY.into())),
            1 => env.push((
                "UNRELATED_BIN".into(),
                OsString::from_vec(vec![0xff, 0x80, b'z']),
            )),
            2 => {
                let mut key = String::from("FUZZAPP");
                for _ in 0..(1 + rng.range(160)) {
                    key.push_str("__A");
                }
                env.push((key.into(), "1".into()));
            }
            3 => env.push(("FUZZAPP_RUN__PORT".into(), (*rng.pick(tokens)).into())),
            _ => {}
        }

        match FuzzApp::parse_from(argv, env) {
            Ok(Outcome::Run(parsed)) => {
                let dbg = format!("{:?}", parsed.value);
                assert!(
                    !dbg.contains(CANARY),
                    "CLI fuzz case {case}: Debug output leaked secret:\n{dbg}"
                );
            }
            Ok(Outcome::Exit { stdout, .. }) => {
                assert!(
                    !stdout.contains(CANARY),
                    "CLI fuzz case {case}: Exit stdout leaked secret:\n{stdout}"
                );
            }
            Ok(_) => unreachable!("unexpected Outcome variant"),
            Err(err) => {
                let rendered = err.to_string();
                assert!(
                    !rendered.contains(CANARY),
                    "CLI fuzz case {case}: Error output leaked secret:\n{rendered}"
                );
            }
        }
    }
}

#[test]
#[ignore = "stress scenario; run with -- --ignored"]
fn adversarial_fuzz_config_formats_never_panics_or_leaks_secrets() {
    const CANARY: &str = "TOP_SECRET_CANARY_987654";

    #[derive(Debug, Clic)]
    struct Route {
        target: String,
        tls: bool,
        token: Option<Secret<String>>,
    }

    #[derive(Debug, Clic)]
    enum Cmd {
        Run {
            #[clic(short = 'p', default = 8080, min = 1, max = 65535)]
            port: u16,
            #[clic(default)]
            routes: BTreeMap<String, Route>,
        },
        Status,
    }

    #[derive(Debug, Clic)]
    #[clic(name = "fuzzfmt", version = "2.0.0")]
    struct FuzzFmtApp {
        #[clic(env = "FUZZ_SECRET")]
        secret: Secret<String>,
        #[clic(default = 0.0)]
        ratio: f64,
        #[clic(subcommand)]
        cmd: Option<Cmd>,
    }

    let mut rng = Rng::new(0xF00D_2026_C11C_BEEF);

    // 3,000 mutated TOML, JSON, and YAML config files (1,000 each) with inline secret canaries.
    let dir = temp_dir("fuzz-formats");
    let toml_seeds = [
        format!("secret = \"{CANARY}\"\n[run]\nport = 99999\n"),
        format!(
            "run = {{ port = 99999, routes = {{ a = {{ target = \"x\", token = \"{CANARY}\" }} }} }}\n"
        ),
        format!("secret = \"{CANARY}\", broken = [\n"),
        "ratio = 1e999\n[run]\nport = \"bad\"\n".to_owned(),
    ];
    let json_seeds = [
        format!("{{\"secret\":\"{CANARY}\",\"run\":{{\"port\":99999}}}}"),
        format!("{{\"secret\":\"{CANARY}\",\"secret\":\"dup\"}}"),
        format!(
            "{{\"secret\":\"{CANARY}\",\"run\":{{\"routes\":{{\"a\":{{\"token\":\"{CANARY}\",\"tls\":123}}}}}}}}"
        ),
        format!("{{\"secret\":\"{CANARY}\",\"bad\":\"\\uD800\"}}"),
    ];
    let yaml_seeds = [
        format!("secret: \"{CANARY}\"\nrun: {{ port: 99999 }}\n"),
        format!("run: {{ routes: {{ a: {{ token: \"{CANARY}\", tls: [1, 2] }} }} }}\n"),
        format!("a: &a [1, 2]\nsecret: \"{CANARY}\"\nrun:\n  port: *a\n"),
        format!("secret: \"{CANARY}\"\n: [broken\n"),
    ];

    let mutate_doc = |rng: &mut Rng, seed: &str, ext: &str, idx: usize| -> String {
        match idx % 5 {
            0 => seed.to_owned(),
            1 => {
                // Random byte-safe UTF-8 prefix truncation.
                let chars: Vec<char> = seed.chars().collect();
                let cut = rng.range(chars.len().max(1));
                chars[..cut].iter().collect()
            }
            2 => {
                // Deeply nested containers exceeding `MAX_TREE_DEPTH = 128`.
                let depth = 130 + rng.range(40);
                match ext {
                    "json" => format!(
                        "{}{{\"secret\":\"{CANARY}\"}}{}",
                        "{\"a\":".repeat(depth),
                        "}".repeat(depth)
                    ),
                    "yaml" => format!(
                        "secret: \"{CANARY}\"\n{}",
                        (0..depth)
                            .map(|d| format!("{}k:\n", "  ".repeat(d)))
                            .collect::<String>()
                    ),
                    _ => format!(
                        "secret = \"{CANARY}\"\n[{}]\nx = 1\n",
                        vec!["a"; depth].join(".")
                    ),
                }
            }
            3 => {
                // Inject control characters and duplicate keys on the secret line.
                format!("{seed}\n# ctrl \x07\x1b\x7f")
            }
            _ => {
                // Mutate one ASCII char inside a copy of the seed (keeping CANARY intact if present).
                let mut out = seed.to_owned();
                out.push_str(rng.pick(&["}", "]", "\"", ":", ",", "=", "null", "\n"]));
                out
            }
        }
    };

    for (ext, seeds) in [
        ("toml", &toml_seeds[..]),
        ("json", &json_seeds[..]),
        ("yaml", &yaml_seeds[..]),
    ] {
        let cfg_path = dir.join(format!("fuzz.{ext}"));
        for i in 0..1_000usize {
            let seed = rng.pick(seeds);
            let doc = mutate_doc(&mut rng, seed, ext, i);
            fs::write(&cfg_path, &doc).unwrap();
            let res = FuzzFmtApp::parse_from(
                ["-c", cfg_path.to_str().unwrap(), "run"],
                [("FUZZ_SECRET", CANARY)],
            );
            match res {
                Ok(Outcome::Run(parsed)) => {
                    let dbg = format!("{:?}", parsed.value);
                    assert!(
                        !dbg.contains(CANARY),
                        "{ext} fuzz {i}: Debug leaked secret:\n{dbg}"
                    );
                }
                Ok(Outcome::Exit { stdout, .. }) => {
                    assert!(
                        !stdout.contains(CANARY),
                        "{ext} fuzz {i}: Exit leaked secret:\n{stdout}"
                    );
                }
                Ok(_) => unreachable!("unexpected Outcome variant"),
                Err(err) => {
                    let rendered = err.to_string();
                    assert!(
                        !rendered.contains(CANARY),
                        "{ext} fuzz {i}: Error leaked secret!\ndoc:\n{doc}\nerr:\n{rendered}"
                    );
                }
            }
        }
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
#[ignore = "stress scenario; run with -- --ignored"]
fn downstream_external_crate_hygiene_and_behavior() {
    let dir = temp_dir("downstream");
    let src_dir = dir.join("src");
    fs::create_dir_all(&src_dir).unwrap();

    let manifest_dir = env!("CARGO_MANIFEST_DIR");
    let cargo_toml = format!(
        r#"[package]
name = "clic-downstream-smoke"
version = "0.0.0"
edition = "2024"

[dependencies]
clic = {{ package = "x-tangent-lab-clic", path = {manifest_dir:?}, features = ["derive", "toml", "json", "yaml", "completions", "interactive"] }}
"#
    );
    fs::write(dir.join("Cargo.toml"), cargo_toml).unwrap();

    // Deliberately avoid importing helper traits (`Value`, `Flatten`, `Subcommand`)
    // to verify `#[derive(clic::Clic)]` expands hygienically in an external crate.
    let main_rs = r#"use std::collections::BTreeMap;

#[derive(Debug, clic::Clic)]
struct Endpoint {
    url: String,
    tls: bool,
}

#[derive(Debug, clic::Clic)]
enum Action {
    Serve {
        #[clic(short = 'p', default = 8080, min = 1, max = 65535)]
        port: u16,
        #[clic(default)]
        endpoints: BTreeMap<String, Endpoint>,
    },
    Check,
}

#[derive(Debug, clic::Clic)]
#[clic(
    name = "ext-app",
    version = "9.9.9",
    discover(local),
    remap("serve.endpoints.main.url" => "main-url", short = 'u')
)]
struct ExternalApp {
    #[clic(flatten)]
    verbosity: clic::Verbosity,
    #[clic(env = "EXT_TOKEN")]
    token: clic::Secret<String>,
    #[clic(subcommand)]
    action: Action,
}

fn main() {
    let app = <ExternalApp as clic::Clic>::parse();
    match app.action {
        Action::Serve { port, endpoints } => {
            let main_url = endpoints
                .get("main")
                .map(|e| e.url.as_str())
                .unwrap_or("none");
            println!(
                "{:?}:{:?}:{}:{}",
                app.verbosity.level(),
                app.token,
                port,
                main_url
            );
        }
        Action::Check => println!("check:{:?}:{:?}", app.verbosity.level(), app.token),
    }
}
"#;
    fs::write(src_dir.join("main.rs"), main_rs).unwrap();

    let cargo = env!("CARGO");
    let target_dir = dir.join("target");
    let build = Command::new(cargo)
        .env("CARGO_TERM_COLOR", "never")
        .args(["build", "--offline", "--manifest-path"])
        .arg(dir.join("Cargo.toml"))
        .arg("--target-dir")
        .arg(&target_dir)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "external downstream crate failed to build:\n{}",
        String::from_utf8_lossy(&build.stderr)
    );

    let bin = target_dir.join("debug").join("clic-downstream-smoke");
    let work_dir = dir.join("work");
    fs::create_dir_all(&work_dir).unwrap();
    fs::write(work_dir.join("ext-app.toml"), "[serve]\nport = 9001\n").unwrap();

    // 1. Happy path with local discovered config, remap short flag, verbosity, and non-UTF-8 unrelated env.
    let run_ok = Command::new(&bin)
        .current_dir(&work_dir)
        .env_clear()
        .env("EXT_TOKEN", "live-secret")
        .env("UNRELATED_BIN", OsString::from_vec(vec![0xff, 0xfe]))
        .args(["-vv", "-u", "https://edge.local", "serve"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(
        run_ok.status.code(),
        Some(i32::from(exit::OK)),
        "stderr: {}",
        String::from_utf8_lossy(&run_ok.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&run_ok.stdout).trim(),
        "Debug:\"<redacted>\":9001:https://edge.local"
    );

    // 2. `--version` exits 0 with exact version.
    let ver = Command::new(&bin)
        .current_dir(&work_dir)
        .arg("--version")
        .output()
        .unwrap();
    assert_eq!(ver.status.code(), Some(i32::from(exit::OK)));
    assert_eq!(String::from_utf8_lossy(&ver.stdout), "ext-app 9.9.9\n");

    // 3. Typo exits with USAGE (2) and prints short usage + `--help` hint (not full help).
    let typo = Command::new(&bin)
        .current_dir(&work_dir)
        .args(["serve", "--prot", "80"])
        .output()
        .unwrap();
    assert_eq!(typo.status.code(), Some(i32::from(exit::USAGE)));
    let typo_err = String::from_utf8_lossy(&typo.stderr);
    assert!(typo_err.contains("--port"), "{typo_err}");
    assert!(
        typo_err.contains("Usage: ext-app serve [OPTIONS]"),
        "{typo_err}"
    );
    assert!(
        typo_err.contains("For more information, try 'ext-app serve --help'."),
        "{typo_err}"
    );
    assert!(!typo_err.contains("Built-in options:"), "{typo_err}");

    // 3b. Missing required subcommand exits with USAGE (2) and prints full help for that level.
    let missing_sub = Command::new(&bin)
        .current_dir(&work_dir)
        .env("EXT_TOKEN", "live-secret")
        .output()
        .unwrap();
    assert_eq!(missing_sub.status.code(), Some(i32::from(exit::USAGE)));
    let missing_err = String::from_utf8_lossy(&missing_sub.stderr);
    assert!(
        missing_err.contains("missing required subcommand"),
        "{missing_err}"
    );
    assert!(
        missing_err.contains("Usage: ext-app [OPTIONS] <COMMAND>"),
        "{missing_err}"
    );
    assert!(missing_err.contains("Commands:"), "{missing_err}");
    assert!(missing_err.contains("Built-in options:"), "{missing_err}");

    // 4. Out-of-range port exits with ERROR (1) and does NOT print CLI help.
    let bad_val = Command::new(&bin)
        .current_dir(&work_dir)
        .env("EXT_TOKEN", "live-secret")
        .args(["serve", "-p", "0"])
        .output()
        .unwrap();
    assert_eq!(bad_val.status.code(), Some(i32::from(exit::ERROR)));
    let bad_val_err = String::from_utf8_lossy(&bad_val.stderr);
    assert!(!bad_val_err.contains("Usage:"), "{bad_val_err}");
    assert!(
        !bad_val_err.contains("For more information"),
        "{bad_val_err}"
    );

    // 5. `--print-config` never leaks secret.
    let pc = Command::new(&bin)
        .current_dir(&work_dir)
        .env("EXT_TOKEN", "live-secret")
        .args(["-vv", "--print-config", "serve"])
        .output()
        .unwrap();
    assert_eq!(pc.status.code(), Some(i32::from(exit::OK)));
    let pc_out = String::from_utf8_lossy(&pc.stdout);
    assert!(!pc_out.contains("live-secret"), "{pc_out}");
    assert!(pc_out.contains("verbosity = \"debug\""), "{pc_out}");

    let _ = fs::remove_dir_all(&dir);
}
