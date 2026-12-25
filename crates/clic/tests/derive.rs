//! Integration tests for `#[derive(Clic)]`, the `Clic` orchestration
//! pipeline, nested subcommands, value enums, validation, `meta(...)`, and `overrides`.

#![cfg(feature = "derive")]

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(all(feature = "toml", feature = "json"))]
use clic::LogLevel;
use clic::{Clic, Color, ErrorKind, Outcome, ParseOptions, Secret, Verbosity};

fn temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "clic-derive-{label}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[derive(Debug, PartialEq, Clic)]
struct Forward {
    to: String,
    tls: bool,
}

#[derive(Debug, PartialEq, Clic)]
struct CommonOpts {
    /// Request timeout in seconds
    #[clic(default = 30, min = 1, max = 3600)]
    timeout: u16,
}

#[derive(Debug, PartialEq, Clic)]
enum Mode {
    /// Fast mode
    Fast,
    /// Safe mode
    Safe,
    /// Custom numeric level
    Custom(u16),
    /// Explicitly tuned worker pool
    Tuned {
        #[clic(min = 1, max = 64)]
        threads: u8,
    },
}

#[derive(Debug, PartialEq, Clic)]
struct ServeArgs {
    /// Port to listen on
    #[clic(short = 'p', default = 8080, min = 1, max = 65535)]
    port: u16,
    /// Reject unknown clients
    strict: bool,
    /// Allowed origins
    #[clic(default)]
    allow: Vec<String>,
    /// Named port forwards
    #[clic(default)]
    forwards: BTreeMap<String, Forward>,
    /// Storage directory
    #[clic(default = "data/store")]
    store: clic::Path,
    /// Execution mode
    #[clic(default = Mode::Fast)]
    mode: Mode,
}

#[derive(Debug, PartialEq, Clic)]
enum DbAction {
    /// Run pending migrations
    Migrate { dry_run: bool },
    /// Print schema status
    Status,
}

#[derive(Debug, PartialEq, Clic)]
struct DbCmd {
    /// Database URL
    #[clic(default = "sqlite://local.db")]
    url: String,
    #[clic(subcommand)]
    action: DbAction,
}

#[derive(Debug, PartialEq, Clic)]
enum Command {
    /// Run HTTP server
    Serve(ServeArgs),
    /// Validate files
    Check {
        #[clic(positional)]
        target: clic::Path,
        #[clic(positional, default)]
        extras: Vec<String>,
    },
    /// Database operations
    Db(DbCmd),
    /// Print daemon status
    Status,
}

/// Example multi-command application.
#[derive(Debug, PartialEq, Clic)]
#[clic(name = "app", version = "2.1.0", discover(local), config_name = "app")]
struct AppCli {
    #[clic(flatten)]
    verbosity: Verbosity,
    #[clic(flatten)]
    color: Color,
    #[clic(flatten)]
    common: CommonOpts,
    /// API authentication token
    #[clic(env = "API_KEY")]
    token: Secret<String>,
    #[clic(subcommand)]
    cmd: Command,
}

#[test]
fn derive_full_pipeline_merges_discovered_explicit_env_and_cli_with_subcommands() {
    let dir = temp_dir("pipeline");
    let sub_dir = dir.join("overrides");
    fs::create_dir_all(&sub_dir).unwrap();

    #[cfg(feature = "toml")]
    fs::write(
        dir.join("app.toml"),
        r#"
timeout = 45

[serve]
port = 7000
strict = true
store = "local-store"

[serve.forwards.old]
to = "127.0.0.1:1"

[serve.forwards.web]
to = "127.0.0.1:80"
tls = false

[check]
target = "ignored-while-serving.txt"
"#,
    )
    .unwrap();

    #[cfg(feature = "json")]
    fs::write(
        sub_dir.join("prod.json"),
        r#"{
  "serve": {
    "store": "json-store",
    "mode": { "tuned": { "threads": 8 } },
    "forwards": {
      "old": null
    }
  }
}"#,
    )
    .unwrap();

    let ver = AppCli::parse_with(
        ["-V"],
        Vec::<(&str, &str)>::new(),
        ParseOptions::new().with_cwd(&dir),
    )
    .unwrap();
    let Outcome::Exit { stdout, code, .. } = ver else {
        panic!("expected Exit, got {ver:?}");
    };
    assert_eq!(stdout, "app 2.1.0\n");
    assert_eq!(code, 0);

    #[cfg(all(feature = "toml", feature = "json"))]
    {
        let outcome = AppCli::parse_with(
            [
                "-c",
                "overrides/prod.json",
                "-vv",
                "--color",
                "always",
                "serve",
                "--no-strict",
                "--allow",
                "https://a.example",
                "--allow",
                "https://b.example",
                "--forwards.web.to=127.0.0.1:9000",
                "--forwards.web.tls=true",
            ],
            [
                ("API_KEY", "super-secret"),
                ("APP_SERVE__FORWARDS__API__TO", "127.0.0.1:9001"),
                ("APP_CHECK__TARGET", "other.txt"),
                ("APP_SERVE__PROT", "9999"),
            ],
            ParseOptions::new().with_cwd(&dir),
        )
        .unwrap();

        let Outcome::Run(parsed) = outcome else {
            panic!("expected Run");
        };
        assert_eq!(parsed.files.len(), 2);
        assert_eq!(parsed.warnings.len(), 1, "{:?}", parsed.warnings);
        assert!(
            parsed.warnings[0]
                .to_string()
                .contains("did you mean `APP_SERVE__PORT`")
        );

        let cli = parsed.value;
        assert_eq!(cli.verbosity.level(), LogLevel::Debug);
        assert_eq!(cli.color, Color::Always);
        assert_eq!(cli.common.timeout, 45);
        assert_eq!(cli.token.expose(), "super-secret");

        let Command::Serve(serve) = cli.cmd else {
            panic!("expected Serve");
        };
        assert_eq!(serve.port, 7000);
        assert!(!serve.strict);
        assert_eq!(serve.allow, ["https://a.example", "https://b.example"]);
        assert_eq!(serve.store.as_os_str(), sub_dir.join("json-store"));
        assert_eq!(serve.mode, Mode::Tuned { threads: 8 });
        assert!(!serve.forwards.contains_key("old"));
        assert_eq!(
            serve.forwards["web"],
            Forward {
                to: "127.0.0.1:9000".into(),
                tls: true,
            }
        );
        assert_eq!(
            serve.forwards["api"],
            Forward {
                to: "127.0.0.1:9001".into(),
                tls: false,
            }
        );

        let no_cfg = AppCli::parse_with(
            ["--no-config", "status"],
            [("API_KEY", "s")],
            ParseOptions::new().with_cwd(&dir),
        )
        .unwrap();
        let Outcome::Run(parsed) = no_cfg else {
            panic!("expected Run");
        };
        assert!(parsed.files.is_empty());
        assert_eq!(parsed.value.common.timeout, 30);
        assert_eq!(parsed.value.cmd, Command::Status);

        let nested = AppCli::parse_with(
            [
                "--no-config",
                "db",
                "--url",
                "postgres://db",
                "migrate",
                "--dry-run",
            ],
            [("API_KEY", "s")],
            ParseOptions::new().with_cwd(&dir),
        )
        .unwrap();
        let Outcome::Run(parsed) = nested else {
            panic!("expected Run");
        };
        assert_eq!(
            parsed.value.cmd,
            Command::Db(DbCmd {
                url: "postgres://db".into(),
                action: DbAction::Migrate { dry_run: true },
            })
        );

        let check = AppCli::parse_with(
            ["--no-config", "check", "main.rs", "a.rs", "b.rs"],
            [("API_KEY", "s")],
            ParseOptions::new().with_cwd(&dir),
        )
        .unwrap();
        let Outcome::Run(parsed) = check else {
            panic!("expected Run");
        };
        assert_eq!(
            parsed.value.cmd,
            Command::Check {
                target: clic::Path::from(dir.join("main.rs")),
                extras: vec!["a.rs".into(), "b.rs".into()],
            }
        );

        fs::write(dir.join("typo.toml"), "[serv]\nport = 80\n").unwrap();
        let typo_err = AppCli::parse_with(
            ["--no-config", "-c", "typo.toml", "status"],
            [("API_KEY", "s")],
            ParseOptions::new().with_cwd(&dir),
        )
        .unwrap_err();
        assert_eq!(typo_err.kind(), ErrorKind::Deserialize);
        assert!(
            typo_err.to_string().contains("did you mean `serve`"),
            "{typo_err}"
        );
    }

    let secret_err = AppCli::parse_with(
        ["--no-config", "--token", "leaked", "status"],
        Vec::<(&str, &str)>::new(),
        ParseOptions::new().with_cwd(&dir),
    )
    .unwrap_err();
    assert_eq!(secret_err.kind(), ErrorKind::Operation);
    assert!(secret_err.to_string().contains("secret"), "{secret_err}");

    let _ = fs::remove_dir_all(&dir);
}

fn check_even(value: &u16) -> Result<(), String> {
    if value.is_multiple_of(2) {
        Ok(())
    } else {
        Err(format!("{value} must be even"))
    }
}

#[derive(Debug, PartialEq, Clic)]
enum OptSub {
    Ping,
}

#[derive(Debug, PartialEq, Clic)]
#[clic(name = "strictapp", strict_env)]
struct ValidatedCli {
    #[clic(min = 2, max = 100, validate = check_even)]
    workers: u16,
    #[clic(non_empty)]
    label: String,
    #[clic(allow_cli)]
    cli_secret: Secret<String>,
    #[clic(cli_only)]
    once: bool,
    #[clic(conflicts_with = "beta")]
    alpha: Option<String>,
    #[clic(requires = "label")]
    beta: Option<String>,
    #[clic(subcommand)]
    sub: Option<OptSub>,
}

#[test]
fn derive_constraints_validation_source_rules_and_multi_error_collection() {
    let ok = ValidatedCli::parse_from(
        [
            "--workers",
            "4",
            "--label",
            "prod",
            "--cli-secret",
            "tok",
            "--once",
        ],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap();
    let Outcome::Run(parsed) = ok else {
        panic!("expected Run");
    };
    assert_eq!(parsed.value.workers, 4);
    assert_eq!(parsed.value.cli_secret.expose(), "tok");
    assert!(parsed.value.once);
    assert_eq!(parsed.value.sub, None);

    // - label empty (`non_empty`)
    let err = ValidatedCli::parse_from(
        [
            "--workers",
            "101",
            "--label",
            "",
            "--alpha",
            "a",
            "--beta",
            "b",
        ],
        [("STRICTAPP_ONCE", "true")],
    )
    .unwrap_err();
    let text = err.to_string();
    assert!(
        err.issues().len() >= 5,
        "expected >=5 collected issues:\n{text}"
    );
    assert!(text.contains("must be at most 100"), "{text}");
    assert!(text.contains("101 must be even"), "{text}");
    assert!(text.contains("must not be empty"), "{text}");
    assert!(text.contains("missing field `cli_secret`"), "{text}");
    assert!(text.contains("CLI argument only"), "{text}");
    assert!(
        text.contains("cannot be used together with `beta`"),
        "{text}"
    );

    let strict = ValidatedCli::parse_from(
        ["--workers", "4", "--label", "ok", "--cli-secret", "tok"],
        [("STRICTAPP_WORKRS", "4")],
    )
    .unwrap_err();
    assert_eq!(strict.kind(), ErrorKind::Deserialize);
    assert!(
        strict
            .to_string()
            .contains("did you mean `STRICTAPP_WORKERS`"),
        "{strict}"
    );
}

#[derive(Debug, PartialEq, Clic)]
struct NestedSession {
    interactive: bool,
}

#[derive(Debug, PartialEq, Clic)]
#[clic(name = "outer")]
struct OuterWithNestedInteractive {
    session: NestedSession,
}

#[derive(Debug, PartialEq, Clic)]
#[clic(name = "prefixed", meta(prefix))]
struct PrefixedInteractiveCli {
    interactive: bool,
}

#[derive(Debug, PartialEq, Clic)]
#[clic(name = "custom", meta(prefix = "my"))]
struct CustomPrefixCli {
    interactive: bool,
    #[clic(default = "a")]
    label: String,
}

#[cfg(feature = "toml")]
#[derive(Debug, PartialEq, Clic)]
#[clic(name = "cfgonly")]
struct ConfigOnlyInteractiveCli {
    #[clic(config_only)]
    interactive: bool,
}

#[derive(Debug, PartialEq, Clic)]
#[clic(name = "nointer", meta(interactive = false))]
struct OptOutInteractiveCli {
    interactive: bool,
}

#[test]
fn derive_meta_prefix_and_collision_resolutions() {
    let nested = OuterWithNestedInteractive::parse_from(
        ["--session.interactive=true"],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap();
    let Outcome::Run(parsed) = nested else {
        panic!("expected Run");
    };
    assert!(parsed.value.session.interactive);

    #[cfg(feature = "interactive")]
    let prefixed_args = ["--interactive", "--clic-no-interactive"];
    #[cfg(not(feature = "interactive"))]
    let prefixed_args = ["--interactive"];
    let prefixed =
        PrefixedInteractiveCli::parse_from(prefixed_args, Vec::<(&str, &str)>::new()).unwrap();
    let Outcome::Run(parsed) = prefixed else {
        panic!("expected Run");
    };
    assert!(parsed.value.interactive);

    let custom = CustomPrefixCli::parse_from(
        [
            "--interactive",
            "--label",
            "override",
            "--my-unset",
            "label",
        ],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap();
    let Outcome::Run(parsed) = custom else {
        panic!("expected Run");
    };
    assert!(parsed.value.interactive);
    assert_eq!(parsed.value.label, "a");

    #[cfg(feature = "toml")]
    {
        let dir = temp_dir("cfgonly");
        fs::write(dir.join("c.toml"), "interactive = true\n").unwrap();
        let mut cfg_args = vec!["-c", "c.toml"];
        #[cfg(feature = "interactive")]
        cfg_args.push("--no-interactive");
        let res = ConfigOnlyInteractiveCli::parse_with(
            cfg_args,
            Vec::<(&str, &str)>::new(),
            ParseOptions::new().with_cwd(&dir),
        )
        .unwrap();
        let Outcome::Run(parsed) = res else {
            panic!("expected Run");
        };
        assert!(parsed.value.interactive);
        let _ = fs::remove_dir_all(&dir);
    }

    let optout =
        OptOutInteractiveCli::parse_from(["--interactive"], Vec::<(&str, &str)>::new()).unwrap();
    let Outcome::Run(parsed) = optout else {
        panic!("expected Run");
    };
    assert!(parsed.value.interactive);
}

#[derive(Debug, PartialEq, Clic)]
#[clic(name = "enumapp")]
struct EnumApp {
    mode: Mode,
}

#[test]
fn derive_value_enums_cover_unit_newtype_struct_and_suggestions() {
    let fast = EnumApp::parse_from(["--mode", "fast"], Vec::<(&str, &str)>::new()).unwrap();
    let Outcome::Run(p) = fast else {
        panic!("expected Run");
    };
    assert_eq!(p.value.mode, Mode::Fast);

    #[cfg(feature = "toml")]
    {
        let custom =
            EnumApp::parse_from(["--mode={ custom = 42 }"], Vec::<(&str, &str)>::new()).unwrap();
        let Outcome::Run(p) = custom else {
            panic!("expected Run");
        };
        assert_eq!(p.value.mode, Mode::Custom(42));

        // Unit variant with empty table succeeds; non-empty table fails.
        let safe =
            EnumApp::parse_from(["--mode={ safe = {} }"], Vec::<(&str, &str)>::new()).unwrap();
        let Outcome::Run(p) = safe else {
            panic!("expected Run");
        };
        assert_eq!(p.value.mode, Mode::Safe);

        let bad_unit =
            EnumApp::parse_from(["--mode={ safe = 1 }"], Vec::<(&str, &str)>::new()).unwrap_err();
        assert_eq!(bad_unit.kind(), ErrorKind::Deserialize);
    }

    let bad = EnumApp::parse_from(["--mode", "fsat"], Vec::<(&str, &str)>::new()).unwrap_err();
    assert_eq!(bad.kind(), ErrorKind::Deserialize);
    assert!(bad.to_string().contains("did you mean `fast`"), "{bad}");
}

#[derive(Debug, PartialEq, Clic)]
#[clic(about = "Defaulted server settings")]
struct AllDefaultedNet {
    #[clic(default = "127.0.0.1")]
    host: String,
    #[clic(default = 8080)]
    port: u16,
    #[clic(default = false)]
    help: bool,
}

#[derive(Debug, PartialEq, Clic)]
struct FirstPos {
    #[clic(positional)]
    first: String,
}

#[derive(Debug, PartialEq, Clic)]
enum NestedDb {
    Migrate {
        #[clic(default = false)]
        dry_run: bool,
    },
}

#[derive(Debug, PartialEq, Clic)]
enum RootCmd {
    Db {
        #[clic(subcommand)]
        action: NestedDb,
    },
}

#[derive(Debug, PartialEq, Clic)]
#[clic(
    name = "edgeapp",
    meta(short_help = false, unset = false, config = false),
    env_prefix = "EDGE_"
)]
struct EdgeCli {
    #[clic(short = 'h', default = "localhost")]
    host: String,
    unset: bool,
    #[clic(default = "none")]
    config: String,
    #[clic(short = 'v', count)]
    verbose: u8,
    #[clic(default = 1 << 20, short = 'b')]
    buf_size: u64,
    #[clic(default = "plain")]
    r#type: String,
    net: AllDefaultedNet,
    #[clic(config_only, no_env, default)]
    internal_map: BTreeMap<String, String>,
    tags: Option<Vec<String>>,
    #[clic(flatten)]
    first_pos: FirstPos,
    #[clic(positional)]
    second: String,
    #[clic(subcommand)]
    cmd: Option<RootCmd>,
}

#[test]
fn derive_edge_cases_cover_count_no_short_help_all_defaulted_nested_and_source_rules() {
    let Outcome::Run(parsed) = EdgeCli::parse_from(
        [
            "-h",
            "0.0.0.0",
            "--unset",
            "--type",
            "json",
            "--tags",
            "alpha",
            "--tags",
            "beta",
            "one",
            "two",
            "db",
            "--migrate.dry-run=true",
            "migrate",
        ],
        [("EDGE_CONFIG", "from-env")],
    )
    .unwrap() else {
        panic!("expected Run");
    };
    assert_eq!(parsed.value.host, "0.0.0.0");
    assert!(parsed.value.unset);
    assert_eq!(parsed.value.config, "from-env");
    assert_eq!(parsed.value.verbose, 0);
    assert_eq!(parsed.value.buf_size, 1 << 20);
    assert_eq!(parsed.value.r#type, "json");
    assert_eq!(
        parsed.value.net,
        AllDefaultedNet {
            host: "127.0.0.1".into(),
            port: 8080,
            help: false,
        }
    );
    assert_eq!(parsed.value.tags, Some(vec!["alpha".into(), "beta".into()]));
    assert_eq!(parsed.value.first_pos.first, "one");
    assert_eq!(parsed.value.second, "two");
    assert_eq!(
        parsed.value.cmd,
        Some(RootCmd::Db {
            action: NestedDb::Migrate { dry_run: true }
        })
    );

    let secret_err = AppCli::parse_from(
        ["--token=TOP_SECRET_12345", "status"],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap_err()
    .to_string();
    assert!(!secret_err.contains("TOP_SECRET_12345"), "{secret_err}");

    #[cfg(feature = "toml")]
    {
        #[derive(Debug, PartialEq, Clic)]
        #[clic(name = "cfgonly")]
        struct CfgOnlyCli {
            #[clic(config_only)]
            net: AllDefaultedNet,
        }

        let dir = temp_dir("cfgonly-nested");
        fs::write(dir.join("base.toml"), "[net]\nport = 9000\n").unwrap();
        let err = CfgOnlyCli::parse_with(
            ["-c", "base.toml", "--net.host=evil"],
            Vec::<(&str, &str)>::new(),
            ParseOptions::new().with_cwd(&dir),
        )
        .unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Usage);
        let _ = fs::remove_dir_all(&dir);
    }

    // 4. Default values are validated against declarative `min`/`max`/`non_empty` constraints.
    #[derive(Debug, Clic)]
    #[clic(name = "baddef")]
    struct BadDefault {
        #[clic(default = 0, min = 1)]
        workers: u16,
    }
    let err = BadDefault::parse_from(Vec::<&str>::new(), Vec::<(&str, &str)>::new()).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Validation);
}

#[derive(Debug, PartialEq, Clic)]
#[clic(
    name = "renamed",
    version = "2.0.0",
    discover(local),
    meta(
        prefix = "my",
        help = "usage",
        version = "ver",
        config = "cfg",
        unset = "clear",
        interactive = "ask",
        print_config = "dump",
        print_default_config = "init",
        completions = "gen",
    )
)]
struct RenamedMetaCli {
    #[clic(default = "none")]
    help: String,
    #[clic(default = "none")]
    version: String,
    #[clic(default = "none")]
    config: String,
    #[clic(default = "none")]
    unset: String,
    interactive: bool,
    #[clic(default = "default-label")]
    label: String,
}

