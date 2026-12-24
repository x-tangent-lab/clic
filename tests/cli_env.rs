//! Tests for the schema-guided hybrid CLI parser, environment variable mapper
//! (with warnings and `strict_env`), and opt-in standard option packs.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use clic::__private::cli::{MetaAction, apply_cli_ops, parse_args};
use clic::__private::env::parse_env;
use clic::__private::schema::{
    CommandSpec, DEFAULT_REDACTED, Discover, EnvBinding, EnvPrefix, FieldSpec, MetaConfig,
    OverrideSyntax, PromptMode, SourceRule, SubcommandSpec, TypeSpec,
};
use clic::tree::{Entry, Node, Origin, Scalar, Table, lay};
use clic::value::ReadCtx;
use clic::{Color, ErrorKind, Format, LogLevel, Value, Verbosity};

const FORWARD_FIELDS: &[FieldSpec] = &[
    FieldSpec {
        name: "listen",
        long: "listen",
        short: None,
        doc: "Listen address",
        type_spec: TypeSpec::String,
        required: true,
        default_display: None,
        positional: false,
        variadic: false,
        countable: false,
        env: EnvBinding::Default,
        source: SourceRule::Any,
        prompt: PromptMode::Inherit,
        secret: false,
        allow_cli: false,
        hidden: false,
        constraints: &[],
        conflicts_with: &[],
        requires: &[],
        validator: None,
        ..FieldSpec::PLACEHOLDER
    },
    FieldSpec {
        name: "to",
        long: "to",
        short: None,
        doc: "Target address",
        type_spec: TypeSpec::String,
        required: true,
        default_display: None,
        positional: false,
        variadic: false,
        countable: false,
        env: EnvBinding::Default,
        source: SourceRule::Any,
        prompt: PromptMode::Inherit,
        secret: false,
        allow_cli: false,
        hidden: false,
        constraints: &[],
        conflicts_with: &[],
        requires: &[],
        validator: None,
        ..FieldSpec::PLACEHOLDER
    },
];

const FORWARD_SPEC: TypeSpec = TypeSpec::Struct(FORWARD_FIELDS);
const STRING_SPEC: TypeSpec = TypeSpec::String;

const ROOT_FIELDS: &[FieldSpec] = &[
    FieldSpec {
        name: "work_dir",
        long: "work-dir",
        short: Some('w'),
        doc: "Working directory",
        type_spec: TypeSpec::Path,
        required: false,
        default_display: None,
        positional: false,
        variadic: false,
        countable: false,
        env: EnvBinding::Default,
        source: SourceRule::Any,
        prompt: PromptMode::Inherit,
        secret: false,
        allow_cli: false,
        hidden: false,
        constraints: &[],
        conflicts_with: &[],
        requires: &[],
        validator: None,
        ..FieldSpec::PLACEHOLDER
    },
    FieldSpec {
        name: "verbose",
        long: "verbose",
        short: Some('v'),
        doc: "Increase verbosity",
        type_spec: TypeSpec::Integer("u8"),
        required: false,
        default_display: Some("0"),
        positional: false,
        variadic: false,
        countable: true,
        env: EnvBinding::Disabled,
        source: SourceRule::CliOnly,
        prompt: PromptMode::Never,
        secret: false,
        allow_cli: false,
        hidden: false,
        constraints: &[],
        conflicts_with: &["quiet"],
        requires: &[],
        validator: None,
        ..FieldSpec::PLACEHOLDER
    },
    FieldSpec {
        name: "quiet",
        long: "quiet",
        short: Some('q'),
        doc: "Quiet output",
        type_spec: TypeSpec::Bool,
        required: false,
        default_display: Some("false"),
        positional: false,
        variadic: false,
        countable: false,
        env: EnvBinding::Default,
        source: SourceRule::Any,
        prompt: PromptMode::Never,
        secret: false,
        allow_cli: false,
        hidden: false,
        constraints: &[],
        conflicts_with: &["verbose"],
        requires: &[],
        validator: None,
        ..FieldSpec::PLACEHOLDER
    },
    FieldSpec {
        name: "api_token",
        long: "api-token",
        short: None,
        doc: "Custom env token",
        type_spec: TypeSpec::String,
        required: false,
        default_display: None,
        positional: false,
        variadic: false,
        countable: false,
        env: EnvBinding::Custom("CUSTOM_API_TOKEN"),
        source: SourceRule::Any,
        prompt: PromptMode::Inherit,
        secret: true,
        allow_cli: false,
        hidden: false,
        constraints: &[],
        conflicts_with: &[],
        requires: &[],
        validator: None,
        ..FieldSpec::PLACEHOLDER
    },
];

