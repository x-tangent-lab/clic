//! End-to-end integration tests uniting all input layers (discovered system,
//! user, walk-up, and local multi-format config files, explicit env/CLI config
//! files, environment variables, CLI flags/overrides/`--unset`, and interactive
//! prompts) in a single `#[derive(Clic)]` CLI.

#![cfg(all(feature = "derive", feature = "toml", feature = "json"))]

use std::collections::{BTreeMap, VecDeque};
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use clic::{Clic, Color, Format, LogLevel, Outcome, ParseOptions, Prompter, Secret, Verbosity};

fn temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("clic-e2e-{label}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

struct ScriptedPrompter(VecDeque<String>);

impl ScriptedPrompter {
    fn new(answers: impl IntoIterator<Item = &'static str>) -> Self {
        Self(answers.into_iter().map(str::to_owned).collect())
    }
}

impl Prompter for ScriptedPrompter {
    fn is_interactive(&self) -> bool {
        true
    }

    fn prompt_line(&mut self, _prompt: &str) -> io::Result<Option<String>> {
        Ok(self.0.pop_front())
    }
}

#[derive(Debug, PartialEq, Clic)]
struct Route {
    target: String,
    tls: bool,
}

#[derive(Debug, PartialEq, Clic)]
enum Action {
    /// Run the reverse proxy
    Proxy {
        /// Listening port
        #[clic(short = 'p', default = 8080, min = 1, max = 65535)]
        port: u16,
        /// Named upstream routes
        #[clic(default)]
        routes: BTreeMap<String, Route>,
        /// Explicit route evaluation order
        route_order: Option<Vec<String>>,
        /// Data directory resolved relative to the source that set it
        #[clic(default = "data")]
        data_dir: clic::Path,
        /// Extra target paths after `--`
        #[clic(positional, default)]
        targets: Vec<clic::Path>,
    },
    /// Inspect health
    Health,
}

/// Full-stack end-to-end proxy CLI.
#[derive(Debug, PartialEq, Clic)]
#[clic(
    name = "gateway",
    version = "1.0.0",
    discover(system, user, walk_up, local),
    config_name = "gateway",
    meta(prefix),
    interactive
)]
struct GatewayCli {
    #[clic(flatten)]
    verbosity: Verbosity,
    #[clic(flatten)]
    color: Color,
    #[clic(flatten)]
    format: Format,
    /// User-owned `--interactive` mode flag coexisting with `--clic-interactive`.
    interactive: bool,
    /// Cluster signing secret (prompted when absent).
    signing_key: Secret<String>,
    /// Optional audit log file.
    audit_log: Option<clic::Path>,
    #[clic(subcommand)]
    action: Action,
}

