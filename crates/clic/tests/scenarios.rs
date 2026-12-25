//! Robustness, OS/filesystem, shell-completion syntax, deterministic
//! adversarial fuzzing, and external downstream consumer scenarios.
//!
//! Heavy fuzzing and external crate build tests are marked `#[ignore]` and run
//! via `-- --ignored`.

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

    // Skip unreadable-file check when running as root.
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
                format!("{seed}\n# ctrl \x07\x1b\x7f")
            }
            _ => {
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

    let ver = Command::new(&bin)
        .current_dir(&work_dir)
        .arg("--version")
        .output()
        .unwrap();
    assert_eq!(ver.status.code(), Some(i32::from(exit::OK)));
    assert_eq!(String::from_utf8_lossy(&ver.stdout), "ext-app 9.9.9\n");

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

fn is_grammar_fuzz_tail(tok: &std::ffi::OsStr) -> bool {
    let bytes = std::os::unix::ffi::OsStrExt::as_bytes(tok);
    matches!(bytes, b"(" | b"!") || (bytes.starts_with(b"-") && !bytes.starts_with(b"--"))
}

fn parse_grammar_fuzz_tail(args: &[OsString]) -> Result<Vec<OsString>, String> {
    if args.is_empty() {
        return Err("empty custom tail".to_owned());
    }
    if args.iter().any(|a| a == "--fail-tail") {
        return Err("explicit tail failure".to_owned());
    }
    Ok(args.to_vec())
}

#[test]
fn concurrent_parsing_help_schema_and_completions() {
    #[derive(Debug, PartialEq, Clic)]
    enum WorkerSub {
        Run {
            #[clic(short = 'C')]
            commit: Option<String>,
            #[clic(short = 'n', default = 1, min = 1, max = 1000)]
            jobs: u16,
        },
        Check {
            strict: bool,
        },
    }

    #[derive(Debug, PartialEq, Clic)]
    #[clic(name = "concapp", version = "1.0.0", no_config)]
    struct ConcApp {
        #[clic(short = 'C', local)]
        dir: Option<String>,
        #[clic(
            short = 'p',
            negate_short = 'P',
            negate_long = "no-pager",
            local,
            default = true
        )]
        pager: bool,
        #[clic(
            short = 'x',
            alias = "get",
            hidden_alias = "legacy-get",
            short_alias = 'e'
        )]
        extract: bool,
        #[clic(short = '#', long = "progress-bar")]
        progress: bool,
        #[clic(long = "http1.0")]
        http10: bool,
        #[clic(long = "arg", num_args = 2, default)]
        vars: BTreeMap<String, String>,
        #[clic(env = "CONC_SECRET")]
        secret: Option<Secret<String>>,
        #[clic(subcommand)]
        cmd: Option<WorkerSub>,
    }

    let handles: Vec<_> = (0..8usize)
        .map(|tid| {
            std::thread::spawn(move || {
                let expected_dir = format!("/work/t{tid}");
                let expected_commit = format!("rev-{tid}");
                let expected_val = format!("val-{tid}");
                let jobs_str = ((tid % 50) + 1).to_string();
                let canary = format!("THREAD_SECRET_{tid}");

                for iter in 0..100usize {
                    let pager_flag = if (tid + iter).is_multiple_of(2) {
                        "-P"
                    } else {
                        "-p"
                    };
                    let Outcome::Run(parsed) = ConcApp::parse_from(
                        [
                            "-C",
                            expected_dir.as_str(),
                            pager_flag,
                            "--get",
                            "-#",
                            "--http1.0",
                            "--arg",
                            "k",
                            expected_val.as_str(),
                            "run",
                            "-C",
                            expected_commit.as_str(),
                            "-n",
                            jobs_str.as_str(),
                        ],
                        [("CONC_SECRET", canary.as_str())],
                    )
                    .unwrap() else {
                        panic!("expected Run");
                    };
                    assert_eq!(parsed.value.dir.as_deref(), Some(expected_dir.as_str()));
                    assert_eq!(parsed.value.pager, !(tid + iter).is_multiple_of(2));
                    assert!(parsed.value.extract);
                    assert!(parsed.value.progress);
                    assert!(parsed.value.http10);
                    assert_eq!(
                        parsed.value.vars.get("k").map(String::as_str),
                        Some(expected_val.as_str())
                    );
                    assert_eq!(
                        parsed.value.secret.as_ref().map(|s| s.expose().as_str()),
                        Some(canary.as_str())
                    );
                    assert!(!format!("{:?}", parsed.value).contains(&canary));
                    assert_eq!(
                        parsed.value.cmd,
                        Some(WorkerSub::Run {
                            commit: Some(expected_commit.clone()),
                            jobs: ((tid % 50) + 1) as u16,
                        })
                    );

                    if iter % 25 == 0 {
                        let help = clic::render_help::<ConcApp>();
                        assert!(help.contains("-P, --no-pager"));
                        assert!(!help.contains("legacy-get"));
                        let schema = clic::render_schema::<ConcApp>();
                        assert!(schema.contains("2020-12/schema"));
                        let bash = clic::render_completions::<ConcApp>("bash").unwrap();
                        assert!(!bash.is_empty());
                    }
                }
            })
        })
        .collect();

    for handle in handles {
        handle.join().unwrap();
    }
}