const SERVE_FIELDS: &[FieldSpec] = &[
    FieldSpec {
        name: "port",
        long: "port",
        short: Some('p'),
        doc: "Port number",
        type_spec: TypeSpec::Integer("u16"),
        required: false,
        default_display: Some("8080"),
        positional: false,
        variadic: false,
        countable: false,
        env: EnvBinding::Default,
        source: SourceRule::Any,
        prompt: PromptMode::Inherit,
        secret: false,
        allow_cli: false,
        hidden: false,
        constraints: &[],
        conflicts_with: &[],
        requires: &[],
        validator: None,
        ..FieldSpec::PLACEHOLDER
    },
    FieldSpec {
        name: "strict",
        long: "strict",
        short: Some('s'),
        doc: "Strict mode",
        type_spec: TypeSpec::Bool,
        required: false,
        default_display: Some("false"),
        positional: false,
        variadic: false,
        countable: false,
        env: EnvBinding::Default,
        source: SourceRule::Any,
        prompt: PromptMode::Inherit,
        secret: false,
        allow_cli: false,
        hidden: false,
        constraints: &[],
        conflicts_with: &[],
        requires: &[],
        validator: None,
        ..FieldSpec::PLACEHOLDER
    },
    FieldSpec {
        name: "allow",
        long: "allow",
        short: None,
        doc: "Allowed origins",
        type_spec: TypeSpec::List(&STRING_SPEC),
        required: false,
        default_display: None,
        positional: false,
        variadic: false,
        countable: false,
        env: EnvBinding::Default,
        source: SourceRule::Any,
        prompt: PromptMode::Inherit,
        secret: false,
        allow_cli: false,
        hidden: false,
        constraints: &[],
        conflicts_with: &[],
        requires: &[],
        validator: None,
        ..FieldSpec::PLACEHOLDER
    },
    FieldSpec {
        name: "forwards",
        long: "forwards",
        short: None,
        doc: "Named port forwards",
        type_spec: TypeSpec::Map(&FORWARD_SPEC),
        required: false,
        default_display: None,
        positional: false,
        variadic: false,
        countable: false,
        env: EnvBinding::Default,
        source: SourceRule::Any,
        prompt: PromptMode::Inherit,
        secret: false,
        allow_cli: false,
        hidden: false,
        constraints: &[],
        conflicts_with: &[],
        requires: &[],
        validator: None,
        ..FieldSpec::PLACEHOLDER
    },
    FieldSpec {
        name: "files",
        long: "",
        short: None,
        doc: "Input files",
        type_spec: TypeSpec::List(&STRING_SPEC),
        required: false,
        default_display: None,
        positional: true,
        variadic: true,
        countable: false,
        env: EnvBinding::Default,
        source: SourceRule::Any,
        prompt: PromptMode::Inherit,
        secret: false,
        allow_cli: false,
        hidden: false,
        constraints: &[],
        conflicts_with: &[],
        requires: &[],
        validator: None,
        ..FieldSpec::PLACEHOLDER
    },
];

const CHECK_FIELDS: &[FieldSpec] = &[FieldSpec {
    name: "target",
    long: "target",
    short: None,
    doc: "Target file",
    type_spec: TypeSpec::Path,
    required: true,
    default_display: None,
    positional: true,
    variadic: false,
    countable: false,
    env: EnvBinding::Default,
    source: SourceRule::Any,
    prompt: PromptMode::Inherit,
    secret: false,
    allow_cli: false,
    hidden: false,
    constraints: &[],
    conflicts_with: &[],
    requires: &[],
    validator: None,
    ..FieldSpec::PLACEHOLDER
}];

const SPEC: CommandSpec = CommandSpec {
    name: "mytool",
    version: Some("1.0.0"),
    about: "Test CLI",
    before_help: "",
    after_help: "",
    env_prefix: EnvPrefix::Auto,
    strict_env: false,
    discover: Discover::NONE,
    config_names: &[],
    interactive: false,
    overrides: OverrideSyntax::Flag,
    meta: MetaConfig {
        completions: Some("completions"),
        interactive: Some("interactive"),
        no_interactive: Some("no-interactive"),
        ..MetaConfig::DEFAULT
    },
    redacted: DEFAULT_REDACTED,
    no_cli: false,
    no_config: false,
    no_env: false,
    remaps: &[],
    fields: ROOT_FIELDS,
    subcommands: &[
        SubcommandSpec {
            name: "serve",
            aliases: &[],
            hidden_aliases: &[],
            config_key: "serve",
            about: "Start server",
            before_help: "",
            after_help: "",
            hidden: false,
            deprecated: None,
            is_default: false,
            is_external: false,
            no_cli: false,
            no_config: false,
            no_env: false,
            remaps: &[],
            fields: SERVE_FIELDS,
            subcommands: &[],
            subcommand_required: false,
        },
        SubcommandSpec {
            name: "check",
            aliases: &[],
            hidden_aliases: &[],
            config_key: "check",
            about: "Check config",
            before_help: "",
            after_help: "",
            hidden: false,
            deprecated: None,
            is_default: false,
            is_external: false,
            no_cli: false,
            no_config: false,
            no_env: false,
            remaps: &[],
            fields: CHECK_FIELDS,
            subcommands: &[],
            subcommand_required: false,
        },
    ],
    subcommand_required: true,
};

fn os_args(items: &[&str]) -> Vec<OsString> {
    items.iter().map(OsString::from).collect()
}

