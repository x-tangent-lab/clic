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

    // Discovered local TOML config with shared sibling `[check]` section.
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

    // Explicit JSON override unsetting `forwards.old` via `null` and setting `mode`.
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

    // Version meta-action returns Exit(0) before requiring secrets or subcommands.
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

    // Full merge across local TOML + explicit JSON + env + CLI.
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
                // Sibling subcommand var ignored without warning.
                ("APP_CHECK__TARGET", "other.txt"),
                // Typo env var emits a non-fatal warning with suggestion.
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
        // Relative path from `overrides/prod.json` resolved against `overrides/`.
        assert_eq!(serve.store.as_os_str(), sub_dir.join("json-store"));
        assert_eq!(serve.mode, Mode::Tuned { threads: 8 });
        // `old` was removed by JSON `null`; `web` updated by CLI; `api` added by env.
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

        // `--no-config` skips discovered `app.toml` so `timeout` falls back to default 30.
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

        // Nested subcommand `db migrate --dry-run`.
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

        // Struct subcommand with single + variadic positionals.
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

        // Typo section in config file errors with suggestion (not silently ignored).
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

    // Secret refused via CLI by default.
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
    // Valid run with optional subcommand omitted and `allow_cli` secret permitted.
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

    // Multiple independent errors collected in one pass:
    // - workers out of range AND not even
    // - label empty (`non_empty`)
    // - cli_secret missing
    // - once supplied via env (violates `cli_only`)
    // - alpha conflicts_with beta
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

    // `strict_env` turns unknown prefixed env var into a hard error.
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
    /// Nested field named `interactive` does NOT collide with root `--interactive`.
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
    /// User's own `--interactive` flag enabled via `meta(prefix)` (`--clic-interactive`).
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
    // 1. Nested struct field named `interactive` works under default root.
    let nested = OuterWithNestedInteractive::parse_from(
        ["--session.interactive=true"],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap();
    let Outcome::Run(parsed) = nested else {
        panic!("expected Run");
    };
    assert!(parsed.value.session.interactive);

    // 2. Default `#[clic(meta(prefix))]` frees `--interactive` and moves built-in flags under `--clic-*`.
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

    // 3. Custom `#[clic(meta(prefix = "my"))]` moves `--unset` to `--my-unset`.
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

    // 4. `config_only` field named `interactive` works without `meta(prefix)`.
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

    // 5. `#[clic(meta(interactive = false))]` opts out of built-in and lets user claim `--interactive`.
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
    // Unit variant from string.
    let fast = EnumApp::parse_from(["--mode", "fast"], Vec::<(&str, &str)>::new()).unwrap();
    let Outcome::Run(p) = fast else {
        panic!("expected Run");
    };
    assert_eq!(p.value.mode, Mode::Fast);

    // Newtype primitive variant from inline TOML table.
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

    // Unknown variant suggests nearest match.
    let bad = EnumApp::parse_from(["--mode", "fsat"], Vec::<(&str, &str)>::new()).unwrap_err();
    assert_eq!(bad.kind(), ErrorKind::Deserialize);
    assert!(bad.to_string().contains("did you mean `fast`"), "{bad}");
}

/// Nested struct with `#[clic(about = "...")]` and a field named `help` must
/// not trigger false root built-in collision errors.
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
    /// Freed `-h` short flag via `meta(short_help = false)`.
    #[clic(short = 'h', default = "localhost")]
    host: String,
    /// Freed `--unset` flag via `meta(unset = false)`.
    unset: bool,
    /// Freed `EDGE_CONFIG` env var via `meta(config = false)`.
    #[clic(default = "none")]
    config: String,
    /// `#[clic(count)]` implicitly defaults to 0 without explicit `default = 0`.
    #[clic(short = 'v', count)]
    verbose: u8,
    /// Bitshift expression in `default` followed by another attribute.
    #[clic(default = 1 << 20, short = 'b')]
    buf_size: u64,
    /// Raw Rust keyword identifier.
    #[clic(default = "plain")]
    r#type: String,
    /// Omitted all-defaulted nested struct materializes its `#[clic(default = ...)]` fields.
    net: AllDefaultedNet,
    /// `config_only` + `no_env` combination enforced recursively into nested maps.
    #[clic(config_only, no_env, default)]
    internal_map: BTreeMap<String, String>,
    /// `Option<Vec<String>>` supports repeatable flags.
    tags: Option<Vec<String>>,
    /// Flattened positional appears BEFORE own positional in declaration order.
    #[clic(flatten)]
    first_pos: FirstPos,
    #[clic(positional)]
    second: String,
    #[clic(subcommand)]
    cmd: Option<RootCmd>,
}