#[test]
fn end_to_end_layers_all_sources_and_formats_in_exact_precedence() {
    let root = temp_dir("all-layers");
    let sys_etc = root.join("etc");
    let xdg_home = root.join("xdg");
    let workspace = root.join("workspace");
    let project = workspace.join("subproject");
    let explicit_dir = root.join("explicit");

    fs::create_dir_all(sys_etc.join("gateway")).unwrap();
    fs::create_dir_all(xdg_home.join("gateway")).unwrap();
    fs::create_dir_all(&project).unwrap();
    fs::create_dir_all(&explicit_dir).unwrap();

    // Layer 1 (lowest file): system TOML
    fs::write(
        sys_etc.join("gateway/config.toml"),
        r#"
audit_log = "system.log"

[proxy]
port = 1000
data_dir = "sys-data"

[proxy.routes.legacy]
target = "10.0.0.1:80"

[proxy.routes.web]
target = "10.0.0.2:80"
tls = false
"#,
    )
    .unwrap();

    // Layer 2: user XDG JSON (overrides port, unsets `legacy` via null)
    fs::write(
        xdg_home.join("gateway/config.json"),
        r#"{
  "proxy": {
    "port": 2000,
    "routes": {
      "legacy": null,
      "api": { "target": "10.0.0.3:8080", "tls": true }
    }
  }
}"#,
    )
    .unwrap();

    // Layer 3: walk-up TOML in `workspace/gateway.toml`
    fs::write(
        workspace.join("gateway.toml"),
        r#"
format = "json"

[proxy]
port = 3000
route_order = ["web", "api"]
"#,
    )
    .unwrap();

    // Layer 4: local file in `workspace/subproject/gateway.*` (YAML when enabled, else TOML)
    #[cfg(feature = "yaml")]
    fs::write(
        project.join("gateway.yaml"),
        "proxy:\n  port: 4000\n  data_dir: local-data\n",
    )
    .unwrap();
    #[cfg(not(feature = "yaml"))]
    fs::write(
        project.join("gateway.toml"),
        "[proxy]\nport = 4000\ndata_dir = \"local-data\"\n",
    )
    .unwrap();

    // Layer 5: explicit env config (`GATEWAY_CONFIG`)
    let env_cfg = explicit_dir.join("env.toml");
    fs::write(&env_cfg, "[proxy]\nport = 5000\n").unwrap();

    // Layer 6: explicit CLI `-c` config (overrides port to 6000)
    let cli_cfg = explicit_dir.join("cli.json");
    fs::write(&cli_cfg, r#"{ "proxy": { "port": 6000 } }"#).unwrap();

    let env_vars: Vec<(OsString, OsString)> = vec![
        ("XDG_CONFIG_HOME".into(), xdg_home.clone().into_os_string()),
        ("GATEWAY_CONFIG".into(), env_cfg.clone().into_os_string()),
        // Layer 7: env overrides port to 7000 and adds `admin` route
        ("GATEWAY_PROXY__PORT".into(), "7000".into()),
        (
            "GATEWAY_PROXY__ROUTES__ADMIN__TARGET".into(),
            "127.0.0.1:9090".into(),
        ),
        // Unknown prefixed var emits a non-fatal warning
        ("GATEWAY_PROXY__PRTO".into(), "1".into()),
    ];

    let args = [
        "-c",
        cli_cfg.to_str().unwrap(),
        "-vv",
        "--color",
        "always",
        "--interactive",
        "proxy",
        "--routes.web.tls=true",
        "--clic-unset",
        "audit_log",
        "--",
        "-dash-file.txt",
    ];

    // Layer 8 & 9: CLI + interactive prompt filling missing `signing_key`.
    let outcome = GatewayCli::parse_with(
        args,
        env_vars.clone(),
        ParseOptions::new()
            .with_cwd(&project)
            .with_system_config_dir(&sys_etc)
            .with_prompter(ScriptedPrompter::new(["prompted-cluster-secret"])),
    )
    .unwrap();

    let Outcome::Run(parsed) = outcome else {
        panic!("expected Run");
    };

    // All 6 files loaded in exact lowest -> highest precedence order.
    assert_eq!(parsed.files.len(), 6, "{:?}", parsed.files);
    assert_eq!(parsed.warnings.len(), 1, "{:?}", parsed.warnings);
    assert!(
        parsed.warnings[0]
            .to_string()
            .contains("did you mean `GATEWAY_PROXY__PORT`")
    );

    let cli = parsed.value;
    assert_eq!(cli.verbosity.level(), LogLevel::Debug);
    assert_eq!(cli.color, Color::Always);
    assert_eq!(cli.format, Format::Json);
    assert!(cli.interactive);
    assert_eq!(cli.signing_key.expose(), "prompted-cluster-secret");
    // Unset via `--clic-unset audit_log`.
    assert_eq!(cli.audit_log, None);

    let Action::Proxy {
        port,
        routes,
        route_order,
        data_dir,
        targets,
    } = cli.action
    else {
        panic!("expected Proxy");
    };
    assert_eq!(port, 7000);
    // Relative `data_dir` from `project/gateway.*` resolves against `project/`.
    assert_eq!(data_dir.as_os_str(), project.join("local-data"));
    // Positional starting with `-` accepted after `--`.
    assert_eq!(targets, [clic::Path::from(project.join("-dash-file.txt"))]);
    // `legacy` unset by JSON null; `web` TLS toggled by CLI; `api` from user JSON; `admin` from env.
    assert!(!routes.contains_key("legacy"));
    assert_eq!(routes.len(), 3);
    assert!(routes["web"].tls);
    assert_eq!(routes["admin"].target, "127.0.0.1:9090");

    // Explicit route ordering via `clic::ordered` picks ["web", "api"] and omits "admin".
    let ordered = clic::ordered(routes, route_order).unwrap();
    assert_eq!(
        ordered,
        [
            Route {
                target: "10.0.0.2:80".into(),
                tls: true,
            },
            Route {
                target: "10.0.0.3:8080".into(),
                tls: true,
            },
        ]
    );

    // `--clic-print-config` shows provenance across file, env, CLI, prompt, and default,
    // while redacting `signing_key`.
    let mut print_args = vec!["--clic-print-config"];
    print_args.extend(args);
    let printed = GatewayCli::parse_with(
        print_args,
        env_vars,
        ParseOptions::new()
            .with_cwd(&project)
            .with_system_config_dir(&sys_etc)
            .with_prompter(ScriptedPrompter::new(["prompted-cluster-secret"])),
    )
    .unwrap();
    let Outcome::Exit { stdout, code } = printed else {
        panic!("expected Exit");
    };
    assert_eq!(code, 0);
    assert!(
        stdout.contains("signing_key = \"<redacted>\"  # from prompt"),
        "{stdout}"
    );
    assert!(!stdout.contains("prompted-cluster-secret"), "{stdout}");
    assert!(
        stdout.contains("port = 7000  # from env GATEWAY_PROXY__PORT"),
        "{stdout}"
    );
    assert!(
        stdout.contains("interactive = true  # from cli --interactive"),
        "{stdout}"
    );

    let _ = fs::remove_dir_all(&root);
}