#[test]
fn cli_parser_handles_hybrid_flags_negation_dotted_overrides_unset_and_positionals() {
    let cwd = Path::new("/work");
    let parsed = parse_args(
        &SPEC,
        &os_args(&[
            "-c",
            "base.toml",
            "-vv",
            "serve",
            "-p9090",
            "--work-dir",
            "data",
            "--strict",
            "--no-strict",
            "--allow",
            "a",
            "--allow=b",
            "--forwards.web.listen=0.0.0.0:80",
            "--forwards.web.to",
            "127.0.0.1:9090",
            "--unset",
            "forwards.old",
            "--",
            "-dash-file.txt",
            "second.txt",
        ]),
        cwd,
    )
    .unwrap();

    assert_eq!(parsed.subcommands, ["serve"]);
    assert_eq!(parsed.config_files, [PathBuf::from("base.toml")]);
    assert!(parsed.meta.is_none());

    // Pre-seed tree with inherited `forwards.old` and `allow` to verify `--unset` and list replacement.
    let mut tree = Table::new();
    let cfg = Origin::file("base.toml", PathBuf::from("/cfg"), String::new());
    let mut old_fwd = Table::new();
    old_fwd.insert(
        "listen".into(),
        Entry::new(
            Node::Scalar(Scalar::String("old".into())),
            cfg.clone(),
            None,
        ),
    );
    let mut fwds = Table::new();
    fwds.insert(
        "old".into(),
        Entry::new(Node::Table(old_fwd), cfg.clone(), None),
    );
    let mut serve_tbl = Table::new();
    serve_tbl.insert(
        "forwards".into(),
        Entry::new(Node::Table(fwds), cfg.clone(), None),
    );
    serve_tbl.insert(
        "allow".into(),
        Entry::new(
            Node::List(vec![Entry::new(
                Node::Scalar(Scalar::String("inherited".into())),
                cfg.clone(),
                None,
            )]),
            cfg.clone(),
            None,
        ),
    );
    tree.insert(
        "serve".into(),
        Entry::new(Node::Table(serve_tbl), cfg, None),
    );

    apply_cli_ops(&mut tree, parsed.ops).unwrap();

    let mut ctx = ReadCtx::new();
    assert_eq!(u8::read(&tree["verbose"], &mut ctx), Some(2));
    assert_eq!(
        clic::Path::read(&tree["work_dir"], &mut ctx),
        Some(clic::Path::from("/work/data"))
    );
    let Node::Table(serve) = &tree["serve"].node else {
        panic!("expected serve table");
    };
    assert_eq!(u16::read(&serve["port"], &mut ctx), Some(9090));
    assert_eq!(bool::read(&serve["strict"], &mut ctx), Some(false));
    assert_eq!(
        Vec::<String>::read(&serve["allow"], &mut ctx),
        Some(vec!["a".into(), "b".into()])
    );
    assert_eq!(
        Vec::<String>::read(&serve["files"], &mut ctx),
        Some(vec!["-dash-file.txt".into(), "second.txt".into()])
    );
    let Node::Table(forwards) = &serve["forwards"].node else {
        panic!("expected forwards table");
    };
    assert!(!forwards.contains_key("old"));
    let Node::Table(web) = &forwards["web"].node else {
        panic!("expected web table");
    };
    assert_eq!(
        String::read(&web["to"], &mut ctx),
        Some("127.0.0.1:9090".into())
    );
    assert!(ctx.finish().is_ok());
}

#[test]
fn cli_parser_supports_meta_actions_meta_prefix_and_typo_suggestions() {
    let cwd = Path::new("/work");

    // Help captures active subcommand path.
    let help = parse_args(&SPEC, &os_args(&["serve", "--help"]), cwd).unwrap();
    assert_eq!(
        help.meta,
        Some(MetaAction::Help {
            subcommand_path: vec!["serve".into()],
            detailed: true,
        })
    );

    // Version and completions.
    let ver = parse_args(&SPEC, &os_args(&["-V"]), cwd).unwrap();
    assert_eq!(ver.meta, Some(MetaAction::Version));
    let comp = parse_args(&SPEC, &os_args(&["--completions", "zsh"]), cwd).unwrap();
    assert_eq!(
        comp.meta,
        Some(MetaAction::Completions {
            shell: "zsh".into()
        })
    );

    // Space-separated optional format after `--print-config`.
    let spaced = parse_args(&SPEC, &os_args(&["--print-config", "json", "serve"]), cwd).unwrap();
    assert_eq!(
        spaced.meta,
        Some(MetaAction::PrintConfig {
            format: Some("json".into()),
            diff: false,
        })
    );
    assert_eq!(spaced.subcommands, ["serve"]);

    // Namespaced `meta(prefix)` (`--clic-interactive`, `--clic-print-config=json`).
    let prefixed = CommandSpec {
        meta: MetaConfig {
            interactive: Some("clic-interactive"),
            no_interactive: Some("clic-no-interactive"),
            completions: Some("clic-completions"),
            ..MetaConfig::CLIC_PREFIXED
        },
        ..SPEC
    };
    let res = parse_args(
        &prefixed,
        &os_args(&["--clic-interactive", "--clic-print-config=json", "serve"]),
        cwd,
    )
    .unwrap();
    assert_eq!(res.interactive, Some(true));
    assert_eq!(
        res.meta,
        Some(MetaAction::PrintConfig {
            format: Some("json".into()),
            diff: false,
        })
    );

    // Unknown option and unknown subcommand give nearest-match suggestions.
    let bad_opt = parse_args(&SPEC, &os_args(&["serve", "--prot", "80"]), cwd).unwrap_err();
    assert_eq!(bad_opt.kind(), ErrorKind::Usage);
    assert!(
        bad_opt.to_string().contains("did you mean `--port`"),
        "{bad_opt}"
    );

    let bad_sub = parse_args(&SPEC, &os_args(&["sevre"]), cwd).unwrap_err();
    assert_eq!(bad_sub.kind(), ErrorKind::Usage);
    assert!(
        bad_sub.to_string().contains("did you mean `serve`"),
        "{bad_sub}"
    );
}