#[test]
fn derive_edge_cases_cover_count_no_short_help_all_defaulted_nested_and_source_rules() {
    // 1. Freed `-h`, `--unset`, `EDGE_CONFIG`, implicit count=0, `1 << 20`,
    //    all-defaulted nested struct, raw ident, `Option<Vec<T>>`, flattened positional order,
    //    and positional-before-subcommand + nested subcommand dotted override!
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

    // 2. `Secret<T>` rejected on CLI does NOT leak the secret value in stderr text.
    let secret_err = AppCli::parse_from(
        ["--token=TOP_SECRET_12345", "status"],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap_err()
    .to_string();
    assert!(!secret_err.contains("TOP_SECRET_12345"), "{secret_err}");

    // 3. `#[clic(config_only)]` on a nested struct rejects CLI overrides of its children
    //    even when a config file creates the parent table.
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
    /// User fields claiming the original default built-in flag names.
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
    // 1. Original names bind to user fields while renamed built-ins (`--clear`, `--my-no-config`, `--no-ask`) work.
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

    // 2. Renamed `--ver`, `--usage`, `--dump`, `--init`, and `--gen` work and render new names.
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

    // 3. `print_config = false` disables both print-config and print-default-config,
    //    while explicit `print_default_config = "init"` keeps `--init`.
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
    /// Listening port
    #[clic(short = 'p', default = 8080)]
    port: u16,
    /// User fields that would otherwise collide with built-in flags
    unset: Option<String>,
    help: bool,
    #[clic(no_env)]
    config: Option<String>,
    interactive: bool,
    /// Repeatable tags
    #[clic(default)]
    tags: Vec<String>,
    /// Named routes
    #[clic(default)]
    routes: BTreeMap<String, BareRoute>,
    /// Secret allowed via CLI (must still redact in provenance)
    #[clic(allow_cli)]
    secret_key: Option<Secret<String>>,
    /// Positional target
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
    // 1. Bare mode: user fields `unset`/`help`/`config`/`interactive` coexist with `--unset`/`--help`/`--config`.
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

    // 2. Bare mode: `--` allows passing literal `key=value` as a positional; `--print-config` redacts secret.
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

    // 3. Bare mode rejects `--port` (with helpful hint), `-p`, and unknown bare `prot=80` (with suggestion).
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

    // 4. Bare mode `--help` and completions render `key=<type>` / `key=` instead of `--user-flag`.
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

    // 5. `overrides = "both"` accepts both POSIX flags and bare `key=value`,
    //    falling through unknown `foo=bar` to open positional slots.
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

    // In `both` mode with no positional slot, unknown `prot=80` suggests `port`.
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
    // 1. Valid directly instantiated struct passes cleanly.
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

    // 2. Invalid directly instantiated struct collects ALL violations across root,
    //    secrets (redacted!), cross-field relations (including flattened fields),
    //    value enum variants, Vec, Tuple, BTreeMap, and Subcommand scopes.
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

    // 3. Flattened `requires` check and newtype subcommand + value-enum validation.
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

// ---------------------------------------------------------------------------
// Source disabling (global/scope/nested/field, opt-ins, combinations)
// ---------------------------------------------------------------------------

#[derive(Debug, PartialEq, Clic)]
#[clic(name = "nocfg", no_config)]
struct NoConfigFreeFlagCli {
    /// User field reusing `-c` / `--config` freed by `no_config`.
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
    /// Named `help` to prove container source attrs on nested structs do not
    /// trigger root built-in collision checks.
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

    // 1. Global `no_config` with no opt-ins frees `-c`/`--config` for user fields
    //    and omits `--config` and `--print-default-config` from `--help`.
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

    // 2. Global `no_config` with per-field `#[clic(config)]` opt-ins keeps `-c` active,
    //    accepts opted-in root/nested/subcommand keys, and rejects non-opted-in keys.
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

    // `--print-default-config` emits only config-eligible fields.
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

    // Subcommand-level `no_env` suppresses non-opted-in env while allowing `#[clic(env)]`.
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

    // 3. Global `no_cli` + `no_env, env_prefix = "SVC"` + packs + nested structs + combined disables.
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

        // Combined `no_cli, no_config` rejects config file, and `no_cli, no_config, no_env, no_prompt`
        // rejects config file too.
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

    // Non-opted-in pack `-v`, non-opted-in root field, and non-opted-in nested field are rejected on CLI.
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

    // 1. Container `no_config` passes through nested struct, BTreeMap, nested BTreeMap,
    //    and struct-payload enum to accept opted-in leaves, merging cleanly with CLI.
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

    // 2. `--print-config` (TOML + JSON) emits ONLY opted-in leaves, omits non-opted-in
    //    siblings and hard-locked `locked_routes`, and reloads cleanly via `-c`.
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

    // 3. Every non-opted-in sibling, every non-opted-in enum variant, and the hard
    //    field-level `no_config` map (even when merged with CLI!) are rejected.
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

// ---------------------------------------------------------------------------
// CLI argument remapping (concrete, prefix, dynamic, reordered, existing
// namespace, exclusive, inline-table enforcement, help & completions)
// ---------------------------------------------------------------------------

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

    // 1. Concrete leaf + short (`-t`), prefix (`--web.listen`), dynamic under static
    //    prefix (`--f.api.listen`, quoted key `--f."a.b".to`), existing namespace
    //    merge (`--other.to.admin`, `--other.host`), and boolean negation (`--no-tls`).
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

    // 1b. Root-level capture reordering (`forwards.{1}.{2}` => `{2}.{1}`).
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

    // 2. Exclusive canonical paths are rejected on CLI with a hint to the remap,
    //    including inline tables writing through an exclusively remapped key.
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

    // 3. Config files and env vars still use canonical paths, and `--unset` accepts
    //    both remapped aliases and canonical paths.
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

    // 4. Container `no_cli` + remap exposes targeted subcommand leaf and subcommand-level remap.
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

    // 5. Bare overrides mode (`overrides = "bare"`) supports remaps and enforces exclusive.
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

    // 6. `--help` and `--completions` advertise remaps and hide exclusively remapped canonicals.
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
            "bad_short_non_alnum",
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
            "must be an ASCII letter or digit",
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

    // Pre-build dependencies once so each fixture check only compiles its bin.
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

    // 1. Bare dotted booleans, dotted negation (both spellings), dotted remaps,
    //    dotted countables, and `no_negate` coexistence.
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

    // Dotted boolean remap works bare (`--net.tls`) and negated (`--no-net.tls`, `--net.no-tls`).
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

    // `no_negate` refuses negation on both top-level and dotted bool fields, and omits
    // `--no-<flag>` from `--help` (and dotted bool remap omits `<bool>`).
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

    // 2. Inactive subcommand CLI overrides (direct and via root remap) fail with Usage
    //    and never leak secret inline values, while active subcommand & config sections work.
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

    // Active subcommand accepts `--serve.port=9000` before `serve`.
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

    // 3. `Box<Sub>` forwards `no_cli`, `no_config`, `no_env`, and `remap(...)`.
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
    // `no_env` on `BoxedSub` means `CORRECT_BOXED__INTERNAL` is ignored/unknown rather than bound.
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

    // 4. Non-bool `"false"` strings stay active for `conflicts_with` / `requires`,
    //    while bool `false` remains inactive.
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

    // 5. CLI inline table merges onto config/prior CLI tables, config `[serve]` stays ignored
    //    when `status` is active, `meta(config = "cfg-file")` uses `<PREFIX>_CFG_FILE`, and
    //    `Verbosity` CLI `-v` overrides config `quiet = true`.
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

        // Prior CLI dotted override + subsequent CLI inline table merge instead of clobbering.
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

        // `BoxedSub` `no_config` rejects config-file entries for `[boxed]`.
        let bad_box_cfg = dir.join("boxed.toml");
        fs::write(&bad_box_cfg, "[boxed]\ninternal = \"from-file\"\n").unwrap();
        let boxed_cfg_err = App::parse_from(
            ["-c", bad_box_cfg.to_str().unwrap(), "boxed"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap_err();
        assert_eq!(boxed_cfg_err.kind(), ErrorKind::Operation);

        // `meta(config = "cfg-file")` moves config env to `<PREFIX>_CFG_FILE`, freeing `<PREFIX>_CONFIG`.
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

        // Printing and reloading that config round-trips cleanly.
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

    // 1. CLI + env parsing across all custom-parsed containers, bracketed literal, unit-enum MapKey, and `Arc<Scope>`.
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

    // 2. `--help` displays kebab-case type label (`<duration>`) for custom leaf parsers.
    let Outcome::Exit { stdout: help, .. } =
        App::parse_from(["--help"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected help exit");
    };
    assert!(help.contains("--timeout <duration>"), "{help}");

    // 3. `Secret<CustomId>` parse error redacts BOTH raw input AND `FromStr::Err` message.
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

    // 4. Unit-enum `MapKey` typo suggests nearest variant.
    let enum_key_err =
        App::parse_from(["--mode-weights.fas=1"], Vec::<(&str, &str)>::new()).unwrap_err();
    assert_eq!(enum_key_err.kind(), ErrorKind::Deserialize);
    assert!(
        enum_key_err.to_string().contains("did you mean `fast`"),
        "{enum_key_err}"
    );

    // 5. `conflicts_with` and `validate = ...` work on custom-parsed `Option<Duration>` in both
    //    `parse_from` and direct `.validate()`.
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

    // 6. `Arc<ArcSubScope>` forwards `IS_SCOPE` and `SCOPE_NO_CONFIG` as a subcommand newtype.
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

    // 7. Interactive prompting re-prompts immediately when `#[clic(parse = ...)]` fails.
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

    // Newtype wrapping a non-`CheckConstraints` derived struct compiles cleanly
    // and forwards scope metadata for nested & subcommand usage.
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

    // 1. Clean baseline with defaults emits ZERO warnings (omitted deprecated fields stay silent).
    let Outcome::Run(base) =
        App::parse_from(Vec::<&str>::new(), Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected Run");
    };
    assert_eq!(base.value.port, Port(8080));
    assert_eq!(base.value.schedule, Schedule::Every(30, "s".into()));
    assert_eq!(base.value.inner_scope.0.label, "inner-ok");
    assert!(base.warnings.is_empty(), "{:?}", base.warnings);

    // 2. Newtypes (with outer `min`, inner `parse`, `SecretPin`, `Vec<Port>`, `BTreeMap<_, Port>`),
    //    multi-field tuple variants (inline TOML & JSON), and wrapped subcommand newtype all work.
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

    // `SecretPin` still refuses CLI arguments by default.
    let sec_cli_err = App::parse_from(["--pin=1234"], Vec::<(&str, &str)>::new()).unwrap_err();
    assert_eq!(sec_cli_err.kind(), ErrorKind::Operation);

    // 3. Newtype inner bounds, outer bounds, container validator, and tuple variant multi-error collection.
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

    // Outer `min = 1024` on `Port` delegates through `CheckConstraints` to `u16`.
    let outer_min_err = App::parse_from(["--port=800"], Vec::<(&str, &str)>::new()).unwrap_err();
    assert_eq!(outer_min_err.kind(), ErrorKind::Validation);
    assert!(
        outer_min_err.to_string().contains("at least 1024"),
        "{outer_min_err}"
    );

    // Repeatable container validators on root collect ALL failing validators together.
    let two_root_err = App::parse_from(
        ["--port=65000", "--tls", "--range.hi=200"],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap_err();
    let two_msg = two_root_err.to_string();
    assert!(two_msg.contains("cannot use tls"), "{two_msg}");
    assert!(two_msg.contains("range.hi <= 100"), "{two_msg}");

    // Enum-level and variant-level validators run during parsing AND direct `.validate()`.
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

    // Direct `.validate()` checks newtype inner/container validators, nested/flat/root validators,
    // tuple variant validators, and subcommand variant/enum validators in one pass.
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

    // 4. Deprecation warnings across config files (with line snippet + secret snippet redaction),
    //    env vars, hidden & visible remaps (long, short, negated), enum variants, and subcommands.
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

    // Deprecated short remap (`-L 4042`) also emits deprecation warning; hidden remap is NOT suggested on typo.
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

    // 1. Subcommand aliases, hidden_aliases, default subcommand, external catch-all,
    //    default_missing_value, repeated map flags, and delimiter across CLI & env.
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

    // 1a. Omitting subcommand activates `#[clic(default)]` (`Serve`) and loads its env bindings!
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

    // 1b. Passing a flag belonging to the default subcommand without naming `serve` activates `Serve`.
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

    // 1c. Visible and hidden subcommand aliases resolve cleanly.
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

    // 1d. `--help` and completions show visible aliases, `[default]`, `--color-mode[=<string>]`,
    //     and omit `hidden_alias` and `external`.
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

    // 1e. `default_missing_value`: bare `--color-mode` / `-C` / remapped `--colour` use `"always"`
    //     without stealing the next token (`status` subcommand!). Explicit `=` / attached value overrides.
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

    // 1f. Repeated map flags `-H KEY=VALUE`, typed `MapKey` `-P 80=http`, secret map `-S`,
    //     merging over env without clobbering siblings, and rejecting malformed entries.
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

    // 2. `#[clic(external)]` captures unknown subcommand + all remaining args verbatim,
    //    including `--help`, `-v`, `--`, and non-UTF-8 Unix bytes, even when paired with
    //    a `#[clic(default)]` subcommand in the same enum!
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

    // Omitting subcommand still enters `Known` via `#[clic(default)]`.
    let Outcome::Run(ext_def) =
        ExtApp::parse_from(Vec::<&str>::new(), Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected default Known Run");
    };
    assert_eq!(ext_def.value.cmd, ExtCmd::Known { port: 80 });

    // 3. `#[clic(positional, trailing)]` captures everything after first positional verbatim.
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

    // 4. `#[clic(positional, last)]` collects strictly arguments after `--`.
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

    // 1. Ordered fallback env var list: first present wins, lower-priority names
    //    do NOT emit unknown-env warnings even when prefixed with `PR32_`, and
    //    `--help` lists all bound names.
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

    // 2. YAML-only env list parsing (`cargo test --no-default-features --features derive,yaml`).
    #[cfg(all(feature = "yaml", not(feature = "toml"), not(feature = "json")))]
    {
        let Outcome::Run(yaml_env) =
            App::parse_from(Vec::<&str>::new(), [("PR32_TAGS", "[\"a,b\", c]")]).unwrap()
        else {
            panic!("expected Run");
        };
        assert_eq!(yaml_env.value.tags, ["a,b", "c"]);
    }

    // 3. Full precedence across base layer -> discovered ($XDG_CONFIG_DIRS, stop_at .git,
    //    multi-stem) -> overlay layer -> optional file -> <PREFIX>_CONFIG format hint ->
    //    stdin `-c -` / `json:-` -> extensionless file -> CLI.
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

        // Outer ancestor above `.git` must be ignored because of `stop_at = [".git"]`.
        fs::write(outer.join(".pr32rc.toml"), "host = 'outer-ignored'\n").unwrap();
        fs::write(sys.join("pr32/config.toml"), "layer = 'etc'\n").unwrap();
        fs::write(xdg_lo.join("pr32/config.toml"), "layer = 'xdg_lo'\n").unwrap();
        fs::write(xdg_hi.join("pr32/config.json"), "{\"layer\": \"xdg_hi\"}").unwrap();
        fs::write(
            repo.join(".pr32rc.toml"),
            "host = 'repo-host'\nport = 7001\n",
        )
        .unwrap();

        // Base programmatic layer sits below discovered files; overlay sits above discovered.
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

        // Optional existing file with invalid syntax still fails loudly!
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

        // Extensionless file + format hint (`json:./.customrc`) + stdin (`-c -` & `json:-`)
        // + `<PREFIX>_CONFIG` with format hints (`json:<file>:toml:-`).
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

        // Bare `-c -` and bare extensionless file honor `with_default_format("json")`.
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

        // `<PREFIX>_CONFIG` supports `<fmt>:<path>` hints alongside `:`-separated entries.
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

        // Duplicate stdin `-c - -c -` fails cleanly with Usage error.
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

        // Literal file whose name starts with `toml:` on disk is NOT misread as a format hint.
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

    // 1. Defaults pass cleanly: defaulted `port` does NOT trigger `requires = "tls.key"`
    //    or conflict with `--unix-socket` when omitted!
    let Outcome::Run(ok) =
        App::parse_from(["--unix-socket", "/tmp/a.sock"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected Run");
    };
    assert_eq!(ok.value.port, 8080);
    assert_eq!(ok.value.unix_socket.as_deref(), Some("/tmp/a.sock"));
    assert!(ok.value.validate().is_ok());

    // 2. Explicitly providing defaulted `port` DOES enforce `requires = "tls.key"`
    //    and `conflicts_with` against `--unix-socket`.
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

    // Dotted `conflicts_with = "tls.cert"` triggers in BOTH `parse_from` and direct `.validate()`.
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

    // 3. Exclusive `gt`/`lt`, `u128` > `i128::MAX`, Unicode `min_len`/`max_len`,
    //    secret length redaction, and `unique` (including `from_str` & secret lists).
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
    // Secret length error must NOT leak exact secret length `2` or canary text.
    assert!(msg.contains("length must be at least 4"), "{msg}");
    assert!(!msg.contains("length 2 must be at least 4"), "{msg}");
    assert!(!msg.contains("SEC_DUP_CANARY"), "{msg}");
    assert!(msg.contains("duplicate item in list"), "{msg}");
    assert!(multi_err.issues().len() >= 8, "{msg}");

    // 4. `--help` renders new constraints and cross-field relations.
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
