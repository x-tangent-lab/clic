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

    fn prompt_secret(&mut self, prompt: &str) -> io::Result<Option<String>> {
        self.prompt_line(prompt)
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
    let Outcome::Exit { stdout, code, .. } = printed else {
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

    // Pin every adjacent precedence boundary directly on the same fixture:
    // local (4000) < GATEWAY_CONFIG (5000) < -c (6000) < env var (7000) < CLI flag (8000).
    let parse_port = |root_args: &[&str], sub_args: &[&str], extra_env: &[(&str, OsString)]| {
        let mut env: Vec<(OsString, OsString)> = vec![
            ("XDG_CONFIG_HOME".into(), xdg_home.clone().into_os_string()),
            ("GATEWAY_SIGNING_KEY".into(), "boundary-secret".into()),
        ];
        env.extend(
            extra_env
                .iter()
                .map(|(k, v)| (OsString::from(*k), v.clone())),
        );
        let mut argv: Vec<&str> = root_args.to_vec();
        argv.push("proxy");
        argv.extend_from_slice(sub_args);
        let Outcome::Run(res) = GatewayCli::parse_with(
            argv,
            env,
            ParseOptions::new()
                .with_cwd(&project)
                .with_system_config_dir(&sys_etc),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        let Action::Proxy { port, .. } = res.value.action else {
            panic!("expected Proxy");
        };
        (port, res.files)
    };

    // Local beats walk-up (3000), user (2000), and system (1000).
    let (p_local, files_local) = parse_port(&[], &[], &[]);
    assert_eq!(p_local, 4000);
    assert_eq!(files_local.len(), 4, "{files_local:?}");

    // `GATEWAY_CONFIG` beats local (4000).
    let (p_env_cfg, files_env_cfg) = parse_port(
        &[],
        &[],
        &[("GATEWAY_CONFIG", env_cfg.clone().into_os_string())],
    );
    assert_eq!(p_env_cfg, 5000);
    assert_eq!(files_env_cfg.len(), 5, "{files_env_cfg:?}");
    assert_eq!(files_env_cfg.last().unwrap(), &env_cfg);

    // Explicit `-c` beats `GATEWAY_CONFIG` (5000) and loads strictly after it.
    let (p_cli_cfg, files_cli_cfg) = parse_port(
        &["-c", cli_cfg.to_str().unwrap()],
        &[],
        &[("GATEWAY_CONFIG", env_cfg.clone().into_os_string())],
    );
    assert_eq!(p_cli_cfg, 6000);
    assert_eq!(files_cli_cfg.len(), 6, "{files_cli_cfg:?}");
    assert_eq!(&files_cli_cfg[4], &env_cfg);
    assert_eq!(&files_cli_cfg[5], &cli_cfg);

    // Env variable beats explicit `-c` (6000).
    let (p_env_var, _) = parse_port(
        &["-c", cli_cfg.to_str().unwrap()],
        &[],
        &[
            ("GATEWAY_CONFIG", env_cfg.clone().into_os_string()),
            ("GATEWAY_PROXY__PORT", OsString::from("7000")),
        ],
    );
    assert_eq!(p_env_var, 7000);

    // Explicit CLI flag beats env variable (7000).
    let (p_cli_flag, _) = parse_port(
        &["-c", cli_cfg.to_str().unwrap()],
        &["-p", "8000"],
        &[
            ("GATEWAY_CONFIG", env_cfg.clone().into_os_string()),
            ("GATEWAY_PROXY__PORT", OsString::from("7000")),
        ],
    );
    assert_eq!(p_cli_flag, 8000);

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn end_to_end_full_feature_matrix_layers_remaps_controls_prompts_and_roundtrip() {
    use std::rc::Rc;

    use clic::tree::{Entry, Node, Origin, Scalar, Table};
    use clic::{ConfigFormat, Error, ErrorKind};

    struct KvFormat;
    impl ConfigFormat for KvFormat {
        fn extensions(&self) -> &'static [&'static str] {
            &["kv"]
        }
        fn parse(&self, origin: &Rc<Origin>, input: &str) -> Result<Table, Error> {
            let mut root = Table::new();
            for (idx, raw) in input.lines().enumerate() {
                let line = raw.trim();
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                let Some((k, v)) = line.split_once('=') else {
                    return Err(Error::new(ErrorKind::Syntax, "expected key=value"));
                };
                let key = k.trim();
                let val = v.trim();
                let entry = Entry::new(
                    Node::Scalar(Scalar::String(val.to_owned())),
                    origin.clone(),
                    Some(idx + 1),
                );
                let segs: Vec<String> = key.split('.').map(str::to_owned).collect();
                clic::tree::set_at(&mut root, &segs, entry).map_err(Error::from_issue)?;
            }
            Ok(root)
        }
    }

    fn even_port(p: &u16) -> Result<(), String> {
        if p.is_multiple_of(2) {
            Ok(())
        } else {
            Err(format!("port {p} must be even"))
        }
    }

    #[derive(Debug, Default, PartialEq, Clic)]
    struct ForwardSpec {
        #[clic(default = "0.0.0.0:0")]
        listen: String,
        #[clic(default = "127.0.0.1:80")]
        to: String,
    }

    #[derive(Debug, Default, PartialEq, Clic)]
    struct OtherNs {
        #[clic(default = "edge.internal")]
        host: String,
    }

    #[derive(Debug, PartialEq, Clic)]
    struct AuditFlat {
        #[clic(default = "v1.0")]
        release: String,
    }

    #[derive(Debug, PartialEq, Clic)]
    enum RetryPolicy {
        None,
        Fixed(u16),
        Backoff { base_ms: u32, max_ms: u32 },
    }

    #[derive(Debug, PartialEq, Clic)]
    enum Command {
        #[clic(remap("routes.*.to" => "dst.*"))]
        Deploy {
            /// Listening port (validated even)
            #[clic(short = 'p', default = 8080, min = 2, max = 65534, validate = even_port)]
            port: u16,
            /// Dotted endpoint value via plain `--endpoint=api.v2.local`
            #[clic(default = "localhost")]
            endpoint: String,
            /// Named routes with dynamic map keys and subcommand-scoped remap
            #[clic(default)]
            routes: BTreeMap<String, ForwardSpec>,
            /// Existing static struct sharing namespace with root `other.{2}.{1}`
            other: OtherNs,
            /// Retry policy value enum
            #[clic(default = RetryPolicy::None)]
            retry: RetryPolicy,
            /// Config path preserving written spelling + resolving relative to source
            manifest: Option<clic::Written>,
            /// Positional targets (accepting negative/flag-like tokens after `--`)
            #[clic(positional, default)]
            targets: Vec<String>,
        },
        #[clic(no_cli)]
        Inspect {
            #[clic(cli, default = "summary")]
            mode: String,
            #[clic(default = "internal")]
            secret_tag: String,
        },
    }

    #[derive(Debug, PartialEq, Clic)]
    #[clic(
        name = "mesh",
        version = "2.1.0",
        no_env,
        strict_env,
        discover(walk_up, local),
        meta(prefix, unset = "clear"),
        remap("deploy.routes.web.to" => "to", short = 't', exclusive),
        remap("deploy.routes.{1}.{2}" => "other.{2}.{1}"),
        interactive
    )]
    struct MeshCli {
        #[clic(flatten)]
        verbosity: Verbosity,
        #[clic(flatten)]
        color: Color,
        #[clic(flatten)]
        audit: AuditFlat,
        /// User `--interactive` and `--unset` freed by `meta(prefix, unset = "clear")`.
        interactive: bool,
        unset: Option<String>,
        /// Per-field env opt-in under root `no_env`, combinable with `no_cli, no_config`.
        #[clic(env, no_cli, no_config, default = "us-east")]
        region: String,
        /// Explicit custom env secret prompted if missing.
        #[clic(env = "MESH_AUTH_TOKEN")]
        token: Secret<String>,
        #[clic(conflicts_with = "dry_run")]
        force: bool,
        dry_run: bool,
        #[clic(subcommand)]
        cmd: Command,
    }

    let root = temp_dir("full-matrix");
    let parent = root.join("org");
    let work = parent.join("svc");
    let extra = root.join("extra");
    fs::create_dir_all(&work).unwrap();
    fs::create_dir_all(&extra).unwrap();

    // 1. Walk-up TOML in `org/mesh.toml`
    fs::write(
        parent.join("mesh.toml"),
        r#"
release = "walkup.1"
unset = "from-walkup"

[deploy]
port = 7000
manifest = "org-manifest.json"
retry = { backoff = { base_ms = 50, max_ms = 500 } }

[deploy.routes.legacy]
listen = "0.0.0.0:1"
to = "127.0.0.1:1"

[deploy.routes.web]
listen = "0.0.0.0:80"
to = "127.0.0.1:80"
"#,
    )
    .unwrap();

    // 2. Local JSON in `org/svc/mesh.json` (unsets `legacy`, sets `api`)
    fs::write(
        work.join("mesh.json"),
        r#"{
  "deploy": {
    "routes": {
      "legacy": null,
      "api": { "listen": "0.0.0.0:9000", "to": "127.0.0.1:9000" }
    }
  }
}"#,
    )
    .unwrap();

    // 3. Custom `.kv` explicit config passed via `-c`
    let kv_path = extra.join("override.kv");
    fs::write(&kv_path, "deploy.other.host = custom.kv.host\n").unwrap();

    let opts = || {
        ParseOptions::new()
            .with_cwd(&work)
            .with_format(KvFormat)
            .with_prompter(ScriptedPrompter::new(["prompted-mesh-token"]))
    };

    let cli_args = [
        "-c",
        kv_path.to_str().unwrap(),
        "-v",
        "--color=never",
        "--interactive",
        "--unset=draft.v1",
        "--clear",
        "release",
        "deploy",
        // Plain long flag with dotted value (defect 1 regression guard).
        "--endpoint=api.v2.example.com",
        // Exclusive short remap `-t` for `deploy.routes.web.to`.
        "-t",
        "10.0.0.10:443",
        // Reordered root remap `other.{2}.{1}` merged into static `other` namespace.
        "--other.listen.metrics=0.0.0.0:9100",
        // Subcommand-scoped dynamic remap `dst.*` -> `deploy.routes.*.to`.
        "--dst.metrics=10.0.0.20:9100",
        // Quoted dynamic map key with dots and escaped quote.
        "--routes.\"edge.\\\"1\".to=10.0.0.30:80",
        "--",
        "-5",
        "--not-a-flag=a.b",
    ];
    let env_vars = vec![("MESH_REGION", "eu-central")];

    let Outcome::Run(parsed) = MeshCli::parse_with(cli_args, env_vars.clone(), opts()).unwrap()
    else {
        panic!("expected Run");
    };

    assert_eq!(parsed.files.len(), 3, "{:?}", parsed.files);
    assert_eq!(parsed.value.verbosity.level(), LogLevel::Info);
    assert_eq!(parsed.value.color, Color::Never);
    // `release` was unset via `--clear release`, falling back to its schema default.
    assert_eq!(parsed.value.audit.release, "v1.0");
    assert!(parsed.value.interactive);
    assert_eq!(parsed.value.unset.as_deref(), Some("draft.v1"));
    assert_eq!(parsed.value.region, "eu-central");
    assert_eq!(parsed.value.token.expose(), "prompted-mesh-token");
    assert!(parsed.value.validate().is_ok());

    let Command::Deploy {
        port,
        endpoint,
        routes,
        other,
        retry,
        manifest,
        targets,
    } = &parsed.value.cmd
    else {
        panic!("expected Deploy");
    };
    assert_eq!(*port, 7000);
    assert_eq!(endpoint, "api.v2.example.com");
    assert_eq!(other.host, "custom.kv.host");
    assert_eq!(
        *retry,
        RetryPolicy::Backoff {
            base_ms: 50,
            max_ms: 500
        }
    );
    // Relative `manifest` came from `org/mesh.toml`, so it resolves against `org/`.
    let manifest = manifest.as_ref().expect("manifest from org/mesh.toml");
    assert_eq!(manifest.text, "org-manifest.json");
    assert_eq!(manifest.resolve(), parent.join("org-manifest.json"));
    assert_eq!(targets, &["-5", "--not-a-flag=a.b"]);
    assert!(!routes.contains_key("legacy"));
    assert_eq!(routes["web"].to, "10.0.0.10:443");
    assert_eq!(routes["metrics"].listen, "0.0.0.0:9100");
    assert_eq!(routes["metrics"].to, "10.0.0.20:9100");
    assert_eq!(routes["edge.\"1"].to, "10.0.0.30:80");

    // Source control enforcement:
    // - `region` is `no_cli, no_config` -> rejected from CLI.
    assert_eq!(
        MeshCli::parse_with(
            ["--region=bad", "deploy"],
            [("MESH_AUTH_TOKEN", "t")],
            opts(),
        )
        .unwrap_err()
        .kind(),
        ErrorKind::Usage
    );
    // - Exclusive canonical path `--deploy.routes.web.to` rejected with hint to `--to`.
    let excl_err = MeshCli::parse_with(
        ["deploy", "--routes.web.to=bad"],
        [("MESH_AUTH_TOKEN", "t")],
        opts(),
    )
    .unwrap_err();
    assert_eq!(excl_err.kind(), ErrorKind::Usage);
    assert!(excl_err.to_string().contains("--to"), "{excl_err}");
    // - Subcommand `no_cli` blocks `--secret-tag` while allowing opted-in `--mode`.
    assert!(
        MeshCli::parse_with(
            ["inspect", "--secret-tag=x"],
            [("MESH_AUTH_TOKEN", "t")],
            opts(),
        )
        .is_err()
    );
    let Outcome::Run(inspected) = MeshCli::parse_with(
        ["inspect", "--mode=full.detail"],
        [("MESH_AUTH_TOKEN", "t")],
        opts(),
    )
    .unwrap() else {
        panic!("expected Run");
    };
    assert_eq!(
        inspected.value.cmd,
        Command::Inspect {
            mode: "full.detail".into(),
            secret_tag: "internal".into(),
        }
    );
    // - `strict_env` turns unknown `MESH_*` var into `ErrorKind::Deserialize`.
    let strict_err = MeshCli::parse_with(
        ["deploy"],
        [("MESH_AUTH_TOKEN", "t"), ("MESH_REGIN", "bad")],
        opts(),
    )
    .unwrap_err();
    assert_eq!(strict_err.kind(), ErrorKind::Deserialize);
    // - Cross-field `conflicts_with` and custom `validate` fail cleanly via `validate()`.
    let mut broken = parsed.value;
    broken.force = true;
    broken.dry_run = true;
    let val_err = broken.validate().unwrap_err();
    assert_eq!(val_err.kind(), ErrorKind::Validation);

    // `--clic-print-config json` redacts secrets and expands nested structs as tables.
    let mut print_args = vec!["--clic-print-config", "json"];
    print_args.extend(cli_args);
    let Outcome::Exit { stdout, code, .. } =
        MeshCli::parse_with(print_args, env_vars, opts()).unwrap()
    else {
        panic!("expected Exit");
    };
    assert_eq!(code, 0);
    assert!(!stdout.contains("prompted-mesh-token"), "{stdout}");
    assert!(stdout.contains("<redacted>"), "{stdout}");
    assert!(stdout.contains("\"custom.kv.host\""), "{stdout}");
    assert!(!stdout.contains(": \"default\""), "{stdout}");

    let _ = fs::remove_dir_all(&root);
}