#[test]
fn env_mapper_resolves_nested_maps_ignores_siblings_warns_by_default_and_errors_in_strict_mode() {
    let cwd = Path::new("/work");
    let joined_configs = std::env::join_paths(["a.toml", "b.json"]).unwrap();
    let mut vars = vec![
        (
            OsString::from("CUSTOM_API_TOKEN"),
            OsString::from("secret-123"),
        ),
        (OsString::from("MYTOOL_CONFIG"), joined_configs),
        (OsString::from("MYTOOL_WORK_DIR"), OsString::from("env-dir")),
        (OsString::from("MYTOOL_SERVE__PORT"), OsString::from("7000")),
        (
            OsString::from("MYTOOL_SERVE__FORWARDS__WEB__TO"),
            OsString::from("127.0.0.1:7000"),
        ),
        // Sibling subcommand var: must NOT warn when running `serve`.
        (
            OsString::from("MYTOOL_CHECK__TARGET"),
            OsString::from("file.toml"),
        ),
        // Unknown typo var: warns by default, errors in `strict_env`.
        (OsString::from("MYTOOL_SERVE__PROT"), OsString::from("9999")),
        // Unrelated env var: completely ignored.
        (OsString::from("PATH"), OsString::from("/usr/bin")),
    ];
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        // Non-UTF-8 path through CLI and env preserves bytes losslessly.
        let raw_dir = OsString::from_vec(b"raw-\xff-dir".to_vec());
        let cli_raw =
            parse_args(&SPEC, &[OsString::from("--work-dir"), raw_dir.clone()], cwd).unwrap();
        let mut raw_tree = Table::new();
        apply_cli_ops(&mut raw_tree, cli_raw.ops).unwrap();
        let mut ctx = ReadCtx::default();
        let resolved = clic::Path::read(&raw_tree["work_dir"], &mut ctx).unwrap();
        assert_eq!(resolved.as_os_str(), Path::new("/work").join(&raw_dir));
        assert!(ctx.finish().is_ok());

        let env_raw = parse_env(
            &SPEC,
            &[],
            &[(OsString::from("MYTOOL_WORK_DIR"), raw_dir.clone())],
            cwd,
        )
        .unwrap();
        let mut ctx = ReadCtx::default();
        let resolved = clic::Path::read(&env_raw.table["work_dir"], &mut ctx).unwrap();
        assert_eq!(resolved.as_os_str(), Path::new("/work").join(&raw_dir));
        assert!(ctx.finish().is_ok());
    }
    let _ = &mut vars;

    let env_res = parse_env(&SPEC, &["serve".into()], &vars, cwd).unwrap();
    assert_eq!(
        env_res.config_files,
        [PathBuf::from("a.toml"), PathBuf::from("b.json")]
    );
    assert_eq!(env_res.warnings.len(), 1, "{:?}", env_res.warnings);
    assert!(
        env_res.warnings[0]
            .to_string()
            .contains("did you mean `MYTOOL_SERVE__PORT`"),
        "{}",
        env_res.warnings[0]
    );

    let mut ctx = ReadCtx::new();
    assert_eq!(
        String::read(&env_res.table["api_token"], &mut ctx),
        Some("secret-123".into())
    );
    assert_eq!(
        clic::Path::read(&env_res.table["work_dir"], &mut ctx),
        Some(clic::Path::from("/work/env-dir"))
    );
    let Node::Table(serve) = &env_res.table["serve"].node else {
        panic!("expected serve table");
    };
    assert_eq!(u16::read(&serve["port"], &mut ctx), Some(7000));
    let Node::Table(forwards) = &serve["forwards"].node else {
        panic!("expected forwards table");
    };
    let Node::Table(web) = &forwards["web"].node else {
        panic!("expected lowercased web key");
    };
    assert_eq!(
        String::read(&web["to"], &mut ctx),
        Some("127.0.0.1:7000".into())
    );
    assert!(ctx.finish().is_ok());

    // Strict mode turns unknown MYTOOL_* vars into hard errors.
    let strict = CommandSpec {
        strict_env: true,
        ..SPEC
    };
    let err = parse_env(&strict, &["serve".into()], &vars, cwd).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Deserialize);
    assert!(
        err.to_string()
            .contains("did you mean `MYTOOL_SERVE__PORT`"),
        "{err}"
    );
}