#[test]
#[ignore = "stress scenario; run with -- --ignored"]
fn adversarial_fuzz_grammar_extensions_and_custom_tails() {
    const CANARY: &str = "EXT_SECRET_CANARY_554433";

    #[derive(Debug, Clic)]
    enum ExtSub {
        Exec {
            #[clic(short = 'C')]
            commit: Option<String>,
            #[clic(short = 'p')]
            patch: bool,
            #[clic(positional, default)]
            paths: Vec<OsString>,
            #[clic(
                positional,
                trailing,
                trigger = is_grammar_fuzz_tail,
                parse_args = parse_grammar_fuzz_tail,
                default
            )]
            tail: Option<Vec<OsString>>,
        },
        Inspect,
    }

    #[derive(Debug, Clic)]
    #[clic(name = "extfuzz", version = "3.0.0", meta(short_help = false))]
    struct ExtFuzzApp {
        #[clic(short = 'C', local)]
        dir: Option<String>,
        #[clic(
            short = 'p',
            negate_short = 'P',
            negate_long = "no-pager",
            local,
            default = true
        )]
        pager: bool,
        #[clic(
            short = 'x',
            short_alias = 'e',
            alias = "get",
            hidden_alias = "legacy-get"
        )]
        extract: bool,
        #[clic(short = '#', long = "progress-bar")]
        progress: bool,
        #[clic(short = '?', long = "usage")]
        usage_flag: bool,
        #[clic(short = '.', long = "hidden-files")]
        dot_files: bool,
        #[clic(short = '@', long = "at-mode")]
        at_mode: bool,
        #[clic(short = '$', long = "dollar-mode")]
        dollar_mode: bool,
        #[clic(short = ';', long = "semi-mode")]
        semi_mode: bool,
        #[clic(long = "http1.0")]
        http10: bool,
        #[clic(long = "http1.1")]
        http11: bool,
        #[clic(long = "arg", num_args = 2, default)]
        vars: BTreeMap<String, String>,
        #[clic(long = "triple", num_args = 3, default)]
        triples: Vec<(String, u16, bool)>,
        #[clic(env = "EXTFUZZ_SECRET", secret_file)]
        secret: Secret<String>,
        #[clic(subcommand)]
        cmd: Option<ExtSub>,
    }

    for shell in ["bash", "zsh"] {
        let script = clic::render_completions::<ExtFuzzApp>(shell).unwrap();
        assert!(
            !script.contains("legacy-get"),
            "{shell} leaked hidden alias"
        );
        assert!(
            !script.contains("--secret ") && !script.contains("--secret'"),
            "{shell} advertised direct secret flag:\n{script}"
        );
        assert!(
            script.contains("--secret-file"),
            "{shell} missing --secret-file:\n{script}"
        );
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
                "`{shell} -n` failed on extfuzz completions:\n{}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
    }

    let mut rng = Rng::new(0xE7F0_2026_9988_7766);
    let tokens: &[&str] = &[
        "",
        "-",
        "--",
        "-C",
        "/tmp/repo",
        "-p",
        "-P",
        "--no-pager",
        "--pager",
        "-x",
        "-e",
        "--get",
        "--legacy-get",
        "--no-get",
        "-#",
        "-?",
        "-.",
        "-@",
        "-$",
        "-;",
        "-pP#?.@$;",
        "-xdelete",
        "-pxunknown",
        "--http1.0",
        "--http1.1",
        "--http1.2",
        "--arg",
        "--arg=k=v",
        "--triple",
        "--triple=a,1,true",
        "key",
        "42",
        "true",
        "false",
        "exec",
        "inspect",
        "src/lib.rs",
        "(",
        "!",
        "-name",
        "*.rs",
        ")",
        "--fail-tail",
        "--help",
        "--print-config",
        "json",
        "--print-schema",
        "--completions",
        "bash",
    ];

    for case in 0..5_000usize {
        let mut argv: Vec<OsString> = Vec::new();
        match case % 20 {
            0 => argv.push(OsString::from(format!("--secret={CANARY}"))),
            1 => {
                argv.push(OsString::from("exec"));
                argv.push(OsString::from(format!("--secret={CANARY}")));
            }
            2 => {
                argv.push(OsString::from("--secret-file"));
                argv.push(OsString::from("/nonexistent/secret.txt"));
            }
            _ => {}
        }

        let argc = rng.range(12);
        for _ in 0..argc {
            match rng.range(18) {
                0 => {
                    let raw = vec![b'-', b'n', b'a', b'm', b'e', 0xff, 0xfe];
                    argv.push(OsString::from_vec(raw));
                }
                1 => {
                    let raw = vec![b'f', b'i', b'l', b'e', b'-', 0x80, 0xff];
                    argv.push(OsString::from_vec(raw));
                }
                _ => argv.push(OsString::from(*rng.pick(tokens))),
            }
        }

        let env = [("EXTFUZZ_SECRET", CANARY)];
        match ExtFuzzApp::parse_from(argv, env) {
            Ok(Outcome::Run(parsed)) => {
                let dbg = format!("{:?}", parsed.value);
                assert!(
                    !dbg.contains(CANARY),
                    "grammar fuzz case {case} leaked secret in Debug:\n{dbg}"
                );
            }
            Ok(Outcome::Exit { stdout, .. }) => {
                assert!(
                    !stdout.contains(CANARY),
                    "grammar fuzz case {case} leaked secret in Exit:\n{stdout}"
                );
            }
            Ok(_) => unreachable!("unexpected Outcome variant"),
            Err(err) => {
                let rendered = err.to_string();
                assert!(
                    !rendered.contains(CANARY),
                    "grammar fuzz case {case} leaked secret in Error:\n{rendered}"
                );
            }
        }
    }
}
