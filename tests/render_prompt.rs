//! Integration tests for `--help`, `--version`, `--print-config`,
//! `--print-default-config`, `--completions`, interactive prompting (`Prompter`),
//! and the optional `serde` bridge (`clic::Serde<T>`).

#![cfg(feature = "derive")]

use std::collections::{BTreeMap, VecDeque};
use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use clic::{Clic, ErrorKind, Outcome, ParseOptions, Prompter, Secret, exit};

fn temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("clic-m5-{label}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[derive(Debug, PartialEq, Clic)]
enum Level {
    Low,
    High,
}

#[derive(Debug, PartialEq, Clic)]
struct DbConfig {
    /// Database host
    #[clic(default = "localhost")]
    host: String,
    /// Database password
    password: Secret<String>,
}

#[derive(Debug, PartialEq, Clic)]
enum SubCmd {
    /// Start HTTP server
    Serve {
        /// Listening port
        #[clic(short = 'p', default = 8080, min = 1, max = 65535)]
        port: u16,
        /// Security level
        #[clic(default = Level::Low)]
        level: Level,
        /// Enable TLS
        tls: bool,
        /// Allowed hosts
        #[clic(default)]
        hosts: Vec<String>,
        /// Extra labels
        #[clic(default)]
        labels: BTreeMap<String, String>,
        /// Target path
        #[clic(positional)]
        root: Option<clic::Path>,
    },
    /// Check status
    Status,
}

/// Service runner tool.
#[derive(Debug, PartialEq, Clic)]
#[clic(name = "svc", version = "1.2.3", meta(prefix))]
struct ServiceCli {
    /// API access token
    #[clic(env = "SVC_TOKEN")]
    token: Secret<String>,
    /// Database settings
    db: DbConfig,
    /// CLI-only dry run flag
    #[clic(cli_only)]
    dry_run: bool,
    /// Hidden debug knob
    #[clic(hidden, default = "off")]
    internal_debug: String,
    #[clic(subcommand)]
    cmd: SubCmd,
}

#[test]
fn help_and_version_render_root_subcommand_hidden_and_meta_prefix() {
    let ver = ServiceCli::parse_from(["--version"], Vec::<(&str, &str)>::new()).unwrap();
    let Outcome::Exit { stdout, code, .. } = ver else {
        panic!("expected Exit, got {ver:?}");
    };
    assert_eq!(stdout, "svc 1.2.3\n");
    assert_eq!(code, exit::OK);

    let root_help = ServiceCli::parse_from(["--help"], Vec::<(&str, &str)>::new()).unwrap();
    let Outcome::Exit { stdout, code, .. } = root_help else {
        panic!("expected Exit");
    };
    assert_eq!(code, exit::OK);
    assert!(stdout.contains("svc 1.2.3"), "{stdout}");
    assert!(stdout.contains("Service runner tool."), "{stdout}");
    assert!(
        stdout.contains("Usage: svc [OPTIONS] <COMMAND>"),
        "{stdout}"
    );
    assert!(stdout.contains("serve"), "{stdout}");
    assert!(stdout.contains("status"), "{stdout}");
    assert!(stdout.contains("env: SVC_TOKEN"), "{stdout}");
    // Respects `meta(prefix)` (`--clic-unset`, `--clic-print-config`, and `--clic-interactive`).
    assert!(stdout.contains("--clic-unset"), "{stdout}");
    #[cfg(feature = "interactive")]
    assert!(stdout.contains("--clic-interactive"), "{stdout}");
    assert!(stdout.contains("--clic-print-config"), "{stdout}");
    // Hidden field must not appear in help output.
    assert!(!stdout.contains("internal-debug"), "{stdout}");

    // Subcommand help includes subcommand options, constraints, enum choices, and global options.
    let sub_help = ServiceCli::parse_from(["serve", "-h"], Vec::<(&str, &str)>::new()).unwrap();
    let Outcome::Exit { stdout, .. } = sub_help else {
        panic!("expected Exit");
    };
    assert!(
        stdout.contains("Usage: svc serve [OPTIONS] [ROOT]"),
        "{stdout}"
    );
    assert!(stdout.contains("-p, --port <u16>"), "{stdout}");
    assert!(stdout.contains("min: 1; max: 65535"), "{stdout}");
    assert!(stdout.contains("possible values: low, high"), "{stdout}");
    assert!(stdout.contains("Global options:"), "{stdout}");
    assert!(stdout.contains("env: SVC_DB"), "{stdout}");
    assert!(!stdout.contains("env: SVCDB"), "{stdout}");
}

#[test]
fn print_config_emits_provenance_redacts_secrets_and_roundtrips_json() {
    #[cfg(all(feature = "toml", feature = "json"))]
    {
        let dir = temp_dir("print-config");
        let cfg = dir.join("base.toml");
        fs::write(
            &cfg,
            r#"
[db]
host = "db.internal"
password = "db-secret-value"

[serve]
port = 9090
"#,
        )
        .unwrap();

        let toml_out = ServiceCli::parse_with(
            ["-c", "base.toml", "--clic-print-config", "serve", "--tls"],
            [("SVC_TOKEN", "top-secret-token")],
            ParseOptions::new().with_cwd(&dir),
        )
        .unwrap();
        let Outcome::Exit { stdout, code, .. } = toml_out else {
            panic!("expected Exit");
        };
        assert_eq!(code, exit::OK);
        assert!(stdout.contains("base.toml"), "{stdout}");
        assert!(
            stdout.contains("token = \"<redacted>\"  # from env SVC_TOKEN"),
            "{stdout}"
        );
        assert!(
            stdout.contains("password = \"<redacted>\"  # from"),
            "{stdout}"
        );
        assert!(
            stdout.contains("host = \"db.internal\"  # from"),
            "{stdout}"
        );
        assert!(stdout.contains("port = 9090  # from"), "{stdout}");
        assert!(stdout.contains("tls = true  # from cli --tls"), "{stdout}");
        assert!(stdout.contains("level = \"low\"  # default"), "{stdout}");
        assert!(stdout.contains("labels = {}  # default"), "{stdout}");
        // Raw secret values must NEVER leak.
        assert!(!stdout.contains("top-secret-token"), "{stdout}");
        assert!(!stdout.contains("db-secret-value"), "{stdout}");

        // JSON format is valid JSON and also redacts all secrets.
        let json_out = ServiceCli::parse_with(
            [
                "-c",
                "base.toml",
                "--clic-print-config=json",
                "serve",
                "--tls",
            ],
            [("SVC_TOKEN", "top-secret-token")],
            ParseOptions::new().with_cwd(&dir),
        )
        .unwrap();
        let Outcome::Exit { stdout: jstr, .. } = json_out else {
            panic!("expected Exit");
        };
        assert!(!jstr.contains("top-secret-token"), "{jstr}");
        assert!(!jstr.contains("db-secret-value"), "{jstr}");
        let json_file = dir.join("out.json");
        fs::write(&json_file, &jstr).unwrap();
        let parsed = clic::FormatRegistry::defaults()
            .parse_file(&json_file)
            .unwrap();
        assert_eq!(
            parsed["token"].node,
            clic::tree::Node::Scalar(clic::tree::Scalar::String("<redacted>".into()))
        );

        // Unknown format returns Usage error.
        let bad_fmt = ServiceCli::parse_with(
            ["-c", "base.toml", "--clic-print-config=xml", "status"],
            [("SVC_TOKEN", "tok")],
            ParseOptions::new().with_cwd(&dir),
        )
        .unwrap_err();
        assert_eq!(bad_fmt.kind(), ErrorKind::Usage);

        let _ = fs::remove_dir_all(&dir);
    }
}

#[test]
fn print_default_config_generates_toml_template_and_valid_json() {
    let toml_tpl =
        ServiceCli::parse_from(["--clic-print-default-config"], Vec::<(&str, &str)>::new())
            .unwrap();
    let Outcome::Exit { stdout, code, .. } = toml_tpl else {
        panic!("expected Exit");
    };
    assert_eq!(code, exit::OK);
    assert!(
        stdout.contains("# Default configuration template for svc"),
        "{stdout}"
    );
    assert!(
        stdout.contains("# token = <secret>  # required, env: SVC_TOKEN"),
        "{stdout}"
    );
    assert!(stdout.contains("[db]"), "{stdout}");
    assert!(stdout.contains("host = \"localhost\""), "{stdout}");
    assert!(stdout.contains("[serve]"), "{stdout}");
    assert!(stdout.contains("port = 8080"), "{stdout}");
    assert!(stdout.contains("labels = {}"), "{stdout}");
    assert!(!stdout.contains("labels = \"default\""), "{stdout}");
    // `cli_only` field must not be emitted into config templates.
    assert!(!stdout.contains("dry_run"), "{stdout}");

    // The generated TOML template must parse cleanly as valid TOML.
    #[cfg(feature = "toml")]
    {
        let dir = temp_dir("default-toml");
        let path = dir.join("template.toml");
        fs::write(&path, &stdout).unwrap();
        let table = clic::FormatRegistry::defaults().parse_file(&path).unwrap();
        assert!(table.contains_key("serve"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(feature = "json")]
    {
        let json_tpl = ServiceCli::parse_from(
            ["--clic-print-default-config", "json"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap();
        let Outcome::Exit { stdout: jstr, .. } = json_tpl else {
            panic!("expected Exit");
        };
        let dir = temp_dir("default-json");
        let path = dir.join("default.json");
        fs::write(&path, &jstr).unwrap();
        let table = clic::FormatRegistry::defaults().parse_file(&path).unwrap();
        assert!(table.contains_key("db"));
        assert!(table.contains_key("serve"));
        let _ = fs::remove_dir_all(&dir);
    }
}

#[test]
fn completions_generate_bash_zsh_and_fish_respecting_meta_prefix() {
    #[cfg(feature = "completions")]
    {
        for (shell, marker) in [
            ("bash", "complete -F _svc_completions svc"),
            ("zsh", "#compdef svc"),
            ("fish", "complete -c svc"),
        ] {
            let res =
                ServiceCli::parse_from(["--clic-completions", shell], Vec::<(&str, &str)>::new())
                    .unwrap();
            let Outcome::Exit { stdout, code, .. } = res else {
                panic!("expected Exit for {shell}");
            };
            assert_eq!(code, exit::OK);
            assert!(stdout.contains(marker), "{shell}:\n{stdout}");
            assert!(stdout.contains("serve"), "{shell}:\n{stdout}");
            assert!(stdout.contains("clic-interactive"), "{shell}:\n{stdout}");
            assert!(stdout.contains("low"), "{shell}:\n{stdout}");
            assert!(stdout.contains("no-tls"), "{shell}:\n{stdout}");
            assert!(!stdout.contains("internal-debug"), "{shell}:\n{stdout}");
        }

        let bad =
            ServiceCli::parse_from(["--clic-completions", "tcsh"], Vec::<(&str, &str)>::new())
                .unwrap_err();
        assert_eq!(bad.kind(), ErrorKind::Usage);
    }
}

#[derive(Clone, Default)]
struct MockLog {
    prompts: Vec<(String, bool)>,
    errors: Vec<String>,
}

struct MockPrompter {
    interactive: bool,
    answers: VecDeque<Option<String>>,
    log: Arc<Mutex<MockLog>>,
}

impl MockPrompter {
    fn new(answers: impl IntoIterator<Item = Option<&'static str>>) -> (Self, Arc<Mutex<MockLog>>) {
        let log = Arc::new(Mutex::new(MockLog::default()));
        (
            Self {
                interactive: true,
                answers: answers.into_iter().map(|a| a.map(str::to_owned)).collect(),
                log: Arc::clone(&log),
            },
            log,
        )
    }
}

impl Prompter for MockPrompter {
    fn is_interactive(&self) -> bool {
        self.interactive
    }

    fn prompt_line(&mut self, prompt: &str) -> io::Result<Option<String>> {
        self.log
            .lock()
            .unwrap()
            .prompts
            .push((prompt.to_owned(), false));
        Ok(self.answers.pop_front().flatten())
    }

    fn prompt_secret(&mut self, prompt: &str) -> io::Result<Option<String>> {
        self.log
            .lock()
            .unwrap()
            .prompts
            .push((prompt.to_owned(), true));
        Ok(self.answers.pop_front().flatten())
    }

    fn report_error(&mut self, message: &str) {
        self.log.lock().unwrap().errors.push(message.to_owned());
    }
}

#[derive(Debug, PartialEq, Clic)]
enum WizardCmd {
    Deploy {
        /// Number of replicas
        #[clic(min = 1, max = 10)]
        replicas: u8,
        /// Target region
        region: Level,
        /// Confirm rollout
        #[clic(prompt = "Proceed with rollout?")]
        confirm: bool,
        /// Tags to apply
        #[clic(default)]
        tags: Vec<String>,
    },
    Dry,
}

#[derive(Debug, PartialEq, Clic)]
#[clic(name = "wiz", interactive)]
struct WizardCli {
    /// API key
    api_key: Secret<String>,
    /// Never prompted even under `--interactive`
    #[clic(no_prompt, default = "fixed")]
    skipped: String,
    #[clic(subcommand)]
    cmd: WizardCmd,
}

#[test]
fn interactive_prompting_handles_missing_fields_reprompting_secrets_subcommands_and_gating() {
    // 1. Full interactive wizard: secret prompt, subcommand pick by number,
    // invalid int re-prompt, enum choice by number, bool [y/N], and skipped `no_prompt`.
    let (prompter, log) = MockPrompter::new([
        Some("secret-xyz"), // api_key (secret!)
        Some("1"),          // command -> deploy
        Some("99"),         // replicas > max 10 -> re-prompt!
        Some("3"),          // replicas valid
        Some("2"),          // region -> high
        Some("yes"),        // confirm -> true
    ]);
    let res = WizardCli::parse_with(
        Vec::<&str>::new(),
        Vec::<(&str, &str)>::new(),
        ParseOptions::new().with_prompter(prompter),
    )
    .unwrap();
    let Outcome::Run(parsed) = res else {
        panic!("expected Run");
    };
    assert_eq!(parsed.value.api_key.expose(), "secret-xyz");
    assert_eq!(parsed.value.skipped, "fixed");
    assert_eq!(
        parsed.value.cmd,
        WizardCmd::Deploy {
            replicas: 3,
            region: Level::High,
            confirm: true,
            tags: Vec::new(),
        }
    );
    let recorded = log.lock().unwrap();
    // First prompt (`api_key`) used `prompt_secret` (`secret == true`).
    assert!(
        recorded.prompts[0].1,
        "expected secret prompt: {:?}",
        recorded.prompts
    );
    assert_eq!(recorded.errors.len(), 1, "{:?}", recorded.errors);
    assert!(
        recorded.errors[0].contains("at most 10"),
        "{:?}",
        recorded.errors
    );

    // 2. `--interactive --print-config` records `# from prompt` and redacts secrets.
    let (prompter, _) = MockPrompter::new([
        Some("secret-pipe"), // api_key
        Some("deploy"),      // command by name
        Some("2"),           // replicas
        Some("low"),         // region by name
        Some("n"),           // confirm
        Some("a, b"),        // tags (comma-separated list under `--interactive`)
    ]);
    let piped = WizardCli::parse_with(
        ["--interactive", "--print-config"],
        Vec::<(&str, &str)>::new(),
        ParseOptions::new().with_prompter(prompter),
    )
    .unwrap();
    let Outcome::Exit { stdout, code, .. } = piped else {
        panic!("expected Exit");
    };
    assert_eq!(code, exit::OK);
    assert!(
        stdout.contains("api_key = \"<redacted>\"  # from prompt"),
        "{stdout}"
    );
    assert!(!stdout.contains("secret-pipe"), "{stdout}");
    assert!(stdout.contains("replicas = 2  # from prompt"), "{stdout}");
    assert!(
        stdout.contains("tags = [\"a\", \"b\"]  # from prompt"),
        "{stdout}"
    );

    // 3. EOF returns `ErrorKind::Cancelled` (exit code 130).
    let (prompter, _) = MockPrompter::new([None]);
    let cancelled = WizardCli::parse_with(
        Vec::<&str>::new(),
        Vec::<(&str, &str)>::new(),
        ParseOptions::new().with_prompter(prompter),
    )
    .unwrap_err();
    assert_eq!(cancelled.kind(), ErrorKind::Cancelled);
    assert_eq!(cancelled.exit_code(), exit::signaled(2));

    // 4. `CI=true` suppresses interactive prompting even with an interactive prompter.
    let (prompter, log_ci) = MockPrompter::new([Some("should-not-be-read")]);
    let ci_err = WizardCli::parse_with(
        Vec::<&str>::new(),
        [("CI", "true")],
        ParseOptions::new().with_prompter(prompter),
    )
    .unwrap_err();
    assert_eq!(ci_err.kind(), ErrorKind::Deserialize);
    assert!(log_ci.lock().unwrap().prompts.is_empty());

    // 5. `--no-interactive` suppresses prompting.
    let (prompter, log_no) = MockPrompter::new([Some("should-not-be-read")]);
    let no_int = WizardCli::parse_with(
        ["--no-interactive"],
        Vec::<(&str, &str)>::new(),
        ParseOptions::new().with_prompter(prompter),
    )
    .unwrap_err();
    assert_eq!(no_int.kind(), ErrorKind::Deserialize);
    assert!(log_no.lock().unwrap().prompts.is_empty());
}

#[cfg(all(feature = "serde", feature = "toml"))]
#[test]
fn serde_bridge_deserializes_custom_serde_types_with_provenance() {
    use clic::Serde;
    use serde::de::{self, Deserialize, Deserializer, MapAccess, Visitor};

    #[derive(Debug, PartialEq)]
    struct CustomRule {
        pattern: String,
        limit: u32,
        tags: Vec<String>,
    }

    impl<'de> Deserialize<'de> for CustomRule {
        fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            struct RuleVisitor;
            impl<'de> Visitor<'de> for RuleVisitor {
                type Value = CustomRule;

                fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                    f.write_str("a rule table with pattern, limit, and tags")
                }

                fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                    let mut pattern = None;
                    let mut limit = None;
                    let mut tags = Vec::new();
                    while let Some(key) = map.next_key::<String>()? {
                        match key.as_str() {
                            "pattern" => pattern = Some(map.next_value()?),
                            "limit" => limit = Some(map.next_value()?),
                            "tags" => tags = map.next_value()?,
                            other => {
                                return Err(de::Error::unknown_field(
                                    other,
                                    &["pattern", "limit", "tags"],
                                ));
                            }
                        }
                    }
                    Ok(CustomRule {
                        pattern: pattern.ok_or_else(|| de::Error::missing_field("pattern"))?,
                        limit: limit.ok_or_else(|| de::Error::missing_field("limit"))?,
                        tags,
                    })
                }
            }
            deserializer.deserialize_map(RuleVisitor)
        }
    }

    #[derive(Debug, PartialEq, Clic)]
    #[clic(name = "serdeapp")]
    struct SerdeCli {
        rule: Serde<CustomRule>,
    }

    #[cfg(feature = "toml")]
    {
        let dir = temp_dir("serde");
        fs::write(
            dir.join("cfg.toml"),
            "[rule]\npattern = \"*.rs\"\nlimit = 42\ntags = [\"fast\", \"safe\"]\n",
        )
        .unwrap();
        let res = SerdeCli::parse_with(
            ["-c", "cfg.toml"],
            Vec::<(&str, &str)>::new(),
            ParseOptions::new().with_cwd(&dir),
        )
        .unwrap();
        let Outcome::Run(parsed) = res else {
            panic!("expected Run");
        };
        assert_eq!(
            parsed.value.rule.into_inner(),
            CustomRule {
                pattern: "*.rs".into(),
                limit: 42,
                tags: vec!["fast".into(), "safe".into()],
            }
        );

        // Bad type inside `Serde<T>` surfaces with provenance (`cfg.toml:line`).
        fs::write(
            dir.join("bad.toml"),
            "[rule]\npattern = \"x\"\nlimit = \"nope\"\n",
        )
        .unwrap();
        let err = SerdeCli::parse_with(
            ["-c", "bad.toml"],
            Vec::<(&str, &str)>::new(),
            ParseOptions::new().with_cwd(&dir),
        )
        .unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Deserialize);
        assert!(err.to_string().contains("bad.toml"), "{err}");
        assert!(
            err.to_string().contains("rule.limit"),
            "expected nested path: {err}"
        );

        // Serde enum (unit + newtype + struct variants) and malformed inline `{...}` syntax.
        #[derive(Debug, PartialEq)]
        enum SerdeMode {
            Auto,
            Fixed(u16),
            Range { min: u16, max: u16 },
        }
        impl<'de> serde::Deserialize<'de> for SerdeMode {
            fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                use serde::de::{self, EnumAccess, MapAccess, VariantAccess, Visitor};
                struct ModeVisitor;
                impl<'de> Visitor<'de> for ModeVisitor {
                    type Value = SerdeMode;
                    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        f.write_str("SerdeMode")
                    }
                    fn visit_enum<A: EnumAccess<'de>>(
                        self,
                        data: A,
                    ) -> Result<Self::Value, A::Error> {
                        let (variant, access): (String, _) = data.variant()?;
                        match variant.as_str() {
                            "auto" => {
                                access.unit_variant()?;
                                Ok(SerdeMode::Auto)
                            }
                            "fixed" => Ok(SerdeMode::Fixed(access.newtype_variant()?)),
                            "range" => {
                                struct RangeVis;
                                impl<'de> Visitor<'de> for RangeVis {
                                    type Value = (u16, u16);
                                    fn expecting(
                                        &self,
                                        f: &mut std::fmt::Formatter<'_>,
                                    ) -> std::fmt::Result {
                                        f.write_str("range map")
                                    }
                                    fn visit_map<M: MapAccess<'de>>(
                                        self,
                                        mut map: M,
                                    ) -> Result<Self::Value, M::Error>
                                    {
                                        let (mut min, mut max) = (None, None);
                                        while let Some(k) = map.next_key::<String>()? {
                                            match k.as_str() {
                                                "min" => min = Some(map.next_value()?),
                                                "max" => max = Some(map.next_value()?),
                                                _ => {
                                                    let _: de::IgnoredAny = map.next_value()?;
                                                }
                                            }
                                        }
                                        Ok((
                                            min.ok_or_else(|| de::Error::missing_field("min"))?,
                                            max.ok_or_else(|| de::Error::missing_field("max"))?,
                                        ))
                                    }
                                }
                                let (min, max) =
                                    access.struct_variant(&["min", "max"], RangeVis)?;
                                Ok(SerdeMode::Range { min, max })
                            }
                            other => Err(de::Error::custom(format!("unknown {other}"))),
                        }
                    }
                }
                deserializer.deserialize_enum("SerdeMode", &["auto", "fixed", "range"], ModeVisitor)
            }
        }

        #[derive(Debug, PartialEq, Clic)]
        #[clic(name = "serdeenum")]
        struct SerdeEnumCli {
            mode: Serde<SerdeMode>,
        }
        let Outcome::Run(p1) =
            SerdeEnumCli::parse_from(["--mode", "auto"], Vec::<(&str, &str)>::new()).unwrap()
        else {
            panic!("expected Run");
        };
        assert_eq!(p1.value.mode.into_inner(), SerdeMode::Auto);

        let Outcome::Run(p2) =
            SerdeEnumCli::parse_from(["--mode={ fixed = 7 }"], Vec::<(&str, &str)>::new()).unwrap()
        else {
            panic!("expected Run");
        };
        assert_eq!(p2.value.mode.into_inner(), SerdeMode::Fixed(7));

        let Outcome::Run(p3) = SerdeEnumCli::parse_from(
            ["--mode={ range = { min = 1, max = 9 } }"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(
            p3.value.mode.into_inner(),
            SerdeMode::Range { min: 1, max: 9 }
        );

        let bad_syn =
            SerdeEnumCli::parse_from(["--mode={ broken"], Vec::<(&str, &str)>::new()).unwrap_err();
        assert_eq!(bad_syn.kind(), ErrorKind::Syntax);

        let _ = fs::remove_dir_all(&dir);
    }
}