#[test]
fn standard_option_packs_resolve_verbosity_color_and_format() {
    // Verbosity: `-vv` -> Debug, `-q` -> Quiet, conflict between `-v` and `-q`.
    let cli = Origin::cli("-vv", PathBuf::from("/work"));
    let mut tbl = Table::new();
    tbl.insert(
        "verbose".into(),
        Entry::new(Node::Scalar(Scalar::Uint(2)), cli.clone(), None),
    );
    let mut ctx = ReadCtx::new();
    let v = Verbosity::read_flattened(&tbl, &mut ctx).unwrap();
    assert_eq!(v.level(), LogLevel::Debug);
    assert!(ctx.finish().is_ok());

    // `-v` + `-q` conflict produces a Validation error.
    let mut conflict = Table::new();
    conflict.insert(
        "verbose".into(),
        Entry::new(Node::Scalar(Scalar::Uint(1)), cli.clone(), None),
    );
    conflict.insert(
        "quiet".into(),
        Entry::new(Node::Scalar(Scalar::Bool(true)), cli.clone(), None),
    );
    let mut ctx = ReadCtx::new();
    let _ = Verbosity::read_flattened(&conflict, &mut ctx);
    let err = ctx.finish().unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Validation);

    // Explicit `verbosity = "trace"` when neither `-v` nor `-q` is set.
    let mut explicit = Table::new();
    explicit.insert(
        "verbosity".into(),
        Entry::new(Node::typed("trace"), cli.clone(), None),
    );
    let mut ctx = ReadCtx::new();
    assert_eq!(
        Verbosity::read_flattened(&explicit, &mut ctx)
            .unwrap()
            .level(),
        LogLevel::Trace
    );
    assert!(ctx.finish().is_ok());

    // Color honors NO_COLOR and CLICOLOR_FORCE in Auto mode.
    assert!(Color::Always.use_color_with(false, |_| Some("1".into())));
    assert!(!Color::Never.use_color_with(true, |_| Some("1".into())));
    assert!(Color::Auto.use_color_with(true, |_| None));
    assert!(!Color::Auto.use_color_with(false, |_| None));
    assert!(!Color::Auto.use_color_with(true, |k| (k == "NO_COLOR").then(|| "1".into())));
    assert!(Color::Auto.use_color_with(false, |k| (k == "CLICOLOR_FORCE").then(|| "1".into())));
    assert!(!Color::Auto.use_color_with(false, |k| (k == "CLICOLOR_FORCE").then(|| "0".into())));

    // Format parses `text`/`json` and suggests on typos.
    let mut ctx = ReadCtx::new();
    assert_eq!(
        Format::read(
            &Entry::new(Node::typed("json"), cli.clone(), None),
            &mut ctx
        ),
        Some(Format::Json)
    );
    assert!(ctx.finish().is_ok());

    let mut ctx = ReadCtx::new();
    assert!(Format::read(&Entry::new(Node::typed("jsno"), cli, None), &mut ctx).is_none());
    let err = ctx.finish().unwrap_err();
    assert!(err.to_string().contains("did you mean `json`"), "{err}");

    // Ensure layer precedence (env -> CLI) integrates cleanly via `lay`.
    let mut env_tbl = Table::new();
    let env_origin = Origin::env("APP_COLOR", PathBuf::from("/work"));
    env_tbl.insert(
        "color".into(),
        Entry::new(Node::typed("never"), env_origin, None),
    );
    let mut cli_tbl: BTreeMap<String, Entry> = BTreeMap::new();
    let cli_origin = Origin::cli("--color=always", PathBuf::from("/work"));
    cli_tbl.insert(
        "color".into(),
        Entry::new(Node::typed("always"), cli_origin, None),
    );
    lay(&mut env_tbl, cli_tbl);
    let mut ctx = ReadCtx::new();
    assert_eq!(
        Color::read(&env_tbl["color"], &mut ctx),
        Some(Color::Always)
    );
    assert!(ctx.finish().is_ok());

    // `Color::Auto` also disables colors for `CLICOLOR=0` and `TERM=dumb`.
    assert!(!Color::Auto.use_color_with(true, |k| (k == "CLICOLOR").then(|| "0".into())));
    assert!(!Color::Auto.use_color_with(true, |k| (k == "TERM").then(|| "dumb".into())));

    // `Verbosity`: CLI `--verbosity debug` overrides config `quiet = true`;
    // `quiet = false` does NOT conflict with `-v`; `verbose` from config file fails `CliOnly`;
    // table form rejects unknown keys.
    let file_origin = Origin::file("cfg.toml", PathBuf::from("/cfg"), "quiet = true\n".into());
    let mut layered = Table::new();
    layered.insert(
        "quiet".into(),
        Entry::new(Node::Scalar(Scalar::Bool(true)), file_origin.clone(), None),
    );
    layered.insert(
        "verbosity".into(),
        Entry::new(
            Node::typed("debug"),
            Origin::cli("--verbosity debug", PathBuf::from("/work")),
            None,
        ),
    );
    let mut ctx = ReadCtx::new();
    assert_eq!(
        Verbosity::read_flattened(&layered, &mut ctx)
            .unwrap()
            .level(),
        LogLevel::Debug
    );
    assert!(ctx.finish().is_ok());

    let mut no_conflict = Table::new();
    no_conflict.insert(
        "quiet".into(),
        Entry::new(Node::Scalar(Scalar::Bool(false)), file_origin.clone(), None),
    );
    no_conflict.insert(
        "verbose".into(),
        Entry::new(
            Node::Scalar(Scalar::Uint(1)),
            Origin::cli("-v", PathBuf::from("/work")),
            None,
        ),
    );
    let mut ctx = ReadCtx::new();
    assert_eq!(
        Verbosity::read_flattened(&no_conflict, &mut ctx)
            .unwrap()
            .level(),
        LogLevel::Info
    );
    assert!(ctx.finish().is_ok());

    // CLI `-v` overrides config/env `quiet = true` across layers, while CLI `-v -q` still errors.
    for lower_origin in [
        file_origin.clone(),
        Origin::env("APP_QUIET", PathBuf::from("/work")),
    ] {
        let mut override_tbl = Table::new();
        override_tbl.insert(
            "quiet".into(),
            Entry::new(Node::Scalar(Scalar::Bool(true)), lower_origin, None),
        );
        override_tbl.insert(
            "verbose".into(),
            Entry::new(
                Node::Scalar(Scalar::Uint(2)),
                Origin::cli("-vv", PathBuf::from("/work")),
                None,
            ),
        );
        let mut ctx = ReadCtx::new();
        assert_eq!(
            Verbosity::read_flattened(&override_tbl, &mut ctx)
                .unwrap()
                .level(),
            LogLevel::Debug
        );
        assert!(ctx.finish().is_ok());
    }

    let mut same_layer_conflict = Table::new();
    same_layer_conflict.insert(
        "quiet".into(),
        Entry::new(
            Node::Scalar(Scalar::Bool(true)),
            Origin::cli("-q", PathBuf::from("/work")),
            None,
        ),
    );
    same_layer_conflict.insert(
        "verbose".into(),
        Entry::new(
            Node::Scalar(Scalar::Uint(1)),
            Origin::cli("-v", PathBuf::from("/work")),
            None,
        ),
    );
    let mut ctx = ReadCtx::new();
    assert!(Verbosity::read_flattened(&same_layer_conflict, &mut ctx).is_none());
    assert_eq!(ctx.finish().unwrap_err().kind(), ErrorKind::Validation);

    let mut bad_file_verbose = Table::new();
    bad_file_verbose.insert(
        "verbose".into(),
        Entry::new(Node::Scalar(Scalar::Uint(2)), file_origin.clone(), None),
    );
    let mut ctx = ReadCtx::new();
    assert!(Verbosity::read_flattened(&bad_file_verbose, &mut ctx).is_none());
    assert_eq!(ctx.finish().unwrap_err().kind(), ErrorKind::Operation);

    let mut unknown_tbl = Table::new();
    unknown_tbl.insert(
        "bogus".into(),
        Entry::new(Node::Scalar(Scalar::Bool(true)), file_origin.clone(), None),
    );
    let mut ctx = ReadCtx::new();
    let _ = Verbosity::read(
        &Entry::new(Node::Table(unknown_tbl), file_origin, None),
        &mut ctx,
    );
    assert_eq!(ctx.finish().unwrap_err().kind(), ErrorKind::Deserialize);
}