#[test]
fn derive_meta_renames_prefix_precedence_and_help_completions() {
    let Outcome::Run(parsed) = RenamedMetaCli::parse_from(
        [
            "--help",
            "user-help",
            "--version",
            "user-ver",
            "--config",
            "user-cfg",
            "--unset",
            "user-unset",
            "--interactive",
            "--label",
            "temp",
            "--clear",
            "label",
            "--my-no-config",
            "--no-ask",
        ],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap() else {
        panic!("expected Run");
    };
    assert_eq!(parsed.value.help, "user-help");
    assert_eq!(parsed.value.version, "user-ver");
    assert_eq!(parsed.value.config, "user-cfg");
    assert_eq!(parsed.value.unset, "user-unset");
    assert!(parsed.value.interactive);
    assert_eq!(parsed.value.label, "default-label");

    let Outcome::Exit { stdout: ver, .. } =
        RenamedMetaCli::parse_from(["--ver"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected version Exit");
    };
    assert_eq!(ver, "renamed 2.0.0\n");

    let Outcome::Exit { stdout: help, .. } =
        RenamedMetaCli::parse_from(["--usage"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected help Exit");
    };
    let dump_help = if cfg!(feature = "yaml") {
        "--dump [toml|json|yaml]"
    } else {
        "--dump [toml|json]"
    };
    let init_help = if cfg!(feature = "yaml") {
        "--init [toml|json|yaml]"
    } else {
        "--init [toml|json]"
    };
    for expected in [
        "-h, --usage",
        "-V, --ver",
        "-c, --cfg <file>",
        "--my-no-config",
        "--clear <path>",
        "--ask",
        "--no-ask",
        dump_help,
        init_help,
    ] {
        assert!(help.contains(expected), "missing `{expected}` in:\n{help}");
    }

    let Outcome::Exit { stdout: dump, .. } =
        RenamedMetaCli::parse_from(["--dump", "--label", "live"], Vec::<(&str, &str)>::new())
            .unwrap()
    else {
        panic!("expected dump Exit");
    };
    assert!(dump.contains("label = \"live\""), "{dump}");

    let Outcome::Exit { stdout: init, .. } =
        RenamedMetaCli::parse_from(["--init"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected init Exit");
    };
    assert!(init.contains("label = \"default-label\""), "{init}");

    #[cfg(feature = "completions")]
    for shell in ["bash", "zsh", "fish"] {
        let Outcome::Exit { stdout: comp, .. } =
            RenamedMetaCli::parse_from(["--gen", shell], Vec::<(&str, &str)>::new()).unwrap()
        else {
            panic!("expected completions Exit for {shell}");
        };
        for expected in [
            "usage",
            "ver",
            "cfg",
            "my-no-config",
            "clear",
            "ask",
            "no-ask",
            "dump",
            "init",
            "gen",
        ] {
            assert!(
                comp.contains(expected),
                "{shell} missing `{expected}`:\n{comp}"
            );
        }
    }

    #[derive(Debug, PartialEq, Clic)]
    #[clic(name = "pc", meta(print_config = false, print_default_config = "init"))]
    struct PrintSplit {
        print_config: bool,
    }
    let Outcome::Run(p) =
        PrintSplit::parse_from(["--print-config"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected Run");
    };
    assert!(p.value.print_config);
    let Outcome::Exit { stdout, .. } =
        PrintSplit::parse_from(["--init"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected Exit");
    };
    assert!(stdout.contains("print_config = false"), "{stdout}");
}

#[derive(Debug, PartialEq, Clic)]
struct BareRoute {
    #[clic(default = "127.0.0.1:80")]
    target: String,
    tls: bool,
}

#[derive(Debug, PartialEq, Clic)]
enum BareCmd {
    /// Run workers
    Run {
        #[clic(default = 2)]
        workers: u16,
    },
}

#[derive(Debug, PartialEq, Clic)]
#[clic(name = "bareapp", version = "1.0.0", overrides = "bare")]
struct BareApp {
    #[clic(short = 'p', default = 8080)]
    port: u16,
    unset: Option<String>,
    help: bool,
    #[clic(no_env)]
    config: Option<String>,
    interactive: bool,
    #[clic(default)]
    tags: Vec<String>,
    #[clic(default)]
    routes: BTreeMap<String, BareRoute>,
    #[clic(allow_cli)]
    secret_key: Option<Secret<String>>,
    #[clic(positional)]
    target: Option<String>,
    #[clic(subcommand)]
    cmd: Option<BareCmd>,
}

#[derive(Debug, PartialEq, Clic)]
#[clic(name = "bothapp", overrides = "both")]
struct BothApp {
    #[clic(short = 'p', default = 8080)]
    port: u16,
    #[clic(default)]
    routes: BTreeMap<String, BareRoute>,
    #[clic(positional, default)]
    extra: Vec<String>,
}

#[test]
fn derive_overrides_bare_and_both_syntaxes() {
    let Outcome::Run(parsed) = BareApp::parse_from(
        [
            "port=9000",
            "unset=user-val",
            "help=true",
            "config=user-cfg",
            "interactive=true",
            "tags=one",
            "tags=two",
            "routes.web.tls=true",
            "routes.\"api.v1\".target=10.0.0.1:443",
            "secret_key=SUPER_SECRET",
            "https://example.com/?a=1",
            "--unset",
            "config",
            "run",
            "workers=6",
        ],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap() else {
        panic!("expected Run");
    };
    assert_eq!(parsed.value.port, 9000);
    assert_eq!(parsed.value.unset.as_deref(), Some("user-val"));
    assert!(parsed.value.help);
    assert_eq!(parsed.value.config, None);
    assert!(parsed.value.interactive);
    assert_eq!(parsed.value.tags, ["one", "two"]);
    assert!(parsed.value.routes["web"].tls);
    assert_eq!(parsed.value.routes["api.v1"].target, "10.0.0.1:443");
    assert_eq!(
        parsed
            .value
            .secret_key
            .as_ref()
            .map(|s| s.expose().as_str()),
        Some("SUPER_SECRET")
    );
    assert_eq!(
        parsed.value.target.as_deref(),
        Some("https://example.com/?a=1")
    );
    assert_eq!(parsed.value.cmd, Some(BareCmd::Run { workers: 6 }));

    let Outcome::Run(after_dd) =
        BareApp::parse_from(["--", "port=literal-pos"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected Run");
    };
    assert_eq!(after_dd.value.port, 8080);
    assert_eq!(after_dd.value.target.as_deref(), Some("port=literal-pos"));

    let Outcome::Exit {
        stdout: printed, ..
    } = BareApp::parse_from(
        ["secret_key=TOP_SECRET_BARE", "port=9001", "--print-config"],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap()
    else {
        panic!("expected Exit");
    };
    assert!(
        printed.contains("port = 9001  # from cli port=9001"),
        "{printed}"
    );
    assert!(printed.contains("secret_key = \"<redacted>\""), "{printed}");
    assert!(!printed.contains("TOP_SECRET_BARE"), "{printed}");

    let flag_err = BareApp::parse_from(["--port", "80"], Vec::<(&str, &str)>::new()).unwrap_err();
    assert_eq!(flag_err.kind(), ErrorKind::Usage);
    assert!(flag_err.to_string().contains("port=<value>"), "{flag_err}");
    let short_err = BareApp::parse_from(["-p", "80"], Vec::<(&str, &str)>::new()).unwrap_err();
    assert_eq!(short_err.kind(), ErrorKind::Usage);
    let typo_err = BareApp::parse_from(["prot=80"], Vec::<(&str, &str)>::new()).unwrap_err();
    assert_eq!(typo_err.kind(), ErrorKind::Usage);
    assert!(
        typo_err.to_string().contains("did you mean `port`"),
        "{typo_err}"
    );

    let Outcome::Exit { stdout: help, .. } =
        BareApp::parse_from(["--help"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected help Exit");
    };
    assert!(
        help.contains("Usage: bareapp [OPTIONS] [KEY=VALUE]..."),
        "{help}"
    );
    assert!(help.contains("Options (key=value):"), "{help}");
    assert!(help.contains("port=<u16>"), "{help}");
    assert!(help.contains("help=<bool>"), "{help}");
    assert!(!help.contains("--port"), "{help}");
    assert!(!help.contains("--no-help"), "{help}");

    #[cfg(feature = "completions")]
    {
        let Outcome::Exit { stdout: bash, .. } =
            BareApp::parse_from(["--completions", "bash"], Vec::<(&str, &str)>::new()).unwrap()
        else {
            panic!("expected bash Exit");
        };
        assert!(bash.contains("port="), "{bash}");
        assert!(!bash.contains("--port"), "{bash}");
        assert!(bash.contains("--unset"), "{bash}");

        let Outcome::Exit { stdout: fish, .. } =
            BareApp::parse_from(["--completions", "fish"], Vec::<(&str, &str)>::new()).unwrap()
        else {
            panic!("expected fish Exit");
        };
        assert!(fish.contains("port="), "{fish}");
        assert!(!fish.contains("-l port"), "{fish}");
    }

    let Outcome::Run(both) = BothApp::parse_from(
        [
            "--port",
            "3000",
            "routes.web.tls=true",
            "foo=bar",
            "baz=qux",
        ],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap() else {
        panic!("expected Run");
    };
    assert_eq!(both.value.port, 3000);
    assert!(both.value.routes["web"].tls);
    assert_eq!(both.value.extra, ["foo=bar", "baz=qux"]);

    #[derive(Debug, PartialEq, Clic)]
    #[clic(name = "bothnopos", overrides = "both")]
    struct BothNoPos {
        #[clic(default = 8080)]
        port: u16,
    }
    let err = BothNoPos::parse_from(["prot=80"], Vec::<(&str, &str)>::new()).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Usage);
    assert!(err.to_string().contains("did you mean `port`"), "{err}");
}

fn check_even_u16(n: &u16) -> Result<(), String> {
    if n.is_multiple_of(2) {
        Ok(())
    } else {
        Err(format!("{n} must be even"))
    }
}

#[derive(Debug, PartialEq, Clic)]
struct ValidatedTarget {
    #[clic(non_empty)]
    host: String,
    #[clic(min = 1, max = 65535)]
    port: u16,
}

#[derive(Debug, PartialEq, Clic)]
struct FlattenedAuth {
    token: Option<String>,
    #[clic(requires = "token")]
    refresh: bool,
}

#[derive(Debug, PartialEq, Clic)]
enum ValidatedMode {
    Fast,
    Custom(ValidatedTarget),
    Detail {
        #[clic(min = 2, max = 16, validate = check_even_u16)]
        workers: u16,
    },
}

#[derive(Debug, PartialEq, Clic)]
enum ValidatedCmd {
    Status,
    Serve {
        #[clic(min = 1, max = 65535)]
        port: u16,
        #[clic(non_empty)]
        routes: BTreeMap<String, ValidatedTarget>,
    },
    Inspect(ValidatedTarget),
}

#[derive(Debug, PartialEq, Clic)]
#[clic(name = "direct")]
struct DirectCli {
    #[clic(min = 100)]
    pin: Secret<u32>,
    #[clic(conflicts_with = "beta")]
    alpha: Option<String>,
    beta: Option<String>,
    #[clic(conflicts_with = "token")]
    anonymous: bool,
    #[clic(flatten)]
    auth: FlattenedAuth,
    mode: ValidatedMode,
    extra: Vec<ValidatedTarget>,
    pair: (ValidatedTarget, u8),
    #[clic(subcommand)]
    cmd: Option<ValidatedCmd>,
}

#[test]
fn direct_rust_instantiation_validate_checks_constraints_validators_relations_and_nesting() {
    let valid = DirectCli {
        pin: Secret::new(4242),
        alpha: Some("a".into()),
        beta: None,
        anonymous: false,
        auth: FlattenedAuth {
            token: Some("tok".into()),
            refresh: true,
        },
        mode: ValidatedMode::Detail { workers: 4 },
        extra: vec![ValidatedTarget {
            host: "127.0.0.1".into(),
            port: 8080,
        }],
        pair: (
            ValidatedTarget {
                host: "localhost".into(),
                port: 80,
            },
            1,
        ),
        cmd: Some(ValidatedCmd::Serve {
            port: 443,
            routes: [(
                "web".into(),
                ValidatedTarget {
                    host: "10.0.0.1".into(),
                    port: 8443,
                },
            )]
            .into(),
        }),
    };
    assert!(valid.validate().is_ok());

    let invalid = DirectCli {
        pin: Secret::new(42), // fails min = 100, must NOT leak "42"
        alpha: Some("a".into()),
        beta: Some("b".into()), // conflicts with alpha
        anonymous: true,        // conflicts with flattened auth.token
        auth: FlattenedAuth {
            token: Some("tok".into()),
            refresh: false,
        },
        mode: ValidatedMode::Detail { workers: 17 }, // fails max = 16 AND must be even
        extra: vec![ValidatedTarget {
            host: String::new(), // fails non_empty at extra.0.host
            port: 80,
        }],
        pair: (
            ValidatedTarget {
                host: "ok".into(),
                port: 0, // fails min = 1 at pair.0.port
            },
            0,
        ),
        cmd: Some(ValidatedCmd::Serve {
            port: 0, // fails min = 1 at serve.port
            routes: [(
                "web".into(),
                ValidatedTarget {
                    host: String::new(), // fails non_empty at serve.routes.web.host
                    port: 0,             // fails min = 1 at serve.routes.web.port
                },
            )]
            .into(),
        }),
    };
    let err = invalid.validate().unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Validation);
    let rendered = err.to_string();
    assert!(
        !rendered.contains("42"),
        "secret value leaked in validate(): {rendered}"
    );
    assert!(
        !rendered.contains("default:"),
        "direct validate() must not claim `default:` origin: {rendered}"
    );
    for expected in [
        "`pin`: value must be at least 100",
        "`alpha`: `alpha` cannot be used together with `beta`",
        "`anonymous`: `anonymous` cannot be used together with `token`",
        "`mode.detail.workers`: value 17 must be at most 16",
        "`mode.detail.workers`: 17 must be even",
        "`extra.0.host`: value must not be empty",
        "`pair.0.port`: value 0 must be at least 1",
        "`serve.port`: value 0 must be at least 1",
        "`serve.routes.web.host`: value must not be empty",
        "`serve.routes.web.port`: value 0 must be at least 1",
    ] {
        assert!(
            rendered.contains(expected),
            "missing `{expected}` in:\n{rendered}"
        );
    }

    let req_fail = DirectCli {
        pin: Secret::new(100),
        alpha: None,
        beta: None,
        anonymous: false,
        auth: FlattenedAuth {
            token: None,
            refresh: true, // requires `token`
        },
        mode: ValidatedMode::Custom(ValidatedTarget {
            host: String::new(),
            port: 80,
        }),
        extra: Vec::new(),
        pair: (
            ValidatedTarget {
                host: "ok".into(),
                port: 80,
            },
            0,
        ),
        cmd: Some(ValidatedCmd::Inspect(ValidatedTarget {
            host: "ok".into(),
            port: 0,
        })),
    };
    let err = req_fail.validate().unwrap_err();
    let rendered = err.to_string();
    for expected in [
        "`refresh`: `refresh` requires `token` to be set",
        "`mode.custom.host`: value must not be empty",
        "`inspect.port`: value 0 must be at least 1",
    ] {
        assert!(
            rendered.contains(expected),
            "missing `{expected}` in:\n{rendered}"
        );
    }
}

#[derive(Debug, PartialEq, Clic)]
#[clic(name = "nocfg", no_config)]
struct NoConfigFreeFlagCli {
    #[clic(short = 'c', default = "ok")]
    config: String,
    #[clic(default = 8080)]
    port: u16,
}

#[derive(Debug, PartialEq, Clic)]
struct MixedNested {
    #[clic(config, default = "cfg-ok")]
    allowed: String,
    #[clic(default = "cli-only-default")]
    blocked: String,
}

#[derive(Debug, PartialEq, Clic)]
enum MixedSub {
    Run {
        #[clic(config, default = 1)]
        retries: u8,
        #[clic(default = false)]
        force: bool,
    },
    #[clic(no_env)]
    QuietEnv {
        #[clic(default = "a")]
        ignored_env: String,
        #[clic(env, default = "b")]
        opted_env: String,
    },
}

#[derive(Debug, PartialEq, Clic)]
#[clic(name = "optcfg", no_config)]
struct OptInConfigCli {
    #[clic(config, default = "root-ok")]
    root_cfg: String,
    #[clic(default = "root-no-cfg")]
    root_plain: String,
    nested: MixedNested,
    #[clic(subcommand)]
    cmd: Option<MixedSub>,
}

#[derive(Debug, PartialEq, Clic)]
struct PartialCliNested {
    #[clic(cli, default = "exposed")]
    exposed: String,
    #[clic(default = "hidden-from-cli")]
    internal: String,
}

#[derive(Debug, PartialEq, Clic)]
#[clic(no_cli, no_config, no_env)]
struct LockedNested {
    #[clic(default = "nested-help")]
    help: String,
    #[clic(cli, default = "reopened")]
    reopened: String,
}

#[derive(Debug, PartialEq, Clic)]
#[clic(name = "nocli", no_cli, no_env, env_prefix = "SVC")]
struct OptInCliAndEnv {
    #[clic(flatten)]
    verbosity: clic::Verbosity,
    #[clic(flatten, cli)]
    color: clic::Color,
    #[clic(cli, default = "yes")]
    flag: String,
    #[clic(default = "cfg-or-default")]
    hidden_cli: String,
    #[clic(env, default = "env-default")]
    env_opted: String,
    #[clic(env = "EXPLICIT_SVC_KEY", default = "custom-default")]
    env_custom: String,
    #[clic(no_cli, no_config, default = "env-only-combo")]
    env_combo: String,
    #[clic(no_cli, no_config, no_env, no_prompt, default = "fixed")]
    locked_default: String,
    nested: PartialCliNested,
    locked_nested: LockedNested,
}

#[test]
fn derive_source_controls_global_scope_opt_ins_and_combinations() {
    #[cfg(feature = "toml")]
    let dir = temp_dir("source_controls");

    let Outcome::Run(parsed) = NoConfigFreeFlagCli::parse_from(
        ["-c", "custom", "--port", "9000"],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap() else {
        panic!("expected Run");
    };
    assert_eq!(parsed.value.config, "custom");
    assert_eq!(parsed.value.port, 9000);
    let Outcome::Exit { stdout: help, .. } =
        NoConfigFreeFlagCli::parse_from(["--help"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected Help exit");
    };
    assert!(!help.contains("--print-default-config"), "{help}");
    assert!(help.contains("-c, --config <string>"), "{help}");

    #[cfg(feature = "toml")]
    {
        let ok_cfg = dir.join("ok.toml");
        fs::write(
            &ok_cfg,
            "root_cfg = \"from-file\"\n[nested]\nallowed = \"nested-file\"\n[run]\nretries = 5\n",
        )
        .unwrap();
        let Outcome::Run(parsed) = OptInConfigCli::parse_from(
            ["-c", ok_cfg.to_str().unwrap(), "run"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(parsed.value.root_cfg, "from-file");
        assert_eq!(parsed.value.nested.allowed, "nested-file");
        assert_eq!(
            parsed.value.cmd,
            Some(MixedSub::Run {
                retries: 5,
                force: false
            })
        );

        let bad_cfg = dir.join("bad.toml");
        fs::write(
            &bad_cfg,
            "root_plain = \"nope\"\n[nested]\nblocked = \"nope\"\n[run]\nforce = true\n",
        )
        .unwrap();
        let err = OptInConfigCli::parse_from(
            ["-c", bad_cfg.to_str().unwrap(), "run"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Operation);
        let msg = err.to_string();
        assert!(msg.contains("root_plain"), "{msg}");
        assert!(msg.contains("nested.blocked"), "{msg}");
        assert!(msg.contains("run.force"), "{msg}");
    }

    let Outcome::Exit {
        stdout: def_toml, ..
    } = OptInConfigCli::parse_from(["--print-default-config"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected Exit");
    };
    assert!(def_toml.contains("root_cfg"), "{def_toml}");
    assert!(def_toml.contains("allowed"), "{def_toml}");
    assert!(def_toml.contains("retries"), "{def_toml}");
    assert!(!def_toml.contains("root_plain"), "{def_toml}");
    assert!(!def_toml.contains("blocked"), "{def_toml}");
    assert!(!def_toml.contains("force"), "{def_toml}");

    let Outcome::Run(parsed) = OptInConfigCli::parse_from(
        ["quiet-env"],
        [
            ("OPTCFG_QUIET_ENV__IGNORED_ENV", "should-not-bind"),
            ("OPTCFG_QUIET_ENV__OPTED_ENV", "bound"),
        ],
    )
    .unwrap() else {
        panic!("expected Run");
    };
    assert_eq!(
        parsed.value.cmd,
        Some(MixedSub::QuietEnv {
            ignored_env: "a".into(),
            opted_env: "bound".into(),
        })
    );
    assert_eq!(parsed.warnings.len(), 1);

    #[cfg(feature = "toml")]
    {
        let cfg = dir.join("nocli.toml");
        fs::write(&cfg, "hidden_cli = \"from-toml\"\n").unwrap();
        let Outcome::Run(parsed) = OptInCliAndEnv::parse_from(
            [
                "-c",
                cfg.to_str().unwrap(),
                "--flag",
                "cli-flag",
                "--color",
                "always",
                "--nested.exposed",
                "nested-cli",
                "--locked-nested.reopened",
                "reopen-cli",
            ],
            [
                ("SVC_ENV_OPTED", "from-prefixed-env"),
                ("SVC_HIDDEN_CLI", "ignored-under-no-env"),
                ("EXPLICIT_SVC_KEY", "from-custom-env"),
            ],
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(parsed.value.flag, "cli-flag");
        assert_eq!(parsed.value.color, clic::Color::Always);
        assert_eq!(parsed.value.hidden_cli, "from-toml");
        assert_eq!(parsed.value.env_opted, "from-prefixed-env");
        assert_eq!(parsed.value.env_custom, "from-custom-env");
        assert_eq!(parsed.value.nested.exposed, "nested-cli");
        assert_eq!(parsed.value.locked_nested.reopened, "reopen-cli");
        assert_eq!(parsed.value.locked_nested.help, "nested-help");

        let bad_combo = dir.join("combo.toml");
        fs::write(
            &bad_combo,
            "env_combo = \"bad\"\nlocked_default = \"bad\"\n",
        )
        .unwrap();
        let err = OptInCliAndEnv::parse_from(
            ["-c", bad_combo.to_str().unwrap()],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Operation);
        let msg = err.to_string();
        assert!(msg.contains("env_combo"), "{msg}");
        assert!(msg.contains("locked_default"), "{msg}");
        let _ = fs::remove_dir_all(&dir);
    }

    for bad_args in [
        vec!["-v"],
        vec!["--hidden-cli", "x"],
        vec!["--nested.internal", "x"],
        vec!["--locked-nested.help", "x"],
        vec!["--env-combo", "x"],
    ] {
        let err = OptInCliAndEnv::parse_from(&bad_args, Vec::<(&str, &str)>::new()).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Usage, "args {bad_args:?}: {err}");
    }
}

#[cfg(all(feature = "toml", feature = "json"))]
#[test]
fn container_no_config_passes_through_structs_maps_and_enums_while_field_no_config_locks_hard() {
    #[derive(Debug, PartialEq, Clic)]
    struct DbCfg {
        #[clic(config, default = "init")]
        password: String,
        #[clic(default = "localhost")]
        host: String,
    }

    #[derive(Debug, PartialEq, Clic)]
    struct RouteCfg {
        #[clic(config, default = "127.0.0.1:80")]
        target: String,
        tls: bool,
    }

    #[derive(Debug, PartialEq, Clic)]
    enum Endpoint {
        Local,
        Remote(String),
        Ssh {
            #[clic(config, default = "bastion")]
            host: String,
            #[clic(default = 22)]
            port: u16,
        },
        Docker {
            #[clic(default = "alpine")]
            image: String,
        },
    }

    #[derive(Debug, PartialEq, Clic)]
    #[clic(name = "softcfg", no_config)]
    struct SoftNoConfigApp {
        db: DbCfg,
        #[clic(default)]
        routes: BTreeMap<String, RouteCfg>,
        #[clic(default)]
        regions: BTreeMap<String, BTreeMap<String, RouteCfg>>,
        #[clic(default = Endpoint::Local)]
        endpoint: Endpoint,
        #[clic(no_config, default)]
        locked_routes: BTreeMap<String, RouteCfg>,
    }

    let dir = temp_dir("soft-no-config");

    let ok_cfg = dir.join("ok.toml");
    fs::write(
        &ok_cfg,
        r#"
[db]
password = "from-toml"

[routes.web]
target = "10.0.0.1:80"

[regions.us.api]
target = "10.0.0.2:443"

[endpoint.ssh]
host = "prod.internal"
"#,
    )
    .unwrap();
    let Outcome::Run(parsed) = SoftNoConfigApp::parse_from(
        [
            "-c",
            ok_cfg.to_str().unwrap(),
            "--db.host=cli-db",
            "--routes.web.tls=true",
            "--endpoint.ssh.port=2222",
            "--locked-routes.admin.target=127.0.0.1:9000",
        ],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap() else {
        panic!("expected Run");
    };
    assert_eq!(parsed.value.db.password, "from-toml");
    assert_eq!(parsed.value.db.host, "cli-db");
    assert_eq!(parsed.value.routes["web"].target, "10.0.0.1:80");
    assert!(parsed.value.routes["web"].tls);
    assert_eq!(parsed.value.regions["us"]["api"].target, "10.0.0.2:443");
    assert_eq!(
        parsed.value.endpoint,
        Endpoint::Ssh {
            host: "prod.internal".into(),
            port: 2222,
        }
    );
    assert_eq!(parsed.value.locked_routes["admin"].target, "127.0.0.1:9000");

    for (fmt, ext) in [("toml", "toml"), ("json", "json")] {
        let Outcome::Exit { stdout, .. } = SoftNoConfigApp::parse_from(
            [
                "-c",
                ok_cfg.to_str().unwrap(),
                "--db.host=cli-db",
                "--routes.web.tls=true",
                "--endpoint.ssh.port=2222",
                "--locked-routes.admin.target=127.0.0.1:9000",
                "--print-config",
                fmt,
            ],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected print-config exit for {fmt}");
        };
        assert!(stdout.contains("from-toml"), "{fmt}:\n{stdout}");
        assert!(stdout.contains("10.0.0.1:80"), "{fmt}:\n{stdout}");
        assert!(stdout.contains("10.0.0.2:443"), "{fmt}:\n{stdout}");
        assert!(stdout.contains("prod.internal"), "{fmt}:\n{stdout}");
        assert!(
            !stdout.contains("cli-db"),
            "{fmt} leaked non-config db.host:\n{stdout}"
        );
        assert!(
            !stdout.contains("tls"),
            "{fmt} leaked non-config tls:\n{stdout}"
        );
        let body_without_comments: String = stdout
            .lines()
            .map(|line| line.split('#').next().unwrap_or(line))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            !body_without_comments.contains("2222"),
            "{fmt} leaked non-config ssh.port:\n{stdout}"
        );
        assert!(
            !stdout.contains("locked_routes"),
            "{fmt} leaked hard no_config map:\n{stdout}"
        );

        let rt_file = dir.join(format!("rt.{ext}"));
        fs::write(&rt_file, &stdout).unwrap();
        let Outcome::Run(reloaded) = SoftNoConfigApp::parse_from(
            ["-c", rt_file.to_str().unwrap()],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run reloading {fmt}");
        };
        assert_eq!(reloaded.value.db.password, "from-toml");
        assert_eq!(reloaded.value.db.host, "localhost");
        assert_eq!(reloaded.value.routes["web"].target, "10.0.0.1:80");
        assert!(!reloaded.value.routes["web"].tls);
        assert_eq!(reloaded.value.regions["us"]["api"].target, "10.0.0.2:443");
        assert_eq!(
            reloaded.value.endpoint,
            Endpoint::Ssh {
                host: "prod.internal".into(),
                port: 22,
            }
        );
        assert!(reloaded.value.locked_routes.is_empty());
    }

    let bad_configs = [
        ("non-opted db.host", "[db]\nhost = \"nope\"\n", &[][..]),
        (
            "non-opted routes.web.tls",
            "[routes.web]\ntarget = \"10.0.0.1:80\"\ntls = true\n",
            &[][..],
        ),
        (
            "non-opted nested map tls",
            "[regions.us.api]\ntls = true\n",
            &[][..],
        ),
        (
            "non-opted ssh.port",
            "[endpoint.ssh]\nhost = \"ok\"\nport = 2222\n",
            &[][..],
        ),
        ("unit enum scalar", "endpoint = \"local\"\n", &[][..]),
        ("unit enum table", "[endpoint.local]\n", &[][..]),
        (
            "newtype enum without opt-in",
            "[endpoint]\nremote = \"https://example.com\"\n",
            &[][..],
        ),
        ("struct enum without opt-in", "[endpoint.docker]\n", &[][..]),
        (
            "hard field-level no_config map",
            "[locked_routes.web]\ntarget = \"10.0.0.1:80\"\n",
            &[][..],
        ),
        (
            "hard field-level no_config map merged with CLI",
            "[locked_routes.web]\ntarget = \"10.0.0.1:80\"\n",
            &["--locked-routes.web.tls=true"][..],
        ),
    ];

    for (label, content, extra_cli) in bad_configs {
        let path = dir.join("bad.toml");
        fs::write(&path, content).unwrap();
        let mut argv = vec!["-c", path.to_str().unwrap()];
        argv.extend_from_slice(extra_cli);
        let err = SoftNoConfigApp::parse_from(argv, Vec::<(&str, &str)>::new())
            .expect_err(&format!("case `{label}` unexpectedly succeeded"));
        assert_eq!(err.kind(), ErrorKind::Operation, "case `{label}`: {err}");
    }

    let _ = fs::remove_dir_all(&dir);
}

#[derive(Debug, Default, PartialEq, Clic)]
struct ForwardRule {
    /// Local listen address.
    #[clic(default = "127.0.0.1:0")]
    listen: String,
    /// Upstream target address.
    #[clic(default = "127.0.0.1:80")]
    to: String,
}

#[derive(Debug, Default, PartialEq, Clic)]
struct OtherNs {
    #[clic(default = "localhost")]
    host: String,
    #[clic(default = 443)]
    port: u16,
}

#[derive(Debug, PartialEq, Clic)]
#[clic(
    name = "proxy",
    remap("forwards.web.to" => "to", short = 't', exclusive),
    remap("forwards.web" => "web"),
    remap("forwards.*" => "f.*"),
    remap("forwards.{1}.{2}" => "other.{2}.{1}"),
    remap("nested.tls" => "tls", exclusive),
)]
struct RemapCli {
    #[clic(default)]
    forwards: BTreeMap<String, ForwardRule>,
    other: OtherNs,
    nested: RemapNested,
}

#[derive(Debug, PartialEq, Clic)]
#[clic(
    name = "reordered",
    remap("forwards.{1}.{2}" => "{2}.{1}"),
)]
struct ReorderedRemapCli {
    #[clic(default)]
    forwards: BTreeMap<String, ForwardRule>,
}

#[derive(Debug, Default, PartialEq, Clic)]
struct RemapNested {
    /// Enable TLS termination.
    #[clic(default = false)]
    tls: bool,
}

#[derive(Debug, PartialEq, Clic)]
#[clic(
    name = "subremap",
    no_cli,
    remap("serve.port" => "port", short = 'p', exclusive),
)]
struct SubRemapRoot {
    #[clic(subcommand)]
    cmd: SubRemapCmd,
}

#[derive(Debug, PartialEq, Clic)]
enum SubRemapCmd {
    #[clic(remap("forwards.*.to" => "to.*"))]
    Serve {
        #[clic(default = 8080)]
        port: u16,
        #[clic(default)]
        forwards: BTreeMap<String, ForwardRule>,
    },
}

#[derive(Debug, PartialEq, Clic)]
#[clic(
    name = "bareremap",
    overrides = "bare",
    remap("forwards.{1}.{2}" => "other.{2}.{1}", exclusive),
)]
struct BareRemapCli {
    #[clic(default)]
    forwards: BTreeMap<String, ForwardRule>,
    other: OtherNs,
}

#[test]
fn derive_remaps_concrete_dynamic_reordered_exclusive_and_render() {
    #[cfg(feature = "toml")]
    let dir = temp_dir("remaps");

    let Outcome::Run(parsed) = RemapCli::parse_from(
        [
            "-t",
            "10.0.0.1:8080",
            "--web.listen",
            "0.0.0.0:80",
            "--f.api.listen",
            "0.0.0.0:9000",
            "--f.api.to",
            "10.0.0.2:9000",
            "--f.\"a.b\".to",
            "10.0.0.9:80",
            "--other.to.admin",
            "10.0.0.3:7000",
            "--other.host",
            "edge.local",
            "--tls",
            "--no-tls",
        ],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap() else {
        panic!("expected Run");
    };
    assert_eq!(parsed.value.forwards["web"].to, "10.0.0.1:8080");
    assert_eq!(parsed.value.forwards["web"].listen, "0.0.0.0:80");
    assert_eq!(parsed.value.forwards["api"].listen, "0.0.0.0:9000");
    assert_eq!(parsed.value.forwards["api"].to, "10.0.0.2:9000");
    assert_eq!(parsed.value.forwards["a.b"].to, "10.0.0.9:80");
    assert_eq!(parsed.value.forwards["admin"].to, "10.0.0.3:7000");
    assert_eq!(parsed.value.other.host, "edge.local");
    assert!(!parsed.value.nested.tls);

    let Outcome::Run(reordered) = ReorderedRemapCli::parse_from(
        [
            "--listen.metrics",
            "127.0.0.1:9100",
            "--to.metrics",
            "10.0.0.4:9100",
        ],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap() else {
        panic!("expected Run");
    };
    assert_eq!(reordered.value.forwards["metrics"].listen, "127.0.0.1:9100");
    assert_eq!(reordered.value.forwards["metrics"].to, "10.0.0.4:9100");

    let err = RemapCli::parse_from(
        ["--forwards.web.to", "1.2.3.4:80"],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Usage);
    assert!(err.to_string().contains("--to"), "{err}");

    #[cfg(feature = "toml")]
    {
        let err_inline = RemapCli::parse_from(
            ["--forwards.web", "{to = \"1.2.3.4:80\"}"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap_err();
        assert_eq!(err_inline.kind(), ErrorKind::Usage);
        assert!(err_inline.to_string().contains("--to"), "{err_inline}");
    }

    let err_tls = RemapCli::parse_from(["--nested.tls"], Vec::<(&str, &str)>::new()).unwrap_err();
    assert_eq!(err_tls.kind(), ErrorKind::Usage);
    assert!(err_tls.to_string().contains("--tls"), "{err_tls}");

    #[cfg(feature = "toml")]
    {
        let cfg = dir.join("proxy.toml");
        fs::write(
            &cfg,
            "[forwards.web]\nlisten = \"0.0.0.0:80\"\nto = \"from-file\"\n[nested]\ntls = true\n",
        )
        .unwrap();
        let Outcome::Run(parsed) = RemapCli::parse_from(
            [
                "-c",
                cfg.to_str().unwrap(),
                "--unset",
                "to",
                "--unset",
                "nested.tls",
            ],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(parsed.value.forwards["web"].to, "127.0.0.1:80");
        assert!(!parsed.value.nested.tls);
        let _ = fs::remove_dir_all(&dir);
    }

    let Outcome::Run(parsed) = SubRemapRoot::parse_from(
        ["-p", "9090", "serve", "--to.web", "127.0.0.1:3000"],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap() else {
        panic!("expected Run");
    };
    let SubRemapCmd::Serve { port, forwards } = parsed.value.cmd;
    assert_eq!(port, 9090);
    assert_eq!(forwards["web"].to, "127.0.0.1:3000");

    let Outcome::Run(parsed) = BareRemapCli::parse_from(
        ["other.to.web=10.0.0.5:80", "other.host=bare.local"],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap() else {
        panic!("expected Run");
    };
    assert_eq!(parsed.value.forwards["web"].to, "10.0.0.5:80");
    assert_eq!(parsed.value.other.host, "bare.local");
    let err_bare =
        BareRemapCli::parse_from(["forwards.web.to=bad"], Vec::<(&str, &str)>::new()).unwrap_err();
    assert_eq!(err_bare.kind(), ErrorKind::Usage);
    assert!(err_bare.to_string().contains("other.to.web"), "{err_bare}");

    let Outcome::Exit { stdout: help, .. } =
        RemapCli::parse_from(["--help"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected Help");
    };
    assert!(help.contains("-t, --to <string>"), "{help}");
    assert!(help.contains("remaps forwards.web.to"), "{help}");
    assert!(help.contains("--f.<forwards>.listen <string>"), "{help}");
    assert!(help.contains("--other.to.<forwards> <string>"), "{help}");
    assert!(help.contains("--tls"), "{help}");
    assert!(help.contains("--no-tls"), "{help}");
    assert!(!help.contains("--nested.tls"), "{help}");

    #[cfg(feature = "completions")]
    {
        for shell in ["bash", "zsh", "fish"] {
            let Outcome::Exit { stdout: script, .. } =
                RemapCli::parse_from(["--completions", shell], Vec::<(&str, &str)>::new()).unwrap()
            else {
                panic!("expected Completions");
            };
            assert!(
                script.contains("--to") || script.contains("-l to"),
                "{shell}:\n{script}"
            );
            assert!(
                script.contains("--tls") || script.contains("-l tls"),
                "{shell}:\n{script}"
            );
            assert!(!script.contains("nested.tls"), "{shell}:\n{script}");
        }
    }
}

#[test]
fn derive_type_errors_point_to_faulty_field_or_attribute() {
    use std::process::Command;

    let dir = temp_dir("spans");
    let src_dir = dir.join("src");
    fs::create_dir_all(&src_dir).unwrap();

    let manifest_dir = env!("CARGO_MANIFEST_DIR");
    let cargo_toml = format!(
        r#"[package]
name = "clic-span-fixture"
version = "0.0.0"
edition = "2024"

[dependencies]
clic = {{ package = "x-tangent-lab-clic", path = {manifest_dir:?}, default-features = false, features = ["derive"] }}
"#
    );
    fs::write(dir.join("Cargo.toml"), cargo_toml).unwrap();
    fs::write(src_dir.join("lib.rs"), "").unwrap();

    let cases: &[(&str, &str, usize, usize, &str)] = &[
        (
            "bad_type",
            r#"use clic::Clic;
struct NotAValue;
#[derive(Clic)]
struct App {
    ok: u16,
    bad: NotAValue,
}
fn main() {}
"#,
            3,
            6,
            "Value",
        ),
        (
            "bad_default_expr",
            r#"use clic::Clic;
#[derive(Clic)]
struct App {
    ok: u16,
    #[clic(default = "x")]
    bad: u16,
}
fn main() {}
"#,
            2,
            5,
            "From<&str>",
        ),
        (
            "bad_default_trait",
            r#"use clic::Clic;
#[derive(Clic)]
enum Mode { Fast, Safe }
#[derive(Clic)]
struct App {
    #[clic(default)]
    mode: Mode,
}
fn main() {}
"#,
            4,
            6,
            "Default",
        ),
        (
            "bad_validate",
            r#"use clic::Clic;
fn check(_: &String) -> Result<(), &'static str> { Ok(()) }
#[derive(Clic)]
struct App {
    ok: u16,
    #[clic(validate = check)]
    bad: u16,
}
fn main() {}
"#,
            3,
            6,
            "mismatched types",
        ),
        (
            "bad_flatten",
            r#"use clic::Clic;
struct NotFlatten;
#[derive(Clic)]
struct App {
    #[clic(flatten)]
    bad: NotFlatten,
}
fn main() {}
"#,
            3,
            6,
            "Flatten",
        ),
        (
            "bad_newtype",
            r#"use clic::Clic;
struct NotAValue;
#[derive(Clic)]
enum E {
    Good,
    Bad(NotAValue),
}
fn main() {}
"#,
            3,
            6,
            "Value",
        ),
        (
            "bad_nested_default",
            r#"use clic::Clic;
#[derive(Default, Clic)]
struct Inner {
    #[clic(default = 1)]
    x: u16,
}
#[derive(Clic)]
struct App {
    #[clic(default)]
    inner: Inner,
}
fn main() {}
"#,
            7,
            9,
            "not allowed on nested",
        ),
        (
            "bad_float_min_on_int",
            r#"use clic::Clic;
#[derive(Clic)]
struct App {
    #[clic(min = 0.5, max = 10.5)]
    n: i32,
}
fn main() {}
"#,
            2,
            5,
            "floating-point `min` is only valid on float fields",
        ),
        (
            "bad_min_on_string",
            r#"use clic::Clic;
#[derive(Clic)]
struct App {
    #[clic(min = 3)]
    s: String,
}
fn main() {}
"#,
            2,
            5,
            "`min` is only valid on integer or float fields",
        ),
        (
            "bad_max_on_vec",
            r#"use clic::Clic;
#[derive(Clic)]
struct App {
    #[clic(max = 1)]
    items: Vec<u8>,
}
fn main() {}
"#,
            2,
            5,
            "`max` is only valid on integer or float fields",
        ),
        (
            "bad_non_empty_on_int",
            r#"use clic::Clic;
#[derive(Clic)]
struct App {
    #[clic(non_empty)]
    n: u16,
}
fn main() {}
"#,
            2,
            5,
            "`non_empty` is only valid on string, path, list, or map fields",
        ),
        (
            "bad_min_gt_max",
            r#"use clic::Clic;
#[derive(Clic)]
struct App {
    #[clic(min = 10, max = 5)]
    n: u16,
}
fn main() {}
"#,
            2,
            5,
            "`min` must not exceed `max`",
        ),
        (
            "bad_conflicts_with_self",
            r#"use clic::Clic;
#[derive(Clic)]
#[clic(name = "app")]
struct App {
    #[clic(conflicts_with = "a")]
    a: Option<String>,
}
fn main() {}
"#,
            0,
            2,
            "`conflicts_with` cannot reference the declaring field itself",
        ),
        (
            "bad_duplicate_env",
            r#"use clic::Clic;
#[derive(Clic)]
#[clic(name = "app")]
struct App {
    port: u16,
    #[clic(env = "APP_PORT")]
    other: u16,
}
fn main() {}
"#,
            0,
            2,
            "duplicate environment variable binding",
        ),
        (
            "bad_gt_ge_lt",
            r#"use clic::Clic;
#[derive(Clic)]
struct App {
    #[clic(gt = 5, lt = 5)]
    n: u16,
}
fn main() {}
"#,
            2,
            5,
            "`gt` must be less than `lt`",
        ),
        (
            "bad_unique_on_string",
            r#"use clic::Clic;
#[derive(Clic)]
struct App {
    #[clic(unique)]
    s: String,
}
fn main() {}
"#,
            2,
            5,
            "`unique` is only valid on list, set, or array fields",
        ),
        (
            "bad_generic_struct",
            r#"use clic::Clic;
#[derive(Clic)]
struct App<T> {
    x: T,
}
fn main() {}
"#,
            2,
            3,
            "does not support generic",
        ),
        (
            "bad_tuple_struct",
            r#"use clic::Clic;
#[derive(Clic)]
struct App(u16, String);
fn main() {}
"#,
            2,
            3,
            "newtype pattern",
        ),
        (
            "bad_newtype_root_attr",
            r#"use clic::Clic;
#[derive(Clic)]
#[clic(name = "bad")]
struct App(u16);
fn main() {}
"#,
            2,
            4,
            "container-level",
        ),
        (
            "bad_newtype_field_attr",
            r#"use clic::Clic;
#[derive(Clic)]
struct App(#[clic(short = 'p')] u16);
fn main() {}
"#,
            2,
            3,
            "newtype inner field",
        ),
        (
            "bad_unknown_container_attr",
            r#"use clic::Clic;
#[derive(Clic)]
#[clic(bogus)]
struct App {
    x: u16,
}
fn main() {}
"#,
            2,
            3,
            "unknown container attribute",
        ),
        (
            "bad_unknown_field_attr",
            r#"use clic::Clic;
#[derive(Clic)]
struct App {
    #[clic(bogus)]
    x: u16,
}
fn main() {}
"#,
            2,
            4,
            "unknown field attribute",
        ),
        (
            "bad_overrides_value",
            r#"use clic::Clic;
#[derive(Clic)]
#[clic(overrides = "weird")]
struct App {
    x: u16,
}
fn main() {}
"#,
            2,
            3,
            "unknown `overrides` value",
        ),
        (
            "bad_meta_help_false",
            r#"use clic::Clic;
#[derive(Clic)]
#[clic(meta(help = false))]
struct App {
    x: u16,
}
fn main() {}
"#,
            2,
            3,
            "`help` cannot be disabled",
        ),
        (
            "bad_source_conflict",
            r#"use clic::Clic;
#[derive(Clic)]
struct App {
    #[clic(cli_only, no_cli)]
    x: u16,
}
fn main() {}
"#,
            2,
            4,
            "conflicting source",
        ),
        (
            "bad_remap_missing_arrow",
            r#"use clic::Clic;
#[derive(Clic)]
#[clic(remap("a.b" "c"))]
struct App {
    x: u16,
}
fn main() {}
"#,
            2,
            3,
            "expected `=>`",
        ),
        (
            "bad_remap_short_on_dotted",
            r#"use clic::Clic;
#[derive(Clic)]
#[clic(remap("a.b" => "x.y", short = 'x'))]
struct App {
    x: u16,
}
fn main() {}
"#,
            2,
            3,
            "single static segment",
        ),
        (
            "bad_short_disallowed",
            r#"use clic::Clic;
#[derive(Clic)]
struct App {
    #[clic(short = '-')]
    x: u16,
}
fn main() {}
"#,
            2,
            4,
            "printable ASCII character other than `-` or `=`",
        ),
        (
            "bad_enum_discriminant",
            r#"use clic::Clic;
#[derive(Clic)]
enum Mode {
    Fast = 1,
}
fn main() {}
"#,
            2,
            4,
            "explicit enum discriminants",
        ),
        (
            "bad_discover_unknown",
            r#"use clic::Clic;
#[derive(Clic)]
#[clic(discover(bogus))]
struct App {
    x: u16,
}
fn main() {}
"#,
            2,
            3,
            "unknown discovery layer",
        ),
        (
            "bad_no_negate_non_bool",
            r#"use clic::Clic;
#[derive(Clic)]
struct App {
    #[clic(no_negate, default = "x")]
    name: String,
}
fn main() {}
"#,
            2,
            5,
            "only valid on boolean fields",
        ),
    ];

    let bin_dir = src_dir.join("bin");
    fs::create_dir_all(&bin_dir).unwrap();
    for &(name, code, _, _, _) in cases {
        fs::write(bin_dir.join(format!("{name}.rs")), code).unwrap();
    }

    let cargo = env!("CARGO");
    let target_dir = dir.join("target");

    let prebuild = Command::new(cargo)
        .env("CARGO_TERM_COLOR", "never")
        .args([
            "check",
            "--offline",
            "--color=never",
            "--lib",
            "--manifest-path",
        ])
        .arg(dir.join("Cargo.toml"))
        .arg("--target-dir")
        .arg(&target_dir)
        .output()
        .unwrap();
    assert!(
        prebuild.status.success(),
        "fixture lib prebuild failed:\n{}",
        String::from_utf8_lossy(&prebuild.stderr)
    );

    for &(name, _, derive_line, expected_line, expected_substr) in cases {
        let out = Command::new(cargo)
            .env("CARGO_TERM_COLOR", "never")
            .args([
                "check",
                "--offline",
                "--color=never",
                "--message-format=short",
                "--bin",
                name,
                "--manifest-path",
            ])
            .arg(dir.join("Cargo.toml"))
            .arg("--target-dir")
            .arg(&target_dir)
            .output()
            .unwrap();
        assert!(
            !out.status.success(),
            "case `{name}` unexpectedly compiled cleanly"
        );
        let stderr = String::from_utf8_lossy(&out.stderr);
        let expected_loc = format!("src/bin/{name}.rs:{expected_line}:");
        let derive_loc = format!("src/bin/{name}.rs:{derive_line}:");
        let error_lines: Vec<&str> = stderr.lines().filter(|l| l.contains(": error")).collect();
        assert!(
            error_lines.iter().any(|l| l.contains(&expected_loc)),
            "case `{name}` did not report error at `{expected_loc}`:\n{stderr}"
        );
        assert!(
            !error_lines.iter().any(|l| l.contains(&derive_loc)),
            "case `{name}` still reported an error on the derive line `{derive_loc}`:\n{stderr}"
        );
        assert!(
            stderr.contains(expected_substr),
            "case `{name}` missing expected message `{expected_substr}`:\n{stderr}"
        );
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn derive_cli_config_env_correctness_regressions() {
    #[derive(Debug, PartialEq, Clic)]
    struct Tls {
        enabled: bool,
        #[clic(no_negate)]
        no_verify: bool,
    }

    #[derive(Debug, PartialEq, Clic)]
    struct Route {
        #[clic(default = "127.0.0.1:80")]
        target: String,
        tls: bool,
    }

    #[derive(Debug, PartialEq, Clic)]
    #[clic(no_cli, no_config, no_env, remap("secret_port" => "sp"))]
    struct BoxedSub {
        #[clic(cli, default = 8080)]
        secret_port: u16,
        #[clic(default = "hidden")]
        internal: String,
    }

    #[derive(Debug, PartialEq, Clic)]
    enum SubCmd {
        Serve {
            #[clic(default = 8080)]
            port: u16,
            #[clic(count)]
            verbose: u8,
            use_tls: bool,
            #[clic(allow_cli)]
            secret: Option<Secret<String>>,
        },
        Status,
        Boxed(Box<BoxedSub>),
    }

    #[derive(Debug, PartialEq, Clic)]
    #[clic(
        name = "correct",
        remap("tls.enabled" => "net.tls"),
        remap("serve.port" => "serve-port"),
    )]
    struct App {
        #[clic(no_negate)]
        proxy: bool,
        no_proxy: Option<String>,
        #[clic(no_negate)]
        no_cache: bool,
        tls: Tls,
        #[clic(default)]
        routes: BTreeMap<String, Route>,
        #[clic(conflicts_with = "other")]
        tag: Option<String>,
        #[clic(requires = "tag")]
        need_tag: Option<String>,
        other: Option<String>,
        #[clic(conflicts_with = "other")]
        flag: bool,
        #[clic(subcommand)]
        cmd: Option<SubCmd>,
    }

    let Outcome::Run(parsed) = App::parse_from(
        [
            "--proxy",
            "--no-proxy",
            "localhost",
            "--no-cache",
            "--tls.enabled",
            "--tls.no-verify",
            "--routes.web.tls",
            "--routes.api.tls",
            "--no-routes.api.tls",
            "--routes.edge.tls",
            "--routes.edge.no-tls",
            "--serve.verbose",
            "--serve.verbose",
            "--serve.use-tls",
            "serve",
        ],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap() else {
        panic!("expected Run");
    };
    assert!(parsed.value.proxy);
    assert_eq!(parsed.value.no_proxy.as_deref(), Some("localhost"));
    assert!(parsed.value.no_cache);
    assert!(parsed.value.tls.enabled);
    assert!(parsed.value.tls.no_verify);
    assert!(parsed.value.routes["web"].tls);
    assert!(!parsed.value.routes["api"].tls);
    assert!(!parsed.value.routes["edge"].tls);
    assert_eq!(
        parsed.value.cmd,
        Some(SubCmd::Serve {
            port: 8080,
            verbose: 2,
            use_tls: true,
            secret: None,
        })
    );

    let Outcome::Run(remapped_on) =
        App::parse_from(["--net.tls"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected Run");
    };
    assert!(remapped_on.value.tls.enabled);
    for neg in [
        "--no-net.tls",
        "--net.no-tls",
        "--no-tls.enabled",
        "--tls.no-enabled",
    ] {
        let Outcome::Run(remapped_off) =
            App::parse_from(["--net.tls", neg], Vec::<(&str, &str)>::new()).unwrap()
        else {
            panic!("expected Run for {neg}");
        };
        assert!(!remapped_off.value.tls.enabled, "{neg}");
    }

    for bad_neg in ["--no-no-cache", "--no-tls.no-verify", "--tls.no-no-verify"] {
        let err = App::parse_from([bad_neg], Vec::<(&str, &str)>::new()).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Usage, "{bad_neg}: {err}");
    }
    let Outcome::Exit { stdout: help, .. } =
        App::parse_from(["--help"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected Help");
    };
    assert!(!help.contains("--no-no-cache"), "{help}");
    assert!(!help.contains("--net.tls <bool>"), "{help}");
    assert!(help.contains("--net.tls"), "{help}");

    #[cfg(feature = "completions")]
    for shell in ["bash", "zsh", "fish"] {
        let Outcome::Exit { stdout: comp, .. } =
            App::parse_from(["--completions", shell], Vec::<(&str, &str)>::new()).unwrap()
        else {
            panic!("expected completions for {shell}");
        };
        assert!(!comp.contains("--no-no-cache"), "{shell}:\n{comp}");
    }

    let inactive_direct =
        App::parse_from(["--serve.port=9000", "status"], Vec::<(&str, &str)>::new()).unwrap_err();
    assert_eq!(inactive_direct.kind(), ErrorKind::Usage);
    assert!(
        inactive_direct.to_string().contains("serve"),
        "{inactive_direct}"
    );
    assert!(
        inactive_direct.to_string().contains("status"),
        "{inactive_direct}"
    );

    let inactive_remap =
        App::parse_from(["--serve-port=9000", "status"], Vec::<(&str, &str)>::new()).unwrap_err();
    assert_eq!(inactive_remap.kind(), ErrorKind::Usage);

    const CANARY: &str = "INACTIVE_SUB_SECRET_777";
    let inactive_secret = App::parse_from(
        [format!("--serve.secret={CANARY}"), "status".into()],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap_err();
    assert_eq!(inactive_secret.kind(), ErrorKind::Usage);
    assert!(
        !inactive_secret.to_string().contains(CANARY),
        "{inactive_secret}"
    );

    let Outcome::Run(active_pre) =
        App::parse_from(["--serve.port=9000", "serve"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected Run");
    };
    assert_eq!(
        active_pre.value.cmd,
        Some(SubCmd::Serve {
            port: 9000,
            verbose: 0,
            use_tls: false,
            secret: None,
        })
    );

    let Outcome::Run(boxed_ok) =
        App::parse_from(["boxed", "--sp=9191"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected Run");
    };
    assert_eq!(
        boxed_ok.value.cmd,
        Some(SubCmd::Boxed(Box::new(BoxedSub {
            secret_port: 9191,
            internal: "hidden".into(),
        })))
    );
    let boxed_no_cli =
        App::parse_from(["boxed", "--internal=bad"], Vec::<(&str, &str)>::new()).unwrap_err();
    assert_eq!(boxed_no_cli.kind(), ErrorKind::Usage);
    let Outcome::Run(boxed_env) =
        App::parse_from(["boxed"], [("CORRECT_BOXED__INTERNAL", "env-val")]).unwrap()
    else {
        panic!("expected Run");
    };
    assert_eq!(
        boxed_env.value.cmd,
        Some(SubCmd::Boxed(Box::new(BoxedSub {
            secret_port: 8080,
            internal: "hidden".into(),
        })))
    );

    let str_conflict = App::parse_from(
        ["--tag", "false", "--other", "x"],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap_err();
    assert_eq!(str_conflict.kind(), ErrorKind::Validation, "{str_conflict}");

    let Outcome::Run(str_requires) = App::parse_from(
        ["--tag", "false", "--need-tag", "ok"],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap() else {
        panic!("expected Run");
    };
    assert_eq!(str_requires.value.tag.as_deref(), Some("false"));
    assert_eq!(str_requires.value.need_tag.as_deref(), Some("ok"));

    let Outcome::Run(bool_inactive) =
        App::parse_from(["--flag=false", "--other", "x"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected Run");
    };
    assert!(!bool_inactive.value.flag);
    assert_eq!(bool_inactive.value.other.as_deref(), Some("x"));

    #[cfg(all(feature = "toml", feature = "json"))]
    {
        let dir = temp_dir("pr12");
        let cfg_path = dir.join("app.toml");
        fs::write(
            &cfg_path,
            "[routes.web]\ntarget = \"10.0.0.1:80\"\ntls = true\n\n[serve]\nport = 9999\n",
        )
        .unwrap();

        let Outcome::Run(merged) = App::parse_from(
            [
                "-c",
                cfg_path.to_str().unwrap(),
                "--routes.web={ tls = false }",
                "status",
            ],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(merged.value.routes["web"].target, "10.0.0.1:80");
        assert!(!merged.value.routes["web"].tls);
        assert_eq!(merged.value.cmd, Some(SubCmd::Status));

        let Outcome::Run(cli_merged) = App::parse_from(
            [
                "--routes.web.target=10.0.0.2:80",
                "--routes.web={ tls = true }",
            ],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(cli_merged.value.routes["web"].target, "10.0.0.2:80");
        assert!(cli_merged.value.routes["web"].tls);

        let bad_box_cfg = dir.join("boxed.toml");
        fs::write(&bad_box_cfg, "[boxed]\ninternal = \"from-file\"\n").unwrap();
        let boxed_cfg_err = App::parse_from(
            ["-c", bad_box_cfg.to_str().unwrap(), "boxed"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap_err();
        assert_eq!(boxed_cfg_err.kind(), ErrorKind::Operation);

        #[derive(Debug, PartialEq, Clic)]
        #[clic(name = "mycfg", meta(config = "cfg-file"))]
        struct RenamedCfgEnv {
            #[clic(default = 8080)]
            port: u16,
            config: Option<String>,
            #[clic(flatten)]
            verbosity: Verbosity,
        }
        let renamed_cfg = dir.join("renamed.toml");
        fs::write(&renamed_cfg, "port = 7070\nquiet = true\n").unwrap();

        let Outcome::Run(ren) = RenamedCfgEnv::parse_from(
            ["-v"],
            [
                ("MYCFG_CFG_FILE", renamed_cfg.to_str().unwrap()),
                ("MYCFG_CONFIG", "user-env-val"),
            ],
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(ren.value.port, 7070);
        assert_eq!(ren.value.config.as_deref(), Some("user-env-val"));
        assert_eq!(ren.value.verbosity.level(), LogLevel::Info);

        let Outcome::Exit {
            stdout: printed, ..
        } = RenamedCfgEnv::parse_from(
            ["-v", "--print-config"],
            [("MYCFG_CFG_FILE", renamed_cfg.to_str().unwrap())],
        )
        .unwrap()
        else {
            panic!("expected print-config Exit");
        };
        let rt_file = dir.join("rt.toml");
        fs::write(&rt_file, printed).unwrap();
        let Outcome::Run(rt) = RenamedCfgEnv::parse_from(
            ["--cfg-file", rt_file.to_str().unwrap()],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(rt.value.port, 7070);

        let _ = fs::remove_dir_all(&dir);
    }
}

#[test]
fn derive_custom_leaf_parsers_and_std_types() {
    use std::borrow::Cow;
    use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
    use std::str::FromStr;
    use std::sync::Arc;
    use std::time::Duration;

    use clic::ParseOptions;
    use clic::prompt::Prompter;

    #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
    struct CustomId(String);

    impl FromStr for CustomId {
        type Err = String;
        fn from_str(s: &str) -> Result<Self, Self::Err> {
            if s.starts_with("id:") && s.len() > 3 {
                Ok(Self(s.to_owned()))
            } else {
                Err(format!("bad id `{s}`: expected `id:<name>`"))
            }
        }
    }

    fn parse_dur(raw: &str) -> Result<Duration, String> {
        if let Some(secs) = raw.strip_suffix('s') {
            secs.parse::<u64>()
                .map(Duration::from_secs)
                .map_err(|e| format!("bad seconds in `{raw}`: {e}"))
        } else if let Some(mins) = raw.strip_suffix('m') {
            mins.parse::<u64>()
                .map(|m| Duration::from_secs(m * 60))
                .map_err(|e| format!("bad minutes in `{raw}`: {e}"))
        } else {
            Err(format!("expected `<n>s` or `<n>m`, got `{raw}`"))
        }
    }

    fn parse_pattern(raw: &str) -> Result<String, &'static str> {
        if raw.is_empty() {
            Err("pattern must not be empty")
        } else {
            Ok(raw.to_owned())
        }
    }

    fn check_max_dur(d: &Option<Duration>) -> Result<(), &'static str> {
        if d.is_some_and(|v| v > Duration::from_secs(3600)) {
            Err("duration cannot exceed 1h")
        } else {
            Ok(())
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Clic)]
    enum Mode {
        Fast,
        Safe,
    }

    #[derive(Debug, PartialEq, Clic)]
    #[clic(no_config)]
    struct ArcSubScope {
        #[clic(default = "ok")]
        label: Cow<'static, str>,
    }

    #[derive(Debug, PartialEq, Clic)]
    enum Action {
        Run {
            #[clic(parse = parse_dur, default = Duration::from_secs(5))]
            delay: Duration,
        },
        ArcSub(Arc<ArcSubScope>),
    }

    #[derive(Debug, PartialEq, Clic)]
    #[clic(name = "pr21")]
    struct App {
        #[clic(parse = parse_dur, default = Duration::from_secs(30))]
        timeout: Duration,
        #[clic(parse = parse_dur, validate = check_max_dur, conflicts_with = "other")]
        opt_timeout: Option<Duration>,
        other: Option<String>,
        #[clic(from_str)]
        secret_id: Option<Secret<CustomId>>,
        #[clic(parse = parse_dur)]
        boxed: Option<Box<Duration>>,
        #[clic(parse = parse_dur)]
        arced: Option<Arc<Duration>>,
        #[clic(parse = parse_dur, default)]
        windows: Vec<Duration>,
        #[clic(from_str, default)]
        id_set: BTreeSet<CustomId>,
        #[clic(from_str, default)]
        id_hash: HashSet<CustomId>,
        #[clic(parse = parse_dur, default = [Duration::from_secs(1), Duration::from_secs(2)])]
        pair: [Duration; 2],
        #[clic(parse = parse_dur, default)]
        port_timeouts: BTreeMap<u16, Duration>,
        #[clic(from_str, default)]
        mode_ids: HashMap<Mode, CustomId>,
        #[clic(default)]
        mode_weights: BTreeMap<Mode, u16>,
        #[clic(parse = parse_pattern, default = String::from(".*"))]
        pattern: String,
        #[clic(default = Cow::Borrowed("default-cow"), non_empty)]
        tag: Cow<'static, str>,
        #[clic(subcommand)]
        action: Option<Action>,
    }

    let Outcome::Run(parsed) = App::parse_from(
        [
            "--timeout=2m",
            "--opt-timeout=45s",
            "--boxed=10s",
            "--arced=20s",
            "--windows=5s",
            "--windows=15s",
            "--id-set=id:b",
            "--id-set=id:a",
            "--id-set=id:b",
            "--id-hash=id:x",
            "--pair=3s",
            "--pair=4s",
            "--port-timeouts.80=1s",
            "--port-timeouts.443=2s",
            "--mode-ids.fast=id:f1",
            "--mode-weights.safe=10",
            "--pattern=[a-z]+",
            "--tag=hello",
            "run",
            "--delay=9s",
        ],
        [("PR21_SECRET_ID", "id:top-secret")],
    )
    .unwrap() else {
        panic!("expected Run");
    };
    let v = parsed.value;
    assert_eq!(v.timeout, Duration::from_secs(120));
    assert_eq!(v.opt_timeout, Some(Duration::from_secs(45)));
    assert_eq!(
        v.secret_id.as_ref().map(|s| s.expose()),
        Some(&CustomId("id:top-secret".into()))
    );
    assert_eq!(v.boxed, Some(Box::new(Duration::from_secs(10))));
    assert_eq!(v.arced, Some(Arc::new(Duration::from_secs(20))));
    assert_eq!(
        v.windows,
        vec![Duration::from_secs(5), Duration::from_secs(15)]
    );
    assert_eq!(
        v.id_set,
        BTreeSet::from([CustomId("id:a".into()), CustomId("id:b".into())])
    );
    assert_eq!(v.id_hash, HashSet::from([CustomId("id:x".into())]));
    assert_eq!(v.pair, [Duration::from_secs(3), Duration::from_secs(4)]);
    assert_eq!(v.port_timeouts[&80], Duration::from_secs(1));
    assert_eq!(v.port_timeouts[&443], Duration::from_secs(2));
    assert_eq!(v.mode_ids[&Mode::Fast], CustomId("id:f1".into()));
    assert_eq!(v.mode_weights[&Mode::Safe], 10);
    assert_eq!(v.pattern, "[a-z]+");
    assert_eq!(v.tag, "hello");
    assert_eq!(
        v.action,
        Some(Action::Run {
            delay: Duration::from_secs(9)
        })
    );
    assert!(v.validate().is_ok());

    let Outcome::Exit { stdout: help, .. } =
        App::parse_from(["--help"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected help exit");
    };
    assert!(help.contains("--timeout <duration>"), "{help}");

    let sec_err = App::parse_from(
        Vec::<&str>::new(),
        [("PR21_SECRET_ID", "CANARY_BAD_SECRET")],
    )
    .unwrap_err();
    assert_eq!(sec_err.kind(), ErrorKind::Deserialize);
    assert!(
        !sec_err.to_string().contains("CANARY_BAD_SECRET"),
        "{sec_err}"
    );

    let enum_key_err =
        App::parse_from(["--mode-weights.fas=1"], Vec::<(&str, &str)>::new()).unwrap_err();
    assert_eq!(enum_key_err.kind(), ErrorKind::Deserialize);
    assert!(
        enum_key_err.to_string().contains("did you mean `fast`"),
        "{enum_key_err}"
    );

    let conflict_err = App::parse_from(
        ["--opt-timeout=10s", "--other=x"],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap_err();
    assert_eq!(conflict_err.kind(), ErrorKind::Validation);

    let mut bad_direct = App::parse_from(Vec::<&str>::new(), Vec::<(&str, &str)>::new())
        .map(|o| match o {
            Outcome::Run(p) => p.value,
            Outcome::Exit { .. } => unreachable!(),
            _ => unreachable!(),
        })
        .unwrap();
    bad_direct.opt_timeout = Some(Duration::from_secs(7200));
    bad_direct.other = Some("x".into());
    let direct_err = bad_direct.validate().unwrap_err();
    assert!(direct_err.to_string().contains("exceed 1h"), "{direct_err}");
    assert!(
        direct_err.to_string().contains("cannot be used together"),
        "{direct_err}"
    );

    let Outcome::Run(arc_sub) =
        App::parse_from(["arc-sub", "--label=arc-ok"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected Run");
    };
    assert_eq!(
        arc_sub.value.action,
        Some(Action::ArcSub(Arc::new(ArcSubScope {
            label: Cow::Owned("arc-ok".into())
        })))
    );

    #[derive(Debug, PartialEq, Clic)]
    #[clic(name = "pr21prompt", interactive)]
    struct PromptCustom {
        #[clic(parse = parse_dur)]
        timeout: Duration,
    }
    struct MockP(std::collections::VecDeque<&'static str>);
    impl Prompter for MockP {
        fn is_interactive(&self) -> bool {
            true
        }
        fn prompt_line(&mut self, _prompt: &str) -> std::io::Result<Option<String>> {
            Ok(self.0.pop_front().map(str::to_owned))
        }
    }
    let Outcome::Run(prompted) = PromptCustom::parse_with(
        Vec::<&str>::new(),
        Vec::<(&str, &str)>::new(),
        ParseOptions::new().with_prompter(MockP(["bad", "15s"].into())),
    )
    .unwrap() else {
        panic!("expected Run");
    };
    assert_eq!(prompted.value.timeout, Duration::from_secs(15));
}

#[cfg(feature = "toml")]
#[test]
fn derive_newtypes_tuple_variants_container_validation_and_deprecations() {
    use clic::{ParseOptions, WarningKind};
    use std::collections::BTreeMap;

    fn check_even_port(p: &Port) -> Result<(), &'static str> {
        if !p.0.is_multiple_of(2) {
            Err("port must be even")
        } else {
            Ok(())
        }
    }

    fn parse_upper_tag(raw: &str) -> Result<String, &'static str> {
        if raw.is_empty() {
            Err("tag cannot be empty")
        } else {
            Ok(raw.to_ascii_uppercase())
        }
    }

    #[derive(Debug, PartialEq, Clic)]
    #[clic(validate = check_even_port)]
    struct Port(#[clic(min = 1, max = 65535)] u16);

    #[derive(Debug, PartialEq, Clic)]
    struct UpperTag(#[clic(parse = parse_upper_tag)] String);

    #[derive(Debug, PartialEq, Clic)]
    struct SecretPin(Secret<u16>);

    #[derive(Debug, PartialEq, Clic)]
    struct InnerScope {
        #[clic(default = "inner-ok")]
        label: String,
    }

    #[derive(Debug, PartialEq, Clic)]
    struct WrappedScope(InnerScope);

    fn check_range(r: &Range) -> Result<(), &'static str> {
        if r.lo > r.hi {
            Err("lo must be <= hi")
        } else {
            Ok(())
        }
    }

    #[derive(Debug, PartialEq, Clic)]
    #[clic(validate = check_range)]
    struct Range {
        #[clic(default = 1)]
        lo: u16,
        #[clic(default = 10)]
        hi: u16,
    }

    fn check_flat_bounds(b: &FlatBounds) -> Result<(), &'static str> {
        if b.min_workers > b.max_workers {
            Err("min_workers must be <= max_workers")
        } else {
            Ok(())
        }
    }

    #[derive(Debug, PartialEq, Clic)]
    #[clic(validate = check_flat_bounds)]
    struct FlatBounds {
        #[clic(default = 1)]
        min_workers: u16,
        #[clic(default = 4)]
        max_workers: u16,
    }

    fn check_schedule_enum(s: &Schedule) -> Result<(), &'static str> {
        if let Schedule::Every(0, _) = s {
            Err("interval count must be positive")
        } else {
            Ok(())
        }
    }

    fn check_every_unit(s: &Schedule) -> Result<(), &'static str> {
        if let Schedule::Every(_, unit) = s
            && !matches!(unit.as_str(), "s" | "m" | "h")
        {
            return Err("interval unit must be s, m, or h");
        }
        Ok(())
    }

    #[derive(Debug, PartialEq, Clic)]
    #[clic(validate = check_schedule_enum)]
    enum Schedule {
        Never,
        #[clic(validate = check_every_unit)]
        Every(u64, String),
        Window(u16, u16, bool),
        #[clic(deprecated = "use `every` instead")]
        Legacy(u32, String),
    }

    fn check_cmd_enum(c: &Cmd) -> Result<(), &'static str> {
        if let Cmd::Span { start, end } = c
            && *start == 0
            && *end == 0
        {
            return Err("span cannot be 0..0");
        }
        Ok(())
    }

    fn check_range_cmd(c: &Cmd) -> Result<(), &'static str> {
        if let Cmd::Span { start, end } = c
            && start > end
        {
            return Err("start must be <= end");
        }
        Ok(())
    }

    #[derive(Debug, PartialEq, Clic)]
    #[clic(validate = check_cmd_enum)]
    enum Cmd {
        #[clic(deprecated = "use `span` instead")]
        OldServe,
        #[clic(validate = check_range_cmd)]
        Span {
            #[clic(default = 1)]
            start: u16,
            #[clic(default = 5)]
            end: u16,
        },
        Wrapped(WrappedScope),
    }

    fn check_app_one(a: &App) -> Result<(), &'static str> {
        if a.port.0 == 65000 && a.tls {
            Err("port 65000 cannot use tls")
        } else {
            Ok(())
        }
    }

    fn check_app_two(a: &App) -> Result<(), &'static str> {
        if a.port.0 == 65000 && a.range.hi > 100 {
            Err("port 65000 requires range.hi <= 100")
        } else {
            Ok(())
        }
    }

    #[derive(Debug, PartialEq, Clic)]
    #[clic(
        name = "pr22",
        validate = check_app_one,
        validate = check_app_two,
        remap("port" => "legacy-port", short = 'L', hidden, deprecated = "use --port"),
        remap("tls" => "old-tls", deprecated = "use --tls"),
    )]
    struct App {
        #[clic(min = 1024, default = Port(8080))]
        port: Port,
        #[clic(default = false)]
        tls: bool,
        tag: Option<UpperTag>,
        pin: Option<SecretPin>,
        #[clic(default)]
        ports: Vec<Port>,
        #[clic(default)]
        named_ports: BTreeMap<String, Port>,
        range: Range,
        #[clic(flatten)]
        bounds: FlatBounds,
        inner_scope: WrappedScope,
        #[clic(default = Schedule::Every(30, "s".into()))]
        schedule: Schedule,
        #[clic(deprecated = "use `port` instead")]
        old_host: Option<String>,
        #[clic(deprecated)]
        old_secret: Option<Secret<String>>,
        #[clic(subcommand)]
        cmd: Option<Cmd>,
    }

    let Outcome::Run(base) =
        App::parse_from(Vec::<&str>::new(), Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected Run");
    };
    assert_eq!(base.value.port, Port(8080));
    assert_eq!(base.value.schedule, Schedule::Every(30, "s".into()));
    assert_eq!(base.value.inner_scope.0.label, "inner-ok");
    assert!(base.warnings.is_empty(), "{:?}", base.warnings);

    let Outcome::Run(parsed) = App::parse_from(
        [
            "--port=8444",
            "--tag=alpha",
            "--ports=2000",
            "--ports=2002",
            "--named-ports.web=4000",
            "--schedule={ window = [8, 17, true] }",
            "wrapped",
            "--label=sub-ok",
        ],
        [("PR22_PIN", "1234")],
    )
    .unwrap() else {
        panic!("expected Run");
    };
    assert_eq!(parsed.value.port, Port(8444));
    assert_eq!(parsed.value.tag, Some(UpperTag("ALPHA".into())));
    assert_eq!(*parsed.value.pin.as_ref().unwrap().0.expose(), 1234);
    assert_eq!(parsed.value.ports, [Port(2000), Port(2002)]);
    assert_eq!(parsed.value.named_ports["web"], Port(4000));
    assert_eq!(parsed.value.schedule, Schedule::Window(8, 17, true));
    assert_eq!(
        parsed.value.cmd,
        Some(Cmd::Wrapped(WrappedScope(InnerScope {
            label: "sub-ok".into()
        })))
    );
    assert!(parsed.warnings.is_empty(), "{:?}", parsed.warnings);

    let sec_cli_err = App::parse_from(["--pin=1234"], Vec::<(&str, &str)>::new()).unwrap_err();
    assert_eq!(sec_cli_err.kind(), ErrorKind::Operation);

    let multi_err = App::parse_from(
        [
            "--port=801",
            "--range.lo=20",
            "--range.hi=5",
            "--min-workers=8",
            "--max-workers=2",
            "--schedule={ every = [\"bad\", 42] }",
        ],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap_err();
    let multi_msg = multi_err.to_string();
    assert!(multi_msg.contains("port must be even"), "{multi_msg}");
    assert!(multi_msg.contains("lo must be <= hi"), "{multi_msg}");
    assert!(
        multi_msg.contains("min_workers must be <= max_workers"),
        "{multi_msg}"
    );
    assert!(multi_msg.contains("`schedule.every.0`"), "{multi_msg}");
    assert!(multi_msg.contains("`schedule.every.1`"), "{multi_msg}");

    let outer_min_err = App::parse_from(["--port=800"], Vec::<(&str, &str)>::new()).unwrap_err();
    assert_eq!(outer_min_err.kind(), ErrorKind::Validation);
    assert!(
        outer_min_err.to_string().contains("at least 1024"),
        "{outer_min_err}"
    );

    let two_root_err = App::parse_from(
        ["--port=65000", "--tls", "--range.hi=200"],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap_err();
    let two_msg = two_root_err.to_string();
    assert!(two_msg.contains("cannot use tls"), "{two_msg}");
    assert!(two_msg.contains("range.hi <= 100"), "{two_msg}");

    let enum_err = App::parse_from(
        ["--schedule={ every = [0, \"bad\"] }"],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap_err();
    assert_eq!(enum_err.kind(), ErrorKind::Validation);
    assert!(
        enum_err.to_string().contains("interval unit must be"),
        "{enum_err}"
    );

    let sub_var_err = App::parse_from(
        ["span", "--start=10", "--end=2"],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap_err();
    assert_eq!(sub_var_err.kind(), ErrorKind::Validation);
    assert!(
        sub_var_err.to_string().contains("start must be <= end"),
        "{sub_var_err}"
    );

    let sub_enum_err =
        App::parse_from(["span", "--start=0", "--end=0"], Vec::<(&str, &str)>::new()).unwrap_err();
    assert_eq!(sub_enum_err.kind(), ErrorKind::Validation);
    assert!(
        sub_enum_err.to_string().contains("cannot be 0..0"),
        "{sub_enum_err}"
    );

    let direct_bad = App {
        port: Port(65000),
        tls: true,
        tag: None,
        pin: None,
        ports: vec![Port(0), Port(3)],
        named_ports: BTreeMap::new(),
        range: Range { lo: 300, hi: 200 },
        bounds: FlatBounds {
            min_workers: 5,
            max_workers: 1,
        },
        inner_scope: WrappedScope(InnerScope { label: "ok".into() }),
        schedule: Schedule::Every(0, "days".into()),
        old_host: None,
        old_secret: None,
        cmd: Some(Cmd::Span { start: 9, end: 3 }),
    };
    let direct_err = direct_bad.validate().unwrap_err();
    let dmsg = direct_err.to_string();
    assert!(dmsg.contains("cannot use tls"), "{dmsg}");
    assert!(dmsg.contains("range.hi <= 100"), "{dmsg}");
    assert!(dmsg.contains("at least 1"), "{dmsg}");
    assert!(dmsg.contains("port must be even"), "{dmsg}");
    assert!(dmsg.contains("lo must be <= hi"), "{dmsg}");
    assert!(
        dmsg.contains("min_workers must be <= max_workers"),
        "{dmsg}"
    );
    assert!(dmsg.contains("interval unit must be"), "{dmsg}");
    assert!(dmsg.contains("interval count must be positive"), "{dmsg}");
    assert!(dmsg.contains("start must be <= end"), "{dmsg}");

    let dir = temp_dir("pr22_deprecations");
    let cfg = dir.join("app.toml");
    fs::write(
        &cfg,
        "old_host = \"legacy.local\"\nold_secret = \"TOP_SECRET_CANARY_42\"\n[schedule]\nlegacy = [5, \"m\"]\n",
    )
    .unwrap();
    let Outcome::Run(dep_run) = App::parse_with(
        [
            "-c",
            cfg.to_str().unwrap(),
            "--legacy-port=4040",
            "--no-old-tls",
            "old-serve",
        ],
        Vec::<(&str, &str)>::new(),
        ParseOptions::new().with_cwd(&dir),
    )
    .unwrap() else {
        panic!("expected Run");
    };
    assert_eq!(dep_run.value.port, Port(4040));
    assert!(!dep_run.value.tls);
    assert_eq!(dep_run.value.schedule, Schedule::Legacy(5, "m".into()));
    assert_eq!(dep_run.value.cmd, Some(Cmd::OldServe));

    assert!(
        dep_run
            .warnings
            .iter()
            .all(|w| w.kind() == WarningKind::Deprecated),
        "{:?}",
        dep_run.warnings
    );

    let w_remap = dep_run
        .warnings
        .iter()
        .find(|w| w.message().contains("`--legacy-port`"))
        .expect("missing hidden deprecated remap warning");
    assert_eq!(w_remap.origin(), Some("`--legacy-port`"));
    assert_eq!(w_remap.path(), ["port"]);
    assert!(w_remap.message().contains("use --port"));

    let w_neg = dep_run
        .warnings
        .iter()
        .find(|w| w.message().contains("`--no-old-tls`"))
        .expect("missing negated deprecated remap warning");
    assert_eq!(w_neg.path(), ["tls"]);

    let w_field = dep_run
        .warnings
        .iter()
        .find(|w| w.path() == ["old_host"])
        .expect("missing deprecated field warning");
    assert!(
        w_field.line().is_some_and(|l| l.contains("old_host =")),
        "expected source line snippet: {w_field:?}"
    );
    assert!(w_field.message().contains("use `port` instead"));

    let w_secret = dep_run
        .warnings
        .iter()
        .find(|w| w.path() == ["old_secret"])
        .expect("missing deprecated secret field warning");
    assert!(
        w_secret.line().is_none(),
        "secret deprecation warning must not attach raw line snippet: {w_secret:?}"
    );
    assert!(
        w_secret.origin().is_some_and(|o| o.contains("app.toml:2")),
        "expected file:line origin for secret deprecation: {w_secret:?}"
    );
    assert!(
        !w_secret.to_string().contains("TOP_SECRET_CANARY_42"),
        "secret value leaked in deprecation warning: {w_secret}"
    );

    let w_variant = dep_run
        .warnings
        .iter()
        .find(|w| w.message().contains("variant `legacy`"))
        .expect("missing deprecated variant warning");
    assert_eq!(w_variant.path(), ["schedule"]);
    assert!(w_variant.message().contains("use `every` instead"));

    let w_sub = dep_run
        .warnings
        .iter()
        .find(|w| w.message().contains("subcommand `old-serve`"))
        .expect("missing deprecated subcommand warning");
    assert_eq!(w_sub.path(), ["old_serve"]);
    assert!(w_sub.message().contains("use `span` instead"));

    let Outcome::Run(short_run) =
        App::parse_from(["-L", "4042"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected Run");
    };
    assert_eq!(short_run.value.port, Port(4042));
    assert!(
        short_run
            .warnings
            .iter()
            .any(|w| w.kind() == WarningKind::Deprecated && w.origin() == Some("`-L`")),
        "{:?}",
        short_run.warnings
    );

    let typo_err = App::parse_from(["--legacy-por"], Vec::<(&str, &str)>::new()).unwrap_err();
    assert!(
        !typo_err.to_string().contains("legacy-port"),
        "hidden remap leaked into typo suggestion: {typo_err}"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn derive_subcommand_aliases_default_external_trailing_last_missing_val_map_and_delimiter() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    #[derive(Debug, PartialEq, Clic)]
    enum Cmd {
        /// Run HTTP server
        #[clic(default, alias = "s", alias = "srv", hidden_alias = "legacy-run")]
        Serve {
            #[clic(short = 'p', default = 8080)]
            port: u16,
            #[clic(positional)]
            bind: Option<String>,
        },
        /// Show status
        #[clic(alias = "st")]
        Status,
        #[clic(external)]
        External(Vec<OsString>),
    }

    #[derive(Debug, PartialEq, Clic)]
    #[clic(
        name = "pr31",
        remap("color_mode" => "colour", short = 'K'),
    )]
    struct App {
        /// Color mode with optional value
        #[clic(short = 'C', default_missing_value = "always")]
        color_mode: Option<String>,
        /// Repeated HTTP headers
        #[clic(short = 'H', long = "header", default)]
        headers: BTreeMap<String, String>,
        /// Repeated numeric port-name map
        #[clic(short = 'P', default)]
        ports: BTreeMap<u16, String>,
        /// Secret map values
        #[clic(short = 'S', allow_cli, default)]
        secrets: BTreeMap<String, Secret<String>>,
        /// Delimited list shared across CLI and env
        #[clic(delimiter = ',', default)]
        tags: Vec<String>,
        #[clic(subcommand)]
        cmd: Cmd,
    }

    let Outcome::Run(def_run) = App::parse_from(
        Vec::<&str>::new(),
        [
            ("PR31_SERVE__PORT", "7070"),
            ("PR31_TAGS", "alpha,beta,gamma"),
        ],
    )
    .unwrap() else {
        panic!("expected Run");
    };
    assert_eq!(
        def_run.value.cmd,
        Cmd::Serve {
            port: 7070,
            bind: None
        }
    );
    assert_eq!(def_run.value.tags, ["alpha", "beta", "gamma"]);

    let Outcome::Run(def_flag) =
        App::parse_from(["--port", "9091"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected Run");
    };
    assert_eq!(
        def_flag.value.cmd,
        Cmd::Serve {
            port: 9091,
            bind: None
        }
    );
    let Outcome::Run(def_short) = App::parse_from(["-p9092"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected Run");
    };
    assert_eq!(
        def_short.value.cmd,
        Cmd::Serve {
            port: 9092,
            bind: None
        }
    );

    for alias in ["s", "srv", "legacy-run"] {
        let Outcome::Run(r) =
            App::parse_from([alias, "-p", "8111"], Vec::<(&str, &str)>::new()).unwrap()
        else {
            panic!("expected Run for alias {alias}");
        };
        assert_eq!(
            r.value.cmd,
            Cmd::Serve {
                port: 8111,
                bind: None
            }
        );
    }
    let Outcome::Run(st_run) = App::parse_from(["st"], Vec::<(&str, &str)>::new()).unwrap() else {
        panic!("expected Run for `st`");
    };
    assert_eq!(st_run.value.cmd, Cmd::Status);

    let Outcome::Exit { stdout: help, .. } =
        App::parse_from(["--help"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected help Exit");
    };
    assert!(help.contains("[COMMAND]"), "{help}");
    assert!(help.contains("[default; aliases: s, srv]"), "{help}");
    assert!(!help.contains("legacy-run"), "{help}");
    assert!(!help.contains("external"), "{help}");
    assert!(help.contains("--color-mode[=<string>]"), "{help}");
    assert!(help.contains("--colour[=<string>]"), "{help}");

    #[cfg(feature = "completions")]
    for shell in ["bash", "zsh", "fish"] {
        let Outcome::Exit { stdout: comp, .. } =
            App::parse_from(["--completions", shell], Vec::<(&str, &str)>::new()).unwrap()
        else {
            panic!("expected completions Exit");
        };
        assert!(
            comp.contains("srv"),
            "missing visible alias in {shell}:\n{comp}"
        );
        assert!(
            !comp.contains("legacy-run"),
            "hidden alias leaked into {shell}:\n{comp}"
        );
        assert!(
            !comp.contains("external"),
            "external leaked into {shell}:\n{comp}"
        );
    }

    let Outcome::Run(bare_opt) =
        App::parse_from(["--color-mode", "status"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected Run");
    };
    assert_eq!(bare_opt.value.color_mode.as_deref(), Some("always"));
    assert_eq!(bare_opt.value.cmd, Cmd::Status);

    let Outcome::Run(short_opt) =
        App::parse_from(["-C", "status"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected Run");
    };
    assert_eq!(short_opt.value.color_mode.as_deref(), Some("always"));
    assert_eq!(short_opt.value.cmd, Cmd::Status);

    let Outcome::Run(remap_opt) =
        App::parse_from(["--colour", "status"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected Run");
    };
    assert_eq!(remap_opt.value.color_mode.as_deref(), Some("always"));
    assert_eq!(remap_opt.value.cmd, Cmd::Status);

    let Outcome::Run(eq_opt) =
        App::parse_from(["--color-mode=never", "status"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected Run");
    };
    assert_eq!(eq_opt.value.color_mode.as_deref(), Some("never"));

    let Outcome::Run(attached_opt) =
        App::parse_from(["-Cauto", "status"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected Run");
    };
    assert_eq!(attached_opt.value.color_mode.as_deref(), Some("auto"));

    let Outcome::Run(map_run) = App::parse_from(
        [
            "-H",
            "Accept=application/json",
            "--header=X-Trace=1=2",
            "-H",
            "Accept=text/plain",
            "-P",
            "80=http",
            "-P",
            "443=https",
            "-S",
            "api=MAP_SECRET_CANARY",
            "--tags",
            "a,b",
            "--tags",
            "c",
            "status",
        ],
        [("PR31_HEADERS__FROM_ENV", "kept")],
    )
    .unwrap() else {
        panic!("expected Run");
    };
    assert_eq!(map_run.value.headers["Accept"], "text/plain");
    assert_eq!(map_run.value.headers["X-Trace"], "1=2");
    assert_eq!(map_run.value.headers["from_env"], "kept");
    assert_eq!(map_run.value.ports[&80], "http");
    assert_eq!(map_run.value.ports[&443], "https");
    assert_eq!(map_run.value.secrets["api"].expose(), "MAP_SECRET_CANARY");
    assert_eq!(map_run.value.tags, ["a", "b", "c"]);

    // Malformed `-H` without `=` or with empty key fails with usage error.
    let bad_map =
        App::parse_from(["-H", "no_equals", "status"], Vec::<(&str, &str)>::new()).unwrap_err();
    assert_eq!(bad_map.kind(), ErrorKind::Usage);
    let bad_key =
        App::parse_from(["-H", "=val", "status"], Vec::<(&str, &str)>::new()).unwrap_err();
    assert_eq!(bad_key.kind(), ErrorKind::Usage);

    // Delimiter with empty string sets empty list; explicit inline TOML list preserves commas.
    let Outcome::Run(empty_tags) =
        App::parse_from(["--tags=", "status"], [("PR31_TAGS", "x,y")]).unwrap()
    else {
        panic!("expected Run");
    };
    assert!(empty_tags.value.tags.is_empty());

    #[cfg(feature = "toml")]
    {
        let Outcome::Run(inline_tags) =
            App::parse_from(["status"], [("PR31_TAGS", r#"["a,b", "c"]"#)]).unwrap()
        else {
            panic!("expected Run");
        };
        assert_eq!(inline_tags.value.tags, ["a,b", "c"]);
    }

    #[derive(Debug, PartialEq, Clic)]
    enum ExtCmd {
        #[clic(default)]
        Known {
            #[clic(default = 80)]
            port: u16,
        },
        #[clic(external)]
        External(Vec<OsString>),
    }

    #[derive(Debug, PartialEq, Clic)]
    #[clic(name = "extapp")]
    struct ExtApp {
        #[clic(short = 'v', count)]
        verbose: u8,
        #[clic(subcommand)]
        cmd: ExtCmd,
    }

    let raw_non_utf8 = OsString::from_vec(b"raw-\xff-arg".to_vec());
    let ext_args = vec![
        OsString::from("-v"),
        OsString::from("custom-plugin"),
        OsString::from("--help"),
        OsString::from("--"),
        OsString::from("-x"),
        raw_non_utf8.clone(),
    ];
    let Outcome::Run(ext_run) = ExtApp::parse_from(ext_args, Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected External Run, not root --help");
    };
    assert_eq!(ext_run.value.verbose, 1);
    assert_eq!(
        ext_run.value.cmd,
        ExtCmd::External(vec![
            OsString::from("custom-plugin"),
            OsString::from("--help"),
            OsString::from("--"),
            OsString::from("-x"),
            raw_non_utf8,
        ])
    );

    let Outcome::Run(ext_def) =
        ExtApp::parse_from(Vec::<&str>::new(), Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected default Known Run");
    };
    assert_eq!(ext_def.value.cmd, ExtCmd::Known { port: 80 });

    #[derive(Debug, PartialEq, Clic)]
    #[clic(name = "runner")]
    struct TrailingApp {
        #[clic(short = 'q')]
        quiet: bool,
        #[clic(positional, trailing, default)]
        command: Vec<OsString>,
    }

    let raw_trail = OsString::from_vec(b"bytes-\xfe".to_vec());
    let trail_args = vec![
        OsString::from("-q"),
        OsString::from("echo"),
        OsString::from("--help"),
        OsString::from("-q"),
        OsString::from("--"),
        OsString::from("{not=toml}"),
        raw_trail.clone(),
    ];
    let Outcome::Run(trail_run) =
        TrailingApp::parse_from(trail_args, Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected TrailingApp Run");
    };
    assert!(trail_run.value.quiet);
    assert_eq!(
        trail_run.value.command,
        vec![
            OsString::from("echo"),
            OsString::from("--help"),
            OsString::from("-q"),
            OsString::from("--"),
            OsString::from("{not=toml}"),
            raw_trail,
        ]
    );

    #[derive(Debug, PartialEq, Clic)]
    #[clic(name = "testrunner")]
    struct LastApp {
        #[clic(short = 'v')]
        verbose: bool,
        #[clic(positional, default)]
        files: Vec<String>,
        #[clic(positional, last, default)]
        extra: Vec<String>,
    }

    let Outcome::Run(last_run) = LastApp::parse_from(
        ["-v", "a.rs", "b.rs", "--", "--nocapture", "-v"],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap() else {
        panic!("expected LastApp Run");
    };
    assert!(last_run.value.verbose);
    assert_eq!(last_run.value.files, ["a.rs", "b.rs"]);
    assert_eq!(last_run.value.extra, ["--nocapture", "-v"]);

    let Outcome::Run(no_dash) = LastApp::parse_from(["a.rs"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected LastApp Run without --");
    };
    assert_eq!(no_dash.value.files, ["a.rs"]);
    assert!(no_dash.value.extra.is_empty());

    let Outcome::Exit { stdout: lhelp, .. } =
        LastApp::parse_from(["--help"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected LastApp help");
    };
    assert!(lhelp.contains("[FILES]... [-- [EXTRA]...]"), "{lhelp}");
}

#[test]
fn derive_config_layers_stdin_discovery_and_env_fallbacks() {
    #[derive(Debug, PartialEq, Clic)]
    #[clic(
        name = "pr32",
        discover(system, walk_up, local, stop_at = [".git"]),
        config_name = [".pr32rc", "pr32"]
    )]
    struct App {
        #[clic(default = "def-host")]
        host: String,
        #[clic(default = 8080)]
        port: u16,
        #[clic(default = "def-layer")]
        layer: String,
        #[clic(default)]
        data_dir: Option<clic::Path>,
        #[clic(env = ["PRIMARY_TOK", "LEGACY_TOK", "PR32_OLD_TOK"], default = "none")]
        token: String,
        #[clic(default)]
        tags: Vec<String>,
    }

    let Outcome::Run(env_first) = App::parse_from(
        Vec::<&str>::new(),
        [
            ("PRIMARY_TOK", "p1"),
            ("LEGACY_TOK", "p2"),
            ("PR32_OLD_TOK", "p3"),
        ],
    )
    .unwrap() else {
        panic!("expected Run");
    };
    assert_eq!(env_first.value.token, "p1");
    assert!(env_first.warnings.is_empty(), "{:?}", env_first.warnings);

    let Outcome::Run(env_second) = App::parse_from(
        Vec::<&str>::new(),
        [("LEGACY_TOK", "p2"), ("PR32_OLD_TOK", "p3")],
    )
    .unwrap() else {
        panic!("expected Run");
    };
    assert_eq!(env_second.value.token, "p2");
    assert!(env_second.warnings.is_empty(), "{:?}", env_second.warnings);

    let Outcome::Run(env_third) =
        App::parse_from(Vec::<&str>::new(), [("PR32_OLD_TOK", "p3")]).unwrap()
    else {
        panic!("expected Run");
    };
    assert_eq!(env_third.value.token, "p3");
    assert!(env_third.warnings.is_empty(), "{:?}", env_third.warnings);

    let Outcome::Exit { stdout: help, .. } =
        App::parse_from(["--help"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected help");
    };
    assert!(
        help.contains("env: PRIMARY_TOK, LEGACY_TOK, PR32_OLD_TOK"),
        "{help}"
    );

    #[cfg(all(feature = "yaml", not(feature = "toml"), not(feature = "json")))]
    {
        let Outcome::Run(yaml_env) =
            App::parse_from(Vec::<&str>::new(), [("PR32_TAGS", "[\"a,b\", c]")]).unwrap()
        else {
            panic!("expected Run");
        };
        assert_eq!(yaml_env.value.tags, ["a,b", "c"]);
    }

    #[cfg(all(feature = "toml", feature = "json"))]
    {
        use clic::{ConfigLayer, ParseOptions};

        let dir = temp_dir("pr32_layers");
        let sys = dir.join("etc");
        let xdg_hi = dir.join("xdg_hi");
        let xdg_lo = dir.join("xdg_lo");
        let outer = dir.join("outer");
        let repo = outer.join("repo");
        let sub = repo.join("sub");
        let base_assets = dir.join("assets");
        fs::create_dir_all(&sub).unwrap();
        fs::create_dir_all(repo.join(".git")).unwrap();
        fs::create_dir_all(sys.join("pr32")).unwrap();
        fs::create_dir_all(xdg_lo.join("pr32")).unwrap();
        fs::create_dir_all(xdg_hi.join("pr32")).unwrap();
        fs::create_dir_all(&base_assets).unwrap();

        fs::write(outer.join(".pr32rc.toml"), "host = 'outer-ignored'\n").unwrap();
        fs::write(sys.join("pr32/config.toml"), "layer = 'etc'\n").unwrap();
        fs::write(xdg_lo.join("pr32/config.toml"), "layer = 'xdg_lo'\n").unwrap();
        fs::write(xdg_hi.join("pr32/config.json"), "{\"layer\": \"xdg_hi\"}").unwrap();
        fs::write(
            repo.join(".pr32rc.toml"),
            "host = 'repo-host'\nport = 7001\n",
        )
        .unwrap();

        let opts = ParseOptions::new()
            .with_cwd(&sub)
            .with_system_config_dir(&sys)
            .with_config_layer(
                ConfigLayer::str("toml", "host = 'base-host'\ndata_dir = 'sub/data'\n")
                    .before_discovered()
                    .with_name("builtin-preset")
                    .with_base_dir(&base_assets),
            )
            .with_optional_config_file(sub.join("does-not-exist.toml"))
            .with_config_str("json", "{\"port\": 7002}");

        let xdg_val = format!("{}:{}", xdg_hi.display(), xdg_lo.display());
        let Outcome::Run(r) = App::parse_with(
            Vec::<&str>::new(),
            [("XDG_CONFIG_DIRS", xdg_val.as_str())],
            opts,
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(r.value.host, "repo-host"); // discovered repo overrode base preset; outer ignored
        assert_eq!(r.value.port, 7002); // overlay overrode discovered repo
        assert_eq!(r.value.layer, "xdg_hi"); // xdg_hi overrode xdg_lo and etc
        assert_eq!(
            r.value.data_dir.as_deref(),
            Some(base_assets.join("sub/data").as_path())
        );

        let bad_opt = sub.join("broken.toml");
        fs::write(&bad_opt, "port = [unclosed").unwrap();
        let bad_err = App::parse_with(
            Vec::<&str>::new(),
            Vec::<(&str, &str)>::new(),
            ParseOptions::new()
                .with_cwd(&sub)
                .with_optional_config_file(&bad_opt),
        )
        .unwrap_err();
        assert_eq!(bad_err.kind(), ErrorKind::Syntax);

        let extless = sub.join(".customrc");
        fs::write(&extless, "{\"host\": \"extless-json\", \"port\": 7010}").unwrap();

        let Outcome::Run(r_hint) = App::parse_with(
            ["-c", &format!("json:{}", extless.display()), "-c", "toml:-"],
            Vec::<(&str, &str)>::new(),
            ParseOptions::new()
                .with_cwd(&sub)
                .with_stdin("port = 7020\ndata_dir = 'from-stdin'\n"),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(r_hint.value.host, "extless-json");
        assert_eq!(r_hint.value.port, 7020);
        assert_eq!(
            r_hint.value.data_dir.as_deref(),
            Some(sub.join("from-stdin").as_path())
        );

        let Outcome::Run(r_def) = App::parse_with(
            ["-c", extless.to_str().unwrap(), "-c", "-"],
            Vec::<(&str, &str)>::new(),
            ParseOptions::new()
                .with_cwd(&sub)
                .with_default_format("json")
                .with_stdin("{\"layer\": \"stdin-json\"}"),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(r_def.value.host, "extless-json");
        assert_eq!(r_def.value.layer, "stdin-json");

        let env_cfg = format!("json:{}:toml:-", extless.display());
        let Outcome::Run(r_env_cfg) = App::parse_with(
            Vec::<&str>::new(),
            [("PR32_CONFIG", env_cfg.as_str())],
            ParseOptions::new()
                .with_cwd(&sub)
                .with_stdin("layer = 'env-stdin'\n"),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(r_env_cfg.value.host, "extless-json");
        assert_eq!(r_env_cfg.value.layer, "env-stdin");

        let dup_stdin = App::parse_with(
            ["-c", "-", "-c", "-"],
            Vec::<(&str, &str)>::new(),
            ParseOptions::new()
                .with_cwd(&sub)
                .with_stdin("port = 7000\n"),
        )
        .unwrap_err();
        assert_eq!(dup_stdin.kind(), ErrorKind::Usage);
        assert!(
            dup_stdin.to_string().contains("more than once"),
            "{dup_stdin}"
        );

        let colon_file = sub.join("toml:literal.json");
        fs::write(&colon_file, "{\"host\": \"literal-colon\"}").unwrap();
        let Outcome::Run(r_colon) = App::parse_with(
            ["-c", "toml:literal.json"],
            Vec::<(&str, &str)>::new(),
            ParseOptions::new().with_cwd(&sub),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(r_colon.value.host, "literal-colon");

        let _ = fs::remove_dir_all(&dir);
    }
}

#[test]
fn derive_constraints_relations_and_json_ansi_diagnostics() {
    #[derive(Debug, Clone, PartialEq, Eq)]
    struct Tag(String);

    impl std::str::FromStr for Tag {
        type Err = &'static str;
        fn from_str(s: &str) -> Result<Self, Self::Err> {
            Ok(Self(s.to_owned()))
        }
    }

    #[derive(Debug, PartialEq, Clic)]
    struct Tls {
        cert: Option<String>,
        key: Option<String>,
    }

    #[derive(Debug, PartialEq, Clic)]
    #[clic(name = "pr33")]
    struct App {
        #[clic(gt = 0, lt = 100, default = 10)]
        workers: u16,
        #[clic(gt = 0.0, lt = 1.0, default = 0.5)]
        ratio: f64,
        #[clic(
            min = 200_000_000_000_000_000_000_000_000_000_000_000_000,
            max = 300_000_000_000_000_000_000_000_000_000_000_000_000,
            default = 250_000_000_000_000_000_000_000_000_000_000_000_000u128
        )]
        huge_id: u128,
        #[clic(min_len = 2, max_len = 4, default = "ok")]
        label: String,
        #[clic(min_len = 4, allow_cli, default = Secret::new("abcd".into()))]
        secret_pin: Secret<String>,
        #[clic(min_len = 1, max_len = 3, unique, default = vec!["a".into()])]
        tags: Vec<String>,
        #[clic(from_str, unique, default)]
        custom_tags: Vec<Tag>,
        #[clic(unique, allow_cli, default)]
        secret_tags: Vec<Secret<String>>,
        #[clic(default = 8080, requires = "tls.key")]
        port: u16,
        #[clic(conflicts_with = "port", conflicts_with = "tls.cert")]
        unix_socket: Option<String>,
        tls: Tls,
    }

    let Outcome::Run(ok) =
        App::parse_from(["--unix-socket", "/tmp/a.sock"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected Run");
    };
    assert_eq!(ok.value.port, 8080);
    assert_eq!(ok.value.unix_socket.as_deref(), Some("/tmp/a.sock"));
    assert!(ok.value.validate().is_ok());

    let req_err = App::parse_from(["--port", "9090"], Vec::<(&str, &str)>::new()).unwrap_err();
    assert_eq!(req_err.kind(), ErrorKind::Validation);
    assert!(
        req_err.to_string().contains("requires `tls.key`"),
        "{req_err}"
    );

    let conf_err = App::parse_from(
        [
            "--port",
            "9090",
            "--tls.key",
            "k.pem",
            "--unix-socket",
            "/tmp/a.sock",
        ],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap_err();
    assert_eq!(conf_err.kind(), ErrorKind::Validation);
    assert!(
        conf_err
            .to_string()
            .contains("cannot be used together with `port`"),
        "{conf_err}"
    );

    let dot_err = App::parse_from(
        ["--unix-socket", "/tmp/a.sock", "--tls.cert", "c.pem"],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap_err();
    assert_eq!(dot_err.kind(), ErrorKind::Validation);
    assert!(
        dot_err
            .to_string()
            .contains("cannot be used together with `tls.cert`"),
        "{dot_err}"
    );
    let direct_dot_err = App {
        unix_socket: Some("/tmp/a.sock".into()),
        tls: Tls {
            cert: Some("c.pem".into()),
            key: None,
        },
        ..ok.value
    }
    .validate()
    .unwrap_err();
    assert!(
        direct_dot_err
            .to_string()
            .contains("cannot be used together with `tls.cert`"),
        "{direct_dot_err}"
    );

    let Outcome::Run(unicode_ok) = App::parse_from(
        [
            "--label",
            "éé",
            "--huge-id",
            "200000000000000000000000000000000000000",
        ],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap() else {
        panic!("expected Run");
    };
    assert_eq!(unicode_ok.value.label, "éé");
    assert_eq!(
        unicode_ok.value.huge_id,
        200_000_000_000_000_000_000_000_000_000_000_000_000u128
    );

    let multi_err = App::parse_from(
        [
            "--workers",
            "0",
            "--ratio",
            "1.0",
            "--huge-id",
            "199999999999999999999999999999999999999",
            "--label",
            "é",
            "--secret-pin",
            "ab",
            "--tags",
            "x",
            "--tags",
            "x",
            "--custom-tags",
            "k",
            "--custom-tags",
            "k",
            "--secret-tags",
            "SEC_DUP_CANARY",
            "--secret-tags",
            "SEC_DUP_CANARY",
        ],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap_err();
    assert_eq!(multi_err.kind(), ErrorKind::Validation);
    let msg = multi_err.to_string();
    assert!(msg.contains("greater than 0"), "{msg}");
    assert!(msg.contains("less than 1"), "{msg}");
    assert!(
        msg.contains("at least 200000000000000000000000000000000000000"),
        "{msg}"
    );
    assert!(msg.contains("length 1 must be at least 2"), "{msg}");
    assert!(msg.contains("length must be at least 4"), "{msg}");
    assert!(!msg.contains("length 2 must be at least 4"), "{msg}");
    assert!(!msg.contains("SEC_DUP_CANARY"), "{msg}");
    assert!(msg.contains("duplicate item in list"), "{msg}");
    assert!(multi_err.issues().len() >= 8, "{msg}");

    let Outcome::Exit { stdout: help, .. } =
        App::parse_from(["--help"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected help");
    };
    assert!(help.contains("> 0; < 100"), "{help}");
    assert!(
        help.contains("min length: 1; max length: 3; unique"),
        "{help}"
    );
    assert!(help.contains("requires: --tls.key"), "{help}");
    assert!(
        help.contains("conflicts with: --port, --tls.cert"),
        "{help}"
    );
}

#[test]
fn typed_bound_suffixes_outcome_map_and_path_as_path() {
    #[derive(Debug, PartialEq, Clic)]
    #[clic(name = "sfx", version = "1.0.0")]
    struct Sfx {
        #[clic(
            default = 200_000_000_000_000_000_000_000_000_000_000_000_000_u128,
            min = 200_000_000_000_000_000_000_000_000_000_000_000_000_u128
        )]
        huge: u128,
        #[clic(default = 5.0, min = 1_f64, max = 10_f64)]
        scale: f64,
        #[clic(default = "dir/file.txt")]
        path: clic::Path,
    }

    let run = Sfx::parse_from(["--scale", "7.5"], [("SFX_TYPO", "1")])
        .unwrap()
        .map(|v| (v.huge, v.scale, v.path.as_path().to_path_buf()));
    let Outcome::Run(parsed) = run else {
        panic!("expected Run");
    };
    assert_eq!(
        parsed.value.0,
        200_000_000_000_000_000_000_000_000_000_000_000_000
    );
    assert_eq!(parsed.value.1, 7.5);
    assert!(parsed.value.2.ends_with("dir/file.txt"));
    assert_eq!(parsed.warnings.len(), 1);

    let exit = Sfx::parse_from(["--version"], Vec::<(&str, &str)>::new())
        .unwrap()
        .map(|_| unreachable!("Exit must not invoke map closure"));
    assert!(matches!(exit, Outcome::Exit { code: 0, .. }));

    let low = Sfx::parse_from(["--scale", "0.5"], Vec::<(&str, &str)>::new()).unwrap_err();
    assert_eq!(low.kind(), ErrorKind::Validation);
}

#[test]
fn cli_grammar_extensions_aliases_negate_local_num_args_punct_and_dotted_flags() {
    use std::collections::BTreeMap;
    #[cfg(feature = "completions")]
    use std::io::Write as _;
    #[cfg(feature = "completions")]
    use std::process::{Command, Stdio};

    #[derive(Debug, PartialEq, Clic)]
    struct NetCfg {
        #[clic(default = "127.0.0.1")]
        host: String,
    }

    #[derive(Debug, PartialEq, Clic)]
    enum GitCmd {
        /// Record changes to the repository.
        Commit {
            /// Re-edit commit message from commit
            #[clic(short = 'c', long = "reedit-message")]
            reedit: Option<String>,
            /// Directory override reusing root local flag
            #[clic(short = 'C', long = "dir")]
            dir: Option<String>,
            /// Commit message
            #[clic(short = 'm', default = "")]
            message: String,
        },
        /// Show changes.
        Diff {
            /// Detect copies (reuses root local `-C`)
            #[clic(short = 'C')]
            copies: bool,
        },
    }

    #[derive(Debug, PartialEq, Clic)]
    #[clic(name = "gram-ext", version = "1.0.0", no_config)]
    struct GramExt {
        /// Change directory before running subcommand
        #[clic(short = 'C', long = "dir", local)]
        dir: Option<String>,
        /// Pass configuration entry (local so subcommands can reuse `-c`)
        #[clic(short = 'c', long = "config-entry", local, default)]
        cfg: Vec<String>,
        /// Use pager (custom negation pair)
        #[clic(
            short = 'p',
            negate_short = 'P',
            negate_long = "no-pager",
            default = true
        )]
        pager: bool,
        /// Color output (short negation with automatic long negation)
        #[clic(short = 'X', negate_short = 'M', default = true)]
        color_out: bool,
        /// Extract files (multi-alias + short alias + hidden alias)
        #[clic(
            short = 'x',
            short_alias = 'e',
            alias = "get",
            hidden_alias = "legacy-get"
        )]
        extract: bool,
        /// Progress bar using punctuation short flag
        #[clic(short = '#', short_alias = '?', long = "progress-bar")]
        progress: bool,
        /// Shell-metachar short flags verifying completion escaping
        #[clic(short = ';', short_alias = '$', long = "meta-flag")]
        meta_flag: bool,
        /// Force HTTP/1.0 (exact literal dotted long flag)
        #[clic(long = "http1.0")]
        http10: bool,
        /// Force HTTP/1.1 (exact literal dotted long flag)
        #[clic(long = "http1.1")]
        http11: bool,
        /// Nested struct coexisting with literal dotted flags
        net: NetCfg,
        /// Two-argument map entries (`--arg name val`)
        #[clic(long = "arg", num_args = 2, value_name = "NAME VALUE", default)]
        vars: BTreeMap<String, String>,
        /// Two-argument repeated tuple (`--pair file fmt`)
        #[clic(long = "pair", short = 'r', num_args = 2, default)]
        pairs: Vec<(String, String)>,
        /// Three-argument single tuple (`--triple host port tls`)
        #[clic(long = "triple", num_args = 3)]
        triple: Option<(String, u16, bool)>,
        #[clic(subcommand)]
        cmd: Option<GitCmd>,
    }

    // Aliases, short_alias, hidden_alias, negate_short/negate_long left-to-right,
    // exact dotted long flags, punctuation shorts, num_args = 2 & 3, and local root options
    // coexisting with subcommand flags reusing `-c` and `-C`.
    let Outcome::Run(parsed) = GramExt::parse_from(
        [
            "-C",
            "/repo",
            "-c",
            "user.name=Ada",
            "-p",
            "-P",
            "-M",
            "--get",
            "-#",
            "-;",
            "--http1.0",
            "--no-http1.1",
            "--net.host=example.org",
            "--arg",
            "env",
            "prod",
            "--arg",
            "region",
            "eu",
            "--pair",
            "out.txt",
            "%p",
            "-r",
            "log.txt",
            "%s",
            "--triple",
            "db.local",
            "5432",
            "true",
            "commit",
            "-c",
            "HEAD",
            "-C",
            "sub",
            "-m",
            "init",
        ],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap() else {
        panic!("expected Run");
    };
    let v = parsed.value;
    assert_eq!(v.dir.as_deref(), Some("/repo"));
    assert_eq!(v.cfg, ["user.name=Ada"]);
    assert!(!v.pager);
    assert!(!v.color_out);
    assert!(v.extract);
    assert!(v.progress);
    assert!(v.meta_flag);
    assert!(v.http10);
    assert!(!v.http11);
    assert_eq!(v.net.host, "example.org");
    assert_eq!(v.vars.get("env").map(String::as_str), Some("prod"));
    assert_eq!(v.vars.get("region").map(String::as_str), Some("eu"));
    assert_eq!(
        v.pairs,
        vec![
            ("out.txt".to_owned(), "%p".to_owned()),
            ("log.txt".to_owned(), "%s".to_owned()),
        ]
    );
    assert_eq!(v.triple, Some(("db.local".to_owned(), 5432, true)));
    assert_eq!(
        v.cmd,
        Some(GitCmd::Commit {
            reedit: Some("HEAD".to_owned()),
            dir: Some("sub".to_owned()),
            message: "init".to_owned(),
        })
    );

    // Last-flag-wins on negation pair, short_alias, hidden_alias, and clustered negate_short.
    let Outcome::Run(p2) = GramExt::parse_from(
        [
            "--no-pager",
            "--pager",
            "-Mx?",
            "--legacy-get",
            "diff",
            "-C",
        ],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap() else {
        panic!("expected Run");
    };
    assert!(p2.value.pager);
    assert!(!p2.value.color_out);
    assert!(p2.value.extract);
    assert!(p2.value.progress);
    assert_eq!(p2.value.cmd, Some(GitCmd::Diff { copies: true }));

    // Custom `negate_long` replaces automatic `--no-<long>` (and rejects inline value).
    let neg_inline =
        GramExt::parse_from(["--no-pager=true"], Vec::<(&str, &str)>::new()).unwrap_err();
    assert_eq!(neg_inline.kind(), ErrorKind::Usage);

    // Root `local` option is rejected after entering a child subcommand.
    let local_after_sub = GramExt::parse_from(
        ["diff", "--config-entry", "k=v"],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap_err();
    assert_eq!(local_after_sub.kind(), ErrorKind::Usage);

    // `num_args > 1` rejects inline values and missing trailing arguments.
    let inline_num_args =
        GramExt::parse_from(["--arg=foo"], Vec::<(&str, &str)>::new()).unwrap_err();
    assert_eq!(inline_num_args.kind(), ErrorKind::Usage);
    assert!(
        inline_num_args.to_string().contains("2 separate arguments"),
        "{inline_num_args}"
    );
    let missing_second =
        GramExt::parse_from(["--arg", "only-key"], Vec::<(&str, &str)>::new()).unwrap_err();
    assert_eq!(missing_second.kind(), ErrorKind::Usage);
    assert!(
        missing_second.to_string().contains("requires 2 arguments"),
        "{missing_second}"
    );

    // `--help` shows visible aliases, custom negation pair, multi-arg placeholders,
    // omits `hidden_alias`, and omits root `local` options from subcommand Global options.
    let root_help = clic::render_help::<GramExt>();
    assert!(root_help.contains("-P, --no-pager"), "{root_help}");
    assert!(root_help.contains("-M, --no-color-out"), "{root_help}");
    assert!(root_help.contains("aliases: -e, --get"), "{root_help}");
    assert!(!root_help.contains("legacy-get"), "{root_help}");
    assert!(root_help.contains("--arg <NAME> <VALUE>"), "{root_help}");
    assert!(
        root_help.contains("--triple <string> <u16> <bool>"),
        "{root_help}"
    );
    assert!(root_help.contains("--config-entry"), "{root_help}");

    let Outcome::Exit {
        stdout: diff_help, ..
    } = GramExt::parse_from(["diff", "--help"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected Exit");
    };
    assert!(!diff_help.contains("--config-entry"), "{diff_help}");
    assert!(diff_help.contains("--progress-bar"), "{diff_help}");

    // Completions include visible aliases/negations, omit hidden aliases and local root flags
    // in subcommands, and pass `bash -n` despite shell metacharacter short flags (`#`, `?`, `;`, `$`).
    #[cfg(feature = "completions")]
    for shell in ["bash", "zsh", "fish"] {
        let script = clic::render_completions::<GramExt>(shell).unwrap();
        if shell == "fish" {
            assert!(script.contains("-l get"), "{shell}:\n{script}");
            assert!(script.contains("-l no-pager"), "{shell}:\n{script}");
            assert!(script.contains("-s '#'"), "{shell}:\n{script}");
        } else {
            assert!(script.contains("--get"), "{shell}:\n{script}");
            assert!(script.contains("--no-pager"), "{shell}:\n{script}");
        }
        assert!(!script.contains("legacy-get"), "{shell}:\n{script}");
        if shell == "bash" {
            let mut child = Command::new("bash")
                .arg("-n")
                .stdin(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .expect("spawn bash -n");
            child
                .stdin
                .as_mut()
                .unwrap()
                .write_all(script.as_bytes())
                .unwrap();
            let output = child.wait_with_output().unwrap();
            assert!(
                output.status.success(),
                "bash -n failed: {}\n{script}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
    }

    // Bare-mode field aliases (`oseek` -> `seek`).
    #[derive(Debug, PartialEq, Clic)]
    #[clic(name = "bare-alias", overrides = "bare", no_config)]
    struct BareAlias {
        #[clic(alias = "oseek", hidden_alias = "legacy-seek", default = 0u64)]
        seek: u64,
    }
    let Outcome::Run(b1) = BareAlias::parse_from(["oseek=42"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected Run");
    };
    assert_eq!(b1.value.seek, 42);
    let Outcome::Run(b2) =
        BareAlias::parse_from(["legacy-seek=7"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected Run");
    };
    assert_eq!(b2.value.seek, 7);
    let bare_help = clic::render_help::<BareAlias>();
    assert!(bare_help.contains("aliases: oseek"), "{bare_help}");
    assert!(!bare_help.contains("legacy-seek"), "{bare_help}");
}

#[test]
fn custom_tail_parser_parse_args_and_trigger() {
    use std::ffi::{OsStr, OsString};
    use std::os::unix::ffi::OsStrExt;
    use std::sync::Arc;

    #[derive(Debug, PartialEq, Default)]
    struct ExprAst(Vec<OsString>);

    fn is_expr_start(tok: &OsStr) -> bool {
        let b = tok.as_bytes();
        b == b"(" || b == b"!" || (b.starts_with(b"-") && b.len() > 1)
    }

    fn parse_expr(args: &[OsString]) -> Result<ExprAst, String> {
        if args.iter().any(|a| a == "--bad-expr") {
            return Err("invalid expression token `--bad-expr`".to_owned());
        }
        Ok(ExprAst(args.to_vec()))
    }

    fn parse_requests(args: &[OsString]) -> Result<Vec<Vec<String>>, String> {
        let mut groups: Vec<Vec<String>> = vec![Vec::new()];
        for tok in args {
            let s = tok.to_string_lossy().into_owned();
            if s == "--next" || s == "-:" {
                if !groups.last().unwrap().is_empty() {
                    groups.push(Vec::new());
                }
            } else {
                groups.last_mut().unwrap().push(s);
            }
        }
        Ok(groups)
    }

    fn validate_non_empty_ast(ast: &ExprAst) -> Result<(), String> {
        if ast.0.iter().any(|a| a == "-forbid") {
            return Err("forbidden predicate".to_owned());
        }
        Ok(())
    }

    // 1. Trigger + `parse_args` following a variadic `Vec<Path>` positional,
    //    including short-cluster rollback (`-d` bool + unknown `'e'` in `-delete`),
    //    `--` escaping, TOML config array input, and non-UTF-8 OsString preservation.
    #[derive(Debug, PartialEq, Clic)]
    #[clic(name = "mini-find", version = "1.0.0")]
    struct MiniFind {
        #[clic(short = 'd')]
        depth_first: bool,
        #[clic(short = 'L')]
        follow: bool,
        #[clic(positional, default)]
        paths: Vec<String>,
        #[clic(
            positional,
            trailing,
            trigger = is_expr_start,
            parse_args = parse_expr,
            validate = validate_non_empty_ast,
            default
        )]
        expr: ExprAst,
    }

    // Normal paths followed by triggered `-name '*.rs'`.
    let Outcome::Run(p1) = MiniFind::parse_from(
        ["-L", "/src", "/tests", "-name", "*.rs", "-o", "-type", "f"],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap() else {
        panic!("expected Run");
    };
    assert!(p1.value.follow);
    assert!(!p1.value.depth_first);
    assert_eq!(p1.value.paths, ["/src", "/tests"]);
    assert_eq!(
        p1.value.expr.0,
        ["-name", "*.rs", "-o", "-type", "f"]
            .into_iter()
            .map(OsString::from)
            .collect::<Vec<_>>()
    );

    // Non-flag trigger token `(` fires before `paths`.
    let Outcome::Run(p2) =
        MiniFind::parse_from(["(", "-name", "a", ")"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected Run");
    };
    assert!(p2.value.paths.is_empty());
    assert_eq!(p2.value.expr.0.len(), 4);

    // Short-cluster rollback: `-delete` matches `-d` on char 0 then fails on `'e'`,
    // rolling back `depth_first` to `false` and handing `-delete` verbatim to `expr`!
    let Outcome::Run(p3) =
        MiniFind::parse_from(["/tmp", "-delete", "-print"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected Run");
    };
    assert!(!p3.value.depth_first);
    assert_eq!(p3.value.paths, ["/tmp"]);
    assert_eq!(
        p3.value.expr.0,
        vec![OsString::from("-delete"), OsString::from("-print")]
    );

    // Valid short cluster `-dL` does NOT trigger `expr`.
    let Outcome::Run(p4) =
        MiniFind::parse_from(["-dL", "/var"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected Run");
    };
    assert!(p4.value.depth_first);
    assert!(p4.value.follow);
    assert_eq!(p4.value.paths, ["/var"]);
    assert!(p4.value.expr.0.is_empty());

    // `--` disables trigger so literal `(` / `-name` become regular paths.
    let Outcome::Run(p5) =
        MiniFind::parse_from(["--", "(", "-name"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected Run");
    };
    assert_eq!(p5.value.paths, ["(", "-name"]);
    assert!(p5.value.expr.0.is_empty());

    // Built-in `--help` / `--version` still win over `trigger`.
    let Outcome::Exit { stdout: ver, .. } =
        MiniFind::parse_from(["--version"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected Exit");
    };
    assert!(ver.contains("mini-find 1.0.0"), "{ver}");

    // Non-UTF-8 raw OsString tokens pass through `parse_args` losslessly.
    let raw_non_utf8 = OsStr::from_bytes(b"pat-\xff.bin").to_os_string();
    let Outcome::Run(p6) = MiniFind::parse_from(
        vec![OsString::from("-name"), raw_non_utf8.clone()],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap() else {
        panic!("expected Run");
    };
    assert_eq!(p6.value.expr.0, vec![OsString::from("-name"), raw_non_utf8]);

    // TOML config file populates `parse_args` field from string array.
    #[cfg(feature = "toml")]
    {
        let opts = clic::ParseOptions::new()
            .with_config_str("toml", "paths = [\"/etc\"]\nexpr = [\"-type\", \"f\"]\n");
        let Outcome::Run(p7) =
            MiniFind::parse_with(Vec::<&str>::new(), Vec::<(&str, &str)>::new(), opts).unwrap()
        else {
            panic!("expected Run");
        };
        assert_eq!(p7.value.paths, ["/etc"]);
        assert_eq!(
            p7.value.expr.0,
            vec![OsString::from("-type"), OsString::from("f")]
        );
    }

    // `parse_args` error and `validate` error both propagate cleanly.
    let parse_err = MiniFind::parse_from(["--bad-expr"], Vec::<(&str, &str)>::new()).unwrap_err();
    assert_eq!(parse_err.kind(), ErrorKind::Deserialize);
    assert!(parse_err.to_string().contains("--bad-expr"), "{parse_err}");

    let val_err = MiniFind::parse_from(["-forbid"], Vec::<(&str, &str)>::new()).unwrap_err();
    assert_eq!(val_err.kind(), ErrorKind::Validation);
    assert!(val_err.to_string().contains("forbidden"), "{val_err}");

    // 2. `parse_args` returning `Vec<Vec<String>>` (NOT unwrapped per element) + `Option`/`Box`/`Arc`
    //    and `parse_args` WITHOUT `trigger`, plus `trigger` WITHOUT `parse_args` (`Vec<OsString>`).
    fn is_next(tok: &OsStr) -> bool {
        tok == "--next" || tok == "-:"
    }

    #[derive(Debug, PartialEq, Clic)]
    #[clic(name = "multi-req", no_config)]
    struct MultiReq {
        #[clic(positional, default)]
        urls: Vec<String>,
        #[clic(positional, trailing, trigger = is_next, parse_args = parse_requests, default)]
        next: Vec<Vec<String>>,
    }

    let Outcome::Run(mr) = MultiReq::parse_from(
        [
            "https://a",
            "--next",
            "-X",
            "POST",
            "https://b",
            "-:",
            "https://c",
        ],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap() else {
        panic!("expected Run");
    };
    assert_eq!(mr.value.urls, ["https://a"]);
    assert_eq!(
        mr.value.next,
        vec![vec!["-X", "POST", "https://b"], vec!["https://c"]]
    );

    #[derive(Debug, PartialEq, Clic)]
    #[clic(name = "untriggered-dsl", no_config)]
    struct UntriggeredDsl {
        #[clic(positional)]
        entry: String,
        #[clic(positional, trailing, parse_args = parse_expr)]
        body: Option<Box<ExprAst>>,
    }

    let Outcome::Run(ud1) =
        UntriggeredDsl::parse_from(["run"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected Run");
    };
    assert_eq!(ud1.value.entry, "run");
    assert_eq!(ud1.value.body, None);

    let Outcome::Run(ud2) =
        UntriggeredDsl::parse_from(["run", "tok1", "--flag", "-x"], Vec::<(&str, &str)>::new())
            .unwrap()
    else {
        panic!("expected Run");
    };
    assert_eq!(
        ud2.value.body.as_deref().map(|a| &a.0),
        Some(&vec![
            OsString::from("tok1"),
            OsString::from("--flag"),
            OsString::from("-x"),
        ])
    );

    #[derive(Debug, PartialEq, Clic)]
    #[clic(name = "arc-dsl", no_config)]
    struct ArcDsl {
        #[clic(positional, trailing, parse_args = parse_expr, default)]
        body: Arc<ExprAst>,
    }
    let Outcome::Run(ad) =
        ArcDsl::parse_from(["first", "--raw", "arg"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected Run");
    };
    assert_eq!(
        ad.value.body.0,
        vec![
            OsString::from("first"),
            OsString::from("--raw"),
            OsString::from("arg")
        ]
    );

    #[derive(Debug, PartialEq, Clic)]
    #[clic(name = "raw-trigger", no_config)]
    struct RawTrigger {
        #[clic(positional, default)]
        lead: Vec<String>,
        #[clic(positional, trailing, trigger = is_next, default)]
        rest: Vec<OsString>,
    }

    let Outcome::Run(rt) =
        RawTrigger::parse_from(["one", "--next", "--any", "-z"], Vec::<(&str, &str)>::new())
            .unwrap()
    else {
        panic!("expected Run");
    };
    assert_eq!(rt.value.lead, ["one"]);
    assert_eq!(
        rt.value.rest,
        vec![
            OsString::from("--next"),
            OsString::from("--any"),
            OsString::from("-z"),
        ]
    );
}

#[test]
fn large_flat_and_subcommand_schemas_compile_fast_without_const_eval_limit() {
    macro_rules! def_many_flags {
        ($name:ident, $($f:ident),* $(,)?) => {
            #[derive(Debug, Clic)]
            #[clic(name = "huge-flat", no_config)]
            struct $name {
                $(
                    #[clic(default = false)]
                    $f: bool,
                )*
            }
        };
    }

    // 300 flat boolean flags (previously hit `long_running_const_eval` around 160 flags).
    def_many_flags!(
        HugeFlat300,
        f000,
        f001,
        f002,
        f003,
        f004,
        f005,
        f006,
        f007,
        f008,
        f009,
        f010,
        f011,
        f012,
        f013,
        f014,
        f015,
        f016,
        f017,
        f018,
        f019,
        f020,
        f021,
        f022,
        f023,
        f024,
        f025,
        f026,
        f027,
        f028,
        f029,
        f030,
        f031,
        f032,
        f033,
        f034,
        f035,
        f036,
        f037,
        f038,
        f039,
        f040,
        f041,
        f042,
        f043,
        f044,
        f045,
        f046,
        f047,
        f048,
        f049,
        f050,
        f051,
        f052,
        f053,
        f054,
        f055,
        f056,
        f057,
        f058,
        f059,
        f060,
        f061,
        f062,
        f063,
        f064,
        f065,
        f066,
        f067,
        f068,
        f069,
        f070,
        f071,
        f072,
        f073,
        f074,
        f075,
        f076,
        f077,
        f078,
        f079,
        f080,
        f081,
        f082,
        f083,
        f084,
        f085,
        f086,
        f087,
        f088,
        f089,
        f090,
        f091,
        f092,
        f093,
        f094,
        f095,
        f096,
        f097,
        f098,
        f099,
        f100,
        f101,
        f102,
        f103,
        f104,
        f105,
        f106,
        f107,
        f108,
        f109,
        f110,
        f111,
        f112,
        f113,
        f114,
        f115,
        f116,
        f117,
        f118,
        f119,
        f120,
        f121,
        f122,
        f123,
        f124,
        f125,
        f126,
        f127,
        f128,
        f129,
        f130,
        f131,
        f132,
        f133,
        f134,
        f135,
        f136,
        f137,
        f138,
        f139,
        f140,
        f141,
        f142,
        f143,
        f144,
        f145,
        f146,
        f147,
        f148,
        f149,
        f150,
        f151,
        f152,
        f153,
        f154,
        f155,
        f156,
        f157,
        f158,
        f159,
        f160,
        f161,
        f162,
        f163,
        f164,
        f165,
        f166,
        f167,
        f168,
        f169,
        f170,
        f171,
        f172,
        f173,
        f174,
        f175,
        f176,
        f177,
        f178,
        f179,
        f180,
        f181,
        f182,
        f183,
        f184,
        f185,
        f186,
        f187,
        f188,
        f189,
        f190,
        f191,
        f192,
        f193,
        f194,
        f195,
        f196,
        f197,
        f198,
        f199,
        f200,
        f201,
        f202,
        f203,
        f204,
        f205,
        f206,
        f207,
        f208,
        f209,
        f210,
        f211,
        f212,
        f213,
        f214,
        f215,
        f216,
        f217,
        f218,
        f219,
        f220,
        f221,
        f222,
        f223,
        f224,
        f225,
        f226,
        f227,
        f228,
        f229,
        f230,
        f231,
        f232,
        f233,
        f234,
        f235,
        f236,
        f237,
        f238,
        f239,
        f240,
        f241,
        f242,
        f243,
        f244,
        f245,
        f246,
        f247,
        f248,
        f249,
        f250,
        f251,
        f252,
        f253,
        f254,
        f255,
        f256,
        f257,
        f258,
        f259,
        f260,
        f261,
        f262,
        f263,
        f264,
        f265,
        f266,
        f267,
        f268,
        f269,
        f270,
        f271,
        f272,
        f273,
        f274,
        f275,
        f276,
        f277,
        f278,
        f279,
        f280,
        f281,
        f282,
        f283,
        f284,
        f285,
        f286,
        f287,
        f288,
        f289,
        f290,
        f291,
        f292,
        f293,
        f294,
        f295,
        f296,
        f297,
        f298,
        f299,
    );

    let Outcome::Run(parsed) =
        HugeFlat300::parse_from(["--f000", "--f299"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected Run");
    };
    assert!(parsed.value.f000);
    assert!(!parsed.value.f150);
    assert!(parsed.value.f299);

    macro_rules! def_many_subs {
        ($name:ident, $($v:ident),* $(,)?) => {
            #[derive(Debug, PartialEq, Clic)]
            enum $name {
                $(
                    $v {
                        #[clic(short = 'v')]
                        verbose: bool,
                        #[clic(short = 'o')]
                        out: Option<String>,
                    },
                )*
            }
        };
    }

    def_many_subs!(
        HugeSubs80, S00, S01, S02, S03, S04, S05, S06, S07, S08, S09, S10, S11, S12, S13, S14, S15,
        S16, S17, S18, S19, S20, S21, S22, S23, S24, S25, S26, S27, S28, S29, S30, S31, S32, S33,
        S34, S35, S36, S37, S38, S39, S40, S41, S42, S43, S44, S45, S46, S47, S48, S49, S50, S51,
        S52, S53, S54, S55, S56, S57, S58, S59, S60, S61, S62, S63, S64, S65, S66, S67, S68, S69,
        S70, S71, S72, S73, S74, S75, S76, S77, S78, S79,
    );

    #[derive(Debug, PartialEq, Clic)]
    #[clic(name = "huge-subs", no_config)]
    struct HugeSubsCli {
        #[clic(short = 'v', local)]
        verbose: bool,
        #[clic(subcommand)]
        cmd: HugeSubs80,
    }

    let Outcome::Run(sp) = HugeSubsCli::parse_from(
        ["-v", "s79", "-v", "-o", "done"],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap() else {
        panic!("expected Run");
    };
    assert!(sp.value.verbose);
    assert_eq!(
        sp.value.cmd,
        HugeSubs80::S79 {
            verbose: true,
            out: Some("done".to_owned()),
        }
    );
}