#[test]
fn secret_redaction_nested_completions_template_roundtrip_and_interactive_subcommand_env() {
    // 1. Secret redaction across Vec<Secret>, (Secret, u16), payload enum variants,
    //    Option<Secret>, and CLI allow_cli provenance.
    #[derive(Debug, PartialEq, Clic)]
    enum Auth {
        Bearer(Secret<String>),
        Basic { user: String, pass: Secret<String> },
    }

    #[derive(Debug, PartialEq, Clic)]
    #[clic(name = "vault")]
    struct VaultCli {
        #[clic(allow_cli)]
        keys: Vec<Secret<String>>,
        #[clic(allow_cli)]
        pair: (Secret<String>, u16),
        #[clic(allow_cli)]
        auth: Auth,
        #[clic(default = Secret::new("def-secret".into()))]
        fallback: Secret<String>,
    }

    #[cfg(feature = "toml")]
    {
        let Outcome::Exit { stdout, code, .. } = VaultCli::parse_from(
            [
                "--keys",
                "K1_SECRET",
                "--pair=[\"P_SECRET\", 8080]",
                "--auth={ basic = { user = \"alice\", pass = \"PASS_SECRET\" } }",
                "--print-config",
            ],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Exit");
        };
        assert_eq!(code, exit::OK);
        for leaked in ["K1_SECRET", "P_SECRET", "PASS_SECRET", "def-secret"] {
            assert!(
                !stdout.contains(leaked),
                "secret `{leaked}` leaked:\n{stdout}"
            );
        }
        assert!(stdout.contains("<redacted>"), "{stdout}");
        assert!(stdout.contains("alice"), "{stdout}");

        // `--print-default-config` also redacts secret defaults.
        let Outcome::Exit { stdout: tpl, .. } =
            VaultCli::parse_from(["--print-default-config"], Vec::<(&str, &str)>::new()).unwrap()
        else {
            panic!("expected Exit");
        };
        assert!(!tpl.contains("def-secret"), "{tpl}");
        assert!(tpl.contains("<redacted>"), "{tpl}");
    }

    // 2. `--print-default-config` with Verbosity, Option<Struct>, EnvOnly, and numeric/expr defaults
    //    produces valid TOML that parses cleanly even with `-v` on CLI!
    #[cfg(feature = "toml")]
    {
        #[derive(Debug, PartialEq, Clic)]
        struct TlsOpt {
            cert: String,
        }
        #[derive(Debug, PartialEq, Clic)]
        #[clic(name = "tplapp")]
        struct TplApp {
            #[clic(flatten)]
            verbosity: clic::Verbosity,
            #[clic(default = 1_000)]
            limit: u32,
            #[clic(default = 1 << 10)]
            computed: u32,
            #[clic(env_only, default = "env-val")]
            only_env: String,
            tls: Option<TlsOpt>,
        }
        let Outcome::Exit { stdout: tpl, .. } =
            TplApp::parse_from(["--print-default-config"], Vec::<(&str, &str)>::new()).unwrap()
        else {
            panic!("expected Exit");
        };
        assert!(tpl.contains("limit = 1000"), "{tpl}");
        assert!(!tpl.contains("only_env ="), "{tpl}");
        assert!(tpl.contains("# [tls]"), "{tpl}");
        assert!(tpl.contains("computed = 1024"), "{tpl}");

        let dir = temp_dir("tpl-roundtrip");
        fs::write(dir.join("default.toml"), &tpl).unwrap();
        let Outcome::Run(parsed) = TplApp::parse_with(
            ["-c", "default.toml", "-v"],
            Vec::<(&str, &str)>::new(),
            ParseOptions::new().with_cwd(&dir),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(parsed.value.verbosity.level(), clic::LogLevel::Info);
        assert_eq!(parsed.value.limit, 1000);
        assert_eq!(parsed.value.computed, 1024);
        assert_eq!(parsed.value.tls, None);
        let _ = fs::remove_dir_all(&dir);
    }

    // 3. Nested 2-level subcommand completions (Bash, Zsh, Fish) with non-ident binary name,
    //    escaped Fish quotes/backslashes, and hidden `!allow_cli` secrets.
    #[cfg(feature = "completions")]
    {
        #[derive(Debug, Clic)]
        enum DbSub {
            /// Run schema migrations (path: C:\db's)
            Migrate {
                #[clic(default = false)]
                dry_run: bool,
            },
        }
        #[derive(Debug, Clic)]
        enum TopSub {
            /// Database tools
            Db {
                #[clic(subcommand)]
                sub: DbSub,
            },
        }
        #[derive(Debug, Clic)]
        #[clic(name = "my.tool")]
        struct DeepCli {
            /// Secret token (not on CLI)
            token: Secret<String>,
            #[clic(subcommand)]
            cmd: TopSub,
        }

        for shell in ["bash", "zsh", "fish"] {
            let Outcome::Exit { stdout, .. } =
                DeepCli::parse_from(["--completions", shell], Vec::<(&str, &str)>::new()).unwrap()
            else {
                panic!("expected Exit for {shell}");
            };
            assert!(stdout.contains("migrate"), "{shell}:\n{stdout}");
            assert!(stdout.contains("dry-run"), "{shell}:\n{stdout}");
            assert!(
                !stdout.contains("--token"),
                "non-allow_cli secret advertised in {shell}:\n{stdout}"
            );
            if shell == "bash" {
                assert!(stdout.contains("_my_tool_completions()"), "{stdout}");
                assert!(stdout.contains("db:migrate"), "{stdout}");
            }
            if shell == "fish" {
                assert!(stdout.contains(r"C:\\db\'s"), "{stdout}");
            }
        }
    }

    // 4. Interactive prompting:
    //    - `Option<NestedStruct>` is NOT force-prompted when absent.
    //    - `PromptMode::Always` prompts even when root `interactive` is off, and `CI=0` allows it.
    //    - `FieldSpec.validator` re-prompts on `u16` overflow and custom `validate` failures.
    //    - Interactive subcommand selection loads `<PREFIX>_<SUB>__*` env vars before prompting!
    fn check_even_port(p: &u16) -> Result<(), String> {
        if p.is_multiple_of(2) {
            Ok(())
        } else {
            Err("port must be even".into())
        }
    }

    #[derive(Debug, PartialEq, Clic)]
    struct OptTls {
        cert: String,
    }
    #[derive(Debug, PartialEq, Clic)]
    enum InteractiveSub {
        Serve {
            #[clic(validate = check_even_port)]
            port: u16,
            host: String,
        },
    }
    #[derive(Debug, PartialEq, Clic)]
    #[clic(name = "iapp", interactive)]
    struct InteractiveApp {
        tls: Option<OptTls>,
        #[clic(subcommand)]
        cmd: InteractiveSub,
    }

    // Subcommand selected interactively -> `IAPP_SERVE__HOST` loaded from env automatically,
    // so only `port` is prompted; `99999` (u16 overflow) and `8081` (odd) both re-prompt until `8080`!
    let (mock, log) = MockPrompter::new([Some("serve"), Some("99999"), Some("8081"), Some("8080")]);
    let Outcome::Run(parsed) = InteractiveApp::parse_with(
        Vec::<&str>::new(),
        [("CI", "false"), ("IAPP_SERVE__HOST", "env-host")],
        ParseOptions::new().with_prompter(mock),
    )
    .unwrap() else {
        panic!("expected Run");
    };
    assert_eq!(parsed.value.tls, None);
    assert_eq!(
        parsed.value.cmd,
        InteractiveSub::Serve {
            port: 8080,
            host: "env-host".into(),
        }
    );
    let recorded = log.lock().unwrap();
    assert!(
        recorded
            .errors
            .iter()
            .any(|e| e.contains("port must be even")),
        "expected validator re-prompt error, got: {:?}",
        recorded.errors
    );
    assert_eq!(
        recorded.errors.len(),
        2,
        "expected 2 re-prompts (overflow + odd): {:?}",
        recorded.errors
    );

    // `PromptMode::Always` works even when root struct does NOT set `#[clic(interactive)]`.
    #[derive(Debug, PartialEq, Clic)]
    #[clic(name = "alwaysapp")]
    struct AlwaysPromptCli {
        #[clic(prompt = "Enter API key")]
        key: String,
    }
    let (mock, _) = MockPrompter::new([Some("my-key")]);
    let Outcome::Run(parsed) = AlwaysPromptCli::parse_with(
        Vec::<&str>::new(),
        [("CI", "0")],
        ParseOptions::new().with_prompter(mock),
    )
    .unwrap() else {
        panic!("expected Run");
    };
    assert_eq!(parsed.value.key, "my-key");
}

#[cfg(all(feature = "toml", feature = "json"))]
#[test]
fn print_config_toml_and_json_roundtrip_all_value_shapes() {
    #[derive(Debug, PartialEq, Clic)]
    struct NestedDefaults {
        #[clic(default = "127.0.0.1")]
        host: String,
        #[clic(default = 8080)]
        port: u16,
    }

    #[derive(Debug, PartialEq, Clic)]
    struct OptGroup {
        cert: String,
        #[clic(default = 30)]
        timeout: u32,
    }

    #[derive(Debug, PartialEq, Clic)]
    struct RouteRule {
        to: String,
        #[clic(default = false)]
        tls: bool,
    }

    #[derive(Debug, PartialEq, Clic)]
    enum Mode {
        Auto,
        Fixed { rate: u16 },
    }

    #[derive(Debug, PartialEq, Clic)]
    struct FlatMeta {
        #[clic(default = "default-tag")]
        tag: String,
    }

    #[derive(Debug, PartialEq, Clic)]
    struct CliOnlyGroup {
        #[clic(no_config)]
        ephemeral: Option<String>,
    }

    #[derive(Debug, PartialEq, Clic)]
    enum Sub {
        Run {
            #[clic(default = 4)]
            workers: u16,
            nested_sub: NestedDefaults,
        },
    }

    #[derive(Debug, PartialEq, Clic)]
    #[clic(name = "rtapp", remap("routes.web.to" => "web-to", exclusive))]
    struct RoundTripCli {
        #[clic(flatten)]
        verbosity: clic::Verbosity,
        #[clic(flatten)]
        flat: FlatMeta,
        #[clic(flatten)]
        color: clic::Color,
        #[clic(no_config)]
        cli_only_opt: Option<String>,
        #[clic(env_only)]
        env_only_opt: Option<String>,
        /// Nested struct whose only field is `no_config` must not emit an empty table.
        cli_group: CliOnlyGroup,
        /// All-defaulted nested struct must expand as a table, never `"default"`.
        nested: NestedDefaults,
        /// Optional group omitted -> must not emit `"default"`.
        opt_absent: Option<OptGroup>,
        /// Optional group populated.
        opt_present: Option<OptGroup>,
        /// Bare `#[clic(default)]` on `Option<String>` must not emit `"default"`.
        #[clic(default)]
        opt_str: Option<String>,
        #[clic(default)]
        routes: BTreeMap<String, RouteRule>,
        #[clic(default)]
        tags: Vec<String>,
        #[clic(default = ("localhost".into(), 443))]
        endpoint: (String, u16),
        #[clic(default = Mode::Auto)]
        mode: Mode,
        #[clic(subcommand)]
        sub: Sub,
    }

    let args = [
        "-vv",
        "--cli-only-opt=temp",
        "--cli-group.ephemeral=hidden-from-file",
        "--tag=prod.v1",
        "--color=always",
        "--opt-present.cert=ca.pem",
        "--web-to=10.0.0.1:80",
        "--routes.\"a.b\".to=10.0.0.2:80",
        "--routes.\"a.b\".tls=true",
        "--tags=one.two",
        "--tags=three",
        "--mode={ fixed = { rate = 42 } }",
        "run",
        "--workers=8",
    ];
    let env = [("RTAPP_ENV_ONLY_OPT", "runtime-only")];

    let Outcome::Run(original) = RoundTripCli::parse_from(args, env).unwrap() else {
        panic!("expected Run");
    };
    assert_eq!(original.value.verbosity.level(), clic::LogLevel::Debug);
    assert_eq!(original.value.cli_only_opt.as_deref(), Some("temp"));
    assert_eq!(original.value.env_only_opt.as_deref(), Some("runtime-only"));
    assert_eq!(
        original.value.cli_group.ephemeral.as_deref(),
        Some("hidden-from-file")
    );
    assert_eq!(original.value.nested.host, "127.0.0.1");
    assert_eq!(original.value.nested.port, 8080);
    assert_eq!(original.value.opt_absent, None);
    assert_eq!(original.value.opt_str, None);

    let dir = temp_dir("print-config-roundtrip");
    for (fmt, ext) in [("toml", "toml"), ("json", "json")] {
        let mut print_args = vec!["--print-config", fmt];
        print_args.extend(args);
        let Outcome::Exit { stdout, code, .. } = RoundTripCli::parse_from(print_args, env).unwrap()
        else {
            panic!("expected Exit for {fmt}");
        };
        assert_eq!(code, exit::OK);
        assert!(
            !stdout.contains("= \"default\"") && !stdout.contains(": \"default\""),
            "unexpected placeholder default in {fmt}:\n{stdout}"
        );
        // Restricted non-config fields (`verbose`, `no_config`, `env_only`, and
        // an empty non-config nested struct) must be omitted from generated configs.
        assert!(
            !stdout.contains("verbose =") && !stdout.contains("\"verbose\""),
            "CLI-only `verbose` leaked into {fmt} `--print-config`:\n{stdout}"
        );
        assert!(
            !stdout.contains("cli_only_opt")
                && !stdout.contains("env_only_opt")
                && !stdout.contains("cli_group")
                && !stdout.contains("ephemeral"),
            "non-config field leaked into {fmt} `--print-config`:\n{stdout}"
        );

        let path = dir.join(format!("out.{ext}"));
        fs::write(&path, &stdout).unwrap();
        let Outcome::Run(reloaded) = RoundTripCli::parse_with(
            ["-c", path.to_str().unwrap(), "run"],
            Vec::<(&str, &str)>::new(),
            ParseOptions::new().with_cwd(&dir),
        )
        .unwrap_or_else(|e| {
            panic!("failed to round-trip {fmt} `--print-config`:\n{stdout}\nerr: {e}")
        }) else {
            panic!("expected Run on {fmt} reload");
        };
        // Config-loadable fields (including resolved verbosity) match identically;
        // CLI/env-only fields reset to defaults.
        assert_eq!(
            reloaded.value.verbosity.level(),
            original.value.verbosity.level()
        );
        assert_eq!(reloaded.value.cli_only_opt, None);
        assert_eq!(reloaded.value.env_only_opt, None);
        assert_eq!(reloaded.value.cli_group.ephemeral, None);
        assert_eq!(reloaded.value.flat, original.value.flat);
        assert_eq!(reloaded.value.color, original.value.color);
        assert_eq!(reloaded.value.nested, original.value.nested);
        assert_eq!(reloaded.value.opt_absent, original.value.opt_absent);
        assert_eq!(reloaded.value.opt_present, original.value.opt_present);
        assert_eq!(reloaded.value.opt_str, original.value.opt_str);
        assert_eq!(reloaded.value.routes, original.value.routes);
        assert_eq!(reloaded.value.tags, original.value.tags);
        assert_eq!(reloaded.value.endpoint, original.value.endpoint);
        assert_eq!(reloaded.value.mode, original.value.mode);
        assert_eq!(reloaded.value.sub, original.value.sub);
    }

    let _ = fs::remove_dir_all(&dir);
}

#[cfg(all(feature = "toml", feature = "json"))]
#[test]
fn secret_redaction_configurable_marker_and_placeholder_detection() {
    #[derive(Debug, Clic)]
    #[clic(name = "secdef")]
    struct DefaultMarkerCli {
        #[clic(flatten)]
        verbosity: clic::Verbosity,
        #[clic(env = "SECDEF_TOKEN")]
        token: Secret<String>,
        #[clic(default)]
        tokens: Vec<Secret<String>>,
        #[clic(default = ("pub".into(), Secret::new("def-secret".into())))]
        pair: (String, Secret<String>),
        #[clic(env = "SECDEF_PIN")]
        pin: Option<Secret<u16>>,
    }

    let dir = temp_dir("secret-redaction-placeholder");
    let env = [
        ("SECDEF_TOKEN", "real-secret-value"),
        ("SECDEF_TOKENS", "[\"s1\", \"s2\"]"),
        ("SECDEF_PIN", "4242"),
    ];

    for (fmt, ext) in [("toml", "toml"), ("json", "json")] {
        let Outcome::Exit { stdout, code, .. } =
            DefaultMarkerCli::parse_from(["-vv", "--print-config", fmt], env).unwrap()
        else {
            panic!("expected Exit for {fmt}");
        };
        assert_eq!(code, exit::OK);
        assert!(!stdout.contains("real-secret-value"), "{fmt}:\n{stdout}");
        assert!(!stdout.contains("def-secret"), "{fmt}:\n{stdout}");
        assert!(!stdout.contains("4242"), "{fmt}:\n{stdout}");
        assert!(stdout.contains("<redacted>"), "{fmt}:\n{stdout}");
        assert!(
            !stdout.contains("verbose =") && !stdout.contains("\"verbose\""),
            "CLI-only `verbose` leaked into {fmt}:\n{stdout}"
        );

        let path = dir.join(format!("default.{ext}"));
        fs::write(&path, &stdout).unwrap();

        // Reloading the printed config WITHOUT overriding secrets must fail with
        // Validation errors pointing to the config file provenance (including for `Secret<u16>`).
        let err = DefaultMarkerCli::parse_with(
            ["-c", path.to_str().unwrap()],
            Vec::<(&str, &str)>::new(),
            ParseOptions::new().with_cwd(&dir),
        )
        .unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Validation, "{fmt}: {err}");
        let msg = err.to_string();
        assert!(
            msg.contains("redaction placeholder `<redacted>`"),
            "{fmt}: {msg}"
        );
        assert!(msg.contains(&format!("default.{ext}:")), "{fmt}: {msg}");
        assert!(msg.contains("`token`"), "{fmt}: {msg}");
        assert!(msg.contains("`pin`"), "{fmt}: {msg}");

        // Overriding the redacted config fields via env succeeds cleanly.
        let Outcome::Run(reloaded) = DefaultMarkerCli::parse_with(
            ["-c", path.to_str().unwrap()],
            [
                ("SECDEF_TOKEN", "fresh-token"),
                ("SECDEF_TOKENS", "[\"t1\"]"),
                ("SECDEF_PAIR", "[\"pub\", \"fresh-pair\"]"),
                ("SECDEF_PIN", "9001"),
            ],
            ParseOptions::new().with_cwd(&dir),
        )
        .unwrap_or_else(|e| panic!("expected env override to succeed in {fmt}: {e}")) else {
            panic!("expected Run");
        };
        assert_eq!(reloaded.value.token.expose(), "fresh-token");
        assert_eq!(reloaded.value.tokens.len(), 1);
        assert_eq!(reloaded.value.tokens[0].expose(), "t1");
        assert_eq!(reloaded.value.pair.1.expose(), "fresh-pair");
        assert_eq!(*reloaded.value.pin.unwrap().expose(), 9001);
    }

    // Custom `#[clic(redacted = "__MASK__")]`:
    // - renders `__MASK__` in `--help`, `--print-default-config`, and `--print-config`
    // - allows loading a real secret literally equal to `"<redacted>"`
    // - rejects `"__MASK__"` from config, env, `allow_cli`, and interactive prompt (re-prompting).
    #[derive(Debug, Clic)]
    #[clic(name = "seccust", interactive, redacted = "__MASK__")]
    struct CustomMarkerCli {
        /// API token
        #[clic(allow_cli, default = Secret::new("initial".into()))]
        token: Secret<String>,
        /// Required key
        key: Secret<String>,
    }

    let Outcome::Exit { stdout: help, .. } =
        CustomMarkerCli::parse_from(["--help"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected help Exit");
    };
    assert!(help.contains("default: __MASK__"), "{help}");
    assert!(!help.contains("initial"), "{help}");

    let Outcome::Exit {
        stdout: def_toml, ..
    } = CustomMarkerCli::parse_from(["--print-default-config"], Vec::<(&str, &str)>::new())
        .unwrap()
    else {
        panic!("expected default config Exit");
    };
    assert!(def_toml.contains("token = \"__MASK__\""), "{def_toml}");
    assert!(!def_toml.contains("<redacted>"), "{def_toml}");

    // Real secret literally equal to `"<redacted>"` is accepted when custom marker is `"__MASK__"`.
    let Outcome::Run(literal_ok) =
        CustomMarkerCli::parse_from(["--token", "<redacted>"], [("SECCUST_KEY", "<redacted>")])
            .unwrap()
    else {
        panic!("expected Run");
    };
    assert_eq!(literal_ok.value.token.expose(), "<redacted>");
    assert_eq!(literal_ok.value.key.expose(), "<redacted>");

    // `--print-config` uses `"__MASK__"` and rejects it when loaded back from CLI or env.
    let Outcome::Exit {
        stdout: cust_toml, ..
    } = CustomMarkerCli::parse_from(
        ["--token", "<redacted>", "--print-config"],
        [("SECCUST_KEY", "<redacted>")],
    )
    .unwrap()
    else {
        panic!("expected Exit");
    };
    assert!(cust_toml.contains("token = \"__MASK__\""), "{cust_toml}");
    assert!(cust_toml.contains("key = \"__MASK__\""), "{cust_toml}");

    let cli_err =
        CustomMarkerCli::parse_from(["--token", "__MASK__"], [("SECCUST_KEY", "ok")]).unwrap_err();
    assert_eq!(cli_err.kind(), ErrorKind::Validation);
    assert!(cli_err.to_string().contains("__MASK__"), "{cli_err}");

    let env_err =
        CustomMarkerCli::parse_from(Vec::<&str>::new(), [("SECCUST_KEY", "__MASK__")]).unwrap_err();
    assert_eq!(env_err.kind(), ErrorKind::Validation);
    assert!(env_err.to_string().contains("__MASK__"), "{env_err}");

    // Interactive prompt re-prompts when the user enters the custom redaction placeholder.
    let (mock, log) = MockPrompter::new([Some("__MASK__"), Some("real-prompted-key")]);
    let Outcome::Run(prompted) = CustomMarkerCli::parse_with(
        Vec::<&str>::new(),
        Vec::<(&str, &str)>::new(),
        ParseOptions::new().with_prompter(mock),
    )
    .unwrap() else {
        panic!("expected Run");
    };
    assert_eq!(prompted.value.key.expose(), "real-prompted-key");
    let rec = log.lock().unwrap();
    assert!(
        rec.errors
            .iter()
            .any(|e| e.contains("redaction placeholder `__MASK__`")),
        "expected interactive re-prompt error for custom placeholder: {:?}",
        rec.errors
    );

    let _ = fs::remove_dir_all(&dir);
}

#[cfg(all(feature = "interactive", unix))]
#[test]
fn terminal_prompter_secret_no_echo_and_ctrl_c_restores_echo_and_cancels() {
    #[derive(Debug, Clic)]
    #[clic(name = "ptysecret", interactive)]
    struct PtySecretCli {
        /// Password
        password: Secret<String>,
    }

    #[derive(Debug, Clic)]
    #[clic(name = "ptyline", interactive)]
    struct PtyLineCli {
        /// Username
        username: String,
    }

    #[cfg(feature = "toml")]
    #[derive(Debug, Clic)]
    #[clic(name = "ptypiped", interactive)]
    struct PtyPipedCli {
        /// Username
        username: String,
        /// Password
        password: Secret<String>,
    }

    if let Ok(mode) = std::env::var("CLIC_PTY_CHILD") {
        let opts = ParseOptions::new().with_prompter(clic::TerminalPrompter::new());
        let empty_args = Vec::<&str>::new();
        let empty_env = Vec::<(&str, &str)>::new();
        match mode.as_str() {
            "secret_ctrl_c" => match PtySecretCli::parse_with(empty_args, empty_env, opts) {
                Err(err) if err.kind() == ErrorKind::Cancelled => std::process::exit(0),
                other => {
                    eprintln!("unexpected secret_ctrl_c result: {other:?}");
                    std::process::exit(41);
                }
            },
            "line_ctrl_c" => match PtyLineCli::parse_with(empty_args, empty_env, opts) {
                Err(err) if err.kind() == ErrorKind::Cancelled => std::process::exit(0),
                other => {
                    eprintln!("unexpected line_ctrl_c result: {other:?}");
                    std::process::exit(42);
                }
            },
            "secret_ok" => match PtySecretCli::parse_with(empty_args, empty_env, opts) {
                Ok(Outcome::Run(parsed)) if parsed.value.password.expose() == "s3cr3t!pass" => {
                    std::process::exit(0)
                }
                other => {
                    eprintln!("unexpected secret_ok result: {other:?}");
                    std::process::exit(43);
                }
            },
            #[cfg(feature = "toml")]
            "piped_stdin_dev_tty_secret" => {
                match PtyPipedCli::parse_with(["-c", "toml:-"], empty_env, opts) {
                    Ok(Outcome::Run(parsed))
                        if parsed.value.username == "alice"
                            && parsed.value.password.expose() == "tty!s3cr3t" =>
                    {
                        std::process::exit(0)
                    }
                    other => {
                        eprintln!("unexpected piped_stdin_dev_tty_secret result: {other:?}");
                        std::process::exit(47);
                    }
                }
            }
            "secret_sigtstp_resume" => {
                match PtySecretCli::parse_with(empty_args, empty_env, opts) {
                    Ok(Outcome::Run(parsed))
                        if parsed.value.password.expose() == "resumed!pass" =>
                    {
                        std::process::exit(0)
                    }
                    other => {
                        eprintln!("unexpected secret_sigtstp_resume result: {other:?}");
                        std::process::exit(45);
                    }
                }
            }
            "secret_sigterm" | "secret_sighup" => {
                let _ = PtySecretCli::parse_with(empty_args, empty_env, opts);
                std::process::exit(46);
            }
            other => {
                eprintln!("unknown CLIC_PTY_CHILD mode: {other}");
                std::process::exit(44);
            }
        }
    }

    let exe = std::env::current_exe().unwrap();
    let test_name = "terminal_prompter_secret_no_echo_and_ctrl_c_restores_echo_and_cancels";
    let driver = r#"
import fcntl, os, pty, select, signal, subprocess, sys, termios, time

exe, test_name = sys.argv[1], sys.argv[2]

def run_case(mode, prompt_marker, expect_no_echo, send_bytes, forbid_bytes=None, piped_stdin=None):
    master, slave = pty.openpty()
    pipe_r = None
    try:
        attrs = termios.tcgetattr(slave)
        attrs[3] |= (termios.ECHO | termios.ISIG | termios.ICANON)
        termios.tcsetattr(slave, termios.TCSANOW, attrs)

        env = os.environ.copy()
        env.pop("CI", None)
        env["CLIC_PTY_CHILD"] = mode

        if piped_stdin is not None:
            pipe_r, pipe_w = os.pipe()
            os.write(pipe_w, piped_stdin)
            os.close(pipe_w)

        def setup_ctty():
            os.setsid()
            fcntl.ioctl(slave, termios.TIOCSCTTY, 0)

        # Keep the PTY session leader alive until ECHO is checked after child
        # exit: macOS revokes `slave` fds as soon as the session leader exits.
        wrapper = (
            "import signal, subprocess, sys, termios; "
            "signal.signal(signal.SIGINT, lambda *_: None); "
            "rc = subprocess.call(sys.argv[1:]); "
            "echo = bool(termios.tcgetattr(2)[3] & termios.ECHO); "
            "sys.exit(99 if not echo else rc)"
        )
        proc = subprocess.Popen(
            [sys.executable, "-c", wrapper, exe, "--exact", test_name, "--nocapture"],
            stdin=pipe_r if pipe_r is not None else slave,
            stdout=slave,
            stderr=slave,
            env=env,
            preexec_fn=setup_ctty,
            close_fds=True,
        )
        if pipe_r is not None:
            os.close(pipe_r)
            pipe_r = None

        buf = bytearray()
        deadline = time.monotonic() + 5.0
        while prompt_marker not in buf:
            rem = deadline - time.monotonic()
            if rem <= 0:
                proc.kill()
                raise AssertionError(f"{mode}: timed out waiting for {prompt_marker!r}, got {bytes(buf)!r}")
            r, _, _ = select.select([master], [], [], min(rem, 0.2))
            if r:
                try:
                    chunk = os.read(master, 4096)
                    if not chunk:
                        break
                    buf.extend(chunk)
                except OSError:
                    break

        echo_during = bool(termios.tcgetattr(slave)[3] & termios.ECHO)
        if expect_no_echo and echo_during:
            proc.kill()
            raise AssertionError(f"{mode}: expected ECHO off during secret prompt")

        os.write(master, send_bytes)

        deadline = time.monotonic() + 5.0
        while proc.poll() is None:
            rem = deadline - time.monotonic()
            if rem <= 0:
                proc.kill()
                raise AssertionError(f"{mode}: child hung after sending {send_bytes!r}, output={bytes(buf)!r}")
            r, _, _ = select.select([master], [], [], min(rem, 0.1))
            if r:
                try:
                    chunk = os.read(master, 4096)
                    if chunk:
                        buf.extend(chunk)
                except OSError:
                    break

        while True:
            r, _, _ = select.select([master], [], [], 0.05)
            if not r:
                break
            try:
                chunk = os.read(master, 4096)
                if not chunk:
                    break
                buf.extend(chunk)
            except OSError:
                break

        if proc.returncode == 99:
            raise AssertionError(f"{mode}: terminal ECHO was left disabled after exit!")
        if proc.returncode != 0:
            raise AssertionError(f"{mode}: expected exit 0, got {proc.returncode}; output={bytes(buf)!r}")
        if forbid_bytes and forbid_bytes in buf:
            raise AssertionError(f"{mode}: secret bytes leaked to PTY output: {bytes(buf)!r}")
    finally:
        if pipe_r is not None:
            os.close(pipe_r)
        os.close(master)
        os.close(slave)

def run_signal_case(mode, sig_num, resume_secret=None):
    master, slave = pty.openpty()
    try:
        attrs = termios.tcgetattr(slave)
        attrs[3] |= (termios.ECHO | termios.ISIG | termios.ICANON)
        termios.tcsetattr(slave, termios.TCSANOW, attrs)

        env = os.environ.copy()
        env.pop("CI", None)
        env["CLIC_PTY_CHILD"] = mode

        def setup_ctty():
            os.setsid()
            fcntl.ioctl(slave, termios.TIOCSCTTY, 0)

        # Spawn child directly inside its own PTY session while parent holds `slave` open
        # on Linux/macOS; for SIGTSTP/SIGTERM/SIGHUP test via a wrapper leader so macOS
        # keeps `slave` open after child termination.
        wrapper = (
            "import os, signal, subprocess, sys, termios, time\n"
            "sig_num = int(sys.argv[1])\n"
            "resume = sys.argv[2]\n"
            "for s in (signal.SIGTSTP, signal.SIGTERM, signal.SIGHUP, signal.SIGTTOU, signal.SIGTTIN):\n"
            "    signal.signal(s, signal.SIG_IGN)\n"
            "def setup_child():\n"
            "    os.setpgrp()\n"
            "    os.tcsetpgrp(0, os.getpid())\n"
            "    for s in (signal.SIGTSTP, signal.SIGTERM, signal.SIGHUP, signal.SIGTTOU, signal.SIGTTIN):\n"
            "        signal.signal(s, signal.SIG_DFL)\n"
            "p = subprocess.Popen(sys.argv[3:], preexec_fn=setup_child)\n"
            "deadline = time.monotonic() + 5.0\n"
            "while bool(termios.tcgetattr(0)[3] & termios.ECHO):\n"
            "    if time.monotonic() > deadline: sys.exit(80)\n"
            "    time.sleep(0.01)\n"
            "os.kill(p.pid, sig_num)\n"
            "if resume:\n"
            "    pid, st = os.waitpid(p.pid, os.WUNTRACED)\n"
            "    if not os.WIFSTOPPED(st): sys.exit(81)\n"
            "    if not bool(termios.tcgetattr(0)[3] & termios.ECHO): sys.exit(82)\n"
            "    os.kill(p.pid, signal.SIGCONT)\n"
            "    deadline = time.monotonic() + 5.0\n"
            "    while bool(termios.tcgetattr(0)[3] & termios.ECHO):\n"
            "        if time.monotonic() > deadline: sys.exit(83)\n"
            "        time.sleep(0.01)\n"
            "    os.write(2, b'__RESUMED__')\n"
            "    rc = p.wait()\n"
            "    if not bool(termios.tcgetattr(0)[3] & termios.ECHO): sys.exit(84)\n"
            "    sys.exit(rc)\n"
            "else:\n"
            "    pid, st = os.waitpid(p.pid, 0)\n"
            "    if not os.WIFSIGNALED(st) or os.WTERMSIG(st) != sig_num: sys.exit(85)\n"
            "    if not bool(termios.tcgetattr(0)[3] & termios.ECHO): sys.exit(86)\n"
            "    sys.exit(0)\n"
        )
        proc = subprocess.Popen(
            [sys.executable, "-c", wrapper, str(sig_num), resume_secret or "", exe, "--exact", test_name, "--nocapture"],
            stdin=slave,
            stdout=slave,
            stderr=slave,
            env=env,
            preexec_fn=setup_ctty,
            close_fds=True,
        )

        buf = bytearray()
        if resume_secret:
            deadline = time.monotonic() + 5.0
            while b"__RESUMED__" not in buf:
                rem = deadline - time.monotonic()
                if rem <= 0:
                    proc.kill()
                    raise AssertionError(f"{mode}: timed out waiting for resume marker, got {bytes(buf)!r}")
                r, _, _ = select.select([master], [], [], min(rem, 0.1))
                if r:
                    try:
                        chunk = os.read(master, 4096)
                        if not chunk:
                            break
                        buf.extend(chunk)
                    except OSError:
                        break
            os.write(master, resume_secret.encode() + b"\n")

        deadline = time.monotonic() + 5.0
        while proc.poll() is None:
            rem = deadline - time.monotonic()
            if rem <= 0:
                proc.kill()
                raise AssertionError(f"{mode}: timed out waiting for exit, got {bytes(buf)!r}")
            r, _, _ = select.select([master], [], [], min(rem, 0.1))
            if r:
                try:
                    chunk = os.read(master, 4096)
                    if chunk:
                        buf.extend(chunk)
                except OSError:
                    break

        if proc.returncode != 0:
            raise AssertionError(f"{mode}: failed with code {proc.returncode}; output={bytes(buf)!r}")
        if resume_secret and resume_secret.encode() in buf:
            raise AssertionError(f"{mode}: resumed secret leaked to PTY output: {bytes(buf)!r}")
    finally:
        os.close(master)
        os.close(slave)

run_case("secret_ctrl_c", b"Password", True, b"\x03")
run_case("line_ctrl_c", b"Username", False, b"\x03")
run_case("secret_ok", b"Password", True, b"s3cr3t!pass\n", forbid_bytes=b"s3cr3t!pass")
if os.environ.get("CLIC_TEST_TOML") == "1":
    run_case(
        "piped_stdin_dev_tty_secret",
        b"Password",
        True,
        b"tty!s3cr3t\n",
        forbid_bytes=b"tty!s3cr3t",
        piped_stdin=b'username = "alice"\n',
    )
run_signal_case("secret_sigtstp_resume", int(signal.SIGTSTP), resume_secret="resumed!pass")
run_signal_case("secret_sigterm", int(signal.SIGTERM))
run_signal_case("secret_sighup", int(signal.SIGHUP))
"#;

    let mut cmd = std::process::Command::new("python3");
    cmd.arg("-c").arg(driver).arg(&exe).arg(test_name);
    #[cfg(feature = "toml")]
    cmd.env("CLIC_TEST_TOML", "1");
    let output = cmd
        .output()
        .expect("python3 must be available to run Unix PTY Ctrl-C verification");
    assert!(
        output.status.success(),
        "PTY verification failed (status={:?}):\nstdout: {}\nstderr: {}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
}

#[cfg(all(feature = "toml", feature = "json"))]
#[test]
fn config_error_snippets_never_leak_same_line_or_syntax_secrets() {
    #[derive(Debug, Clic)]
    struct Db {
        password: Secret<String>,
        port: u16,
    }

    #[derive(Debug, Clic)]
    #[clic(name = "sec-err")]
    struct SecApp {
        db: Db,
        #[clic(default = 80)]
        other_port: u16,
    }

    let dir = temp_dir("sec-snippets");

    // 1. TOML inline table: sibling error on same line as secret must not echo the secret,
    //    while a non-secret line error in the same file still keeps its snippet.
    let toml_inline = dir.join("inline.toml");
    fs::write(
        &toml_inline,
        "db = { password = \"hunter2\", port = 99999 }\nother_port = 99999\n",
    )
    .unwrap();
    let err = SecApp::parse_from(
        ["-c", toml_inline.to_str().unwrap()],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap_err();
    let rendered = err.to_string();
    assert!(!rendered.contains("hunter2"), "secret leaked:\n{rendered}");
    assert!(rendered.contains("inline.toml:1"), "{rendered}");
    assert!(rendered.contains("2 | other_port = 99999"), "{rendered}");

    // 2. Single-line JSON: sibling error on same line as secret must not echo the secret.
    let json_inline = dir.join("inline.json");
    fs::write(
        &json_inline,
        "{\"db\":{\"password\":\"hunter2\",\"port\":99999}}\n",
    )
    .unwrap();
    let err_json = SecApp::parse_from(
        ["-c", json_inline.to_str().unwrap()],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap_err();
    let rendered_json = err_json.to_string();
    assert!(
        !rendered_json.contains("hunter2"),
        "secret leaked:\n{rendered_json}"
    );
    assert!(rendered_json.contains("inline.json:1"), "{rendered_json}");

    // 3. Syntax errors on secret lines in TOML and JSON must not echo the secret.
    let toml_syn = dir.join("syn.toml");
    fs::write(&toml_syn, "db = { password = \"hunter2\", port = ]\n").unwrap();
    let err_syn_toml = SecApp::parse_from(
        ["-c", toml_syn.to_str().unwrap()],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap_err();
    let rendered_syn_toml = err_syn_toml.to_string();
    assert!(
        !rendered_syn_toml.contains("hunter2"),
        "secret leaked:\n{rendered_syn_toml}"
    );
    assert!(
        rendered_syn_toml.contains("syn.toml:1"),
        "{rendered_syn_toml}"
    );

    let json_syn = dir.join("syn.json");
    fs::write(&json_syn, "{\"db\":{\"password\":\"hunter2\",\"port\":}}\n").unwrap();
    let err_syn_json = SecApp::parse_from(
        ["-c", json_syn.to_str().unwrap()],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap_err();
    let rendered_syn_json = err_syn_json.to_string();
    assert!(
        !rendered_syn_json.contains("hunter2"),
        "secret leaked:\n{rendered_syn_json}"
    );
    assert!(
        rendered_syn_json.contains("syn.json:1"),
        "{rendered_syn_json}"
    );

    #[cfg(feature = "yaml")]
    {
        let yaml_inline = dir.join("inline.yaml");
        fs::write(&yaml_inline, "db: { password: \"hunter2\", port: 99999 }\n").unwrap();
        let err_yaml = SecApp::parse_from(
            ["-c", yaml_inline.to_str().unwrap()],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap_err();
        let rendered_yaml = err_yaml.to_string();
        assert!(
            !rendered_yaml.contains("hunter2"),
            "secret leaked:\n{rendered_yaml}"
        );
        assert!(rendered_yaml.contains("inline.yaml:1"), "{rendered_yaml}");
    }

    let _ = fs::remove_dir_all(&dir);
}

#[cfg(all(feature = "toml", feature = "json"))]
#[test]
fn evaluated_default_expressions_render_values_in_help_templates_and_print_config() {
    const DEFAULT_NAME: &str = "my-service";
    const BASE_PORT: u16 = 8080;

    #[derive(Debug, PartialEq, Clic)]
    enum Mode {
        Fast,
        Safe,
    }

    #[derive(Debug, PartialEq, Clic)]
    #[clic(name = "evaldef")]
    struct EvalDef {
        #[clic(default = DEFAULT_NAME.to_owned())]
        name: String,
        #[clic(default = BASE_PORT)]
        port: u16,
        #[clic(default = 1 << 4)]
        workers: u16,
        #[clic(default = 0xFF)]
        mask: u16,
        #[clic(default = vec![10, 20])]
        ports: Vec<u16>,
        #[clic(default = Mode::Fast)]
        mode: Mode,
        #[clic(default = Some("opt-val".to_owned()))]
        note: Option<String>,
        #[clic(default)]
        unset_opt: Option<String>,
    }

    // 1. `--help` prints evaluated values, not Rust source text.
    let Outcome::Exit { stdout: help, .. } =
        EvalDef::parse_from(["--help"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected help");
    };
    assert!(help.contains("[default: my-service;"), "{help}");
    assert!(!help.contains("DEFAULT_NAME"), "{help}");
    assert!(help.contains("[default: 8080;"), "{help}");
    assert!(help.contains("[default: 16;"), "{help}");
    assert!(help.contains("[default: 255;"), "{help}");
    assert!(help.contains("[default: [10, 20];"), "{help}");
    assert!(help.contains("[default: fast;"), "{help}");
    assert!(help.contains("[default: opt-val;"), "{help}");

    // 2. `--print-default-config` and `--print-config` (TOML + JSON) emit exact values
    //    and reload cleanly to identical structs.
    let dir = temp_dir("eval-defaults");
    let Outcome::Run(expected) =
        EvalDef::parse_from(Vec::<&str>::new(), Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected Run");
    };
    for (flag, fmt, ext) in [
        ("--print-config", "toml", "toml"),
        ("--print-config", "json", "json"),
        ("--print-default-config", "toml", "toml"),
        ("--print-default-config", "json", "json"),
    ] {
        let Outcome::Exit { stdout, .. } =
            EvalDef::parse_from([flag, fmt], Vec::<(&str, &str)>::new()).unwrap()
        else {
            panic!("expected exit for {flag} {fmt}");
        };
        assert!(!stdout.contains("DEFAULT_NAME"), "{flag} {fmt}:\n{stdout}");
        assert!(!stdout.contains("1 << 4"), "{flag} {fmt}:\n{stdout}");
        assert!(stdout.contains("my-service"), "{flag} {fmt}:\n{stdout}");
        assert!(stdout.contains("8080"), "{flag} {fmt}:\n{stdout}");
        assert!(stdout.contains("16"), "{flag} {fmt}:\n{stdout}");
        assert!(stdout.contains("255"), "{flag} {fmt}:\n{stdout}");
        let path = dir.join(format!("{flag}_{fmt}.{ext}"));
        fs::write(&path, &stdout).unwrap();
        let Outcome::Run(reloaded) =
            EvalDef::parse_from(["-c", path.to_str().unwrap()], Vec::<(&str, &str)>::new())
                .unwrap()
        else {
            panic!("expected Run reloading {flag} {fmt}");
        };
        assert_eq!(reloaded.value, expected.value, "mismatch for {flag} {fmt}");
    }
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(all(feature = "toml", feature = "json"))]
#[test]
fn print_config_preserves_verbosity_flags_with_provenance_and_roundtrips() {
    #[derive(Debug, PartialEq, Clic)]
    #[clic(name = "vapp")]
    struct VApp {
        #[clic(flatten)]
        verbosity: clic::Verbosity,
    }

    let dir = temp_dir("verbosity-print");
    for (flag, expected_str, expected_level) in [
        ("-v", "info", clic::LogLevel::Info),
        ("-vv", "debug", clic::LogLevel::Debug),
        ("-vvv", "trace", clic::LogLevel::Trace),
        ("-q", "quiet", clic::LogLevel::Quiet),
    ] {
        for (fmt, ext) in [("toml", "toml"), ("json", "json")] {
            let Outcome::Exit { stdout, .. } =
                VApp::parse_from([flag, "--print-config", fmt], Vec::<(&str, &str)>::new())
                    .unwrap()
            else {
                panic!("expected print-config exit");
            };
            assert!(
                stdout.contains(expected_str),
                "{flag} {fmt} missing `{expected_str}`:\n{stdout}"
            );
            if fmt == "toml" {
                let expected_prov = if flag == "-q" { "-q" } else { "-v" };
                assert!(
                    stdout.contains(&format!(
                        "verbosity = \"{expected_str}\"  # from cli {expected_prov}"
                    )),
                    "{flag} toml:\n{stdout}"
                );
            }
            let file = dir.join(format!("{expected_str}.{ext}"));
            fs::write(&file, &stdout).unwrap();
            let Outcome::Run(reloaded) =
                VApp::parse_from(["-c", file.to_str().unwrap()], Vec::<(&str, &str)>::new())
                    .unwrap()
            else {
                panic!("expected Run");
            };
            assert_eq!(
                reloaded.value.verbosity.level(),
                expected_level,
                "{flag} {fmt}"
            );
        }
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn interactive_fails_before_prompting_when_required_field_cannot_be_prompted() {
    #[derive(Debug, PartialEq, Clic)]
    #[clic(name = "unpromptable", interactive)]
    struct MapApp {
        name: String,
        token: Secret<String>,
        labels: BTreeMap<String, String>,
    }

    // 1. Missing required map fails before issuing a single prompt (secret never asked).
    let (mock, log) = MockPrompter::new([Some("alice"), Some("super-secret")]);
    let err = MapApp::parse_with(
        Vec::<&str>::new(),
        Vec::<(&str, &str)>::new(),
        ParseOptions::new().with_prompter(mock),
    )
    .unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Deserialize);
    assert!(err.to_string().contains("labels"), "{err}");
    assert!(
        log.lock().unwrap().prompts.is_empty(),
        "must not prompt when an unpromptable required field is missing: {:?}",
        log.lock().unwrap().prompts
    );

    // 2. Providing the unpromptable map lets interactive prompting complete normally.
    #[cfg(any(feature = "toml", feature = "json"))]
    {
        let (mock, log) = MockPrompter::new([Some("alice"), Some("super-secret")]);
        let Outcome::Run(parsed) = MapApp::parse_with(
            ["--labels", "env=prod"],
            Vec::<(&str, &str)>::new(),
            ParseOptions::new().with_prompter(mock),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(parsed.value.name, "alice");
        assert_eq!(parsed.value.token.expose(), "super-secret");
        assert_eq!(
            parsed.value.labels.get("env").map(String::as_str),
            Some("prod")
        );
        assert_eq!(log.lock().unwrap().prompts.len(), 2);
    }

    // 3. Required `no_prompt` or `Map` field missing also fails with 0 prompts.
    #[derive(Debug, PartialEq, Clic)]
    #[clic(name = "no-prompt-req", interactive)]
    struct BlockedReqApp {
        name: String,
        #[clic(no_prompt)]
        non_interactive_id: String,
        labels: BTreeMap<String, String>,
    }

    let (mock, log) = MockPrompter::new([Some("alice")]);
    let err = BlockedReqApp::parse_with(
        Vec::<&str>::new(),
        Vec::<(&str, &str)>::new(),
        ParseOptions::new().with_prompter(mock),
    )
    .unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Deserialize);
    let msg = err.to_string();
    assert!(msg.contains("non_interactive_id"), "{msg}");
    assert!(msg.contains("labels"), "{msg}");
    assert!(log.lock().unwrap().prompts.is_empty());

    // 4. Interactive subcommand selection stops before prompting subcommand fields
    //    if the chosen subcommand has an unpromptable required field.
    #[derive(Debug, PartialEq, Clic)]
    enum SubCmd {
        Deploy {
            target: String,
            meta: BTreeMap<String, String>,
        },
    }

    #[derive(Debug, PartialEq, Clic)]
    #[clic(name = "sub-unprompt", interactive)]
    struct SubUnpromptApp {
        #[clic(subcommand)]
        cmd: SubCmd,
    }

    let (mock, log) = MockPrompter::new([Some("deploy"), Some("prod")]);
    let err = SubUnpromptApp::parse_with(
        Vec::<&str>::new(),
        Vec::<(&str, &str)>::new(),
        ParseOptions::new().with_prompter(mock),
    )
    .unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Deserialize);
    assert!(err.to_string().contains("meta"), "{err}");
    // Only the subcommand choice prompt ran; `target` was never prompted.
    let log_guard = log.lock().unwrap();
    assert_eq!(
        log_guard.prompts.len(),
        1,
        "expected only subcommand prompt: {:?}",
        log_guard.prompts
    );
    assert!(
        log_guard.prompts[0].0.contains("Command"),
        "{:?}",
        log_guard.prompts
    );
}

#[cfg(all(feature = "toml", feature = "json"))]
#[test]
fn print_config_sanitizes_control_chars_and_handles_extreme_and_non_finite_floats() {
    #[derive(Debug, PartialEq, Clic)]
    #[clic(name = "reload-edge")]
    struct EdgeApp {
        #[clic(default = "ok")]
        text: String,
        #[clic(default = 0.0)]
        val: f64,
    }

    let dir = temp_dir("print-edge");

    // 1. Control characters in CLI values (including NUL-free ESC, BEL, BS, DEL, CR, LF)
    //    must produce valid TOML comments and reload identically.
    let weird = "line1\x07\x08\x1b[31m\x7f\r\nline2\tok";
    let flag = format!("--text={weird}");
    let Outcome::Exit { stdout, .. } = EdgeApp::parse_from(
        [flag.as_str(), "--print-config", "toml"],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap() else {
        panic!("expected print-config exit");
    };
    let toml_file = dir.join("ctrl.toml");
    fs::write(&toml_file, &stdout).unwrap();
    let Outcome::Run(reloaded) = EdgeApp::parse_from(
        ["-c", toml_file.to_str().unwrap()],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap() else {
        panic!("expected Run");
    };
    assert_eq!(reloaded.value.text, weird);

    // 2. Extreme finite floats (including 1e300, f64::MAX, f64::MIN_POSITIVE) round-trip
    //    through both JSON and TOML `--print-config`.
    for raw in [
        "1e300",
        "-1e300",
        "1.7976931348623157e308",
        "2.2250738585072014e-308",
        "0.0",
    ] {
        let expected: f64 = raw.parse().unwrap();
        for (fmt, ext) in [("json", "json"), ("toml", "toml")] {
            let Outcome::Exit { stdout, .. } = EdgeApp::parse_from(
                ["--val", raw, "--print-config", fmt],
                Vec::<(&str, &str)>::new(),
            )
            .unwrap() else {
                panic!("expected print-config exit");
            };
            let file = dir.join(format!("float-{fmt}.{ext}"));
            fs::write(&file, &stdout).unwrap();
            let Outcome::Run(reloaded) =
                EdgeApp::parse_from(["-c", file.to_str().unwrap()], Vec::<(&str, &str)>::new())
                    .unwrap()
            else {
                panic!("expected Run");
            };
            assert_eq!(reloaded.value.val, expected, "{raw} via {fmt}:\n{stdout}");
        }
    }

    // 3. Non-finite floats (`inf`, `-inf`, `NaN`) round-trip through TOML, and fail
    //    explicitly with `ErrorKind::Operation` when rendered as JSON (never `null`).
    for raw in ["inf", "-inf", "NaN"] {
        let Outcome::Exit { stdout, .. } = EdgeApp::parse_from(
            ["--val", raw, "--print-config", "toml"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected TOML print-config exit");
        };
        let toml_path = dir.join("nonfinite.toml");
        fs::write(&toml_path, &stdout).unwrap();
        let Outcome::Run(reloaded) = EdgeApp::parse_from(
            ["-c", toml_path.to_str().unwrap()],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        if raw == "NaN" {
            assert!(reloaded.value.val.is_nan(), "{stdout}");
        } else if raw == "inf" {
            assert!(reloaded.value.val.is_infinite() && reloaded.value.val.is_sign_positive());
        } else {
            assert!(reloaded.value.val.is_infinite() && reloaded.value.val.is_sign_negative());
        }

        let err = EdgeApp::parse_from(
            ["--val", raw, "--print-config", "json"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Operation, "{raw}: {err}");
        assert!(err.to_string().contains("non-finite"), "{err}");
    }

    let _ = fs::remove_dir_all(&dir);
}

#[cfg(all(
    feature = "toml",
    feature = "json",
    feature = "interactive",
    feature = "completions"
))]
#[test]
fn readme_shell_transcripts_match_actual_output() {
    use clic::{Color, Verbosity};

    // Exact structs from `README.md`.
    #[derive(Debug, PartialEq, Clic)]
    struct Route {
        target: String,
        tls: bool,
    }

    #[derive(Debug, PartialEq, Clic)]
    enum Command {
        /// Run the server
        Serve {
            /// Port to bind (`min`/`max` declarative bounds + short flag + default)
            #[clic(short = 'p', default = 8080, min = 1, max = 65535)]
            port: u16,
            /// Named routes merged recursively across config, env, and dotted CLI flags
            #[clic(default)]
            routes: BTreeMap<String, Route>,
            /// Explicit route order for `clic::ordered`
            order: Option<Vec<String>>,
        },
        /// Check status (unit subcommand)
        Status,
    }

    /// Example service CLI.
    #[derive(Debug, PartialEq, Clic)]
    #[clic(name = "svc", version = "1.0.0")]
    struct Cli {
        #[clic(flatten)]
        verbosity: Verbosity,
        #[clic(flatten)]
        color: Color,
        #[clic(env = "API_TOKEN")]
        token: Secret<String>,
        #[clic(subcommand)]
        cmd: Command,
    }

    fn must_be_even(n: &u16) -> Result<(), String> {
        if n.is_multiple_of(2) {
            Ok(())
        } else {
            Err(format!("{n} must be even"))
        }
    }

    /// Interactive wizard with validation and secret prompting.
    #[derive(Debug, PartialEq, Clic)]
    #[clic(name = "wiz", interactive)]
    struct Wizard {
        /// Worker count (`min`/`max` + custom validator)
        #[clic(min = 2, max = 16, validate = must_be_even)]
        workers: u16,
        /// Access secret (prompted with echo disabled on a terminal)
        secret: Secret<String>,
        /// Mutually exclusive options (`conflicts_with`)
        #[clic(conflicts_with = "beta")]
        alpha: Option<String>,
        beta: Option<String>,
    }

    #[derive(Debug, PartialEq, Clic)]
    #[clic(name = "tool", version = "1.0.0", meta(prefix, unset = "clear"))]
    struct Tool {
        /// User-defined `--interactive` flag
        interactive: bool,
        /// User-defined `--unset` field
        unset: Option<String>,
        /// Redacted automatically in `--clic-print-config`
        #[clic(env = "TOOL_KEY")]
        key: Secret<String>,
    }

    #[derive(Debug, PartialEq, Clic)]
    #[clic(name = "kv", overrides = "bare")]
    struct BareTool {
        #[clic(default = 8080)]
        port: u16,
        unset: Option<String>,
    }

    // Parse all ```text fenced blocks from README.md.
    let readme = include_str!("../README.md");
    let mut blocks: Vec<&str> = Vec::new();
    let mut rest = readme;
    while let Some(start) = rest.find("```text\n") {
        let after = &rest[start + "```text\n".len()..];
        let end = after.find("\n```").expect("unclosed ```text block");
        blocks.push(&after[..end]);
        rest = &after[end + "\n```".len()..];
    }
    assert_eq!(blocks.len(), 6, "expected 6 ```text blocks in README.md");

    // Block 0: `$ svc --help`
    let Outcome::Exit {
        stdout: help, code, ..
    } = Cli::parse_from(["--help"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected help Exit");
    };
    assert_eq!(code, exit::OK);
    let expected_help = blocks[0]
        .strip_prefix("$ svc --help\n")
        .expect("block 0 header");
    if cfg!(feature = "yaml") {
        // With `yaml` enabled, `[toml|json]` widens to `[toml|json|yaml]` and
        // dynamic column alignment widens `Built-in options:` padding accordingly.
        let norm_cols = |s: &str| -> Vec<String> {
            s.lines()
                .map(|line| {
                    let trimmed = line.trim_start_matches(' ');
                    let lead = &line[..line.len() - trimmed.len()];
                    if let Some((head, tail)) = trimmed.split_once("  ") {
                        format!("{lead}{head}  {}", tail.trim_start_matches(' '))
                    } else {
                        line.to_owned()
                    }
                })
                .collect()
        };
        let expected_yaml = expected_help.replace("[toml|json]", "[toml|json|yaml]");
        assert_eq!(
            norm_cols(help.trim_end_matches('\n')),
            norm_cols(&expected_yaml),
            "block 0 (--help with yaml)"
        );
    } else {
        assert_eq!(
            help.trim_end_matches('\n'),
            expected_help,
            "block 0 (--help)"
        );
    }

    // Block 1: `$ svc --print-default-config`
    let Outcome::Exit {
        stdout: tpl, code, ..
    } = Cli::parse_from(["--print-default-config"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected print-default-config Exit");
    };
    assert_eq!(code, exit::OK);
    let expected_tpl = blocks[1]
        .strip_prefix("$ svc --print-default-config\n")
        .expect("block 1 header");
    assert_eq!(
        tpl.trim_end_matches('\n'),
        expected_tpl,
        "block 1 (--print-default-config)"
    );

    // Block 2: `$ ... svc -c base.toml -vv --color always --print-config serve ...`
    let dir = temp_dir("readme-svc");
    let base = dir.join("base.toml");
    fs::write(
        &base,
        "[serve]\nport = 7000\norder = [\"api\", \"web\"]\n\
         [serve.routes.web]\ntarget = \"127.0.0.1:80\"\n\
         [serve.routes.old]\ntarget = \"127.0.0.1:1\"\n",
    )
    .unwrap();
    let Outcome::Exit {
        stdout: pc, code, ..
    } = Cli::parse_with(
        [
            "-c",
            "base.toml",
            "-vv",
            "--color",
            "always",
            "--print-config",
            "serve",
            "--routes.web.tls=true",
            "--unset",
            "routes.old",
        ],
        [
            ("API_TOKEN", "top-secret"),
            ("SVC_SERVE__ROUTES__API__TARGET", "127.0.0.1:9000"),
        ],
        ParseOptions::new().with_cwd(&dir),
    )
    .unwrap()
    else {
        panic!("expected print-config Exit");
    };
    assert_eq!(code, exit::OK);
    let norm_pc = pc.replace(&format!("{}/", dir.display()), "");
    let expected_pc = blocks[2]
        .split_once("--unset routes.old\n")
        .expect("block 2 header")
        .1;
    assert_eq!(
        norm_pc.trim_end_matches('\n'),
        expected_pc,
        "block 2 (--print-config)"
    );
    let _ = fs::remove_dir_all(&dir);

    // Block 3: `$ svc serve --prot 80`
    let err = Cli::parse_from(["serve", "--prot", "80"], Vec::<(&str, &str)>::new()).unwrap_err();
    assert_eq!(err.exit_code(), exit::USAGE);
    let actual_typo = format!(
        "error: {err}\n# exit code: {} (`clic::exit::USAGE`)",
        err.exit_code()
    );
    let expected_typo = blocks[3]
        .strip_prefix("$ svc serve --prot 80\n")
        .expect("block 3 header");
    assert_eq!(actual_typo, expected_typo, "block 3 (typo)");

    // Block 4: interactive `$ wiz` transcript + `$ CI=true wiz --workers 17 --alpha a --beta b`
    let (wiz_mock, wiz_log) = MockPrompter::new([Some("99"), Some("4"), Some("s3cr3t")]);
    let Outcome::Run(wiz_parsed) = Wizard::parse_with(
        Vec::<&str>::new(),
        Vec::<(&str, &str)>::new(),
        ParseOptions::new().with_prompter(wiz_mock),
    )
    .unwrap() else {
        panic!("expected wiz Run");
    };
    assert_eq!(wiz_parsed.value.workers, 4);
    assert_eq!(wiz_parsed.value.secret.expose(), "s3cr3t");
    {
        let log = wiz_log.lock().unwrap();
        let interactive_block = blocks[4]
            .split_once("\n\n$ CI=true")
            .expect("block 4 interactive section")
            .0
            .strip_prefix("$ wiz\n")
            .expect("block 4 wiz header");
        let expected_interactive = format!(
            "{}99\n  ! {}\n{}4\n{}",
            log.prompts[0].0,
            log.errors[0],
            log.prompts[1].0,
            log.prompts[2].0.trim_end(),
        );
        assert_eq!(
            interactive_block, expected_interactive,
            "block 4 (interactive wiz)"
        );
        assert!(log.prompts[2].1, "secret prompt must disable echo");
    }

    let wiz_err = Wizard::parse_from(
        ["--workers", "17", "--alpha", "a", "--beta", "b"],
        [("CI", "true")],
    )
    .unwrap_err();
    assert_eq!(wiz_err.exit_code(), exit::ERROR);
    let actual_wiz = format!(
        "error: {wiz_err}\n# exit code: {} (`clic::exit::ERROR`)",
        wiz_err.exit_code()
    );
    let expected_wiz = blocks[4]
        .split_once("$ CI=true wiz --workers 17 --alpha a --beta b\n")
        .expect("block 4 CI header")
        .1;
    assert_eq!(actual_wiz, expected_wiz, "block 4 (CI wiz)");

    // Block 5: `tool --interactive --unset draft --clic-print-config` + `kv ...`
    let Outcome::Exit {
        stdout: tool_pc,
        code,
        ..
    } = Tool::parse_from(
        ["--interactive", "--unset", "draft", "--clic-print-config"],
        [("TOOL_KEY", "raw-secret")],
    )
    .unwrap()
    else {
        panic!("expected tool Exit");
    };
    assert_eq!(code, exit::OK);
    let (tool_part, kv_part) = blocks[5]
        .split_once("\n\n$ kv ")
        .expect("block 5 kv command");
    let expected_tool = tool_part
        .strip_prefix(
            "$ TOOL_KEY=raw-secret tool --interactive --unset draft --clic-print-config\n",
        )
        .expect("block 5 tool header");
    assert_eq!(
        tool_pc.trim_end_matches('\n'),
        expected_tool,
        "block 5 (tool)"
    );

    let kv_args: Vec<&str> = kv_part.lines().next().unwrap().split_whitespace().collect();
    let Outcome::Run(kv_parsed) =
        BareTool::parse_from(kv_args, Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected kv Run");
    };
    assert_eq!(kv_parsed.value.port, 8080);
    assert_eq!(kv_parsed.value.unset.as_deref(), Some("foo"));
}

#[cfg(all(feature = "toml", feature = "json"))]
#[test]
fn print_config_roundtrip_property_across_generated_matrix() {
    #[derive(Debug, Clone, PartialEq, Clic)]
    enum Mode {
        Fast,
        SafeMode,
    }

    #[derive(Debug, Clone, PartialEq, Clic)]
    struct Nested {
        #[clic(default = "nested-default")]
        label: String,
        #[clic(default = 42)]
        limit: u32,
    }

    #[derive(Debug, Clone, PartialEq, Clic)]
    #[clic(name = "rtprop")]
    struct MatrixApp {
        #[clic(flatten)]
        verbosity: clic::Verbosity,
        #[clic(flatten)]
        color: clic::Color,
        #[clic(default = "base")]
        text: String,
        #[clic(default = 0)]
        signed: i64,
        #[clic(default = 0)]
        unsigned: u64,
        #[clic(default = 0.0)]
        ratio: f64,
        enabled: bool,
        #[clic(default = Mode::Fast)]
        mode: Mode,
        note: Option<String>,
        #[clic(default)]
        tags: Vec<String>,
        #[clic(default)]
        labels: BTreeMap<String, String>,
        nested: Nested,
    }

    let texts = [
        "",
        "plain",
        "with \"quotes\" and \\backslash\\",
        "ctrl\x07\x08\x1b[32m\x7f\r\n\tend # not-a-comment",
        "café 🚀 日本語",
        "   leading and trailing   ",
    ];
    let signeds = [0i64, -1, 42, i64::MIN, i64::MAX, -9_007_199_254_740_993];
    let unsigneds = [
        0u64,
        1,
        65535,
        i64::MAX as u64,
        9_007_199_254_740_992,
        123456,
    ];
    let ratios = [
        "0.0",
        "1.5",
        "-0.0000125",
        "1e100",
        "-1e300",
        "1.7976931348623157e308",
    ];
    let verbosities: &[&[&str]] = &[
        &[],
        &["-q"],
        &["-v"],
        &["-vv"],
        &["-vvv"],
        &["--verbosity", "error"],
    ];
    let colors = ["auto", "always", "never"];
    let modes = ["fast", "safe-mode"];
    let map_keys = ["simple", "a.b", "k\"quote", "with space"];

    let dir = temp_dir("print-prop");

    // Sweep 24 deterministic combinations covering every scalar, escape, control char,
    // numeric extreme, list, map key, optional, enum, nested struct, color, and verbosity flag.
    for i in 0..24usize {
        let mut args: Vec<String> = Vec::new();
        for &vf in verbosities[i % verbosities.len()] {
            args.push(vf.to_owned());
        }
        args.push("--color".into());
        args.push(colors[i % colors.len()].into());
        args.push(format!("--text={}", texts[i % texts.len()]));
        args.push(format!("--signed={}", signeds[i % signeds.len()]));
        args.push(format!("--unsigned={}", unsigneds[i % unsigneds.len()]));
        args.push(format!("--ratio={}", ratios[i % ratios.len()]));
        if i % 2 == 1 {
            args.push("--enabled".into());
        }
        args.push("--mode".into());
        args.push(modes[i % modes.len()].into());
        if i % 3 != 0 {
            args.push(format!("--note={}", texts[(i + 2) % texts.len()]));
        }
        if i % 2 == 0 {
            args.push(format!("--tags={}", texts[(i + 1) % texts.len()]));
            args.push(format!("--tags={}", texts[(i + 3) % texts.len()]));
        }
        let mk = map_keys[i % map_keys.len()];
        let escaped_key = mk.replace('\\', "\\\\").replace('"', "\\\"");
        args.push(format!(
            "--labels.\"{escaped_key}\"={}",
            texts[(i + 4) % texts.len()]
        ));
        args.push(format!("--nested.label={}", texts[(i + 5) % texts.len()]));
        args.push(format!("--nested.limit={}", (i as u32) * 100 + 7));

        let Outcome::Run(expected) =
            MatrixApp::parse_from(args.iter().map(String::as_str), Vec::<(&str, &str)>::new())
                .unwrap_or_else(|e| panic!("case {i} baseline parse failed: {e}"))
        else {
            panic!("case {i}: expected Run");
        };

        for (fmt, ext) in [("toml", "toml"), ("json", "json")] {
            let mut print_args = args.clone();
            print_args.push("--print-config".into());
            print_args.push(fmt.into());
            let Outcome::Exit { stdout, code, .. } = MatrixApp::parse_from(
                print_args.iter().map(String::as_str),
                Vec::<(&str, &str)>::new(),
            )
            .unwrap_or_else(|e| panic!("case {i} --print-config {fmt} failed: {e}")) else {
                panic!("case {i}: expected Exit for {fmt}");
            };
            assert_eq!(code, exit::OK);

            let path = dir.join(format!("case_{i}.{ext}"));
            fs::write(&path, &stdout).unwrap();
            let Outcome::Run(reloaded) =
                MatrixApp::parse_from(["-c", path.to_str().unwrap()], Vec::<(&str, &str)>::new())
                    .unwrap_or_else(|e| {
                        panic!("case {i} reload {fmt} failed:\n{stdout}\nerr: {e}")
                    })
            else {
                panic!("case {i}: expected Run reloading {fmt}");
            };
            assert_eq!(
                reloaded.value, expected.value,
                "round-trip mismatch on case {i} ({fmt}):\n{stdout}"
            );
        }
    }

    // Also verify `u64::MAX` (above TOML's signed i64 range) round-trips cleanly via JSON.
    let u64_max = u64::MAX.to_string();
    let Outcome::Exit {
        stdout: json_u64, ..
    } = MatrixApp::parse_from(
        ["--unsigned", u64_max.as_str(), "--print-config", "json"],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap()
    else {
        panic!("expected JSON print-config exit");
    };
    let u64_path = dir.join("u64_max.json");
    fs::write(&u64_path, &json_u64).unwrap();
    let Outcome::Run(reloaded_u64) = MatrixApp::parse_from(
        ["-c", u64_path.to_str().unwrap()],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap() else {
        panic!("expected Run");
    };
    assert_eq!(reloaded_u64.value.unsigned, u64::MAX);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn usage_errors_attach_active_scope_help_and_non_cli_errors_stay_silent() {
    /// Child actions for a subcommand group.
    #[derive(Debug, PartialEq, Clic)]
    enum GroupAction {
        /// Create an entry
        Add {
            /// Entry name
            #[clic(positional)]
            name: String,
        },
        /// Remove an entry
        Remove {
            /// Entry count
            #[clic(min = 1, default = 1)]
            count: u16,
        },
    }

    /// Top-level commands.
    #[derive(Debug, PartialEq, Clic)]
    enum RootCmd {
        /// Manage grouped entries
        #[clic(name = "my-group")]
        MyGroup {
            /// Group scope flag
            #[clic(default = "default")]
            scope: String,
            #[clic(subcommand)]
            action: GroupAction,
        },
        /// Quick status check
        Status {
            /// Listening port
            #[clic(short = 'p', min = 1, default = 8080)]
            port: u16,
        },
    }

    /// Demo CLI with nested subcommands.
    #[derive(Debug, PartialEq, Clic)]
    #[clic(name = "tool", version = "1.0.0", discover(local))]
    struct ToolCli {
        /// API access token
        #[clic(env = "TOOL_TOKEN")]
        token: Secret<String>,
        #[clic(subcommand)]
        cmd: RootCmd,
    }

    let help_for = |args: &[&str]| -> String {
        let Outcome::Exit { stdout, code, .. } =
            ToolCli::parse_from(args.iter().copied(), Vec::<(&str, &str)>::new()).unwrap()
        else {
            panic!("expected help Exit for {args:?}");
        };
        assert_eq!(code, exit::OK);
        stdout
    };

    let root_help = help_for(&["--help"]);
    let group_help = help_for(&["my-group", "--help"]);
    let status_help = help_for(&["status", "--help"]);

    // 1. Missing required subcommand at root (even when a required field declared
    //    earlier is also missing, so primary `kind()` is Deserialize while `exit_code()` is USAGE).
    let root_missing =
        ToolCli::parse_from(Vec::<&str>::new(), Vec::<(&str, &str)>::new()).unwrap_err();
    assert_eq!(root_missing.kind(), ErrorKind::Deserialize);
    assert_eq!(root_missing.exit_code(), exit::USAGE);
    assert_eq!(root_missing.help(), Some(root_help.as_str()));
    assert!(
        !root_missing.to_string().contains("Usage:"),
        "Display must stay unchanged: {root_missing}"
    );

    // 2. Missing required subcommand at a nested renamed subcommand level gets that level's full help.
    let nested_missing = ToolCli::parse_from(["my-group"], [("TOOL_TOKEN", "tok")]).unwrap_err();
    assert_eq!(nested_missing.kind(), ErrorKind::Usage);
    assert_eq!(nested_missing.exit_code(), exit::USAGE);
    assert_eq!(nested_missing.help(), Some(group_help.as_str()));
    assert!(!nested_missing.to_string().contains("Usage:"));

    // `PartialEq` compares issues only so attaching `help` never breaks error equality.
    assert_eq!(
        nested_missing,
        clic::Error::from_issues(nested_missing.issues().to_vec()).unwrap()
    );

    // 3. Unknown subcommand at root and nested levels gets full help for that level.
    let root_unknown = ToolCli::parse_from(["bogus"], [("TOOL_TOKEN", "tok")]).unwrap_err();
    assert_eq!(root_unknown.kind(), ErrorKind::Usage);
    assert_eq!(root_unknown.help(), Some(root_help.as_str()));
    assert!(!root_unknown.to_string().contains("Usage:"));

    let nested_unknown =
        ToolCli::parse_from(["my-group", "bogus"], [("TOOL_TOKEN", "tok")]).unwrap_err();
    assert_eq!(nested_unknown.kind(), ErrorKind::Usage);
    assert_eq!(nested_unknown.help(), Some(group_help.as_str()));

    // 4. Other CLI usage errors get a concise Usage line + `--help` hint at the active level.
    for (args, expected_usage, expected_try) in [
        (
            vec!["--bad-flag"],
            "Usage: tool [OPTIONS] <COMMAND>\n",
            "For more information, try 'tool --help'.\n",
        ),
        (
            vec!["my-group", "--scpoe", "x"],
            "Usage: tool my-group [OPTIONS] <COMMAND>\n",
            "For more information, try 'tool my-group --help'.\n",
        ),
        (
            vec!["my-group", "add", "--unknown"],
            "Usage: tool my-group add [OPTIONS] <NAME>\n",
            "For more information, try 'tool my-group add --help'.\n",
        ),
        (
            vec!["status", "--prot", "80"],
            "Usage: tool status [OPTIONS]\n",
            "For more information, try 'tool status --help'.\n",
        ),
        (
            vec!["status", "extra-positional"],
            "Usage: tool status [OPTIONS]\n",
            "For more information, try 'tool status --help'.\n",
        ),
        (
            vec!["status", "--print-config=xml"],
            "Usage: tool status [OPTIONS]\n",
            "For more information, try 'tool status --help'.\n",
        ),
        (
            vec!["--print-default-config=xml"],
            "Usage: tool [OPTIONS] <COMMAND>\n",
            "For more information, try 'tool --help'.\n",
        ),
    ] {
        let err = ToolCli::parse_from(args.clone(), [("TOOL_TOKEN", "tok")]).unwrap_err();
        assert_eq!(err.exit_code(), exit::USAGE, "args={args:?}");
        let help = err
            .help()
            .unwrap_or_else(|| panic!("expected usage hint for {args:?}"));
        assert_eq!(
            help,
            format!("{expected_usage}\n{expected_try}"),
            "args={args:?}"
        );
        assert!(!help.contains("Built-in options:"), "args={args:?}");
        assert!(!err.to_string().contains("Usage:"), "args={args:?}");
    }

    #[cfg(feature = "completions")]
    {
        let bad_shell = ToolCli::parse_from(["--completions", "bogus"], Vec::<(&str, &str)>::new())
            .unwrap_err();
        assert_eq!(
            bad_shell.help(),
            Some("Usage: tool [OPTIONS] <COMMAND>\n\nFor more information, try 'tool --help'.\n")
        );
    }

    // 5. Custom renamed help flag and `overrides = "bare"` are respected in the usage hint.
    #[derive(Debug, PartialEq, Clic)]
    #[clic(name = "bare-tool", overrides = "bare", meta(help = "usage"))]
    struct BareTool {
        #[clic(default = 8080)]
        port: u16,
    }
    let bare_err = BareTool::parse_from(["bad=1"], Vec::<(&str, &str)>::new()).unwrap_err();
    assert_eq!(
        bare_err.help(),
        Some(
            "Usage: bare-tool [OPTIONS] [KEY=VALUE]...\n\nFor more information, try 'bare-tool --usage'.\n"
        )
    );

    // 6. Non-CLI errors must never attach CLI help text.
    // Validation failure (`min = 1`):
    let val_err =
        ToolCli::parse_from(["status", "--port", "0"], [("TOOL_TOKEN", "tok")]).unwrap_err();
    assert_eq!(val_err.kind(), ErrorKind::Validation);
    assert_eq!(val_err.help(), None);

    // Deserialize failure (type mismatch and missing required field with valid subcommand):
    let type_err =
        ToolCli::parse_from(["status", "--port", "abc"], [("TOOL_TOKEN", "tok")]).unwrap_err();
    assert_eq!(type_err.kind(), ErrorKind::Deserialize);
    assert_eq!(type_err.help(), None);

    let missing_tok = ToolCli::parse_from(["status"], Vec::<(&str, &str)>::new()).unwrap_err();
    assert_eq!(missing_tok.kind(), ErrorKind::Deserialize);
    assert_eq!(missing_tok.help(), None);

    // Operation failure (secret passed on CLI):
    let sec_err =
        ToolCli::parse_from(["--token", "leak", "status"], Vec::<(&str, &str)>::new()).unwrap_err();
    assert_eq!(sec_err.kind(), ErrorKind::Operation);
    assert_eq!(sec_err.help(), None);

    // Config I/O, unsupported extension, and ambiguous discovered config files stay silent.
    #[cfg(any(feature = "toml", feature = "json"))]
    {
        let dir = temp_dir("usage-help-non-cli");

        let missing_name = if cfg!(feature = "toml") {
            "missing.toml"
        } else {
            "missing.json"
        };
        let io_err = ToolCli::parse_with(
            ["-c", missing_name, "status"],
            [("TOOL_TOKEN", "tok")],
            ParseOptions::new().with_cwd(&dir),
        )
        .unwrap_err();
        assert_eq!(io_err.kind(), ErrorKind::Io);
        assert_eq!(io_err.help(), None);

        let unsup = dir.join("cfg.unsupported");
        fs::write(&unsup, "port = 1\n").unwrap();
        let fmt_err = ToolCli::parse_with(
            ["-c", "cfg.unsupported", "status"],
            [("TOOL_TOKEN", "tok")],
            ParseOptions::new().with_cwd(&dir),
        )
        .unwrap_err();
        assert_eq!(fmt_err.kind(), ErrorKind::Usage);
        assert_eq!(fmt_err.help(), None);

        #[cfg(all(feature = "toml", feature = "json"))]
        {
            fs::write(dir.join("tool.toml"), "").unwrap();
            fs::write(dir.join("tool.json"), "{}").unwrap();
            let ambig = ToolCli::parse_with(
                ["status"],
                [("TOOL_TOKEN", "tok")],
                ParseOptions::new().with_cwd(&dir),
            )
            .unwrap_err();
            assert_eq!(ambig.kind(), ErrorKind::Usage);
            assert_eq!(ambig.help(), None);
        }

        let _ = fs::remove_dir_all(&dir);
    }

    // 7. Interactive pre-check missing subcommand attaches full help; prompt cancellation stays silent.
    #[derive(Debug, PartialEq, Clic)]
    #[clic(name = "prompt-tool")]
    struct PromptTool {
        #[clic(prompt)]
        name: String,
        #[clic(subcommand)]
        cmd: RootCmd,
    }
    let (prompter, _log) = MockPrompter::new([]);
    let precheck_err = PromptTool::parse_with(
        ["my-group"],
        Vec::<(&str, &str)>::new(),
        ParseOptions::new().with_prompter(prompter),
    )
    .unwrap_err();
    assert_eq!(precheck_err.exit_code(), exit::USAGE);
    let Outcome::Exit {
        stdout: prompt_group_help,
        ..
    } = PromptTool::parse_from(["my-group", "--help"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected help Exit");
    };
    assert_eq!(precheck_err.help(), Some(prompt_group_help.as_str()));

    let (cancel_prompter, _log) = MockPrompter::new([None]);
    let cancel_err = PromptTool::parse_with(
        ["status"],
        Vec::<(&str, &str)>::new(),
        ParseOptions::new().with_prompter(cancel_prompter),
    )
    .unwrap_err();
    assert_eq!(cancel_err.kind(), ErrorKind::Cancelled);
    assert_eq!(cancel_err.help(), None);

    assert!(status_help.contains("Usage: tool status [OPTIONS]"));
}

#[test]
fn compound_secret_defaults_redacted_and_prompt_secret_fails_closed() {
    #[derive(Debug, PartialEq, Clic)]
    #[clic(name = "cmpsec", redacted = "__MASK__", interactive)]
    struct CompoundSecCli {
        #[clic(default = vec![Secret::new("CANARY_VEC".into())])]
        tokens: Vec<Secret<String>>,
        #[clic(default)]
        empty_tokens: Vec<Secret<String>>,
        #[clic(default = BTreeMap::from([("prod".into(), Secret::new("CANARY_MAP".into()))]))]
        keys: BTreeMap<String, Secret<String>>,
        #[clic(default = ("admin".into(), Secret::new("CANARY_TUP".into())))]
        cred: (String, Secret<String>),
        #[clic(default = Some(vec![Secret::new("CANARY_OPT".into())]))]
        opt_tokens: Option<Vec<Secret<String>>>,
        #[clic(default = Some(Secret::new("CANARY_SINGLE".into())))]
        opt_single: Option<Secret<String>>,
        #[clic(default)]
        none_secret: Option<Secret<String>>,
        #[clic(default = "ok")]
        plain: String,
    }

    let canaries = [
        "CANARY_VEC",
        "CANARY_MAP",
        "CANARY_TUP",
        "CANARY_OPT",
        "CANARY_SINGLE",
    ];

    let Outcome::Exit { stdout: help, .. } =
        CompoundSecCli::parse_from(["--help"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected help Exit");
    };
    for canary in canaries {
        assert!(!help.contains(canary), "--help leaked {canary}:\n{help}");
    }
    assert!(help.contains("default: __MASK__"), "{help}");
    assert!(help.contains("default: []"), "{help}");
    assert!(
        !help.contains("--none-secret <string>  [default:"),
        "{help}"
    );

    for fmt in ["toml", "json"] {
        let Outcome::Exit { stdout: def, .. } =
            CompoundSecCli::parse_from(["--print-default-config", fmt], Vec::<(&str, &str)>::new())
                .unwrap()
        else {
            panic!("expected default config Exit for {fmt}");
        };
        for canary in canaries {
            assert!(
                !def.contains(canary),
                "--print-default-config {fmt} leaked {canary}:\n{def}"
            );
        }
        if fmt == "toml" {
            assert!(def.contains("empty_tokens = []"), "{def}");
            assert!(def.contains("# default: __MASK__"), "{def}");
        }

        let Outcome::Exit { stdout: eff, .. } =
            CompoundSecCli::parse_from(["--print-config", fmt], Vec::<(&str, &str)>::new())
                .unwrap()
        else {
            panic!("expected print-config Exit for {fmt}");
        };
        for canary in canaries {
            assert!(
                !eff.contains(canary),
                "--print-config {fmt} leaked {canary}:\n{eff}"
            );
        }
    }

    // Custom `Prompter` that forgets to override `prompt_secret` must fail closed
    // without invoking `prompt_line`.
    struct LineOnlyPrompter {
        line_calls: usize,
    }

    impl Prompter for LineOnlyPrompter {
        fn is_interactive(&self) -> bool {
            true
        }

        fn prompt_line(&mut self, _prompt: &str) -> io::Result<Option<String>> {
            self.line_calls += 1;
            Ok(Some("plain-answer".into()))
        }
    }

    #[derive(Debug, Clic)]
    #[clic(name = "secprompt", interactive)]
    struct SecPromptCli {
        password: Secret<String>,
    }

    let err = SecPromptCli::parse_with(
        Vec::<&str>::new(),
        Vec::<(&str, &str)>::new(),
        ParseOptions::new().with_prompter(LineOnlyPrompter { line_calls: 0 }),
    )
    .unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Io, "{err}");
    assert!(
        err.to_string()
            .contains("secret prompting is not supported"),
        "{err}"
    );

    // Non-secret prompt still succeeds on a line-only prompter.
    #[derive(Debug, Clic)]
    #[clic(name = "lineprompt", interactive)]
    struct LinePromptCli {
        username: String,
    }
    let Outcome::Run(ok) = LinePromptCli::parse_with(
        Vec::<&str>::new(),
        Vec::<(&str, &str)>::new(),
        ParseOptions::new().with_prompter(LineOnlyPrompter { line_calls: 0 }),
    )
    .unwrap() else {
        panic!("expected Run");
    };
    assert_eq!(ok.value.username, "plain-answer");
}

#[test]
fn help_default_config_and_completions_annotate_deprecations_and_omit_hidden_remaps() {
    #[derive(Debug, PartialEq, Clic)]
    struct Port(u16);

    #[derive(Debug, PartialEq, Clic)]
    enum Schedule {
        Every(u64, String),
    }

    #[derive(Debug, PartialEq, Clic)]
    enum Cmd {
        /// Active server command
        Serve,
        /// Legacy alias command
        #[clic(deprecated = "use `serve` instead")]
        OldServe,
    }

    #[derive(Debug, PartialEq, Clic)]
    #[clic(
        name = "deprender",
        remap("port" => "hidden-port", hidden, deprecated = "use --port"),
        remap("port" => "visible-old-port", deprecated = "use --port"),
    )]
    struct DepApp {
        /// Listening port
        #[clic(default = Port(8080))]
        port: Port,
        /// Legacy hostname
        #[clic(deprecated = "use --port")]
        old_host: Option<String>,
        /// Bare deprecated flag
        #[clic(deprecated)]
        legacy_mode: bool,
        /// Tuple-variant schedule
        #[clic(default = Schedule::Every(15, "s".into()))]
        schedule: Schedule,
        #[clic(subcommand)]
        cmd: Option<Cmd>,
    }

    let Outcome::Exit { stdout: help, .. } =
        DepApp::parse_from(["--help"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected help Exit");
    };
    assert!(
        !help.contains("hidden-port"),
        "hidden remap appeared in --help:\n{help}"
    );
    assert!(
        help.contains("--visible-old-port") && help.contains("deprecated: use --port"),
        "expected visible deprecated remap in --help:\n{help}"
    );
    assert!(
        help.contains("--old-host") && help.contains("[deprecated: use --port"),
        "expected deprecated field annotation in --help:\n{help}"
    );
    assert!(
        help.contains("--legacy-mode") && help.contains("[deprecated;"),
        "expected bare deprecated field annotation in --help:\n{help}"
    );
    assert!(
        help.contains("old-serve") && help.contains("[deprecated: use `serve` instead]"),
        "expected deprecated subcommand annotation in --help:\n{help}"
    );
    assert!(
        help.contains("default: 8080"),
        "expected newtype default in --help:\n{help}"
    );

    let Outcome::Exit {
        stdout: def_toml, ..
    } = DepApp::parse_from(["--print-default-config"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected default config Exit");
    };
    assert!(def_toml.contains("port = 8080"), "{def_toml}");
    assert!(
        def_toml.contains("every = [15, \"s\"]"),
        "expected tuple variant default in --print-default-config:\n{def_toml}"
    );
    assert!(def_toml.contains("# deprecated: use --port"), "{def_toml}");
    assert!(def_toml.contains("# deprecated\n"), "{def_toml}");
    assert!(
        def_toml.contains("# deprecated: use `serve` instead"),
        "{def_toml}"
    );

    #[cfg(feature = "completions")]
    for shell in ["bash", "zsh", "fish"] {
        let Outcome::Exit { stdout: comp, .. } =
            DepApp::parse_from(["--completions", shell], Vec::<(&str, &str)>::new()).unwrap()
        else {
            panic!("expected completions Exit for {shell}");
        };
        assert!(
            !comp.contains("hidden-port"),
            "hidden remap leaked into {shell} completions:\n{comp}"
        );
        assert!(
            comp.contains("visible-old-port"),
            "visible remap missing from {shell} completions:\n{comp}"
        );
    }
}

#[test]
fn structured_prompter_yaml_render_and_custom_format_serialize() {
    use std::rc::Rc;

    use clic::tree::{Entry, Node, Origin, Scalar, Table};
    use clic::{ConfigFormat, PromptKind, PromptRequest};

    #[derive(Debug, PartialEq, Clic)]
    enum Mode {
        Fast,
        Safe,
    }

    #[derive(Debug, PartialEq, Clic)]
    struct Db {
        /// Database host
        host: String,
    }

    #[derive(Debug, PartialEq, Clic)]
    struct EmptyNested {
        note: Option<String>,
    }

    #[derive(Debug, PartialEq, Clic)]
    enum Cmd {
        /// Start server
        Serve {
            /// Bind port
            #[clic(default = 8080)]
            port: u16,
        },
        /// Show status
        Status,
    }

    #[derive(Debug, PartialEq, Clic)]
    #[clic(name = "pr23", interactive)]
    struct App {
        /// Application name
        #[clic(default = "demo")]
        name: String,
        /// API secret token
        #[clic(prompt = "Secret token", default = Secret::new("top-secret-default".into()))]
        token: Secret<String>,
        /// Enable TLS
        #[clic(default = true)]
        tls: bool,
        /// Execution mode
        #[clic(prompt)]
        mode: Mode,
        /// Preferred modes
        #[clic(prompt, default)]
        modes: Vec<Mode>,
        /// Database section
        db: Db,
        /// Empty optional-only nested group
        empty_nested: EmptyNested,
        /// CLI-only flag omitted from rendered configs
        #[clic(cli_only, default = false)]
        dry_run: bool,
        /// Deprecated field
        #[clic(deprecated = "use `name`")]
        old_name: Option<String>,
        #[clic(subcommand)]
        cmd: Cmd,
    }

    // 1. Structured `Prompter::prompt(&PromptRequest)` receives exact metadata for every prompt kind.
    #[derive(Debug, PartialEq, Eq)]
    struct Recorded {
        path: Vec<String>,
        label: String,
        kind: PromptKind,
        choices: Vec<String>,
        default: Option<String>,
        required: bool,
        secret: bool,
    }

    struct StructuredMock {
        answers: VecDeque<String>,
        seen: Arc<Mutex<Vec<Recorded>>>,
    }

    impl Prompter for StructuredMock {
        fn is_interactive(&self) -> bool {
            true
        }

        fn prompt(&mut self, request: &PromptRequest<'_>) -> io::Result<Option<String>> {
            self.seen.lock().unwrap().push(Recorded {
                path: request.path().to_vec(),
                label: request.label().to_owned(),
                kind: request.kind(),
                choices: request.choices().iter().map(|s| (*s).to_owned()).collect(),
                default: request.default().map(str::to_owned),
                required: request.is_required(),
                secret: request.is_secret(),
            });
            Ok(self.answers.pop_front())
        }

        fn prompt_line(&mut self, _prompt: &str) -> io::Result<Option<String>> {
            panic!("structured prompter should dispatch via `prompt(&PromptRequest)`");
        }
    }

    let seen = Arc::new(Mutex::new(Vec::new()));
    let mock = StructuredMock {
        answers: [
            "my-secret".into(),  // token (Secret)
            "safe".into(),       // mode (Choice)
            "fast, safe".into(), // modes (List of Choice)
            "db.local".into(),   // db.host (nested Text)
            "serve".into(),      // cmd (Choice subcommand)
        ]
        .into(),
        seen: Arc::clone(&seen),
    };
    let Outcome::Run(parsed) = App::parse_with(
        ["--tls"],
        Vec::<(&str, &str)>::new(),
        ParseOptions::new().with_prompter(mock),
    )
    .unwrap() else {
        panic!("expected Run");
    };
    assert_eq!(parsed.value.token.expose(), "my-secret");
    assert_eq!(parsed.value.mode, Mode::Safe);
    assert_eq!(parsed.value.modes, [Mode::Fast, Mode::Safe]);
    assert_eq!(parsed.value.db.host, "db.local");
    assert_eq!(parsed.value.cmd, Cmd::Serve { port: 8080 });

    let recorded = seen.lock().unwrap();
    assert_eq!(recorded.len(), 5, "{recorded:?}");
    // Secret field hides its default from `PromptRequest::default()`.
    assert_eq!(recorded[0].path, ["token"]);
    assert_eq!(recorded[0].label, "Secret token");
    assert_eq!(recorded[0].kind, PromptKind::Secret);
    assert!(recorded[0].secret);
    assert_eq!(recorded[0].default, None);
    // Enum field exposes choices.
    assert_eq!(recorded[1].path, ["mode"]);
    assert_eq!(recorded[1].kind, PromptKind::Choice);
    assert_eq!(recorded[1].choices, ["fast", "safe"]);
    assert!(recorded[1].required);
    assert!(!recorded[1].secret);
    // List of unit enums exposes element choices.
    assert_eq!(recorded[2].path, ["modes"]);
    assert_eq!(recorded[2].kind, PromptKind::List);
    assert_eq!(recorded[2].choices, ["fast", "safe"]);
    assert_eq!(recorded[2].default.as_deref(), Some("[]"));
    // Nested struct carries full dotted path.
    assert_eq!(recorded[3].path, ["db", "host"]);
    assert_eq!(recorded[3].label, "Database host");
    assert_eq!(recorded[3].kind, PromptKind::Text);
    assert!(recorded[3].required);
    // Subcommand prompt carries empty path and subcommand CLI names.
    assert!(recorded[4].path.is_empty());
    assert_eq!(recorded[4].label, "Command");
    assert_eq!(recorded[4].kind, PromptKind::Choice);
    assert_eq!(recorded[4].choices, ["serve", "status"]);
    assert!(recorded[4].required);

    // Forced `--interactive` also populates `PromptKind::Bool` with default `"true"`.
    let seen_bool = Arc::new(Mutex::new(Vec::new()));
    let mock_bool = StructuredMock {
        answers: [
            "".into(),         // name (accept default)
            "tok".into(),      // token
            "n".into(),        // tls (Bool)
            "fast".into(),     // mode
            "".into(),         // modes
            "db.local".into(), // db.host
            "".into(),         // empty_nested.note
            "".into(),         // old_name
            "status".into(),   // cmd
        ]
        .into(),
        seen: Arc::clone(&seen_bool),
    };
    let Outcome::Run(parsed_bool) = App::parse_with(
        ["--interactive"],
        Vec::<(&str, &str)>::new(),
        ParseOptions::new().with_prompter(mock_bool),
    )
    .unwrap() else {
        panic!("expected Run");
    };
    assert!(!parsed_bool.value.tls);
    let bool_req = seen_bool
        .lock()
        .unwrap()
        .iter()
        .find(|r| r.path == ["tls"])
        .expect("missing bool request")
        .kind;
    assert_eq!(bool_req, PromptKind::Bool);
    assert_eq!(
        seen_bool
            .lock()
            .unwrap()
            .iter()
            .find(|r| r.path == ["tls"])
            .unwrap()
            .default
            .as_deref(),
        Some("true")
    );

    // 2. Custom `ConfigFormat::serialize` integrates with `--print-config` & `--print-default-config`.
    struct KvSerFormat;
    impl ConfigFormat for KvSerFormat {
        fn extensions(&self) -> &[&str] {
            &["kv"]
        }
        fn parse(&self, origin: &Rc<Origin>, text: &str) -> Result<Table, clic::Error> {
            let mut t = Table::new();
            for line in text.lines().filter(|l| !l.trim().is_empty()) {
                if let Some((k, v)) = line.split_once('=') {
                    t.insert(
                        k.trim().to_owned(),
                        Entry::new(Node::typed(v.trim()), Rc::clone(origin), None),
                    );
                }
            }
            Ok(t)
        }
        fn serialize(&self, table: &Table) -> Option<Result<String, clic::Error>> {
            let mut out = String::new();
            for (k, e) in table {
                let v = match &e.node {
                    Node::Scalar(Scalar::String(s)) => s.clone(),
                    Node::Scalar(Scalar::Int(n)) => n.to_string(),
                    Node::Scalar(Scalar::Uint(n)) => n.to_string(),
                    Node::Scalar(Scalar::Bool(b)) => b.to_string(),
                    _ => continue,
                };
                out.push_str(&format!("{k}={v}\n"));
            }
            Some(Ok(out))
        }
    }

    struct RoFormat;
    impl ConfigFormat for RoFormat {
        fn extensions(&self) -> &[&str] {
            &["ro"]
        }
        fn parse(&self, _origin: &Rc<Origin>, _text: &str) -> Result<Table, clic::Error> {
            Ok(Table::new())
        }
    }

    let Outcome::Exit { stdout: kv_eff, .. } = App::parse_with(
        [
            "--name",
            "yes",
            "--mode",
            "fast",
            "--db.host",
            "127.0.0.1",
            "--dry-run",
            "--print-config",
            "kv",
            "serve",
            "--port",
            "9090",
        ],
        [("PR23_TOKEN", "LIVE_SECRET_CANARY")],
        ParseOptions::new().with_format(KvSerFormat),
    )
    .unwrap() else {
        panic!("expected kv print-config Exit");
    };
    assert!(kv_eff.contains("name=yes\n"), "{kv_eff}");
    assert!(kv_eff.contains("token=<redacted>\n"), "{kv_eff}");
    assert!(!kv_eff.contains("LIVE_SECRET_CANARY"), "{kv_eff}");
    assert!(!kv_eff.contains("dry_run"), "{kv_eff}");

    let Outcome::Exit { stdout: kv_def, .. } = App::parse_with(
        ["--print-default-config=kv"],
        Vec::<(&str, &str)>::new(),
        ParseOptions::new().with_format(KvSerFormat),
    )
    .unwrap() else {
        panic!("expected kv print-default-config Exit");
    };
    assert!(kv_def.contains("name=demo\n"), "{kv_def}");
    assert!(kv_def.contains("token=<redacted>\n"), "{kv_def}");
    assert!(!kv_def.contains("top-secret-default"), "{kv_def}");

    let ro_err = App::parse_with(
        ["--print-default-config=ro"],
        Vec::<(&str, &str)>::new(),
        ParseOptions::new().with_format(RoFormat),
    )
    .unwrap_err();
    assert_eq!(ro_err.kind(), ErrorKind::Usage);
    assert!(
        ro_err
            .to_string()
            .contains("does not support serialization"),
        "{ro_err}"
    );

    // 3. YAML `--print-config` & `--print-default-config` (round-trip, comments, redaction, help/completions).
    #[cfg(feature = "yaml")]
    {
        let dir = temp_dir("pr23_yaml_render");

        let Outcome::Exit {
            stdout: yaml_eff, ..
        } = App::parse_with(
            [
                "--name",
                "yes",
                "--mode",
                "safe",
                "--modes",
                "fast",
                "--modes",
                "safe",
                "--db.host",
                "a: b # c",
                "--dry-run",
                "--print-config",
                "yaml",
                "serve",
                "--port",
                "9191",
            ],
            [("PR23_TOKEN", "YAML_SECRET_CANARY")],
            ParseOptions::new().with_cwd(&dir),
        )
        .unwrap()
        else {
            panic!("expected yaml print-config Exit");
        };
        assert!(
            yaml_eff.contains("# Config files loaded: (none)"),
            "{yaml_eff}"
        );
        assert!(
            yaml_eff.contains("# Active subcommand: serve"),
            "{yaml_eff}"
        );
        assert!(yaml_eff.contains("name: \"yes\"  # from cli"), "{yaml_eff}");
        assert!(
            yaml_eff.contains("token: \"<redacted>\"  # from env PR23_TOKEN"),
            "{yaml_eff}"
        );
        assert!(!yaml_eff.contains("YAML_SECRET_CANARY"), "{yaml_eff}");
        assert!(!yaml_eff.contains("dry_run"), "{yaml_eff}");
        assert!(yaml_eff.contains("host: \"a: b # c\""), "{yaml_eff}");
        assert!(yaml_eff.contains("port: 9191"), "{yaml_eff}");

        // Round-trip emitted YAML back through `-c` (supplying real secret via env, stripping redacted line).
        let yaml_path = dir.join("effective.yaml");
        let loadable: String = yaml_eff
            .lines()
            .filter(|l| !l.trim_start().starts_with("token:"))
            .collect::<Vec<_>>()
            .join("\n")
            + "\n";
        fs::write(&yaml_path, &loadable).unwrap();
        let Outcome::Run(rt) = App::parse_with(
            ["-c", yaml_path.to_str().unwrap(), "serve"],
            [("PR23_TOKEN", "YAML_RT_SECRET")],
            ParseOptions::new().with_cwd(&dir),
        )
        .unwrap() else {
            panic!("expected Run from round-tripped YAML:\n{loadable}");
        };
        assert_eq!(rt.value.name, "yes");
        assert_eq!(rt.value.mode, Mode::Safe);
        assert_eq!(rt.value.modes, [Mode::Fast, Mode::Safe]);
        assert_eq!(rt.value.db.host, "a: b # c");
        assert_eq!(rt.value.cmd, Cmd::Serve { port: 9191 });

        // `--print-default-config=yml` emits docs, deprecations, env hints, redacted defaults,
        // and parses cleanly as YAML when loaded back via `-c`!
        let Outcome::Exit {
            stdout: yaml_def, ..
        } = App::parse_from(["--print-default-config=yml"], Vec::<(&str, &str)>::new()).unwrap()
        else {
            panic!("expected yml print-default-config Exit");
        };
        assert!(
            yaml_def.contains("# Default configuration template for pr23"),
            "{yaml_def}"
        );
        assert!(
            yaml_def.contains("name: \"demo\"  # env: PR23_NAME"),
            "{yaml_def}"
        );
        assert!(
            yaml_def.contains("token: \"<redacted>\"  # env: PR23_TOKEN"),
            "{yaml_def}"
        );
        assert!(!yaml_def.contains("top-secret-default"), "{yaml_def}");
        assert!(yaml_def.contains("# deprecated: use `name`"), "{yaml_def}");
        assert!(yaml_def.contains("# empty_nested:"), "{yaml_def}");

        let tpl_path = dir.join("template.yaml");
        let loadable_tpl: String = yaml_def
            .lines()
            .filter(|l| !l.trim_start().starts_with("token:"))
            .collect::<Vec<_>>()
            .join("\n")
            + "\n";
        fs::write(&tpl_path, &loadable_tpl).unwrap();
        let Outcome::Run(from_tpl) = App::parse_with(
            [
                "-c",
                tpl_path.to_str().unwrap(),
                "--mode",
                "fast",
                "--db.host",
                "localhost",
                "serve",
            ],
            [("PR23_TOKEN", "TPL_SECRET")],
            ParseOptions::new().with_cwd(&dir),
        )
        .unwrap() else {
            panic!("expected Run loading YAML template:\n{loadable_tpl}");
        };
        assert_eq!(from_tpl.value.name, "demo");
        assert_eq!(from_tpl.value.cmd, Cmd::Serve { port: 8080 });

        // `--help` and completions advertise `yaml`.
        let Outcome::Exit { stdout: help, .. } =
            App::parse_from(["--help"], Vec::<(&str, &str)>::new()).unwrap()
        else {
            panic!("expected help Exit");
        };
        assert!(help.contains("--print-config [toml|json|yaml]"), "{help}");
        assert!(
            help.contains("--print-default-config [toml|json|yaml]"),
            "{help}"
        );

        #[cfg(feature = "completions")]
        for shell in ["bash", "zsh", "fish"] {
            let Outcome::Exit { stdout: comp, .. } =
                App::parse_from(["--completions", shell], Vec::<(&str, &str)>::new()).unwrap()
            else {
                panic!("expected completions Exit");
            };
            assert!(
                comp.contains("toml json yaml"),
                "expected `toml json yaml` in {shell} completions:\n{comp}"
            );
        }

        let _ = fs::remove_dir_all(&dir);
    }
}

#[test]
fn colored_outcome_styles_help_errors_and_warnings_without_corrupting_machine_output() {
    use clic::{write_outcome, write_outcome_colored};

    #[derive(Debug, Clone, PartialEq, Clic)]
    #[clic(name = "capp", version = "1.0.0")]
    struct ColorApp {
        #[clic(flatten)]
        color: clic::Color,
        #[clic(default = 8080, gt = 0)]
        port: u16,
    }

    // 1. Plain `write_outcome` emits zero ANSI escape codes for help, warnings, and errors.
    let help_res = ColorApp::parse_from(["--help"], Vec::<(&str, &str)>::new());
    let mut plain_out = Vec::new();
    let mut plain_err = Vec::new();
    assert_eq!(
        write_outcome(help_res.clone(), &mut plain_out, &mut plain_err),
        Err(0)
    );
    let plain_help = String::from_utf8(plain_out).unwrap();
    assert!(!plain_help.contains("\x1b["), "{plain_help}");

    // 2. `write_outcome_colored(..., true, true)` colorizes `--help`, errors, and warnings.
    let mut col_out = Vec::new();
    let mut col_err = Vec::new();
    assert_eq!(
        write_outcome_colored(help_res, &mut col_out, &mut col_err, true, true),
        Err(0)
    );
    let col_help = String::from_utf8(col_out).unwrap();
    assert!(col_help.contains("\x1b[1;36mUsage:\x1b[0m"), "{col_help}");
    assert!(col_help.contains("\x1b[1;36mOptions:\x1b[0m"), "{col_help}");
    assert!(col_help.contains("\x1b[2m[default: 8080"), "{col_help}");

    let warn_res = ColorApp::parse_from(Vec::<&str>::new(), [("CAPP_PROT", "90")]);
    let mut w_out = Vec::new();
    let mut w_err = Vec::new();
    assert!(write_outcome_colored(warn_res, &mut w_out, &mut w_err, true, true).is_ok());
    let w_stderr = String::from_utf8(w_err).unwrap();
    assert!(w_stderr.contains("\x1b[1;33mwarning:\x1b[0m"), "{w_stderr}");

    let err_res = ColorApp::parse_from(["--prot", "90"], Vec::<(&str, &str)>::new());
    let mut e_out = Vec::new();
    let mut e_err = Vec::new();
    assert_eq!(
        write_outcome_colored(err_res, &mut e_out, &mut e_err, true, true),
        Err(clic::exit::USAGE)
    );
    let e_stderr = String::from_utf8(e_err).unwrap();
    assert!(e_stderr.contains("\x1b[1;31merror:\x1b[0m"), "{e_stderr}");
    assert!(e_stderr.contains("\x1b[1;36mUsage:\x1b[0m"), "{e_stderr}");

    // 3. Machine outputs (`--version`, `--print-default-config`) are NEVER colorized even when
    //    `color_stdout == true`.
    let ver_res = ColorApp::parse_from(["--version"], Vec::<(&str, &str)>::new());
    let mut v_out = Vec::new();
    let mut v_err = Vec::new();
    assert_eq!(
        write_outcome_colored(ver_res, &mut v_out, &mut v_err, true, true),
        Err(0)
    );
    let v_str = String::from_utf8(v_out).unwrap();
    assert_eq!(v_str, "capp 1.0.0\n");

    #[cfg(feature = "toml")]
    {
        let tpl_res = ColorApp::parse_from(["--print-default-config"], Vec::<(&str, &str)>::new());
        let mut t_out = Vec::new();
        let mut t_err = Vec::new();
        assert_eq!(
            write_outcome_colored(tpl_res, &mut t_out, &mut t_err, true, true),
            Err(0)
        );
        let t_str = String::from_utf8(t_out).unwrap();
        assert!(!t_str.contains("\x1b["), "{t_str}");
    }
}

#[test]
fn help_compact_vs_detailed_headings_wrapping_hidden_subcommands_and_help_verb() {
    #[derive(Debug, PartialEq, Clic)]
    struct TlsCfg {
        /// Path to TLS certificate
        ///
        /// Must be PEM-encoded X.509 certificate chain.
        #[clic(value_name = "CERT_FILE", value_hint = "path")]
        cert: Option<String>,
        /// Enable TLS
        enabled: bool,
    }

    #[derive(Debug, PartialEq, Clic)]
    enum Sub {
        /// Start the service
        ///
        /// Binds the configured TCP socket and serves requests until SIGTERM.
        #[clic(
            alias = "s",
            before_help = "Serve before banner.",
            after_help = "Serve examples:\n  helpapp serve -p 9090"
        )]
        Serve {
            /// Listening port
            ///
            /// Defaults to 8080 when omitted.
            #[clic(short = 'p', default = 8080, value_name = "PORT")]
            port: u16,
            /// Runtime input file
            #[clic(positional, cli_only, value_name = "INPUT_FILE", value_hint = "path")]
            input: String,
        },
        /// Internal hidden diagnostic subcommand
        #[clic(hidden)]
        InternalDiag {
            #[clic(default = 1)]
            level: u8,
        },
    }

    /// Top summary line.
    ///
    /// Extended multi-line command overview explaining configuration precedence.
    #[derive(Debug, PartialEq, Clic)]
    #[clic(
        name = "helpapp",
        version = "2.0.0",
        before_help = "Root before help.",
        after_help = "Examples:\n  helpapp serve input.txt"
    )]
    struct HelpApp {
        /// Bind host
        ///
        /// Accepts IPv4, IPv6, or DNS hostname.
        #[clic(
            default = "127.0.0.1",
            help_heading = "Network Options",
            value_name = "HOST",
            value_hint = "hostname"
        )]
        host: String,
        /// TLS settings
        #[clic(help_heading = "TLS Options")]
        tls: TlsCfg,
        /// Output directory
        #[clic(value_hint = "dir")]
        out_dir: Option<String>,
        /// Runner command
        #[clic(value_hint = "command")]
        runner: Option<String>,
        #[clic(subcommand)]
        cmd: Sub,
    }

    // 1. Compact `-h` keeps only first doc lines; detailed `--help` preserves multi-line paragraphs.
    let Outcome::Exit {
        stdout: compact,
        code: c1,
        ..
    } = HelpApp::parse_from(["-h"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected Exit");
    };
    assert_eq!(c1, exit::OK);
    assert!(compact.contains("Root before help."), "{compact}");
    assert!(compact.contains("Top summary line."), "{compact}");
    assert!(
        !compact.contains("Extended multi-line command overview"),
        "{compact}"
    );
    assert!(
        !compact.contains("Accepts IPv4, IPv6, or DNS hostname."),
        "{compact}"
    );
    assert!(!compact.contains("Must be PEM-encoded X.509"), "{compact}");
    assert!(
        !compact.contains("Binds the configured TCP socket"),
        "{compact}"
    );
    assert!(compact.contains("Network Options:"), "{compact}");
    assert!(compact.contains("TLS Options:"), "{compact}");
    assert!(compact.contains("--host <HOST>"), "{compact}");
    assert!(compact.contains("--tls.cert <CERT_FILE>"), "{compact}");
    assert!(
        compact.contains("Examples:\n  helpapp serve input.txt"),
        "{compact}"
    );
    // Hidden subcommand is omitted from `Commands:` while `help` verb is shown.
    assert!(!compact.contains("internal-diag"), "{compact}");
    assert!(compact.contains("  help "), "{compact}");

    let Outcome::Exit {
        stdout: detailed,
        code: c2,
        ..
    } = HelpApp::parse_from(["--help"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected Exit");
    };
    assert_eq!(c2, exit::OK);
    assert!(
        detailed.contains("Extended multi-line command overview"),
        "{detailed}"
    );
    assert!(
        detailed.contains("Accepts IPv4, IPv6, or DNS hostname."),
        "{detailed}"
    );
    assert!(detailed.contains("Must be PEM-encoded X.509"), "{detailed}");
    assert!(
        detailed.contains("Binds the configured TCP socket"),
        "{detailed}"
    );

    // Custom headings receive ANSI bold cyan styling in `write_outcome_colored`.
    let mut col_out = Vec::new();
    let mut col_err = Vec::new();
    assert_eq!(
        clic::write_outcome_colored(
            HelpApp::parse_from(["--help"], Vec::<(&str, &str)>::new()),
            &mut col_out,
            &mut col_err,
            true,
            false,
        ),
        Err(0)
    );
    let col_str = String::from_utf8(col_out).unwrap();
    assert!(
        col_str.contains("\x1b[1;36mNetwork Options:\x1b[0m"),
        "{col_str}"
    );
    assert!(
        col_str.contains("\x1b[1;36mTLS Options:\x1b[0m"),
        "{col_str}"
    );

    // 2. `help [subcommand]` verb resolves root, subcommand, alias, hidden subcommand, and typo error.
    let Outcome::Exit {
        stdout: help_verb, ..
    } = HelpApp::parse_from(["help"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected Exit");
    };
    assert_eq!(help_verb, detailed);

    let Outcome::Exit {
        stdout: sub_help, ..
    } = HelpApp::parse_from(["help", "s"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected Exit");
    };
    assert!(sub_help.contains("Serve before banner."), "{sub_help}");
    assert!(
        sub_help.contains("Usage: helpapp serve [OPTIONS] <INPUT_FILE>"),
        "{sub_help}"
    );
    assert!(sub_help.contains("-p, --port <PORT>"), "{sub_help}");
    assert!(
        sub_help.contains("Defaults to 8080 when omitted."),
        "{sub_help}"
    );
    assert!(sub_help.contains("Serve examples:"), "{sub_help}");

    // Hidden subcommand still runs on CLI and is omitted from typo suggestions.
    let Outcome::Run(hidden_run) = HelpApp::parse_from(
        ["internal-diag", "--level", "3"],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap() else {
        panic!("expected Run");
    };
    assert_eq!(hidden_run.value.cmd, Sub::InternalDiag { level: 3 });

    let typo_err = HelpApp::parse_from(["internal-dia"], Vec::<(&str, &str)>::new()).unwrap_err();
    assert!(
        !typo_err.to_string().contains("internal-diag"),
        "{typo_err}"
    );

    let bad_help_arg =
        HelpApp::parse_from(["help", "sevre"], Vec::<(&str, &str)>::new()).unwrap_err();
    assert_eq!(bad_help_arg.kind(), ErrorKind::Usage);
    assert!(
        bad_help_arg.to_string().contains("did you mean `serve`"),
        "{bad_help_arg}"
    );

    // 3. Terminal-width wrapping honors `COLUMNS` and `ParseOptions::with_help_width`.
    let Outcome::Exit {
        stdout: wrapped, ..
    } = HelpApp::parse_from(["--help"], [("COLUMNS", "60")]).unwrap()
    else {
        panic!("expected Exit");
    };
    assert!(
        wrapped.lines().count() > detailed.lines().count(),
        "expected wrapping at 60 columns:\n{wrapped}"
    );
    assert!(wrapped.contains("Accepts IPv4"), "{wrapped}");

    let Outcome::Exit {
        stdout: wrapped_opt,
        ..
    } = HelpApp::parse_with(
        ["--help"],
        Vec::<(&str, &str)>::new(),
        ParseOptions::new().with_help_width(60),
    )
    .unwrap()
    else {
        panic!("expected Exit");
    };
    assert_eq!(wrapped, wrapped_opt);

    // 4. Programmatic offline Rust renderers match CLI meta-action outputs.
    assert_eq!(clic::render_help::<HelpApp>(), detailed);
    assert_eq!(clic::render_help_for::<HelpApp>(&["serve"]), sub_help);
    assert_eq!(clic::render_version::<HelpApp>(), "helpapp 2.0.0\n");

    // 5. Configurable `meta(help_subcommand = false)` allows a user `help` subcommand.
    #[derive(Debug, PartialEq, Clic)]
    enum CustomSubs {
        Help,
        Run,
    }
    #[derive(Debug, PartialEq, Clic)]
    #[clic(name = "customhelp", meta(help_subcommand = false))]
    struct CustomHelpApp {
        #[clic(subcommand)]
        cmd: CustomSubs,
    }
    let Outcome::Run(parsed_custom) =
        CustomHelpApp::parse_from(["help"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected Run for user-owned `help` subcommand");
    };
    assert_eq!(parsed_custom.value.cmd, CustomSubs::Help);
}

#[test]
fn print_config_tolerates_omitted_cli_only_positional_diff_mode_scoped_default_and_json_schema() {
    #[derive(Debug, PartialEq, Clic)]
    enum Mode {
        Fast,
        Safe,
    }

    #[derive(Debug, PartialEq, Clic)]
    enum Action {
        /// Run inline command
        Exec(String),
        /// Idle state
        Idle,
    }

    #[derive(Debug, PartialEq, Clic)]
    enum Cmd {
        /// Run worker
        Serve {
            /// Listening port
            #[clic(short = 'p', default = 8080, gt = 0, lt = 65535)]
            port: u16,
            /// Required runtime-only positional
            #[clic(positional, cli_only)]
            target: String,
        },
        /// Hidden admin command
        #[clic(hidden)]
        SecretAdmin {
            #[clic(default = true)]
            force: bool,
        },
    }

    /// Introspection demo.
    #[derive(Debug, PartialEq, Clic)]
    #[clic(name = "intro", version = "1.0.0")]
    struct IntroApp {
        /// Hostname
        #[clic(default = "localhost", min_len = 2, max_len = 64)]
        host: String,
        /// Unique tags
        #[clic(default, unique, min_len = 0, max_len = 5)]
        tags: Vec<String>,
        /// Execution mode
        #[clic(default = Mode::Fast)]
        mode: Mode,
        /// Action enum
        action: Option<Action>,
        /// Coordinate pair
        #[clic(default = (1u16, "a".to_owned()))]
        pair: (u16, String),
        /// Extra labels
        #[clic(default, min_len = 0, max_len = 10)]
        labels: BTreeMap<String, String>,
        /// Secret API key
        #[clic(default = Secret::new("TOP_SECRET_DEF".to_owned()))]
        api_key: Secret<String>,
        /// Deprecated legacy knob
        #[clic(deprecated = "use --host")]
        old_host: Option<String>,
        #[clic(subcommand)]
        cmd: Cmd,
    }

    // 1. `--print-config` succeeds even when required `cli_only` positional `target` is omitted.
    let Outcome::Exit {
        stdout: eff_toml,
        code,
        ..
    } = IntroApp::parse_from(
        ["--print-config", "serve", "--port", "9090"],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap()
    else {
        panic!("expected Exit");
    };
    assert_eq!(code, exit::OK);
    assert!(
        eff_toml.contains("host = \"localhost\"  # default"),
        "{eff_toml}"
    );
    assert!(
        eff_toml.contains("port = 9090  # from cli --port 9090"),
        "{eff_toml}"
    );
    assert!(eff_toml.contains("api_key = \"<redacted>\""), "{eff_toml}");
    assert!(!eff_toml.contains("TOP_SECRET_DEF"), "{eff_toml}");
    assert!(!eff_toml.contains("target"), "{eff_toml}");

    // Still rejects invalid config values during `--print-config` even when `target` is omitted.
    let bad_pc = IntroApp::parse_from(
        ["--print-config", "serve", "--port", "0"],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap_err();
    assert_eq!(bad_pc.kind(), ErrorKind::Validation);

    // 2. `--print-config-diff` omits defaults and keeps only non-default overrides.
    let Outcome::Exit {
        stdout: diff_none, ..
    } = IntroApp::parse_from(["--print-config-diff", "serve"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected Exit");
    };
    assert!(
        diff_none.contains("all values match defaults"),
        "{diff_none}"
    );
    assert!(!diff_none.contains("host ="), "{diff_none}");
    assert!(!diff_none.contains("port ="), "{diff_none}");

    let Outcome::Exit {
        stdout: diff_some, ..
    } = IntroApp::parse_from(
        ["--print-config-diff", "serve", "--port", "9090"],
        [("INTRO_API_KEY", "LIVE_SECRET")],
    )
    .unwrap()
    else {
        panic!("expected Exit");
    };
    assert!(
        diff_some.contains("port = 9090  # from cli --port 9090"),
        "{diff_some}"
    );
    assert!(
        diff_some.contains("api_key = \"<redacted>\"  # from env INTRO_API_KEY"),
        "{diff_some}"
    );
    assert!(!diff_some.contains("LIVE_SECRET"), "{diff_some}");
    assert!(!diff_some.contains("host ="), "{diff_some}");

    let Outcome::Exit {
        stdout: diff_json, ..
    } = IntroApp::parse_from(
        ["--print-config-diff=json", "serve", "--port", "9090"],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap()
    else {
        panic!("expected Exit");
    };
    assert!(diff_json.contains("\"port\": 9090"), "{diff_json}");
    assert!(!diff_json.contains("\"host\""), "{diff_json}");

    // 3. Subcommand-scoped `--print-default-config` emits only the selected subcommand section,
    //    and hides `#[clic(hidden)]` subcommands in root templates.
    let root_def = clic::render_default_config::<IntroApp>(None).unwrap();
    assert!(root_def.contains("[serve]"), "{root_def}");
    assert!(!root_def.contains("[secret_admin]"), "{root_def}");
    assert!(!root_def.contains("TOP_SECRET_DEF"), "{root_def}");

    let Outcome::Exit {
        stdout: sub_def, ..
    } = IntroApp::parse_from(
        ["serve", "--print-default-config"],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap()
    else {
        panic!("expected Exit");
    };
    assert!(
        sub_def.contains("# Default configuration template for intro serve"),
        "{sub_def}"
    );
    assert!(sub_def.contains("[serve]"), "{sub_def}");
    assert!(sub_def.contains("port = 8080"), "{sub_def}");
    assert!(!sub_def.contains("host = \"localhost\""), "{sub_def}");
    assert!(!sub_def.contains("target"), "{sub_def}");

    let Outcome::Exit {
        stdout: sub_def_json,
        ..
    } = IntroApp::parse_from(
        ["serve", "--print-default-config=json"],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap()
    else {
        panic!("expected Exit");
    };
    assert!(sub_def_json.contains("\"serve\""), "{sub_def_json}");
    assert!(sub_def_json.contains("\"port\": 8080"), "{sub_def_json}");
    assert!(!sub_def_json.contains("\"host\""), "{sub_def_json}");

    #[cfg(feature = "toml")]
    {
        // Scoped template loads directly back into the command.
        let Outcome::Run(rt) = IntroApp::parse_with(
            ["serve", "file.txt"],
            Vec::<(&str, &str)>::new(),
            ParseOptions::new().with_config_str("toml", &sub_def),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(
            rt.value.cmd,
            Cmd::Serve {
                port: 8080,
                target: "file.txt".into()
            }
        );
    }

    // 4. `--print-schema` emits valid JSON Schema Draft 2020-12 and matches `clic::render_schema`.
    let Outcome::Exit {
        stdout: schema_str, ..
    } = IntroApp::parse_from(["--print-schema"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected Exit");
    };
    assert_eq!(schema_str, clic::render_schema::<IntroApp>());
    assert!(
        schema_str.contains("https://json-schema.org/draft/2020-12/schema"),
        "{schema_str}"
    );
    assert!(schema_str.contains("\"writeOnly\": true"), "{schema_str}");
    assert!(!schema_str.contains("TOP_SECRET_DEF"), "{schema_str}");
    assert!(!schema_str.contains("\"secret_admin\""), "{schema_str}");
    assert!(!schema_str.contains("\"target\""), "{schema_str}");
    assert!(schema_str.contains("\"uniqueItems\": true"), "{schema_str}");
    assert!(
        schema_str.contains("\"exclusiveMinimum\": 0"),
        "{schema_str}"
    );
    assert!(
        schema_str.contains("\"exclusiveMaximum\": 65535"),
        "{schema_str}"
    );
    assert!(schema_str.contains("\"minLength\": 2"), "{schema_str}");
    assert!(schema_str.contains("\"maxLength\": 64"), "{schema_str}");
    assert!(schema_str.contains("\"prefixItems\""), "{schema_str}");
    assert!(schema_str.contains("\"oneOf\""), "{schema_str}");
    assert!(schema_str.contains("\"deprecated\": true"), "{schema_str}");
    assert!(
        schema_str.contains("\"additionalProperties\": false"),
        "{schema_str}"
    );

    #[cfg(feature = "json")]
    {
        use clic::format::ConfigFormat;
        let origin = clic::tree::Origin::file(
            "schema.json",
            std::path::PathBuf::from("."),
            schema_str.clone(),
        );
        let parsed_schema = clic::format::json::JsonFormat
            .parse(&origin, &schema_str)
            .expect("JSON Schema output must be valid RFC 8259 JSON");
        assert!(parsed_schema.contains_key("$schema"));
        assert!(parsed_schema.contains_key("properties"));
    }

    // Subcommand-scoped `--print-schema`.
    let Outcome::Exit {
        stdout: sub_schema, ..
    } = IntroApp::parse_from(["serve", "--print-schema"], Vec::<(&str, &str)>::new()).unwrap()
    else {
        panic!("expected Exit");
    };
    assert!(
        sub_schema.contains("\"title\": \"intro serve\""),
        "{sub_schema}"
    );
    assert!(sub_schema.contains("\"serve\""), "{sub_schema}");
    assert!(!sub_schema.contains("\"host\""), "{sub_schema}");
}

#[cfg(feature = "completions")]
#[test]
fn completions_fix_stray_bash_lines_nested_dotted_flags_positionals_hints_and_bare_zsh() {
    #[derive(Debug, PartialEq, Clic)]
    enum LogFmt {
        Text,
        Json,
    }

    #[derive(Debug, PartialEq, Clic)]
    struct TlsOpts {
        #[clic(value_hint = "path")]
        cert: Option<String>,
        enabled: bool,
    }

    #[derive(Debug, PartialEq, Clic)]
    enum CompCmd {
        /// Run command
        Run {
            #[clic(value_hint = "dir")]
            work_dir: Option<String>,
            #[clic(value_hint = "command")]
            shell_cmd: Option<String>,
            #[clic(value_hint = "hostname")]
            peer: Option<String>,
            #[clic(positional)]
            input: Option<clic::Path>,
        },
        #[clic(hidden)]
        SecretCmd,
    }

    #[derive(Debug, PartialEq, Clic)]
    #[clic(name = "compapp", version = "1.0.0")]
    struct CompApp {
        #[clic(default = LogFmt::Text)]
        fmt: LogFmt,
        tls: TlsOpts,
        #[clic(subcommand)]
        cmd: CompCmd,
    }

    let bash = clic::render_completions::<CompApp>("bash").unwrap();
    let zsh = clic::render_completions::<CompApp>("zsh").unwrap();
    let fish = clic::render_completions::<CompApp>("fish").unwrap();

    // 1. No stray Bash `COMPREPLY` lines in Zsh or Fish!
    assert!(!zsh.contains("COMPREPLY"), "{zsh}");
    assert!(!fish.contains("COMPREPLY"), "{fish}");

    // 2. Nested struct dotted flags & negation present in all 3 shells.
    for (shell_name, script) in [("bash", &bash), ("zsh", &zsh), ("fish", &fish)] {
        assert!(
            script.contains("--tls.cert") || script.contains("-l tls.cert"),
            "{shell_name}:\n{script}"
        );
        assert!(
            script.contains("--tls.enabled") || script.contains("-l tls.enabled"),
            "{shell_name}:\n{script}"
        );
        assert!(
            script.contains("--no-tls.enabled") || script.contains("-l no-tls.enabled"),
            "{shell_name}:\n{script}"
        );
        // Hidden subcommand omitted; `help` verb and new built-ins present.
        assert!(!script.contains("secret-cmd"), "{shell_name}:\n{script}");
        assert!(script.contains("print-schema"), "{shell_name}:\n{script}");
        assert!(
            script.contains("print-config-diff"),
            "{shell_name}:\n{script}"
        );
        assert!(script.contains("help"), "{shell_name}:\n{script}");
    }

    // 3. Bash `--flag=value`, `value_hint` actions, and positional file completion.
    assert!(bash.contains("if [[ \"$cur\" == --*=* ]]; then"), "{bash}");
    assert!(
        bash.contains("compgen -P \"$opt=\" -W \"text json\""),
        "{bash}"
    );
    assert!(bash.contains("compgen -d"), "{bash}");
    assert!(bash.contains("compgen -c"), "{bash}");
    assert!(bash.contains("compgen -A hostname"), "{bash}");
    assert!(bash.contains("compgen -f -- \"$cur\""), "{bash}");

    // 4. Zsh `value_hint` actions and positional `_files`.
    assert!(zsh.contains("_files -/"), "{zsh}");
    assert!(zsh.contains("_command_names -e"), "{zsh}");
    assert!(zsh.contains("_hosts"), "{zsh}");
    assert!(zsh.contains("'1:input:_files'"), "{zsh}");

    // 5. Fish `value_hint` actions and positional `-F`.
    assert!(fish.contains("__fish_complete_directories"), "{fish}");
    assert!(fish.contains("__fish_complete_command"), "{fish}");
    assert!(fish.contains("__fish_print_hostnames"), "{fish}");
    assert!(
        fish.contains("complete -c compapp -n '__fish_seen_subcommand_from run' -F"),
        "{fish}"
    );

    // 6. Zsh bare mode emits `bare_opts` with `key=` entries.
    #[derive(Debug, PartialEq, Clic)]
    #[clic(name = "barecomp", overrides = "bare")]
    struct BareComp {
        #[clic(default = 8080)]
        port: u16,
        tls: TlsOpts,
    }
    let bare_zsh = clic::render_completions::<BareComp>("zsh").unwrap();
    assert!(bare_zsh.contains("bare_opts=("), "{bare_zsh}");
    assert!(bare_zsh.contains("'port=:"), "{bare_zsh}");
    assert!(bare_zsh.contains("'tls.cert=:"), "{bare_zsh}");
    assert!(!bare_zsh.contains("COMPREPLY"), "{bare_zsh}");

    // 7. Generated Bash script passes `bash -n` syntax check.
    let status = std::process::Command::new("bash")
        .arg("-n")
        .stdin(std::process::Stdio::piped())
        .spawn()
        .and_then(|mut child| {
            use std::io::Write;
            if let Some(mut stdin) = child.stdin.take() {
                stdin.write_all(bash.as_bytes())?;
            }
            child.wait()
        })
        .expect("bash syntax check failed to run");
    assert!(
        status.success(),
        "generated bash completion has syntax error:\n{bash}"
    );
}

#[test]
fn secret_file_env_cli_dotted_bare_conflicts_help_and_completions() {
    #[derive(Debug, PartialEq, Clic)]
    struct DbSecret {
        /// Database password
        #[clic(secret_file)]
        password: Option<Secret<String>>,
    }

    #[derive(Debug, PartialEq, Clic)]
    #[clic(name = "sfapp")]
    struct SfApp {
        /// Primary API token
        #[clic(secret_file)]
        token: Secret<String>,
        /// External service key
        #[clic(env = ["NEW_KEY", "OLD_KEY"], secret_file)]
        service_key: Option<Secret<String>>,
        db: DbSecret,
    }

    let dir = temp_dir("secret-file");
    let lf_file = dir.join("tok_lf.txt");
    let crlf_file = dir.join("tok_crlf.txt");
    let multi_file = dir.join("tok_multi.txt");
    let db_file = dir.join("db_pw.txt");
    let redacted_file = dir.join("redacted.txt");
    fs::write(&lf_file, "  spaced-token  \n").unwrap();
    fs::write(&crlf_file, "crlf-secret\r\n").unwrap();
    fs::write(&multi_file, "line1\nline2\n\n").unwrap();
    fs::write(&db_file, "db-s3cr3t\n").unwrap();
    fs::write(&redacted_file, "<redacted>\n").unwrap();

    // 1. Prefixed `<PREFIX>_<FIELD>_FILE` strips exactly one trailing `\n` (preserving spaces).
    let Outcome::Run(from_env) = SfApp::parse_from(
        Vec::<&str>::new(),
        [
            ("SFAPP_TOKEN_FILE", lf_file.to_str().unwrap()),
            ("SFAPP_DB__PASSWORD_FILE", db_file.to_str().unwrap()),
            ("NEW_KEY_FILE", crlf_file.to_str().unwrap()),
            ("OLD_KEY", "legacy-should-lose"),
        ],
    )
    .unwrap() else {
        panic!("expected Run");
    };
    assert_eq!(from_env.value.token.expose(), "  spaced-token  ");
    assert_eq!(
        from_env
            .value
            .db
            .password
            .as_ref()
            .map(|s| s.expose().as_str()),
        Some("db-s3cr3t")
    );
    assert_eq!(
        from_env
            .value
            .service_key
            .as_ref()
            .map(|s| s.expose().as_str()),
        Some("crlf-secret")
    );

    // 2. Strips at most one trailing newline, preserving internal newlines and second trailing `\n`.
    let Outcome::Run(multi) = SfApp::parse_from(
        ["--token-file", multi_file.to_str().unwrap()],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap() else {
        panic!("expected Run");
    };
    assert_eq!(multi.value.token.expose(), "line1\nline2\n");

    // 3. CLI `--token-file` and dotted `--db.password-file` work without `allow_cli`,
    //    while direct `--token` is still rejected!
    let Outcome::Run(from_cli) = SfApp::parse_from(
        [
            format!("--token-file={}", crlf_file.display()),
            "--db.password-file".to_owned(),
            db_file.display().to_string(),
        ],
        [("SFAPP_TOKEN", "env-overridden")],
    )
    .unwrap() else {
        panic!("expected Run");
    };
    assert_eq!(from_cli.value.token.expose(), "crlf-secret");
    assert_eq!(
        from_cli
            .value
            .db
            .password
            .as_ref()
            .map(|s| s.expose().as_str()),
        Some("db-s3cr3t")
    );

    let direct_cli_err =
        SfApp::parse_from(["--token", "plain-leak"], Vec::<(&str, &str)>::new()).unwrap_err();
    assert_eq!(direct_cli_err.kind(), ErrorKind::Operation);
    assert!(!direct_cli_err.to_string().contains("plain-leak"));

    // 4. Setting both direct env var and `*_FILE` fails with Usage error (prefixed & custom).
    let conflict_prefixed = SfApp::parse_from(
        Vec::<&str>::new(),
        [
            ("SFAPP_TOKEN", "direct"),
            ("SFAPP_TOKEN_FILE", lf_file.to_str().unwrap()),
        ],
    )
    .unwrap_err();
    assert_eq!(conflict_prefixed.kind(), ErrorKind::Usage);
    assert!(
        conflict_prefixed.to_string().contains("SFAPP_TOKEN")
            && conflict_prefixed.to_string().contains("SFAPP_TOKEN_FILE"),
        "{conflict_prefixed}"
    );

    let conflict_custom = SfApp::parse_from(
        Vec::<&str>::new(),
        [
            ("SFAPP_TOKEN", "ok"),
            ("NEW_KEY", "direct"),
            ("NEW_KEY_FILE", crlf_file.to_str().unwrap()),
        ],
    )
    .unwrap_err();
    assert_eq!(conflict_custom.kind(), ErrorKind::Usage);
    assert!(
        conflict_custom.to_string().contains("NEW_KEY_FILE"),
        "{conflict_custom}"
    );

    // 5. Missing file returns `ErrorKind::Io`; `<redacted>` in file is rejected fail-closed.
    let missing_err = SfApp::parse_from(
        ["--token-file", dir.join("nope.txt").to_str().unwrap()],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap_err();
    assert_eq!(missing_err.kind(), ErrorKind::Io);

    let redacted_err = SfApp::parse_from(
        ["--token-file", redacted_file.to_str().unwrap()],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap_err();
    assert_eq!(redacted_err.kind(), ErrorKind::Validation);

    // 6. `--print-config` redacts secret bytes and keeps file provenance safely.
    let Outcome::Exit {
        stdout: pc_toml, ..
    } = SfApp::parse_from(
        [
            "--token-file",
            crlf_file.to_str().unwrap(),
            "--print-config",
        ],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap()
    else {
        panic!("expected Exit");
    };
    assert!(pc_toml.contains("token = \"<redacted>\""), "{pc_toml}");
    assert!(pc_toml.contains("--token-file"), "{pc_toml}");
    assert!(!pc_toml.contains("crlf-secret"), "{pc_toml}");

    // 7. Bare mode (`overrides = "bare"`) accepts `token-file=<path>` and `db.password-file=<path>`.
    #[derive(Debug, PartialEq, Clic)]
    #[clic(name = "sfbare", overrides = "bare")]
    struct SfBare {
        #[clic(secret_file)]
        token: Secret<String>,
        db: DbSecret,
    }
    let Outcome::Run(bare_run) = SfBare::parse_from(
        [
            format!("token-file={}", crlf_file.display()),
            format!("db.password-file={}", db_file.display()),
        ],
        Vec::<(&str, &str)>::new(),
    )
    .unwrap() else {
        panic!("expected Run");
    };
    assert_eq!(bare_run.value.token.expose(), "crlf-secret");
    assert_eq!(
        bare_run
            .value
            .db
            .password
            .as_ref()
            .map(|s| s.expose().as_str()),
        Some("db-s3cr3t")
    );

    // 8. `--help`, `--print-default-config`, typo suggestion, and completions advertise `--*-file` & `*_FILE`.
    let help = clic::render_help::<SfApp>();
    assert!(help.contains("--token-file <file>"), "{help}");
    assert!(help.contains("--db.password-file <file>"), "{help}");
    assert!(help.contains("SFAPP_TOKEN, SFAPP_TOKEN_FILE"), "{help}");
    assert!(
        help.contains("NEW_KEY, NEW_KEY_FILE, OLD_KEY, OLD_KEY_FILE"),
        "{help}"
    );

    let def_cfg = clic::render_default_config::<SfApp>(None).unwrap();
    assert!(
        def_cfg.contains("SFAPP_TOKEN, SFAPP_TOKEN_FILE"),
        "{def_cfg}"
    );

    let typo = SfApp::parse_from(["--token-fil", "x"], Vec::<(&str, &str)>::new()).unwrap_err();
    assert!(
        typo.to_string().contains("did you mean `--token-file`"),
        "{typo}"
    );

    #[cfg(feature = "completions")]
    {
        let bash = clic::render_completions::<SfApp>("bash").unwrap();
        let zsh = clic::render_completions::<SfApp>("zsh").unwrap();
        let fish = clic::render_completions::<SfApp>("fish").unwrap();
        assert!(bash.contains("--token-file"), "{bash}");
        assert!(bash.contains("--db.password-file"), "{bash}");
        assert!(bash.contains("compgen -f"), "{bash}");
        assert!(zsh.contains("--token-file"), "{zsh}");
        assert!(zsh.contains(":_files"), "{zsh}");
        assert!(fish.contains("-l token-file -r -F"), "{fish}");
        assert!(fish.contains("-l db.password-file -r -F"), "{fish}");
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn interactive_redacted_roundtrip_payload_enums_tuples_defaults_and_confirm() {
    #[derive(Debug, PartialEq, Clic)]
    enum EnvKind {
        Dev,
        Prod,
    }

    fn check_non_empty_user(a: &AuthMode) -> Result<(), &'static str> {
        if let AuthMode::Basic { user, .. } = a
            && user == "root"
        {
            return Err("root user is disallowed");
        }
        Ok(())
    }

    #[derive(Debug, PartialEq, Clic)]
    #[clic(validate = check_non_empty_user)]
    enum AuthMode {
        None,
        Bearer(Secret<String>),
        Pair(String, u16),
        Basic {
            user: String,
            #[clic(prompt("Basic password", confirm))]
            pass: Secret<String>,
            #[clic(default = 30)]
            timeout: u16,
        },
    }

    #[derive(Debug, PartialEq, Clic)]
    struct NetPrompt {
        #[clic(prompt, default = 8080)]
        port: u16,
    }

    #[derive(Debug, PartialEq, Clic)]
    #[clic(name = "pr42prompt", interactive)]
    struct PromptApp {
        /// API password
        #[clic(prompt("API Password", confirm))]
        password: Secret<String>,
        /// Optional backup key
        backup: Option<Secret<String>>,
        /// Auth strategy
        auth: AuthMode,
        /// Target endpoint
        endpoint: (String, u16),
        /// Optional window
        #[clic(default = (1u16, 10u16))]
        window: (u16, u16),
        /// Environment
        #[clic(prompt(confirm), default = EnvKind::Dev)]
        env_kind: EnvKind,
        /// Net settings
        net: NetPrompt,
    }

    // 1. Full interactive session:
    //    - `password` mismatches confirmation once, then matches
    //    - `auth` picks `basic`, enters disallowed `root` -> enum validator re-prompts, then succeeds
    //    - `endpoint` rejects non-numeric port on element 2 and re-prompts element 2
    //    - `env_kind` accepts blank Enter to keep default (skipping confirmation!)
    //    - `net.port` accepts blank Enter to keep default 8080
    let (mock, log) = MockPrompter::new([
        Some("first-pw"),
        Some("wrong-confirm"), // mismatch!
        Some("good-pw"),
        Some("good-pw"), // confirmed!
        Some("basic"),
        Some("root"),
        Some("pw1"),
        Some("pw1"), // fails check_non_empty_user -> re-prompts auth
        Some("4"),   // 4 = basic
        Some("alice"),
        Some("basic-pw"),
        Some("bad-basic-pw"), // mismatch inside struct variant confirm!
        Some("basic-pw"),
        Some("basic-pw"), // confirmed!
        Some("api.local"),
        Some("not-a-port"), // element 2 validation error -> re-prompts element 2
        Some("443"),
        Some(""), // env_kind blank -> keeps default Dev, skips confirmation
        Some(""), // net.port blank -> keeps default 8080
    ]);

    let Outcome::Run(parsed) = PromptApp::parse_with(
        Vec::<&str>::new(),
        Vec::<(&str, &str)>::new(),
        ParseOptions::new().with_prompter(mock),
    )
    .unwrap() else {
        panic!("expected Run");
    };
    assert_eq!(parsed.value.password.expose(), "good-pw");
    assert_eq!(parsed.value.backup, None);
    assert_eq!(
        parsed.value.auth,
        AuthMode::Basic {
            user: "alice".into(),
            pass: Secret::new("basic-pw".into()),
            timeout: 30,
        }
    );
    assert_eq!(parsed.value.endpoint, ("api.local".into(), 443));
    assert_eq!(parsed.value.window, (1, 10));
    assert_eq!(parsed.value.env_kind, EnvKind::Dev);
    assert_eq!(parsed.value.net.port, 8080);

    let errs = &log.lock().unwrap().errors;
    assert!(
        errs.iter()
            .filter(|e| e.contains("values do not match"))
            .count()
            == 2,
        "expected 2 mismatch errors, got: {errs:?}"
    );
    assert!(
        errs.iter().any(|e| e.contains("root user is disallowed")),
        "{errs:?}"
    );

    // 2. Payload enum unit, newtype secret, and tuple variants + optional/defaulted tuple skip & override.
    let (mock2, _) = MockPrompter::new([
        Some("pw-ok"),
        Some("pw-ok"),
        Some("bearer"),
        Some("tok-xyz"),
        Some("db.local"),
        Some("5432"),
        Some("prod"),
        Some("prod"), // confirm matching unit enum
        Some("9090"), // override defaulted `#[clic(prompt)]` nested field
    ]);
    let Outcome::Run(p2) = PromptApp::parse_with(
        Vec::<&str>::new(),
        Vec::<(&str, &str)>::new(),
        ParseOptions::new().with_prompter(mock2),
    )
    .unwrap() else {
        panic!("expected Run");
    };
    assert_eq!(
        p2.value.auth,
        AuthMode::Bearer(Secret::new("tok-xyz".into()))
    );
    assert_eq!(p2.value.env_kind, EnvKind::Prod);
    assert_eq!(p2.value.net.port, 9090);

    let (mock3, _) = MockPrompter::new([
        Some("pw-ok"),
        Some("pw-ok"),
        Some(""),     // backup optional blank
        Some("pair"), // tuple enum variant
        Some("host-a"),
        Some("8000"),
        Some("ep"),
        Some("80"),
        Some(""), // window forced blank on elem 1 -> keeps default (1, 10) without asking elem 2!
        Some(""), // env_kind blank -> Dev
        Some(""), // net.port blank -> 8080
    ]);
    let Outcome::Run(p3) = PromptApp::parse_with(
        ["--interactive"],
        Vec::<(&str, &str)>::new(),
        ParseOptions::new().with_prompter(mock3),
    )
    .unwrap() else {
        panic!("expected Run");
    };
    assert_eq!(p3.value.auth, AuthMode::Pair("host-a".into(), 8000));
    assert_eq!(p3.value.window, (1, 10));

    // 3. `"<redacted>"` round-trip re-prompting from `--print-config`:
    //    Active interactive session re-prompts only redacted secrets; non-interactive fails closed!
    #[cfg(feature = "toml")]
    {
        let Outcome::Exit {
            stdout: saved_toml, ..
        } = PromptApp::parse_with(
            ["--print-config"],
            [("PR42PROMPT_BACKUP", "orig-backup")],
            ParseOptions::new().with_prompter(
                MockPrompter::new([
                    Some("orig-pw"),
                    Some("orig-pw"),
                    Some("none"),
                    Some("h"),
                    Some("1"),
                    Some(""),
                    Some(""),
                ])
                .0,
            ),
        )
        .unwrap()
        else {
            panic!("expected Exit");
        };
        assert!(
            saved_toml.contains("password = \"<redacted>\""),
            "{saved_toml}"
        );
        assert!(
            saved_toml.contains("backup = \"<redacted>\""),
            "{saved_toml}"
        );

        // Non-interactive reload of `<redacted>` config fails closed!
        let fail_closed = PromptApp::parse_with(
            ["--no-interactive"],
            Vec::<(&str, &str)>::new(),
            ParseOptions::new().with_config_str("toml", &saved_toml),
        )
        .unwrap_err();
        assert_eq!(fail_closed.kind(), ErrorKind::Validation);

        // Interactive reload re-prompts `password` (required + confirm) and `backup` (optional: blank clears `<redacted>` -> None)!
        let (rt_mock, rt_log) = MockPrompter::new([
            Some("new-pw"),
            Some("new-pw"),
            Some(""), // blank on optional redacted `backup` -> unsets placeholder to None
        ]);
        let Outcome::Run(reloaded) = PromptApp::parse_with(
            Vec::<&str>::new(),
            Vec::<(&str, &str)>::new(),
            ParseOptions::new()
                .with_config_str("toml", &saved_toml)
                .with_prompter(rt_mock),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(reloaded.value.password.expose(), "new-pw");
        assert_eq!(reloaded.value.backup, None);
        assert_eq!(reloaded.value.auth, AuthMode::None);
        assert_eq!(reloaded.value.endpoint, ("h".into(), 1));
        // Only password (+ confirm) and backup were prompted — non-secret fields from config were NOT re-prompted!
        assert_eq!(rt_log.lock().unwrap().prompts.len(), 3);
    }

    // 4. `prompt(confirm)` also works on bool and list fields.
    #[derive(Debug, PartialEq, Clic)]
    #[clic(name = "confirmmisc")]
    struct ConfirmMisc {
        #[clic(prompt("Enable feature", confirm))]
        enable: bool,
        #[clic(prompt("Tags", confirm))]
        tags: Vec<String>,
    }
    let (cm_mock, cm_log) = MockPrompter::new([
        Some("yes"),
        Some("no"), // mismatch bool
        Some("y"),
        Some("yes"), // both true -> match!
        Some("a, b"),
        Some("a, c"), // mismatch list
        Some("a, b"),
        Some("a,b"), // same trimmed items -> match!
    ]);
    let Outcome::Run(cm) = ConfirmMisc::parse_with(
        Vec::<&str>::new(),
        Vec::<(&str, &str)>::new(),
        ParseOptions::new().with_prompter(cm_mock),
    )
    .unwrap() else {
        panic!("expected Run");
    };
    assert!(cm.value.enable);
    assert_eq!(cm.value.tags, ["a", "b"]);
    assert_eq!(cm_log.lock().unwrap().errors.len(), 2);
}