#[test]
fn cli_and_env_schema_guided_literals_negative_positionals_and_builtins() {
    let cwd = Path::new("/work");

    // 1. Schema-guided CLI & env preserve raw bracket/quote literals on scalar fields,
    //    allow `[::1]:8080` single list elements, and append after inline `--allow='["a"]'`.
    let parsed = parse_args(
        &SPEC,
        &os_args(&[
            "serve",
            "--allow=[\"a\",\"b\"]",
            "--allow",
            "[::1]:8080",
            "--forwards.web.listen=[]",
            "--forwards.web.to={}",
            "-5",
            "\"quoted\"",
        ]),
        cwd,
    )
    .unwrap();
    let mut tree = Table::new();
    apply_cli_ops(&mut tree, parsed.ops).unwrap();
    let Node::Table(serve) = &tree["serve"].node else {
        panic!("expected serve table");
    };
    let mut ctx = ReadCtx::new();
    #[cfg(any(feature = "toml", feature = "json", feature = "yaml"))]
    assert_eq!(
        Vec::<String>::read(&serve["allow"], &mut ctx),
        Some(vec!["a".into(), "b".into(), "[::1]:8080".into()])
    );
    #[cfg(not(any(feature = "toml", feature = "json", feature = "yaml")))]
    assert_eq!(
        Vec::<String>::read(&serve["allow"], &mut ctx),
        Some(vec!["[\"a\",\"b\"]".into(), "[::1]:8080".into()])
    );
    assert_eq!(
        Vec::<String>::read(&serve["files"], &mut ctx),
        Some(vec!["-5".into(), "\"quoted\"".into()])
    );
    let Node::Table(fwds) = &serve["forwards"].node else {
        panic!("expected forwards");
    };
    let Node::Table(web) = &fwds["web"].node else {
        panic!("expected web");
    };
    assert_eq!(String::read(&web["listen"], &mut ctx), Some("[]".into()));
    assert_eq!(String::read(&web["to"], &mut ctx), Some("{}".into()));
    assert!(ctx.finish().is_ok());

    // 2. Built-in flags reject `=value` cleanly and `-hv` cluster prints help.
    let help_val = parse_args(&SPEC, &os_args(&["--help=1"]), cwd).unwrap_err();
    assert_eq!(help_val.kind(), ErrorKind::Usage);
    assert!(
        help_val.to_string().contains("does not take a value"),
        "{help_val}"
    );

    let ver_val = parse_args(&SPEC, &os_args(&["--version=1"]), cwd).unwrap_err();
    assert_eq!(ver_val.kind(), ErrorKind::Usage);
    assert!(
        ver_val.to_string().contains("does not take a value"),
        "{ver_val}"
    );

    let hv = parse_args(&SPEC, &os_args(&["-hv"]), cwd).unwrap();
    assert_eq!(
        hv.meta,
        Some(MetaAction::Help {
            subcommand_path: Vec::new(),
            detailed: false,
        })
    );

    // Invalid dotted option root with no value reports unknown root rather than missing value.
    let bad_dotted = parse_args(&SPEC, &os_args(&["--bogus.key"]), cwd).unwrap_err();
    assert!(
        bad_dotted.to_string().contains("unknown option root"),
        "{bad_dotted}"
    );

    // 3. Env preserves raw string literals (`'secret'`, `[]`) and normalizes trailing `_`
    //    in `EnvPrefix::Custom("MYTOOL_")`.
    let spec_trailing = CommandSpec {
        env_prefix: EnvPrefix::Custom("MYTOOL_"),
        ..SPEC
    };
    let env_parsed = parse_env(
        &spec_trailing,
        &["serve".into()],
        &[
            (
                OsString::from("CUSTOM_API_TOKEN"),
                OsString::from("'secret'"),
            ),
            (
                OsString::from("MYTOOL_SERVE__FORWARDS__WEB__LISTEN"),
                OsString::from("[]"),
            ),
        ],
        cwd,
    )
    .unwrap();
    let mut ctx = ReadCtx::new();
    assert_eq!(
        String::read(&env_parsed.table["api_token"], &mut ctx),
        Some("'secret'".into())
    );
    let Node::Table(serve) = &env_parsed.table["serve"].node else {
        panic!("expected serve");
    };
    let Node::Table(fwds) = &serve["forwards"].node else {
        panic!("expected forwards");
    };
    let Node::Table(web) = &fwds["web"].node else {
        panic!("expected web");
    };
    assert_eq!(String::read(&web["listen"], &mut ctx), Some("[]".into()));
    assert!(ctx.finish().is_ok());
}

#[test]
fn cli_parser_handles_dotted_values_escaped_keys_and_value_edge_cases() {
    let cwd = Path::new("/work");

    // 1. Plain long flags (`--flag=value`) containing dots, `=`, empty values,
    //    negative numbers, and Unicode must parse as plain long flags (not dotted overrides).
    let parsed = parse_args(
        &SPEC,
        &os_args(&[
            "--api-token=tok.v1.a=b",
            "serve",
            "--allow=127.0.0.1",
            "--allow=a.b=c.d",
            "--allow=",
            "--allow=-5.25",
            "--allow=café.é",
            // Short flag form with `=`.
            "-p=8080",
            // Dotted overrides with quoted keys containing dots, `=`, and escaped quotes.
            "--forwards.\"a.b=c\".listen=0.0.0.0:8080",
            "--forwards.\"a.b=c\".to",
            "10.0.0.1:8080",
            "--forwards.\"quote\\\"key\".listen=127.0.0.1:1",
            "--forwards.\"quote\\\"key\".to=127.0.0.1:2",
            // Everything after `--` flows strictly to positionals even with `--flag=a.b`.
            "--",
            "--api-token=literal.pos",
            "-5",
            "k=v.dotted",
        ]),
        cwd,
    )
    .unwrap();

    let mut tree = Table::new();
    apply_cli_ops(&mut tree, parsed.ops).unwrap();
    let mut ctx = ReadCtx::new();
    assert_eq!(
        String::read(&tree["api_token"], &mut ctx),
        Some("tok.v1.a=b".into())
    );
    let Node::Table(serve) = &tree["serve"].node else {
        panic!("expected serve");
    };
    assert_eq!(u16::read(&serve["port"], &mut ctx), Some(8080));
    assert_eq!(
        Vec::<String>::read(&serve["allow"], &mut ctx),
        Some(vec![
            "127.0.0.1".into(),
            "a.b=c.d".into(),
            "".into(),
            "-5.25".into(),
            "café.é".into(),
        ])
    );
    assert_eq!(
        Vec::<String>::read(&serve["files"], &mut ctx),
        Some(vec![
            "--api-token=literal.pos".into(),
            "-5".into(),
            "k=v.dotted".into(),
        ])
    );
    let Node::Table(fwds) = &serve["forwards"].node else {
        panic!("expected forwards");
    };
    let Node::Table(ab) = &fwds["a.b=c"].node else {
        panic!("expected quoted a.b=c key");
    };
    assert_eq!(
        String::read(&ab["listen"], &mut ctx),
        Some("0.0.0.0:8080".into())
    );
    assert_eq!(
        String::read(&ab["to"], &mut ctx),
        Some("10.0.0.1:8080".into())
    );
    let Node::Table(qk) = &fwds["quote\"key"].node else {
        panic!("expected escaped quote key");
    };
    assert_eq!(
        String::read(&qk["listen"], &mut ctx),
        Some("127.0.0.1:1".into())
    );
    assert_eq!(
        String::read(&qk["to"], &mut ctx),
        Some("127.0.0.1:2".into())
    );
    assert!(ctx.finish().is_ok());

    // 2. Bare overrides mode (`overrides = "bare"`) also preserves dots, `=`,
    //    and escaped quotes inside map keys and values.
    let bare_spec = CommandSpec {
        overrides: OverrideSyntax::Bare,
        ..SPEC
    };
    let bare = parse_args(
        &bare_spec,
        &os_args(&[
            "api_token=a.b=c",
            "serve",
            "port=9090",
            "forwards.\"x\\\"y.z\".listen=127.0.0.1:9",
            "forwards.\"x\\\"y.z\".to=10.0.0.2:9",
        ]),
        cwd,
    )
    .unwrap();
    let mut bare_tree = Table::new();
    apply_cli_ops(&mut bare_tree, bare.ops).unwrap();
    let mut ctx = ReadCtx::new();
    assert_eq!(
        String::read(&bare_tree["api_token"], &mut ctx),
        Some("a.b=c".into())
    );
    let Node::Table(serve) = &bare_tree["serve"].node else {
        panic!("expected serve");
    };
    assert_eq!(u16::read(&serve["port"], &mut ctx), Some(9090));
    let Node::Table(fwds) = &serve["forwards"].node else {
        panic!("expected forwards");
    };
    let Node::Table(xyz) = &fwds["x\"y.z"].node else {
        panic!("expected x\"y.z");
    };
    assert_eq!(
        String::read(&xyz["listen"], &mut ctx),
        Some("127.0.0.1:9".into())
    );
    assert_eq!(
        String::read(&xyz["to"], &mut ctx),
        Some("10.0.0.2:9".into())
    );
    assert!(ctx.finish().is_ok());

    // 3. Extremely deep dotted CLI flags, env vars, and programmatic `set_at` paths
    //    hit the nesting depth cap instead of overflowing the stack.
    let mut deep_flag = String::from("--serve.forwards");
    for _ in 0..65_000 {
        deep_flag.push_str(".a");
    }
    deep_flag.push_str("=1");
    let err = parse_args(&SPEC, &os_args(&[deep_flag.as_str()]), cwd).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Usage);

    let mut deep_env = String::from("MYTOOL_SERVE__FORWARDS");
    for _ in 0..200 {
        deep_env.push_str("__A");
    }
    let env_err = parse_env(
        &SPEC,
        &["serve".to_owned()],
        &[(OsString::from(deep_env), OsString::from("1"))],
        cwd,
    )
    .unwrap_err();
    assert_eq!(env_err.kind(), ErrorKind::Operation);
    assert!(env_err.to_string().contains("depth"), "{env_err}");

    let deep_path: Vec<String> = (0..200).map(|i| format!("k{i}")).collect();
    let mut table = Table::new();
    let set_err = clic::tree::set_at(
        &mut table,
        &deep_path,
        clic::tree::Entry::new(
            Node::typed("1"),
            clic::tree::Origin::cli("--deep", cwd.to_path_buf()),
            None,
        ),
    )
    .unwrap_err();
    assert_eq!(set_err.kind(), ErrorKind::Operation);
    assert!(set_err.message().contains("depth"), "{set_err:?}");
}

#[test]
fn cli_usage_errors_never_echo_inline_values() {
    use clic::__private::schema::{RemapSegment, RemapSpec, SourceRule};

    const CANARY: &str = "SUPER_SECRET_INLINE_VALUE_999";
    let cwd = Path::new("/work");

    const DB_FIELDS: &[FieldSpec] = &[
        FieldSpec {
            name: "password",
            long: "password",
            type_spec: TypeSpec::Secret(&TypeSpec::String),
            secret: true,
            ..FieldSpec::PLACEHOLDER
        },
        FieldSpec {
            name: "locked",
            long: "locked",
            type_spec: TypeSpec::String,
            source: SourceRule::NoCli,
            ..FieldSpec::PLACEHOLDER
        },
    ];
    const DB_STRUCT: TypeSpec = TypeSpec::Struct(DB_FIELDS);
    const FIELDS: &[FieldSpec] = &[
        FieldSpec {
            name: "secret",
            long: "secret",
            short: Some('s'),
            type_spec: TypeSpec::Secret(&TypeSpec::String),
            secret: true,
            ..FieldSpec::PLACEHOLDER
        },
        FieldSpec {
            name: "tls",
            long: "tls",
            type_spec: TypeSpec::Bool,
            ..FieldSpec::PLACEHOLDER
        },
        FieldSpec {
            name: "db",
            long: "db",
            type_spec: DB_STRUCT,
            ..FieldSpec::PLACEHOLDER
        },
    ];
    const REMAPS: &[RemapSpec] = &[RemapSpec {
        from: &[RemapSegment::Literal("secret")],
        to: &[RemapSegment::Literal("tok")],
        short: None,
        exclusive: true,
        ..RemapSpec::PLACEHOLDER
    }];

    let base = CommandSpec {
        name: "seccli",
        version: Some("1.0.0"),
        about: "",
        before_help: "",
        after_help: "",
        env_prefix: EnvPrefix::Auto,
        strict_env: false,
        discover: Discover::NONE,
        config_names: &[],
        interactive: false,
        overrides: OverrideSyntax::Both,
        meta: MetaConfig::DEFAULT,
        redacted: DEFAULT_REDACTED,
        no_cli: false,
        no_config: false,
        no_env: false,
        remaps: REMAPS,
        fields: FIELDS,
        subcommands: &[],
        subcommand_required: false,
    };

    let bare_spec = CommandSpec {
        overrides: OverrideSyntax::Bare,
        remaps: &[],
        ..base
    };

    let cases: &[(&CommandSpec, String)] = &[
        (&base, format!("--help={CANARY}")),
        (&base, format!("--version={CANARY}")),
        (&base, format!("--no-tls={CANARY}")),
        (&base, format!("--secert={CANARY}")),
        (&base, format!("--routes.web.token={CANARY}")),
        (&base, format!("--secret={CANARY}")),
        (&base, format!("-s{CANARY}")),
        (&base, format!("-z{CANARY}")),
        (&base, format!("secret={CANARY}")),
        (&base, format!("routes.web.token={CANARY}")),
        (&bare_spec, format!("--secret={CANARY}")),
        (&bare_spec, format!("-s{CANARY}")),
        #[cfg(feature = "toml")]
        (
            &base,
            format!("--db={{ password = \"{CANARY}\", locked = \"x\" }}"),
        ),
        #[cfg(all(feature = "json", not(feature = "toml")))]
        (
            &base,
            format!("--db={{\"password\":\"{CANARY}\",\"locked\":\"x\"}}"),
        ),
    ];

    for (spec, arg) in cases {
        let err = parse_args(spec, &os_args(&[arg.as_str()]), cwd).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Usage, "arg={arg}: {err}");
        let rendered = err.to_string();
        assert!(
            !rendered.contains(CANARY),
            "usage error leaked inline value for `{arg}`:\n{rendered}"
        );
    }
}

#[test]
fn cli_preserves_non_utf8_inline_values_and_paths() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let cwd = Path::new("/work");
    const PATH_FIELDS: &[FieldSpec] = &[
        FieldSpec {
            name: "work_dir",
            long: "work-dir",
            short: Some('w'),
            type_spec: TypeSpec::Path,
            ..FieldSpec::PLACEHOLDER
        },
        FieldSpec {
            name: "label",
            long: "label",
            type_spec: TypeSpec::String,
            ..FieldSpec::PLACEHOLDER
        },
    ];
    let spec = CommandSpec {
        name: "rawbytes",
        version: None,
        about: "",
        before_help: "",
        after_help: "",
        env_prefix: EnvPrefix::Auto,
        strict_env: false,
        discover: Discover::NONE,
        config_names: &[],
        interactive: false,
        overrides: OverrideSyntax::Both,
        meta: MetaConfig::DEFAULT,
        redacted: DEFAULT_REDACTED,
        no_cli: false,
        no_config: false,
        no_env: false,
        remaps: &[],
        fields: PATH_FIELDS,
        subcommands: &[],
        subcommand_required: false,
    };

    let raw_suffix: &[u8] = b"dir-\xff-end";
    let expected_os = OsStr::from_bytes(raw_suffix);
    let expected_path = PathBuf::from(expected_os);

    let make_arg = |prefix: &[u8]| -> OsString {
        let mut buf = prefix.to_vec();
        buf.extend_from_slice(raw_suffix);
        OsStr::from_bytes(&buf).to_os_string()
    };

    // Long `--flag=<bytes>`, short attached `-w<bytes>` and `-w=<bytes>`, bare `work_dir=<bytes>`.
    for arg in [
        make_arg(b"--work-dir="),
        make_arg(b"-w"),
        make_arg(b"-w="),
        make_arg(b"work_dir="),
    ] {
        let parsed = parse_args(&spec, &[arg], cwd).unwrap();
        let mut tree = Table::new();
        apply_cli_ops(&mut tree, parsed.ops).unwrap();
        let mut ctx = ReadCtx::new();
        assert_eq!(
            PathBuf::read(&tree["work_dir"], &mut ctx),
            Some(expected_path.clone())
        );
        assert!(ctx.finish().is_ok());
    }

    // `--config=<bytes>` and `-c<bytes>` preserve non-UTF-8 config file paths.
    for arg in [make_arg(b"--config="), make_arg(b"-c")] {
        let parsed = parse_args(&spec, &[arg], cwd).unwrap();
        assert_eq!(parsed.config_files, vec![expected_path.clone()]);
    }

    // Non-UTF-8 bytes targeting a UTF-8 `String` field fail cleanly during deserialization.
    let parsed = parse_args(&spec, &[make_arg(b"--label=")], cwd).unwrap();
    let mut tree = Table::new();
    apply_cli_ops(&mut tree, parsed.ops).unwrap();
    let mut ctx = ReadCtx::new();
    assert!(String::read(&tree["label"], &mut ctx).is_none());
    assert_eq!(ctx.finish().unwrap_err().kind(), ErrorKind::Deserialize);
}
