//! Core property and edge-case tests for `clic`: errors, warnings,
//! suggestions, exit codes, explicit ordering, and origin-tracked tree merging.

use std::collections::BTreeMap;
use std::net::{IpAddr, SocketAddr};
use std::num::NonZeroU16;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use clic::__private::schema::{
    CommandSpec, Constraint, DEFAULT_REDACTED, Discover, EnvBinding, EnvPrefix, FieldSpec,
    MetaConfig, OverrideSyntax, PromptMode, RemapSegment, RemapSpec, SourceRule, SubcommandSpec,
    TypeSpec, VariantSpec, assert_valid_spec, validate_command_spec,
};
use clic::tree::{
    Entry, Node, Origin, Scalar, Table, format_path, lay, parse_key_path, set_at, unset_at,
    validate_no_table_in_list,
};
use clic::value::ReadCtx;
use clic::{Error, ErrorKind, Issue, Secret, Value, Warning, Written, exit, ordered, suggest};

#[test]
fn error_collects_multiple_issues_with_provenance_and_quotes_non_bare_keys() {
    let first = Issue::new(ErrorKind::Deserialize, "expected u16")
        .with_origin("base.toml")
        .with_path(vec!["env".into(), "A.B".into()])
        .with_line("4 | \"A.B\" = \"bad\"");
    let second = Issue::new(ErrorKind::Validation, "must be non-empty")
        .with_origin("env APP_NAME")
        .with_path(vec!["name".into()]);

    assert!(Error::from_issues(Vec::new()).is_none());
    let err = Error::from_issues(vec![first, second]).unwrap();
    assert_eq!(err.kind(), ErrorKind::Deserialize);
    assert_eq!(err.issues().len(), 2);
    let _: &dyn std::error::Error = &err;
    assert_eq!(
        err.to_string(),
        "base.toml: `env.\"A.B\"`: expected u16\n4 | \"A.B\" = \"bad\"\n\
         env APP_NAME: `name`: must be non-empty"
    );

    let warn =
        Warning::new("unknown variable; did you mean `APP_LISTEN`?").with_origin("env APP_LITSEN");
    assert_eq!(
        warn.to_string(),
        "warning: env APP_LITSEN: unknown variable; did you mean `APP_LISTEN`?"
    );
}

#[test]
fn suggest_handles_transpositions_edits_and_rejects_unrelated_words() {
    let candidates = ["listen", "port", "workers", "strict", "verbose"];
    assert_eq!(suggest("litsen", candidates), Some("listen"));
    assert_eq!(suggest("prots", candidates), Some("port"));
    assert_eq!(suggest("WORKRES", candidates), Some("workers"));
    assert_eq!(suggest("stric", candidates), Some("strict"));
    assert_eq!(suggest("a", candidates), None);
    assert_eq!(suggest("completely-different", candidates), None);
}

#[test]
fn exit_codes_clamp_boundaries() {
    assert_eq!(exit::OK, 0);
    assert_eq!(exit::ERROR, 1);
    assert_eq!(exit::USAGE, 2);
    assert_eq!(exit::FAILED, 125);
    for code in 0..=255 {
        assert_eq!(exit::exited(code), code as u8);
    }
    for bad in [i32::MIN, -1, 256, i32::MAX] {
        assert_eq!(exit::exited(bad), u8::MAX);
    }
    for sig in 1..=127 {
        assert_eq!(exit::signaled(sig), 128 + sig as u8);
    }
    for bad in [i32::MIN, -128, -1, 0, 128, i32::MAX] {
        assert_eq!(exit::signaled(bad), u8::MAX);
    }
}

#[test]
fn ordered_handles_empty_single_reordering_omission_and_errors() {
    let empty: BTreeMap<String, u8> = BTreeMap::new();
    assert_eq!(ordered(empty, None).unwrap(), Vec::<u8>::new());

    let one: BTreeMap<String, u8> = [("only".into(), 1)].into();
    assert_eq!(ordered(one, None).unwrap(), [1]);

    let make = || -> BTreeMap<String, u8> {
        [("c", 3), ("a", 1), ("b", 2)]
            .map(|(k, v)| (k.into(), v))
            .into()
    };
    let err = ordered(make(), None).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Order);
    assert_eq!(
        err.to_string(),
        "`a`, `b`, `c` are several, and nothing says their order"
    );
    assert_eq!(
        ordered(make(), Some(vec!["c".into(), "a".into()])).unwrap(),
        [3, 1]
    );
    assert_eq!(ordered(make(), Some(Vec::new())).unwrap(), []);

    let dup = ordered(make(), Some(vec!["a".into(), "a".into()])).unwrap_err();
    assert_eq!(dup.kind(), ErrorKind::Order);
    assert_eq!(dup.to_string(), "`a` is in the order twice");

    let missing = ordered(make(), Some(vec!["missing".into()])).unwrap_err();
    assert_eq!(missing.kind(), ErrorKind::Order);
    assert_eq!(
        missing.to_string(),
        "`missing` is in the order, and nothing has that name"
    );
}

#[test]
fn tree_merges_unsets_with_null_and_rejects_lists_of_tables() {
    let file1 = Origin::file(
        "base.toml",
        PathBuf::from("/cfg"),
        "port = 8080\n[forwards.web]\nlisten = \"a\"\nto = \"b\"\n".into(),
    );
    let file2 = Origin::file(
        "override.json",
        PathBuf::from("/cfg/sub"),
        "{\"port\": null, \"forwards\": {\"web\": {\"to\": \"c\"}}}".into(),
    );
    let cli = Origin::cli("--forwards.web.to=d", PathBuf::from("/work"));

    let mut base = Table::new();
    set_at(
        &mut base,
        &["port".into()],
        Entry::new(Node::Scalar(Scalar::Uint(8080)), file1.clone(), Some(0)),
    )
    .unwrap();
    set_at(
        &mut base,
        &["forwards".into(), "web".into(), "listen".into()],
        Entry::new(
            Node::Scalar(Scalar::String("a".into())),
            file1.clone(),
            Some(27),
        ),
    )
    .unwrap();
    set_at(
        &mut base,
        &["forwards".into(), "web".into(), "to".into()],
        Entry::new(
            Node::Scalar(Scalar::String("b".into())),
            file1.clone(),
            Some(40),
        ),
    )
    .unwrap();

    let mut over = Table::new();
    set_at(
        &mut over,
        &["forwards".into(), "web".into(), "to".into()],
        Entry::new(
            Node::Scalar(Scalar::String("c".into())),
            file2.clone(),
            Some(40),
        ),
    )
    .unwrap();
    over.insert(
        "port".into(),
        Entry::new(Node::Scalar(Scalar::Null), file2.clone(), Some(1)),
    );

    lay(&mut base, over);
    assert!(!base.contains_key("port"), "Null must unset inherited key");
    let Node::Table(forwards) = &base["forwards"].node else {
        panic!("expected forwards table");
    };
    let Node::Table(web) = &forwards["web"].node else {
        panic!("expected web table");
    };
    assert_eq!(web["listen"].node, Node::Scalar(Scalar::String("a".into())));
    assert_eq!(web["to"].node, Node::Scalar(Scalar::String("c".into())));
    assert_eq!(
        web["listen"].from.provenance(web["listen"].at, false),
        "from base.toml:3"
    );

    let mut seed = Table::new();
    seed.insert(
        "extra".into(),
        Entry::new(Node::Scalar(Scalar::String("x".into())), cli.clone(), None),
    );
    set_at(
        &mut base,
        &["forwards".into(), "web".into()],
        Entry::new(Node::Table(seed), cli.clone(), None),
    )
    .unwrap();
    let mut patch = Table::new();
    patch.insert(
        "extra".into(),
        Entry::new(Node::Scalar(Scalar::Null), cli.clone(), None),
    );
    patch.insert(
        "tls".into(),
        Entry::new(Node::Scalar(Scalar::Bool(true)), cli.clone(), None),
    );
    set_at(
        &mut base,
        &["forwards".into(), "web".into()],
        Entry::new(Node::Table(patch), cli.clone(), None),
    )
    .unwrap();
    let Node::Table(forwards) = &base["forwards"].node else {
        panic!("expected forwards table");
    };
    let Node::Table(web) = &forwards["web"].node else {
        panic!("expected web table");
    };
    assert_eq!(web["listen"].node, Node::Scalar(Scalar::String("a".into())));
    assert_eq!(web["to"].node, Node::Scalar(Scalar::String("c".into())));
    assert!(!web.contains_key("extra"));
    assert_eq!(web["tls"].node, Node::Scalar(Scalar::Bool(true)));

    unset_at(
        &mut base,
        &["forwards".into(), "web".into(), "to".into()],
        &cli,
    )
    .unwrap();
    let missing = unset_at(
        &mut base,
        &["forwards".into(), "web".into(), "to".into()],
        &cli,
    )
    .unwrap_err();
    assert_eq!(missing.kind(), ErrorKind::Operation);
    assert_eq!(
        missing.to_string(),
        "`--forwards.web.to=d`: nothing is at `forwards.web.to`"
    );

    let into_scalar = set_at(
        &mut base,
        &[
            "forwards".into(),
            "web".into(),
            "listen".into(),
            "nested".into(),
        ],
        Entry::new(Node::typed("x"), cli.clone(), None),
    )
    .unwrap_err();
    assert_eq!(into_scalar.kind(), ErrorKind::Operation);
    assert!(
        into_scalar
            .to_string()
            .contains("`forwards.web.listen` is a value"),
        "{into_scalar}"
    );

    let bad_file = Origin::file(
        "bad.toml",
        PathBuf::from("/cfg"),
        "[a]\nitems = [{}]\n".into(),
    );
    let mut bad = Table::new();
    let inner_table = Entry::new(Node::Table(Table::new()), bad_file.clone(), Some(13));
    let nested_list = Entry::new(Node::List(vec![inner_table]), bad_file.clone(), Some(4));
    set_at(
        &mut bad,
        &["a".into(), "items".into()],
        Entry::new(Node::List(vec![nested_list]), bad_file.clone(), Some(4)),
    )
    .unwrap();
    let err = validate_no_table_in_list(&bad).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Deserialize);
    assert!(
        err.to_string()
            .starts_with("bad.toml: `a.items`: a list holds plain values"),
        "{err}"
    );
    assert!(err.to_string().ends_with("\n2 | items = [{}]"), "{err}");

    assert_eq!(
        parse_key_path(r#"env."a.b".'c=d'=val"#),
        Some((vec!["env".into(), "a.b".into(), "c=d".into()], "=val"))
    );
    assert_eq!(format_path(["env", "a.b", ""]), "env.\"a.b\".\"\"");
}

#[test]
fn schema_validation_catches_builtin_collisions_and_allows_meta_prefix_or_config_only() {
    const INTERACTIVE_FIELD: FieldSpec = FieldSpec {
        name: "interactive",
        long: "interactive",
        short: None,
        doc: "Attach interactive TTY.",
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
    };
    const CONFIG_ONLY_INTERACTIVE: FieldSpec = FieldSpec {
        source: SourceRule::ConfigOnly,
        ..INTERACTIVE_FIELD
    };
    const SUB_SHADOW: SubcommandSpec = SubcommandSpec {
        name: "run",
        config_key: "run",
        about: "Run a task.",
        aliases: &[],
        hidden_aliases: &[],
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
        fields: &[FieldSpec {
            name: "port",
            long: "port",
            short: Some('p'),
            doc: "",
            type_spec: TypeSpec::Integer("u16"),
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
        }],
        subcommands: &[],
        subcommand_required: false,
    };

    assert_eq!(
        MetaConfig::DEFAULT.completions.is_some(),
        cfg!(feature = "completions")
    );
    assert_eq!(
        MetaConfig::DEFAULT.interactive.is_some(),
        cfg!(feature = "interactive")
    );

    let full_meta = MetaConfig {
        completions: Some("completions"),
        interactive: Some("interactive"),
        no_interactive: Some("no-interactive"),
        ..MetaConfig::DEFAULT
    };
    let base = CommandSpec {
        name: "sandbox",
        version: Some("1.0.0"),
        about: "Test tool",
        before_help: "",
        after_help: "",
        env_prefix: EnvPrefix::Auto,
        strict_env: false,
        discover: Discover::NONE,
        config_names: &[],
        interactive: false,
        overrides: OverrideSyntax::Flag,
        meta: full_meta,
        redacted: DEFAULT_REDACTED,
        no_cli: false,
        no_config: false,
        no_env: false,
        remaps: &[],
        fields: &[INTERACTIVE_FIELD],
        subcommands: &[],
        subcommand_required: false,
    };

    let err = validate_command_spec(&base).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Usage);
    assert!(err.to_string().contains("meta(...)"), "{err}");

    let prefixed = CommandSpec {
        meta: MetaConfig {
            interactive: Some("clic-interactive"),
            no_interactive: Some("clic-no-interactive"),
            ..MetaConfig::CLIC_PREFIXED
        },
        ..base
    };
    assert!(validate_command_spec(&prefixed).is_ok());

    let cfg_only = CommandSpec {
        fields: &[CONFIG_ONLY_INTERACTIVE],
        ..base
    };
    assert!(validate_command_spec(&cfg_only).is_ok());

    let no_builtin = CommandSpec {
        meta: MetaConfig {
            interactive: None,
            no_interactive: None,
            ..full_meta
        },
        ..base
    };
    assert!(validate_command_spec(&no_builtin).is_ok());

    let bare = CommandSpec {
        overrides: OverrideSyntax::Bare,
        ..base
    };
    assert!(validate_command_spec(&bare).is_ok());

    let dup_meta = CommandSpec {
        fields: &[],
        meta: MetaConfig {
            unset: Some("clear"),
            config: Some("clear"),
            ..full_meta
        },
        ..base
    };
    let dup_err = validate_command_spec(&dup_meta).unwrap_err();
    assert!(
        dup_err
            .to_string()
            .contains("duplicate built-in meta-flag `--clear`"),
        "{dup_err}"
    );

    let shadowed = CommandSpec {
        fields: SUB_SHADOW.fields,
        subcommands: &[SUB_SHADOW],
        ..base
    };
    let err = validate_command_spec(&shadowed).unwrap_err();
    assert!(err.issues().len() >= 2, "{err}");
    assert!(err.to_string().contains("shadows a global"), "{err}");
    assert_eq!(
        EnvPrefix::Auto.resolve("my-tool").as_deref(),
        Some("MY_TOOL")
    );
    assert_eq!(EnvPrefix::Disabled.resolve("my-tool"), None);
}

#[test]
fn value_readers_enforce_types_collect_all_errors_and_preserve_non_utf8_paths() {
    let file = Origin::file("app.toml", PathBuf::from("/etc/app"), "x = 1\n".into());
    let cli = Origin::cli("--port=8080", PathBuf::from("/work"));
    let env = Origin::env("APP_TOKEN", PathBuf::from("/work"));

    #[derive(Debug, PartialEq)]
    struct Tag(String);
    impl FromStr for Tag {
        type Err = &'static str;
        fn from_str(s: &str) -> Result<Self, Self::Err> {
            if s.starts_with('#') {
                Ok(Self(s.to_owned()))
            } else {
                Err("must start with `#`")
            }
        }
    }
    clic::impl_value_from_str!(Tag, "tag");

    let mut ctx = ReadCtx::new();
    assert_eq!(
        u16::read(
            &Entry::new(Node::Scalar(Scalar::Int(8080)), file.clone(), Some(0)),
            &mut ctx
        ),
        Some(8080)
    );
    assert_eq!(
        NonZeroU16::read(&Entry::new(Node::typed("443"), cli.clone(), None), &mut ctx),
        NonZeroU16::new(443)
    );
    assert_eq!(
        f64::read(
            &Entry::new(Node::Scalar(Scalar::Int(2)), file.clone(), None),
            &mut ctx
        ),
        Some(2.0)
    );
    assert_eq!(
        IpAddr::read(&Entry::new(Node::typed("::1"), cli.clone(), None), &mut ctx),
        Some("::1".parse().unwrap())
    );
    assert_eq!(
        SocketAddr::read(
            &Entry::new(Node::typed("[::1]:80"), cli.clone(), None),
            &mut ctx
        ),
        Some("[::1]:80".parse().unwrap())
    );
    assert_eq!(
        Tag::read(&Entry::new(Node::typed("#v1"), cli.clone(), None), &mut ctx),
        Some(Tag("#v1".into()))
    );
    let pair_entry = Entry::new(
        Node::List(vec![
            Entry::new(Node::typed("eth0"), cli.clone(), None),
            Entry::new(Node::typed("24"), cli.clone(), None),
        ]),
        cli.clone(),
        None,
    );
    assert_eq!(
        <(String, u8)>::read(&pair_entry, &mut ctx),
        Some(("eth0".into(), 24))
    );
    assert!(ctx.finish().is_ok());

    let mut ctx = ReadCtx::new();
    let rel_file = clic::Path::read(
        &Entry::new(
            Node::Scalar(Scalar::String("sub/data.db".into())),
            file.clone(),
            None,
        ),
        &mut ctx,
    )
    .unwrap();
    assert_eq!(rel_file, Path::new("/etc/app/sub/data.db"));
    let abs_file = clic::Path::read(
        &Entry::new(
            Node::Scalar(Scalar::String("/var/log/a".into())),
            file.clone(),
            None,
        ),
        &mut ctx,
    )
    .unwrap();
    assert_eq!(abs_file, Path::new("/var/log/a"));
    let written = Written::read(
        &Entry::new(Node::typed("local.txt"), cli.clone(), None),
        &mut ctx,
    )
    .unwrap();
    assert_eq!(written.resolve(), PathBuf::from("/work/local.txt"));
    assert!(ctx.finish().is_ok());

    #[cfg(unix)]
    {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;
        let raw_dir = PathBuf::from(OsStr::from_bytes(b"/tmp/dir-\xff-raw"));
        let raw_origin = Origin::file("cfg.toml", raw_dir.clone(), String::new());
        let mut ctx = ReadCtx::new();
        let resolved = clic::Path::read(
            &Entry::new(
                Node::Scalar(Scalar::String("leaf".into())),
                raw_origin,
                None,
            ),
            &mut ctx,
        )
        .unwrap();
        assert_eq!(resolved, raw_dir.join("leaf"));
        assert!(ctx.finish().is_ok());
    }

    let secret = Secret::new("top-secret".to_owned());
    assert_eq!(format!("{secret:?}"), "\"<redacted>\"");
    assert_eq!(secret.expose(), "top-secret");

    let mut ctx = ReadCtx::new();
    let from_env =
        Secret::<String>::read(&Entry::new(Node::typed("abc"), env.clone(), None), &mut ctx);
    assert_eq!(from_env.unwrap().into_inner(), "abc");
    let from_cli_allowed = ctx.with_allow_cli_secret(true, |ctx| {
        Secret::<String>::read(&Entry::new(Node::typed("ok"), cli.clone(), None), ctx)
    });
    assert_eq!(from_cli_allowed.unwrap().into_inner(), "ok");
    assert!(ctx.finish().is_ok());

    let mut ctx = ReadCtx::new();
    ctx.push("token");
    assert!(
        Secret::<String>::read(
            &Entry::new(Node::typed("leak"), cli.clone(), None),
            &mut ctx
        )
        .is_none()
    );
    ctx.pop();
    let err = ctx.finish().unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Operation);
    assert!(
        err.to_string()
            .contains("secret value cannot be passed via CLI"),
        "{err}"
    );

    let mut ctx = ReadCtx::new();
    ctx.push("token");
    assert!(
        Secret::<String>::read(
            &Entry::new(
                Node::Scalar(Scalar::String("<redacted>".into())),
                file.clone(),
                Some(0)
            ),
            &mut ctx
        )
        .is_none()
    );
    ctx.pop();
    let err = ctx.finish().unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Validation);
    assert!(err.to_string().contains("<redacted>"), "{err}");

    let mut ctx = ReadCtx::new().with_redacted_marker("__MASK__");
    ctx.push("token");
    assert_eq!(
        Secret::<String>::read(
            &Entry::new(Node::typed("<redacted>"), env.clone(), None),
            &mut ctx
        )
        .unwrap()
        .into_inner(),
        "<redacted>"
    );
    assert!(
        Secret::<u16>::read(
            &Entry::new(Node::typed("__MASK__"), env.clone(), None),
            &mut ctx
        )
        .is_none()
    );
    ctx.pop();
    let err = ctx.finish().unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Validation);
    assert!(err.to_string().contains("__MASK__"), "{err}");

    let mut ctx = ReadCtx::new();
    ctx.push("ports");
    let bad_list = Entry::new(
        Node::List(vec![
            Entry::new(Node::typed("not-a-port"), cli.clone(), None),
            Entry::new(Node::Scalar(Scalar::Int(-5)), file.clone(), Some(0)),
        ]),
        cli.clone(),
        None,
    );
    assert!(Vec::<u16>::read(&bad_list, &mut ctx).is_none());
    ctx.pop();

    ctx.push("bad_table");
    let malformed = Entry::new(
        Node::Typed {
            value: "{a=1 b=2}".into(),
            parse_error: Some("expected `}`".into()),
        },
        cli.clone(),
        None,
    );
    assert!(BTreeMap::<String, u16>::read(&malformed, &mut ctx).is_none());
    ctx.pop();

    ctx.push("zero");
    assert!(NonZeroU16::read(&Entry::new(Node::typed("0"), cli.clone(), None), &mut ctx).is_none());
    ctx.pop();

    ctx.push("table_for_list");
    assert!(
        Vec::<String>::read(
            &Entry::new(Node::Table(Table::new()), file.clone(), None),
            &mut ctx
        )
        .is_none()
    );
    ctx.pop();

    ctx.push("list_for_map");
    assert!(
        BTreeMap::<String, String>::read(
            &Entry::new(Node::List(Vec::new()), file.clone(), None),
            &mut ctx
        )
        .is_none()
    );
    ctx.pop();

    let err = ctx.finish().unwrap_err();
    assert_eq!(err.issues().len(), 6, "{err}");
    assert_eq!(err.issues()[2].kind(), ErrorKind::Syntax);
    assert_eq!(err.issues()[3].kind(), ErrorKind::Validation);

    let mut ctx = ReadCtx::new();
    let entry = Entry::new(Node::typed("200"), cli.clone(), None);
    ctx.push("workers");
    assert!(!ctx.check_source(&entry, SourceRule::ConfigOnly));
    assert!(!ctx.check_int_constraints(
        &entry,
        200,
        &[Constraint::MinI128(1), Constraint::MaxI128(64)]
    ));
    assert!(!ctx.check_non_empty(&entry, true, &[Constraint::NonEmpty]));
    ctx.pop();
    ctx.unknown_key(&entry, "wrokers", &["workers", "port"]);

    let mut tbl = Table::new();
    tbl.insert("a".into(), entry.clone());
    tbl.insert("b".into(), entry.clone());
    ctx.check_relations(&tbl, "a", &["b"], &["c"]);
    let err = ctx.finish().unwrap_err();
    assert_eq!(err.issues().len(), 6, "{err}");
    assert!(err.to_string().contains("did you mean `workers`"), "{err}");
    assert!(
        err.to_string().contains("cannot be used together with `b`"),
        "{err}"
    );
    assert!(err.to_string().contains("requires `c`"), "{err}");
}

#[test]
fn exit_code_precedence_null_stripping_escaping_and_value_edge_cases() {
    let mixed_usage = Error::from_issues(vec![
        Issue::new(ErrorKind::Deserialize, "bad int"),
        Issue::new(ErrorKind::Usage, "bad flag"),
    ])
    .unwrap();
    assert_eq!(mixed_usage.exit_code(), exit::USAGE);

    let mixed_cancel = Error::from_issues(vec![
        Issue::new(ErrorKind::Usage, "bad flag"),
        Issue::new(ErrorKind::Cancelled, "eof"),
    ])
    .unwrap();
    assert_eq!(mixed_cancel.exit_code(), exit::signaled(2));

    let mixed_err = Error::from_issues(vec![
        Issue::new(ErrorKind::Io, "io"),
        Issue::new(ErrorKind::Validation, "range"),
    ])
    .unwrap();
    assert_eq!(mixed_err.exit_code(), exit::ERROR);

    let cli = Origin::cli("--k=v", PathBuf::from("/work"));
    let mut base = Table::new();
    set_at(
        &mut base,
        &["ghost".into(), "leaf".into()],
        Entry::new(Node::Scalar(Scalar::Null), cli.clone(), None),
    )
    .unwrap();
    assert!(
        !base.contains_key("ghost"),
        "Null set_at must not create phantom table"
    );

    let mut nested = Table::new();
    nested.insert(
        "keep".into(),
        Entry::new(Node::Scalar(Scalar::Int(1)), cli.clone(), None),
    );
    nested.insert(
        "drop".into(),
        Entry::new(Node::Scalar(Scalar::Null), cli.clone(), None),
    );
    let mut over = Table::new();
    over.insert(
        "section".into(),
        Entry::new(Node::Table(nested), cli.clone(), None),
    );
    lay(&mut base, over);
    let Node::Table(sec) = &base["section"].node else {
        panic!("expected section table");
    };
    assert!(sec.contains_key("keep"));
    assert!(
        !sec.contains_key("drop"),
        "Null inside newly inserted table must be stripped"
    );

    for key in ["a\"b\\c", "line\nbreak\ttab", "café", "esc\u{001b}seq"] {
        let formatted = format_path(["root", key]);
        let (parsed, tail) = parse_key_path(&formatted).expect("formatted path must parse back");
        assert_eq!(tail, "");
        assert_eq!(parsed, vec!["root".to_owned(), key.to_owned()]);
    }

    let multiline_file = Origin::file("bad\nname.toml", PathBuf::from("/cfg"), "x = 1\n".into());
    assert!(!multiline_file.provenance(Some(0), false).contains('\n'));
    let secret_cli = Origin::cli("--token s3cr3t", PathBuf::from("/work"));
    assert_eq!(secret_cli.provenance(None, true), "from cli");

    // 4. Value edge cases: OsString, Box<T>, Written::resolve, empty clic::Path + NonEmpty,
    let mut ctx = ReadCtx::new();
    let os_val = std::ffi::OsString::read(
        &Entry::new(Node::typed("hello"), cli.clone(), None),
        &mut ctx,
    );
    assert_eq!(os_val, Some(std::ffi::OsString::from("hello")));
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        let raw = std::ffi::OsString::from_vec(vec![b'a', 0xff, b'b']);
        let got = std::ffi::OsString::read(
            &Entry::new(
                Node::Scalar(Scalar::OsString(raw.clone())),
                cli.clone(),
                None,
            ),
            &mut ctx,
        );
        assert_eq!(got, Some(raw));
    }
    let boxed = Box::<u16>::read(&Entry::new(Node::typed("42"), cli.clone(), None), &mut ctx);
    assert_eq!(boxed, Some(Box::new(42)));
    let written = clic::Written::read(
        &Entry::new(Node::typed("rel/file.txt"), cli.clone(), None),
        &mut ctx,
    )
    .unwrap();
    assert_eq!(written.resolve(), PathBuf::from("/work/rel/file.txt"));
    assert!(ctx.finish().is_ok());

    // Empty `clic::Path` stays empty so `Constraint::NonEmpty` catches it.
    let mut ctx = ReadCtx::new();
    let empty_entry = Entry::new(Node::typed(""), cli.clone(), None);
    let p = clic::Path::read(&empty_entry, &mut ctx).unwrap();
    assert!(p.as_os_str().is_empty());
    assert!(!clic::CheckConstraints::check_constraints(
        &p,
        &empty_entry,
        &[Constraint::NonEmpty],
        &mut ctx,
    ));
    assert!(ctx.finish().is_err());

    let mut ctx = ReadCtx::new();
    assert!(
        f32::read(
            &Entry::new(Node::Scalar(Scalar::Float(1e300)), cli.clone(), None),
            &mut ctx
        )
        .is_none()
    );
    assert!(
        f64::read(
            &Entry::new(Node::typed("1e500"), cli.clone(), None),
            &mut ctx
        )
        .is_none()
    );
    assert!(!ctx.check_float_constraints(
        &empty_entry,
        0.5,
        &[Constraint::MinI128(1), Constraint::MaxI128(10)],
    ));
    assert!(!ctx.check_float_constraints(&empty_entry, f64::NAN, &[Constraint::MinF64(0.0)],));
    assert_eq!(ctx.finish().unwrap_err().issues().len(), 4);

    let secret_file = Origin::file(
        "secrets.toml",
        PathBuf::from("/cfg"),
        "pin = \"9999999999\"\n".into(),
    );
    let secret_entry = Entry::new(Node::typed("9999999999"), secret_file, Some(6));
    let mut ctx = ReadCtx::new();
    ctx.push("pin");
    assert!(Secret::<u16>::read(&secret_entry, &mut ctx).is_none());
    let err = ctx.finish().unwrap_err().to_string();
    assert!(
        !err.contains("9999999999"),
        "secret value leaked in error: {err}"
    );
    assert!(
        !err.contains("1 | pin ="),
        "secret source line leaked in error: {err}"
    );

    let bad_spec = CommandSpec {
        name: "bad",
        version: None,
        about: "",
        before_help: "",
        after_help: "",
        env_prefix: EnvPrefix::Auto,
        strict_env: false,
        discover: Discover::NONE,
        config_names: &[],
        interactive: false,
        overrides: OverrideSyntax::Flag,
        meta: MetaConfig::DEFAULT,
        redacted: DEFAULT_REDACTED,
        no_cli: false,
        no_config: false,
        no_env: false,
        remaps: &[],
        fields: &[
            FieldSpec {
                name: "color",
                long: "color",
                short: None,
                doc: "",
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
                conflicts_with: &["nonexistent"],
                requires: &[],
                validator: None,
                ..FieldSpec::PLACEHOLDER
            },
            FieldSpec {
                name: "no_color",
                long: "no-color",
                short: None,
                doc: "",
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
        ],
        subcommands: &[],
        subcommand_required: false,
    };
    let spec_err = validate_command_spec(&bad_spec).unwrap_err().to_string();
    assert!(
        spec_err.contains("unknown field `nonexistent`"),
        "{spec_err}"
    );
    assert!(spec_err.contains("--no-color"), "{spec_err}");
}

#[test]
fn key_path_format_and_parse_roundtrip_invariant() {
    let tricky_segments = [
        "simple",
        "with-hyphen",
        "with_underscore",
        "123",
        "",
        ".",
        "..",
        "a.b",
        "a.b.c",
        "k=v",
        "a.b=c.d",
        " ",
        "has space",
        "tab\there",
        "new\nline",
        "cr\rhere",
        "quote\"inside",
        "single'quote",
        "back\\slash",
        "combo\\\"=.\t\n",
        "café.é",
        "日本語",
        "-leading-dash",
    ];

    for seg in tricky_segments {
        let formatted = format_path([seg]);
        let (parsed, rest) = parse_key_path(&formatted).unwrap_or_else(|| {
            panic!("failed to parse formatted single key `{formatted}` for `{seg:?}`")
        });
        assert_eq!(rest, "", "trailing remainder for `{seg:?}` (`{formatted}`)");
        assert_eq!(
            parsed,
            vec![seg.to_owned()],
            "single-key mismatch for `{seg:?}`"
        );
    }

    for (i, a) in tricky_segments.iter().enumerate() {
        let b = tricky_segments[(i * 7 + 3) % tricky_segments.len()];
        let c = tricky_segments[(i * 11 + 5) % tricky_segments.len()];
        for segs in [vec![*a, b], vec![*a, b, c]] {
            let formatted = format_path(segs.iter().copied());
            let (parsed, rest) = parse_key_path(&formatted)
                .unwrap_or_else(|| panic!("failed to parse `{formatted}` for `{segs:?}`"));
            assert_eq!(
                rest, "",
                "trailing remainder for `{segs:?}` (`{formatted}`)"
            );
            let expected: Vec<String> = segs.iter().map(|s| (*s).to_owned()).collect();
            assert_eq!(parsed, expected, "multi-segment mismatch for `{segs:?}`");
        }
    }

    let (parsed, rest) = parse_key_path("routes.\"a.\\\"b=c\".to=10.0.0.1:80").unwrap();
    assert_eq!(parsed, vec!["routes", "a.\"b=c", "to"]);
    assert_eq!(rest, "=10.0.0.1:80");

    // Unterminated quotes and empty segments are rejected cleanly.
    assert!(parse_key_path("a.\"unterminated").is_none());
    assert!(parse_key_path("a.'unterminated").is_none());
    assert!(parse_key_path("a..b").is_none());
    assert!(parse_key_path(".leading").is_none());
}

#[test]
fn const_and_runtime_schema_validators_agree_across_spec_matrix() {
    const FWD_FIELDS: &[FieldSpec] = &[
        FieldSpec {
            name: "listen",
            long: "listen",
            type_spec: TypeSpec::String,
            ..FieldSpec::PLACEHOLDER
        },
        FieldSpec {
            name: "to",
            long: "to",
            type_spec: TypeSpec::String,
            ..FieldSpec::PLACEHOLDER
        },
    ];
    const FWD_STRUCT: TypeSpec = TypeSpec::Struct(FWD_FIELDS);
    const FWD_MAP: TypeSpec = TypeSpec::Map(&FWD_STRUCT);

    const OTHER_OK_FIELDS: &[FieldSpec] = &[FieldSpec {
        name: "host",
        long: "host",
        type_spec: TypeSpec::String,
        ..FieldSpec::PLACEHOLDER
    }];
    const OTHER_OK_STRUCT: TypeSpec = TypeSpec::Struct(OTHER_OK_FIELDS);

    const OTHER_COLLIDE_FIELDS: &[FieldSpec] = &[FieldSpec {
        name: "to",
        long: "to",
        type_spec: TypeSpec::String,
        ..FieldSpec::PLACEHOLDER
    }];
    const OTHER_COLLIDE_STRUCT: TypeSpec = TypeSpec::Struct(OTHER_COLLIDE_FIELDS);

    const INNER_NO_CLI_FIELDS: &[FieldSpec] = &[FieldSpec {
        name: "secret_port",
        long: "secret-port",
        type_spec: TypeSpec::Integer("u16"),
        source: SourceRule::NoCli,
        ..FieldSpec::PLACEHOLDER
    }];
    const INNER_NO_CLI_STRUCT: TypeSpec = TypeSpec::Struct(INNER_NO_CLI_FIELDS);

    const INNER_BOOL_FIELDS: &[FieldSpec] = &[FieldSpec {
        name: "tls",
        long: "tls",
        type_spec: TypeSpec::Bool,
        ..FieldSpec::PLACEHOLDER
    }];
    const INNER_BOOL_STRUCT: TypeSpec = TypeSpec::Struct(INNER_BOOL_FIELDS);

    const BASE_FIELDS: &[FieldSpec] = &[
        FieldSpec {
            name: "forwards",
            long: "forwards",
            type_spec: FWD_MAP,
            ..FieldSpec::PLACEHOLDER
        },
        FieldSpec {
            name: "other",
            long: "other",
            type_spec: OTHER_OK_STRUCT,
            ..FieldSpec::PLACEHOLDER
        },
        FieldSpec {
            name: "inner",
            long: "inner",
            type_spec: INNER_BOOL_STRUCT,
            ..FieldSpec::PLACEHOLDER
        },
    ];

    const SUB_FIELDS: &[FieldSpec] = &[FieldSpec {
        name: "port",
        long: "port",
        short: Some('p'),
        type_spec: TypeSpec::Integer("u16"),
        ..FieldSpec::PLACEHOLDER
    }];

    let base = CommandSpec {
        name: "matrix",
        version: Some("1.0.0"),
        about: "",
        before_help: "",
        after_help: "",
        env_prefix: EnvPrefix::Auto,
        strict_env: false,
        discover: Discover::NONE,
        config_names: &[],
        interactive: false,
        overrides: OverrideSyntax::Flag,
        meta: MetaConfig::DEFAULT,
        redacted: DEFAULT_REDACTED,
        no_cli: false,
        no_config: false,
        no_env: false,
        remaps: &[],
        fields: BASE_FIELDS,
        subcommands: &[],
        subcommand_required: false,
    };

    let cases: Vec<(&str, bool, CommandSpec)> = vec![
        ("valid baseline", true, base),
        (
            "valid concrete + short + exclusive + dynamic + reordered namespace merge",
            true,
            CommandSpec {
                remaps: &[
                    RemapSpec {
                        from: &[
                            RemapSegment::Literal("forwards"),
                            RemapSegment::Literal("web"),
                            RemapSegment::Literal("to"),
                        ],
                        to: &[RemapSegment::Literal("to")],
                        short: Some('t'),
                        exclusive: true,
                        ..RemapSpec::PLACEHOLDER
                    },
                    RemapSpec {
                        from: &[RemapSegment::Literal("forwards"), RemapSegment::Capture(1)],
                        to: &[RemapSegment::Literal("f"), RemapSegment::Capture(1)],
                        short: None,
                        exclusive: false,
                        ..RemapSpec::PLACEHOLDER
                    },
                    RemapSpec {
                        from: &[
                            RemapSegment::Literal("forwards"),
                            RemapSegment::Capture(1),
                            RemapSegment::Capture(2),
                        ],
                        to: &[
                            RemapSegment::Literal("other"),
                            RemapSegment::Capture(2),
                            RemapSegment::Capture(1),
                        ],
                        short: None,
                        exclusive: false,
                        ..RemapSpec::PLACEHOLDER
                    },
                ],
                ..base
            },
        ),
        (
            "valid exclusive remap freeing canonical option name for another remap",
            true,
            CommandSpec {
                remaps: &[
                    RemapSpec {
                        from: &[RemapSegment::Literal("inner"), RemapSegment::Literal("tls")],
                        to: &[RemapSegment::Literal("tls")],
                        short: None,
                        exclusive: true,
                        ..RemapSpec::PLACEHOLDER
                    },
                    RemapSpec {
                        from: &[
                            RemapSegment::Literal("forwards"),
                            RemapSegment::Literal("web"),
                            RemapSegment::Literal("to"),
                        ],
                        to: &[RemapSegment::Literal("inner"), RemapSegment::Literal("tls")],
                        short: None,
                        exclusive: false,
                        ..RemapSpec::PLACEHOLDER
                    },
                ],
                ..base
            },
        ),
        (
            "valid root no_config frees -c/--config",
            true,
            CommandSpec {
                no_config: true,
                meta: MetaConfig {
                    config: None,
                    short_config: false,
                    no_config: None,
                    print_default_config: None,
                    ..MetaConfig::DEFAULT
                },
                fields: &[FieldSpec {
                    name: "config",
                    long: "config",
                    short: Some('c'),
                    type_spec: TypeSpec::String,
                    ..FieldSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid root no_config + discover without field opt-in",
            false,
            CommandSpec {
                no_config: true,
                discover: Discover {
                    local: true,
                    ..Discover::NONE
                },
                ..base
            },
        ),
        (
            "invalid leading dynamic wildcard forwards.* => *",
            false,
            CommandSpec {
                remaps: &[RemapSpec {
                    from: &[RemapSegment::Literal("forwards"), RemapSegment::Capture(1)],
                    to: &[RemapSegment::Capture(1)],
                    short: None,
                    exclusive: false,
                    ..RemapSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid reordered remap root colliding with scalar option",
            false,
            CommandSpec {
                fields: &[
                    FieldSpec {
                        name: "listen",
                        long: "listen",
                        type_spec: TypeSpec::String,
                        ..FieldSpec::PLACEHOLDER
                    },
                    FieldSpec {
                        name: "forwards",
                        long: "forwards",
                        type_spec: FWD_MAP,
                        ..FieldSpec::PLACEHOLDER
                    },
                ],
                remaps: &[RemapSpec {
                    from: &[
                        RemapSegment::Literal("forwards"),
                        RemapSegment::Capture(1),
                        RemapSegment::Capture(2),
                    ],
                    to: &[RemapSegment::Capture(2), RemapSegment::Capture(1)],
                    short: None,
                    exclusive: false,
                    ..RemapSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid namespace merge colliding with existing struct field",
            false,
            CommandSpec {
                fields: &[
                    FieldSpec {
                        name: "forwards",
                        long: "forwards",
                        type_spec: FWD_MAP,
                        ..FieldSpec::PLACEHOLDER
                    },
                    FieldSpec {
                        name: "other",
                        long: "other",
                        type_spec: OTHER_COLLIDE_STRUCT,
                        ..FieldSpec::PLACEHOLDER
                    },
                ],
                remaps: &[RemapSpec {
                    from: &[
                        RemapSegment::Literal("forwards"),
                        RemapSegment::Capture(1),
                        RemapSegment::Capture(2),
                    ],
                    to: &[
                        RemapSegment::Literal("other"),
                        RemapSegment::Capture(2),
                        RemapSegment::Capture(1),
                    ],
                    short: None,
                    exclusive: false,
                    ..RemapSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid dynamic capture directly under static struct namespace",
            false,
            CommandSpec {
                remaps: &[RemapSpec {
                    from: &[RemapSegment::Literal("forwards"), RemapSegment::Capture(1)],
                    to: &[RemapSegment::Literal("other"), RemapSegment::Capture(1)],
                    short: None,
                    exclusive: false,
                    ..RemapSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid remap descending into existing BTreeMap",
            false,
            CommandSpec {
                fields: &[
                    FieldSpec {
                        name: "forwards",
                        long: "forwards",
                        type_spec: FWD_MAP,
                        ..FieldSpec::PLACEHOLDER
                    },
                    FieldSpec {
                        name: "other",
                        long: "other",
                        type_spec: FWD_MAP,
                        ..FieldSpec::PLACEHOLDER
                    },
                ],
                remaps: &[RemapSpec {
                    from: &[
                        RemapSegment::Literal("forwards"),
                        RemapSegment::Capture(1),
                        RemapSegment::Capture(2),
                    ],
                    to: &[
                        RemapSegment::Literal("other"),
                        RemapSegment::Capture(2),
                        RemapSegment::Capture(1),
                    ],
                    short: None,
                    exclusive: false,
                    ..RemapSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid hard no_cli field targeted by remap",
            false,
            CommandSpec {
                fields: &[FieldSpec {
                    name: "inner",
                    long: "inner",
                    type_spec: INNER_NO_CLI_STRUCT,
                    ..FieldSpec::PLACEHOLDER
                }],
                remaps: &[RemapSpec {
                    from: &[
                        RemapSegment::Literal("inner"),
                        RemapSegment::Literal("secret_port"),
                    ],
                    to: &[RemapSegment::Literal("port")],
                    short: None,
                    exclusive: false,
                    ..RemapSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid overlapping prefix remaps",
            false,
            CommandSpec {
                remaps: &[
                    RemapSpec {
                        from: &[
                            RemapSegment::Literal("forwards"),
                            RemapSegment::Literal("web"),
                        ],
                        to: &[RemapSegment::Literal("web")],
                        short: None,
                        exclusive: false,
                        ..RemapSpec::PLACEHOLDER
                    },
                    RemapSpec {
                        from: &[
                            RemapSegment::Literal("forwards"),
                            RemapSegment::Literal("web"),
                            RemapSegment::Literal("to"),
                        ],
                        to: &[RemapSegment::Literal("web"), RemapSegment::Literal("to")],
                        short: None,
                        exclusive: false,
                        ..RemapSpec::PLACEHOLDER
                    },
                ],
                ..base
            },
        ),
        (
            "invalid short flag on container remap",
            false,
            CommandSpec {
                remaps: &[RemapSpec {
                    from: &[
                        RemapSegment::Literal("forwards"),
                        RemapSegment::Literal("web"),
                    ],
                    to: &[RemapSegment::Literal("web")],
                    short: Some('w'),
                    exclusive: false,
                    ..RemapSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid boolean remap --no-<flag> colliding with built-in --no-tls",
            false,
            CommandSpec {
                discover: Discover {
                    local: true,
                    ..Discover::NONE
                },
                meta: MetaConfig {
                    no_config: Some("no-tls"),
                    ..MetaConfig::DEFAULT
                },
                remaps: &[RemapSpec {
                    from: &[RemapSegment::Literal("inner"), RemapSegment::Literal("tls")],
                    to: &[RemapSegment::Literal("tls")],
                    short: None,
                    exclusive: false,
                    ..RemapSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid identity remap",
            false,
            CommandSpec {
                remaps: &[RemapSpec {
                    from: &[RemapSegment::Literal("inner"), RemapSegment::Literal("tls")],
                    to: &[RemapSegment::Literal("inner"), RemapSegment::Literal("tls")],
                    short: None,
                    exclusive: false,
                    ..RemapSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid parent remap colliding with child subcommand option",
            false,
            CommandSpec {
                subcommands: &[SubcommandSpec {
                    name: "serve",
                    config_key: "serve",
                    about: "",
                    aliases: &[],
                    hidden_aliases: &[],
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
                    fields: SUB_FIELDS,
                    subcommands: &[],
                    subcommand_required: false,
                }],
                remaps: &[RemapSpec {
                    from: &[
                        RemapSegment::Literal("forwards"),
                        RemapSegment::Literal("web"),
                        RemapSegment::Literal("to"),
                    ],
                    to: &[RemapSegment::Literal("port")],
                    short: None,
                    exclusive: false,
                    ..RemapSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid child subcommand remap colliding with root remap",
            false,
            CommandSpec {
                subcommands: &[SubcommandSpec {
                    name: "serve",
                    config_key: "serve",
                    about: "",
                    aliases: &[],
                    hidden_aliases: &[],
                    before_help: "",
                    after_help: "",
                    hidden: false,
                    deprecated: None,
                    is_default: false,
                    is_external: false,
                    no_cli: false,
                    no_config: false,
                    no_env: false,
                    remaps: &[RemapSpec {
                        from: &[RemapSegment::Literal("port")],
                        to: &[RemapSegment::Literal("target")],
                        short: None,
                        exclusive: false,
                        ..RemapSpec::PLACEHOLDER
                    }],
                    fields: SUB_FIELDS,
                    subcommands: &[],
                    subcommand_required: false,
                }],
                remaps: &[RemapSpec {
                    from: &[
                        RemapSegment::Literal("forwards"),
                        RemapSegment::Literal("web"),
                        RemapSegment::Literal("to"),
                    ],
                    to: &[RemapSegment::Literal("target")],
                    short: None,
                    exclusive: false,
                    ..RemapSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "valid subcommand remap with no_cli parent exposing targeted leaf",
            true,
            CommandSpec {
                no_cli: true,
                subcommands: &[SubcommandSpec {
                    name: "serve",
                    config_key: "serve",
                    about: "",
                    aliases: &[],
                    hidden_aliases: &[],
                    before_help: "",
                    after_help: "",
                    hidden: false,
                    deprecated: None,
                    is_default: false,
                    is_external: false,
                    no_cli: false,
                    no_config: false,
                    no_env: false,
                    remaps: &[RemapSpec {
                        from: &[RemapSegment::Literal("port")],
                        to: &[RemapSegment::Literal("listen-port")],
                        short: Some('p'),
                        exclusive: true,
                        ..RemapSpec::PLACEHOLDER
                    }],
                    fields: SUB_FIELDS,
                    subcommands: &[],
                    subcommand_required: false,
                }],
                ..base
            },
        ),
        (
            "invalid duplicate short flag across remaps",
            false,
            CommandSpec {
                remaps: &[
                    RemapSpec {
                        from: &[
                            RemapSegment::Literal("forwards"),
                            RemapSegment::Literal("web"),
                            RemapSegment::Literal("to"),
                        ],
                        to: &[RemapSegment::Literal("to")],
                        short: Some('t'),
                        exclusive: false,
                        ..RemapSpec::PLACEHOLDER
                    },
                    RemapSpec {
                        from: &[
                            RemapSegment::Literal("forwards"),
                            RemapSegment::Literal("web"),
                            RemapSegment::Literal("listen"),
                        ],
                        to: &[RemapSegment::Literal("listen")],
                        short: Some('t'),
                        exclusive: false,
                        ..RemapSpec::PLACEHOLDER
                    },
                ],
                ..base
            },
        ),
        (
            "invalid non-bijective remap captures",
            false,
            CommandSpec {
                remaps: &[RemapSpec {
                    from: &[
                        RemapSegment::Literal("forwards"),
                        RemapSegment::Capture(1),
                        RemapSegment::Capture(2),
                    ],
                    to: &[RemapSegment::Literal("f"), RemapSegment::Capture(1)],
                    short: None,
                    exclusive: false,
                    ..RemapSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid empty redacted marker",
            false,
            CommandSpec {
                redacted: "",
                ..base
            },
        ),
        (
            "valid custom redacted marker",
            true,
            CommandSpec {
                redacted: "***",
                ..base
            },
        ),
        (
            "invalid float min on integer field",
            false,
            CommandSpec {
                fields: &[FieldSpec {
                    name: "n",
                    long: "n",
                    type_spec: TypeSpec::Integer("i32"),
                    constraints: &[clic::__private::schema::Constraint::MinF64(0.5)],
                    ..FieldSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid min on string field",
            false,
            CommandSpec {
                fields: &[FieldSpec {
                    name: "s",
                    long: "s",
                    type_spec: TypeSpec::String,
                    constraints: &[clic::__private::schema::Constraint::MinI128(3)],
                    ..FieldSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid non_empty on integer field",
            false,
            CommandSpec {
                fields: &[FieldSpec {
                    name: "n",
                    long: "n",
                    type_spec: TypeSpec::Integer("u16"),
                    constraints: &[clic::__private::schema::Constraint::NonEmpty],
                    ..FieldSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid min exceeding max",
            false,
            CommandSpec {
                fields: &[FieldSpec {
                    name: "n",
                    long: "n",
                    type_spec: TypeSpec::Integer("i32"),
                    constraints: &[
                        clic::__private::schema::Constraint::MinI128(10),
                        clic::__private::schema::Constraint::MaxI128(5),
                    ],
                    ..FieldSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "valid conflicts_with targeting defaulted non-optional field",
            true,
            CommandSpec {
                fields: &[
                    FieldSpec {
                        name: "a",
                        long: "a",
                        type_spec: TypeSpec::Optional(&TypeSpec::String),
                        required: false,
                        conflicts_with: &["b"],
                        ..FieldSpec::PLACEHOLDER
                    },
                    FieldSpec {
                        name: "b",
                        long: "b",
                        type_spec: TypeSpec::String,
                        required: false,
                        default_display: Some("fallback"),
                        ..FieldSpec::PLACEHOLDER
                    },
                ],
                ..base
            },
        ),
        (
            "invalid duplicate custom and automatic env var binding",
            false,
            CommandSpec {
                fields: &[
                    FieldSpec {
                        name: "port",
                        long: "port",
                        type_spec: TypeSpec::Integer("u16"),
                        ..FieldSpec::PLACEHOLDER
                    },
                    FieldSpec {
                        name: "other",
                        long: "other",
                        type_spec: TypeSpec::Integer("u16"),
                        env: clic::__private::schema::EnvBinding::Custom("MATRIX_PORT"),
                        ..FieldSpec::PLACEHOLDER
                    },
                ],
                ..base
            },
        ),
        (
            "invalid duplicate custom env vars",
            false,
            CommandSpec {
                fields: &[
                    FieldSpec {
                        name: "a",
                        long: "a",
                        type_spec: TypeSpec::String,
                        env: EnvBinding::Custom("SHARED_VAR"),
                        ..FieldSpec::PLACEHOLDER
                    },
                    FieldSpec {
                        name: "b",
                        long: "b",
                        type_spec: TypeSpec::String,
                        env: EnvBinding::Custom("SHARED_VAR"),
                        ..FieldSpec::PLACEHOLDER
                    },
                ],
                ..base
            },
        ),
        (
            "invalid duplicate built-in meta-flag name",
            false,
            CommandSpec {
                meta: MetaConfig {
                    config: Some("unset"),
                    ..MetaConfig::DEFAULT
                },
                ..base
            },
        ),
        (
            "invalid positional following variadic positional",
            false,
            CommandSpec {
                fields: &[
                    FieldSpec {
                        name: "files",
                        positional: true,
                        variadic: true,
                        type_spec: TypeSpec::List(&TypeSpec::String),
                        ..FieldSpec::PLACEHOLDER
                    },
                    FieldSpec {
                        name: "tail",
                        positional: true,
                        type_spec: TypeSpec::String,
                        ..FieldSpec::PLACEHOLDER
                    },
                ],
                ..base
            },
        ),
        (
            "invalid max on string field",
            false,
            CommandSpec {
                fields: &[FieldSpec {
                    name: "s",
                    long: "s",
                    type_spec: TypeSpec::String,
                    constraints: &[Constraint::MaxI128(3)],
                    ..FieldSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid float max on integer field",
            false,
            CommandSpec {
                fields: &[FieldSpec {
                    name: "n",
                    long: "n",
                    type_spec: TypeSpec::Integer("i32"),
                    constraints: &[Constraint::MaxF64(9.5)],
                    ..FieldSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid NaN min bound on float field",
            false,
            CommandSpec {
                fields: &[FieldSpec {
                    name: "x",
                    long: "x",
                    type_spec: TypeSpec::Float("f64"),
                    constraints: &[Constraint::MinF64(f64::NAN)],
                    ..FieldSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid NaN max bound on float field",
            false,
            CommandSpec {
                fields: &[FieldSpec {
                    name: "x",
                    long: "x",
                    type_spec: TypeSpec::Float("f64"),
                    constraints: &[Constraint::MaxF64(f64::NAN)],
                    ..FieldSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid float min exceeding float max",
            false,
            CommandSpec {
                fields: &[FieldSpec {
                    name: "x",
                    long: "x",
                    type_spec: TypeSpec::Float("f64"),
                    constraints: &[Constraint::MinF64(5.5), Constraint::MaxF64(2.5)],
                    ..FieldSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid nested struct field constraint",
            false,
            CommandSpec {
                fields: &[FieldSpec {
                    name: "nested",
                    long: "nested",
                    type_spec: TypeSpec::Struct(&[FieldSpec {
                        name: "bad",
                        long: "bad",
                        type_spec: TypeSpec::Bool,
                        constraints: &[Constraint::NonEmpty],
                        ..FieldSpec::PLACEHOLDER
                    }]),
                    ..FieldSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid duplicate field/config key name",
            false,
            CommandSpec {
                fields: &[
                    FieldSpec {
                        name: "port",
                        long: "port-a",
                        type_spec: TypeSpec::Integer("u16"),
                        ..FieldSpec::PLACEHOLDER
                    },
                    FieldSpec {
                        name: "port",
                        long: "port-b",
                        type_spec: TypeSpec::Integer("u16"),
                        ..FieldSpec::PLACEHOLDER
                    },
                ],
                ..base
            },
        ),
        (
            "invalid field name colliding with subcommand config key",
            false,
            CommandSpec {
                fields: &[FieldSpec {
                    name: "serve",
                    long: "serve-flag",
                    type_spec: TypeSpec::String,
                    ..FieldSpec::PLACEHOLDER
                }],
                subcommands: &[SubcommandSpec {
                    name: "serve",
                    config_key: "serve",
                    about: "",
                    aliases: &[],
                    hidden_aliases: &[],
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
                    fields: &[],
                    subcommands: &[],
                    subcommand_required: false,
                }],
                ..base
            },
        ),
        (
            "valid conflicts_with placed on defaulted field",
            true,
            CommandSpec {
                fields: &[
                    FieldSpec {
                        name: "a",
                        long: "a",
                        type_spec: TypeSpec::String,
                        required: false,
                        default_display: Some("x"),
                        conflicts_with: &["b"],
                        ..FieldSpec::PLACEHOLDER
                    },
                    FieldSpec {
                        name: "b",
                        long: "b",
                        type_spec: TypeSpec::Optional(&TypeSpec::String),
                        required: false,
                        ..FieldSpec::PLACEHOLDER
                    },
                ],
                ..base
            },
        ),
        (
            "invalid conflicts_with referencing unknown field",
            false,
            CommandSpec {
                fields: &[FieldSpec {
                    name: "a",
                    long: "a",
                    type_spec: TypeSpec::Optional(&TypeSpec::String),
                    conflicts_with: &["missing"],
                    ..FieldSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid requires referencing unknown field",
            false,
            CommandSpec {
                fields: &[FieldSpec {
                    name: "a",
                    long: "a",
                    type_spec: TypeSpec::Optional(&TypeSpec::String),
                    requires: &["missing"],
                    ..FieldSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "valid requires targeting defaulted field",
            true,
            CommandSpec {
                fields: &[
                    FieldSpec {
                        name: "a",
                        long: "a",
                        type_spec: TypeSpec::Optional(&TypeSpec::String),
                        requires: &["b"],
                        ..FieldSpec::PLACEHOLDER
                    },
                    FieldSpec {
                        name: "b",
                        long: "b",
                        type_spec: TypeSpec::String,
                        required: false,
                        default_display: Some("fallback"),
                        ..FieldSpec::PLACEHOLDER
                    },
                ],
                ..base
            },
        ),
        (
            "valid conflicts_with and requires on Option and non-defaulted bool",
            true,
            CommandSpec {
                fields: &[
                    FieldSpec {
                        name: "a",
                        long: "a",
                        type_spec: TypeSpec::Optional(&TypeSpec::String),
                        conflicts_with: &["b"],
                        ..FieldSpec::PLACEHOLDER
                    },
                    FieldSpec {
                        name: "b",
                        long: "b",
                        type_spec: TypeSpec::Bool,
                        requires: &["c"],
                        ..FieldSpec::PLACEHOLDER
                    },
                    FieldSpec {
                        name: "c",
                        long: "c",
                        type_spec: TypeSpec::Optional(&TypeSpec::String),
                        ..FieldSpec::PLACEHOLDER
                    },
                ],
                ..base
            },
        ),
        (
            "invalid CLI long flag colliding with built-in meta-flag",
            false,
            CommandSpec {
                fields: &[FieldSpec {
                    name: "cfg",
                    long: "config",
                    type_spec: TypeSpec::String,
                    ..FieldSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid boolean --no-<flag> colliding with built-in --no-tls",
            false,
            CommandSpec {
                discover: Discover {
                    local: true,
                    ..Discover::NONE
                },
                meta: MetaConfig {
                    no_config: Some("no-tls"),
                    ..MetaConfig::DEFAULT
                },
                fields: &[FieldSpec {
                    name: "tls",
                    long: "tls",
                    type_spec: TypeSpec::Bool,
                    ..FieldSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid subcommand option shadowing global option",
            false,
            CommandSpec {
                fields: &[FieldSpec {
                    name: "port",
                    long: "port",
                    type_spec: TypeSpec::Integer("u16"),
                    ..FieldSpec::PLACEHOLDER
                }],
                subcommands: &[SubcommandSpec {
                    name: "serve",
                    config_key: "serve",
                    about: "",
                    aliases: &[],
                    hidden_aliases: &[],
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
                    fields: SUB_FIELDS,
                    subcommands: &[],
                    subcommand_required: false,
                }],
                ..base
            },
        ),
        (
            "invalid duplicate CLI long flag in scope",
            false,
            CommandSpec {
                fields: &[
                    FieldSpec {
                        name: "first",
                        long: "same",
                        type_spec: TypeSpec::String,
                        ..FieldSpec::PLACEHOLDER
                    },
                    FieldSpec {
                        name: "second",
                        long: "same",
                        type_spec: TypeSpec::String,
                        ..FieldSpec::PLACEHOLDER
                    },
                ],
                ..base
            },
        ),
        (
            "invalid boolean --no-<flag> colliding with another CLI flag",
            false,
            CommandSpec {
                fields: &[
                    FieldSpec {
                        name: "tls",
                        long: "tls",
                        type_spec: TypeSpec::Bool,
                        ..FieldSpec::PLACEHOLDER
                    },
                    FieldSpec {
                        name: "no_tls",
                        long: "no-tls",
                        type_spec: TypeSpec::String,
                        ..FieldSpec::PLACEHOLDER
                    },
                ],
                ..base
            },
        ),
        (
            "invalid short flag colliding with built-in -h",
            false,
            CommandSpec {
                fields: &[FieldSpec {
                    name: "host",
                    long: "host",
                    short: Some('h'),
                    type_spec: TypeSpec::String,
                    ..FieldSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid subcommand short flag shadowing global short flag",
            false,
            CommandSpec {
                fields: &[FieldSpec {
                    name: "global_p",
                    long: "global-p",
                    short: Some('p'),
                    type_spec: TypeSpec::String,
                    ..FieldSpec::PLACEHOLDER
                }],
                subcommands: &[SubcommandSpec {
                    name: "serve",
                    config_key: "serve",
                    about: "",
                    aliases: &[],
                    hidden_aliases: &[],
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
                    fields: SUB_FIELDS,
                    subcommands: &[],
                    subcommand_required: false,
                }],
                ..base
            },
        ),
        (
            "invalid duplicate CLI short flag in scope",
            false,
            CommandSpec {
                fields: &[
                    FieldSpec {
                        name: "alpha",
                        long: "alpha",
                        short: Some('a'),
                        type_spec: TypeSpec::String,
                        ..FieldSpec::PLACEHOLDER
                    },
                    FieldSpec {
                        name: "alias",
                        long: "alias",
                        short: Some('a'),
                        type_spec: TypeSpec::String,
                        ..FieldSpec::PLACEHOLDER
                    },
                ],
                ..base
            },
        ),
        (
            "invalid duplicate subcommand name",
            false,
            CommandSpec {
                subcommands: &[
                    SubcommandSpec {
                        name: "run",
                        config_key: "run",
                        about: "",
                        aliases: &[],
                        hidden_aliases: &[],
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
                        fields: &[],
                        subcommands: &[],
                        subcommand_required: false,
                    },
                    SubcommandSpec {
                        name: "run",
                        config_key: "run",
                        about: "",
                        aliases: &[],
                        hidden_aliases: &[],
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
                        fields: &[],
                        subcommands: &[],
                        subcommand_required: false,
                    },
                ],
                ..base
            },
        ),
        (
            "invalid duplicate env binding across root and subcommand",
            false,
            CommandSpec {
                fields: &[FieldSpec {
                    name: "token",
                    long: "token",
                    type_spec: TypeSpec::String,
                    env: EnvBinding::Custom("SHARED_TOKEN"),
                    ..FieldSpec::PLACEHOLDER
                }],
                subcommands: &[SubcommandSpec {
                    name: "serve",
                    config_key: "serve",
                    about: "",
                    aliases: &[],
                    hidden_aliases: &[],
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
                    fields: &[FieldSpec {
                        name: "sub_token",
                        long: "sub-token",
                        type_spec: TypeSpec::String,
                        env: EnvBinding::Custom("SHARED_TOKEN"),
                        ..FieldSpec::PLACEHOLDER
                    }],
                    subcommands: &[],
                    subcommand_required: false,
                }],
                ..base
            },
        ),
        (
            "invalid remap with empty from path",
            false,
            CommandSpec {
                remaps: &[RemapSpec {
                    from: &[],
                    to: &[RemapSegment::Literal("x")],
                    short: None,
                    exclusive: false,
                    ..RemapSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid remap targeting unknown field",
            false,
            CommandSpec {
                remaps: &[RemapSpec {
                    from: &[RemapSegment::Literal("does_not_exist")],
                    to: &[RemapSegment::Literal("x")],
                    short: None,
                    exclusive: false,
                    ..RemapSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid remap descending through scalar field",
            false,
            CommandSpec {
                remaps: &[RemapSpec {
                    from: &[
                        RemapSegment::Literal("other"),
                        RemapSegment::Literal("host"),
                        RemapSegment::Literal("deep"),
                    ],
                    to: &[RemapSegment::Literal("deep")],
                    short: None,
                    exclusive: false,
                    ..RemapSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid remap targeting positional field",
            false,
            CommandSpec {
                fields: &[FieldSpec {
                    name: "input",
                    positional: true,
                    type_spec: TypeSpec::String,
                    ..FieldSpec::PLACEHOLDER
                }],
                remaps: &[RemapSpec {
                    from: &[RemapSegment::Literal("input")],
                    to: &[RemapSegment::Literal("in")],
                    short: None,
                    exclusive: false,
                    ..RemapSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid remap capture matching zero CLI fields",
            false,
            CommandSpec {
                fields: &[FieldSpec {
                    name: "hidden_box",
                    long: "hidden-box",
                    type_spec: INNER_NO_CLI_STRUCT,
                    ..FieldSpec::PLACEHOLDER
                }],
                remaps: &[RemapSpec {
                    from: &[
                        RemapSegment::Literal("hidden_box"),
                        RemapSegment::Capture(1),
                    ],
                    to: &[RemapSegment::Literal("x"), RemapSegment::Capture(1)],
                    short: None,
                    exclusive: false,
                    ..RemapSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid remap alias colliding with built-in meta-flag",
            false,
            CommandSpec {
                remaps: &[RemapSpec {
                    from: &[
                        RemapSegment::Literal("other"),
                        RemapSegment::Literal("host"),
                    ],
                    to: &[RemapSegment::Literal("config")],
                    short: None,
                    exclusive: false,
                    ..RemapSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid remap short flag colliding with built-in -h",
            false,
            CommandSpec {
                remaps: &[RemapSpec {
                    from: &[
                        RemapSegment::Literal("other"),
                        RemapSegment::Literal("host"),
                    ],
                    to: &[RemapSegment::Literal("host")],
                    short: Some('h'),
                    exclusive: false,
                    ..RemapSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid remap short flag colliding with existing CLI field short",
            false,
            CommandSpec {
                fields: &[
                    FieldSpec {
                        name: "other",
                        long: "other",
                        type_spec: OTHER_OK_STRUCT,
                        ..FieldSpec::PLACEHOLDER
                    },
                    FieldSpec {
                        name: "port",
                        long: "port",
                        short: Some('p'),
                        type_spec: TypeSpec::Integer("u16"),
                        ..FieldSpec::PLACEHOLDER
                    },
                ],
                remaps: &[RemapSpec {
                    from: &[
                        RemapSegment::Literal("other"),
                        RemapSegment::Literal("host"),
                    ],
                    to: &[RemapSegment::Literal("host")],
                    short: Some('p'),
                    exclusive: false,
                    ..RemapSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid boolean remap --no-<flag> colliding with existing CLI option",
            false,
            CommandSpec {
                fields: &[
                    FieldSpec {
                        name: "inner",
                        long: "inner",
                        type_spec: INNER_BOOL_STRUCT,
                        ..FieldSpec::PLACEHOLDER
                    },
                    FieldSpec {
                        name: "no_tls",
                        long: "no-tls",
                        type_spec: TypeSpec::String,
                        ..FieldSpec::PLACEHOLDER
                    },
                ],
                remaps: &[RemapSpec {
                    from: &[RemapSegment::Literal("inner"), RemapSegment::Literal("tls")],
                    to: &[RemapSegment::Literal("tls")],
                    short: None,
                    exclusive: false,
                    ..RemapSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid remap alias colliding with existing boolean --no-<flag>",
            false,
            CommandSpec {
                fields: &[
                    FieldSpec {
                        name: "other",
                        long: "other",
                        type_spec: OTHER_OK_STRUCT,
                        ..FieldSpec::PLACEHOLDER
                    },
                    FieldSpec {
                        name: "tls",
                        long: "tls",
                        type_spec: TypeSpec::Bool,
                        ..FieldSpec::PLACEHOLDER
                    },
                ],
                remaps: &[RemapSpec {
                    from: &[
                        RemapSegment::Literal("other"),
                        RemapSegment::Literal("host"),
                    ],
                    to: &[RemapSegment::Literal("no-tls")],
                    short: None,
                    exclusive: false,
                    ..RemapSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid remap alias colliding with existing CLI option",
            false,
            CommandSpec {
                remaps: &[RemapSpec {
                    from: &[
                        RemapSegment::Literal("other"),
                        RemapSegment::Literal("host"),
                    ],
                    to: &[RemapSegment::Literal("inner")],
                    short: None,
                    exclusive: false,
                    ..RemapSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid remap alias colliding with subcommand name",
            false,
            CommandSpec {
                subcommands: &[SubcommandSpec {
                    name: "serve",
                    config_key: "serve",
                    about: "",
                    aliases: &[],
                    hidden_aliases: &[],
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
                    fields: SUB_FIELDS,
                    subcommands: &[],
                    subcommand_required: false,
                }],
                remaps: &[RemapSpec {
                    from: &[
                        RemapSegment::Literal("other"),
                        RemapSegment::Literal("host"),
                    ],
                    to: &[RemapSegment::Literal("serve")],
                    short: None,
                    exclusive: false,
                    ..RemapSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid remap descending under existing leaf option",
            false,
            CommandSpec {
                fields: &[
                    FieldSpec {
                        name: "other",
                        long: "other",
                        type_spec: OTHER_OK_STRUCT,
                        ..FieldSpec::PLACEHOLDER
                    },
                    FieldSpec {
                        name: "port",
                        long: "port",
                        type_spec: TypeSpec::Integer("u16"),
                        ..FieldSpec::PLACEHOLDER
                    },
                ],
                remaps: &[RemapSpec {
                    from: &[
                        RemapSegment::Literal("other"),
                        RemapSegment::Literal("host"),
                    ],
                    to: &[RemapSegment::Literal("port"), RemapSegment::Literal("sub")],
                    short: None,
                    exclusive: false,
                    ..RemapSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid remap descending literally into existing BTreeMap",
            false,
            CommandSpec {
                remaps: &[RemapSpec {
                    from: &[
                        RemapSegment::Literal("other"),
                        RemapSegment::Literal("host"),
                    ],
                    to: &[
                        RemapSegment::Literal("forwards"),
                        RemapSegment::Literal("extra"),
                    ],
                    short: None,
                    exclusive: false,
                    ..RemapSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid subcommand remap colliding with root field",
            false,
            CommandSpec {
                subcommands: &[SubcommandSpec {
                    name: "serve",
                    config_key: "serve",
                    about: "",
                    aliases: &[],
                    hidden_aliases: &[],
                    before_help: "",
                    after_help: "",
                    hidden: false,
                    deprecated: None,
                    is_default: false,
                    is_external: false,
                    no_cli: false,
                    no_config: false,
                    no_env: false,
                    remaps: &[RemapSpec {
                        from: &[RemapSegment::Literal("port")],
                        to: &[RemapSegment::Literal("other")],
                        short: None,
                        exclusive: false,
                        ..RemapSpec::PLACEHOLDER
                    }],
                    fields: SUB_FIELDS,
                    subcommands: &[],
                    subcommand_required: false,
                }],
                ..base
            },
        ),
        (
            "invalid boolean remap --no-<flag> colliding with sibling remap",
            false,
            CommandSpec {
                remaps: &[
                    RemapSpec {
                        from: &[RemapSegment::Literal("inner"), RemapSegment::Literal("tls")],
                        to: &[RemapSegment::Literal("tls")],
                        short: None,
                        exclusive: false,
                        ..RemapSpec::PLACEHOLDER
                    },
                    RemapSpec {
                        from: &[
                            RemapSegment::Literal("other"),
                            RemapSegment::Literal("host"),
                        ],
                        to: &[RemapSegment::Literal("no-tls")],
                        short: None,
                        exclusive: false,
                        ..RemapSpec::PLACEHOLDER
                    },
                ],
                ..base
            },
        ),
        (
            "invalid dynamic remap sibling colliding with static remap sibling",
            false,
            CommandSpec {
                remaps: &[
                    RemapSpec {
                        from: &[RemapSegment::Literal("forwards"), RemapSegment::Capture(1)],
                        to: &[RemapSegment::Literal("f"), RemapSegment::Capture(1)],
                        short: None,
                        exclusive: false,
                        ..RemapSpec::PLACEHOLDER
                    },
                    RemapSpec {
                        from: &[
                            RemapSegment::Literal("other"),
                            RemapSegment::Literal("host"),
                        ],
                        to: &[RemapSegment::Literal("f"), RemapSegment::Literal("host")],
                        short: None,
                        exclusive: false,
                        ..RemapSpec::PLACEHOLDER
                    },
                ],
                ..base
            },
        ),
        (
            "invalid duplicate remap alias",
            false,
            CommandSpec {
                remaps: &[
                    RemapSpec {
                        from: &[
                            RemapSegment::Literal("other"),
                            RemapSegment::Literal("host"),
                        ],
                        to: &[RemapSegment::Literal("dup")],
                        short: None,
                        exclusive: false,
                        ..RemapSpec::PLACEHOLDER
                    },
                    RemapSpec {
                        from: &[RemapSegment::Literal("inner"), RemapSegment::Literal("tls")],
                        to: &[RemapSegment::Literal("dup")],
                        short: None,
                        exclusive: false,
                        ..RemapSpec::PLACEHOLDER
                    },
                ],
                ..base
            },
        ),
        (
            "invalid remap descending under unit-only enum",
            false,
            CommandSpec {
                fields: &[
                    FieldSpec {
                        name: "other",
                        long: "other",
                        type_spec: OTHER_OK_STRUCT,
                        ..FieldSpec::PLACEHOLDER
                    },
                    FieldSpec {
                        name: "mode",
                        long: "mode",
                        type_spec: TypeSpec::Enum(&[VariantSpec {
                            name: "fast",
                            doc: "",
                            payload: None,
                            deprecated: None,
                        }]),
                        ..FieldSpec::PLACEHOLDER
                    },
                ],
                remaps: &[RemapSpec {
                    from: &[
                        RemapSegment::Literal("other"),
                        RemapSegment::Literal("host"),
                    ],
                    to: &[RemapSegment::Literal("mode"), RemapSegment::Literal("sub")],
                    short: None,
                    exclusive: false,
                    ..RemapSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid remap alias colliding with payload enum variant",
            false,
            CommandSpec {
                fields: &[
                    FieldSpec {
                        name: "other",
                        long: "other",
                        type_spec: OTHER_OK_STRUCT,
                        ..FieldSpec::PLACEHOLDER
                    },
                    FieldSpec {
                        name: "target",
                        long: "target",
                        type_spec: TypeSpec::Enum(&[VariantSpec {
                            name: "ssh",
                            doc: "",
                            payload: Some(&OTHER_OK_STRUCT),
                            deprecated: None,
                        }]),
                        ..FieldSpec::PLACEHOLDER
                    },
                ],
                remaps: &[RemapSpec {
                    from: &[
                        RemapSegment::Literal("other"),
                        RemapSegment::Literal("host"),
                    ],
                    to: &[
                        RemapSegment::Literal("target"),
                        RemapSegment::Literal("ssh"),
                    ],
                    short: None,
                    exclusive: false,
                    ..RemapSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid trailing on non-variadic positional",
            false,
            CommandSpec {
                fields: &[FieldSpec {
                    name: "arg",
                    positional: true,
                    variadic: false,
                    trailing: true,
                    ..FieldSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid trailing combined with last",
            false,
            CommandSpec {
                fields: &[FieldSpec {
                    name: "args",
                    type_spec: TypeSpec::List(&TypeSpec::String),
                    positional: true,
                    variadic: true,
                    trailing: true,
                    last: true,
                    ..FieldSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid normal positional following last positional",
            false,
            CommandSpec {
                fields: &[
                    FieldSpec {
                        name: "extra",
                        positional: true,
                        last: true,
                        ..FieldSpec::PLACEHOLDER
                    },
                    FieldSpec {
                        name: "file",
                        positional: true,
                        ..FieldSpec::PLACEHOLDER
                    },
                ],
                ..base
            },
        ),
        (
            "valid variadic normal positional followed by variadic last positional",
            true,
            CommandSpec {
                fields: &[
                    FieldSpec {
                        name: "files",
                        type_spec: TypeSpec::List(&TypeSpec::String),
                        positional: true,
                        variadic: true,
                        ..FieldSpec::PLACEHOLDER
                    },
                    FieldSpec {
                        name: "extra",
                        type_spec: TypeSpec::List(&TypeSpec::String),
                        positional: true,
                        variadic: true,
                        last: true,
                        ..FieldSpec::PLACEHOLDER
                    },
                ],
                ..base
            },
        ),
        (
            "invalid default_missing_value on boolean flag",
            false,
            CommandSpec {
                fields: &[FieldSpec {
                    name: "flag",
                    long: "flag",
                    type_spec: TypeSpec::Bool,
                    default_missing_value: Some("true"),
                    ..FieldSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid delimiter on non-list field",
            false,
            CommandSpec {
                fields: &[FieldSpec {
                    name: "host",
                    long: "host",
                    type_spec: TypeSpec::String,
                    delimiter: Some(','),
                    ..FieldSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid duplicate subcommand alias colliding with sibling name",
            false,
            CommandSpec {
                subcommands: &[
                    SubcommandSpec {
                        name: "serve",
                        aliases: &["run"],
                        hidden_aliases: &[],
                        config_key: "serve",
                        about: "",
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
                        fields: &[],
                        subcommands: &[],
                        subcommand_required: false,
                    },
                    SubcommandSpec {
                        name: "run",
                        aliases: &[],
                        hidden_aliases: &[],
                        config_key: "run",
                        about: "",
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
                        fields: &[],
                        subcommands: &[],
                        subcommand_required: false,
                    },
                ],
                ..base
            },
        ),
        (
            "invalid two default subcommands in same scope",
            false,
            CommandSpec {
                subcommands: &[
                    SubcommandSpec {
                        name: "a",
                        aliases: &[],
                        hidden_aliases: &[],
                        config_key: "a",
                        about: "",
                        before_help: "",
                        after_help: "",
                        hidden: false,
                        deprecated: None,
                        is_default: true,
                        is_external: false,
                        no_cli: false,
                        no_config: false,
                        no_env: false,
                        remaps: &[],
                        fields: &[],
                        subcommands: &[],
                        subcommand_required: false,
                    },
                    SubcommandSpec {
                        name: "b",
                        aliases: &[],
                        hidden_aliases: &[],
                        config_key: "b",
                        about: "",
                        before_help: "",
                        after_help: "",
                        hidden: false,
                        deprecated: None,
                        is_default: true,
                        is_external: false,
                        no_cli: false,
                        no_config: false,
                        no_env: false,
                        remaps: &[],
                        fields: &[],
                        subcommands: &[],
                        subcommand_required: false,
                    },
                ],
                ..base
            },
        ),
        (
            "invalid external subcommand also marked default",
            false,
            CommandSpec {
                subcommands: &[SubcommandSpec {
                    name: "",
                    aliases: &[],
                    hidden_aliases: &[],
                    config_key: "ext",
                    about: "",
                    before_help: "",
                    after_help: "",
                    hidden: false,
                    deprecated: None,
                    is_default: true,
                    is_external: true,
                    no_cli: false,
                    no_config: true,
                    no_env: true,
                    remaps: &[],
                    fields: &[],
                    subcommands: &[],
                    subcommand_required: false,
                }],
                ..base
            },
        ),
        (
            "valid discover stop_at, multi config_names, and EnvBinding::CustomList",
            true,
            CommandSpec {
                discover: Discover {
                    walk_up: true,
                    stop_at: &[".git", "Cargo.toml"],
                    ..Discover::NONE
                },
                config_names: &[".matrixrc", "matrix"],
                fields: &[FieldSpec {
                    name: "token",
                    long: "token",
                    type_spec: TypeSpec::String,
                    env: EnvBinding::CustomList(&["NEW_TOKEN", "OLD_TOKEN"]),
                    ..FieldSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid discover stop_at without walk_up",
            false,
            CommandSpec {
                discover: Discover {
                    local: true,
                    stop_at: &[".git"],
                    ..Discover::NONE
                },
                ..base
            },
        ),
        (
            "invalid discover stop_at containing path separator",
            false,
            CommandSpec {
                discover: Discover {
                    walk_up: true,
                    stop_at: &["a/b"],
                    ..Discover::NONE
                },
                ..base
            },
        ),
        (
            "invalid duplicate discover stop_at marker",
            false,
            CommandSpec {
                discover: Discover {
                    walk_up: true,
                    stop_at: &[".git", ".git"],
                    ..Discover::NONE
                },
                ..base
            },
        ),
        (
            "invalid config_names entry `..`",
            false,
            CommandSpec {
                config_names: &[".."],
                ..base
            },
        ),
        (
            "invalid duplicate config_names stem",
            false,
            CommandSpec {
                config_names: &["app", "app"],
                ..base
            },
        ),
        (
            "invalid empty EnvBinding::CustomList",
            false,
            CommandSpec {
                fields: &[FieldSpec {
                    name: "token",
                    long: "token",
                    type_spec: TypeSpec::String,
                    env: EnvBinding::CustomList(&[]),
                    ..FieldSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid duplicate name inside EnvBinding::CustomList",
            false,
            CommandSpec {
                fields: &[FieldSpec {
                    name: "token",
                    long: "token",
                    type_spec: TypeSpec::String,
                    env: EnvBinding::CustomList(&["DUP_TOK", "DUP_TOK"]),
                    ..FieldSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid EnvBinding::CustomList colliding with another field env",
            false,
            CommandSpec {
                fields: &[
                    FieldSpec {
                        name: "a",
                        long: "a",
                        type_spec: TypeSpec::String,
                        env: EnvBinding::CustomList(&["SHARED_A", "SHARED_B"]),
                        ..FieldSpec::PLACEHOLDER
                    },
                    FieldSpec {
                        name: "b",
                        long: "b",
                        type_spec: TypeSpec::String,
                        env: EnvBinding::Custom("SHARED_B"),
                        ..FieldSpec::PLACEHOLDER
                    },
                ],
                ..base
            },
        ),
        (
            "valid gt/lt/u128/min_len/max_len/unique and dotted sibling relations",
            true,
            CommandSpec {
                fields: &[
                    FieldSpec {
                        name: "big",
                        long: "big",
                        type_spec: TypeSpec::Integer("u128"),
                        constraints: &[
                            Constraint::GtU128(i128::MAX as u128 + 10),
                            Constraint::LtU128(u128::MAX),
                        ],
                        ..FieldSpec::PLACEHOLDER
                    },
                    FieldSpec {
                        name: "tags",
                        long: "tags",
                        type_spec: TypeSpec::List(&TypeSpec::String),
                        constraints: &[
                            Constraint::MinLen(1),
                            Constraint::MaxLen(5),
                            Constraint::Unique,
                        ],
                        ..FieldSpec::PLACEHOLDER
                    },
                    FieldSpec {
                        name: "other",
                        long: "other",
                        type_spec: OTHER_OK_STRUCT,
                        ..FieldSpec::PLACEHOLDER
                    },
                    FieldSpec {
                        name: "plain",
                        long: "plain",
                        type_spec: TypeSpec::Bool,
                        conflicts_with: &["other.host"],
                        ..FieldSpec::PLACEHOLDER
                    },
                ],
                ..base
            },
        ),
        (
            "invalid gt >= lt on integer",
            false,
            CommandSpec {
                fields: &[FieldSpec {
                    name: "n",
                    long: "n",
                    type_spec: TypeSpec::Integer("u16"),
                    constraints: &[Constraint::GtI128(5), Constraint::LtI128(5)],
                    ..FieldSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid min_len > max_len",
            false,
            CommandSpec {
                fields: &[FieldSpec {
                    name: "s",
                    long: "s",
                    type_spec: TypeSpec::String,
                    constraints: &[Constraint::MinLen(4), Constraint::MaxLen(2)],
                    ..FieldSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid unique on non-list String",
            false,
            CommandSpec {
                fields: &[FieldSpec {
                    name: "s",
                    long: "s",
                    type_spec: TypeSpec::String,
                    constraints: &[Constraint::Unique],
                    ..FieldSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid u128 bound above i128::MAX on u64",
            false,
            CommandSpec {
                fields: &[FieldSpec {
                    name: "n",
                    long: "n",
                    type_spec: TypeSpec::Integer("u64"),
                    constraints: &[Constraint::MaxU128(i128::MAX as u128 + 1)],
                    ..FieldSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid self-referencing conflicts_with",
            false,
            CommandSpec {
                fields: &[FieldSpec {
                    name: "a",
                    long: "a",
                    type_spec: TypeSpec::Bool,
                    conflicts_with: &["a"],
                    ..FieldSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid dotted requires pointing to unknown nested field",
            false,
            CommandSpec {
                fields: &[
                    FieldSpec {
                        name: "other",
                        long: "other",
                        type_spec: OTHER_OK_STRUCT,
                        ..FieldSpec::PLACEHOLDER
                    },
                    FieldSpec {
                        name: "a",
                        long: "a",
                        type_spec: TypeSpec::Bool,
                        requires: &["other.missing"],
                        ..FieldSpec::PLACEHOLDER
                    },
                ],
                ..base
            },
        ),
        (
            "invalid subcommand colliding with built-in help subcommand",
            false,
            CommandSpec {
                subcommands: &[SubcommandSpec {
                    name: "help",
                    aliases: &[],
                    hidden_aliases: &[],
                    config_key: "help",
                    about: "",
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
                    fields: &[],
                    subcommands: &[],
                    subcommand_required: false,
                }],
                ..base
            },
        ),
        (
            "valid help subcommand when meta help_subcommand disabled",
            true,
            CommandSpec {
                meta: MetaConfig {
                    help_subcommand: None,
                    ..MetaConfig::DEFAULT
                },
                subcommands: &[SubcommandSpec {
                    name: "help",
                    aliases: &[],
                    hidden_aliases: &[],
                    config_key: "help",
                    about: "",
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
                    fields: &[],
                    subcommands: &[],
                    subcommand_required: false,
                }],
                ..base
            },
        ),
        (
            "invalid help_subcommand with leading dash",
            false,
            CommandSpec {
                meta: MetaConfig {
                    help_subcommand: Some("-help"),
                    ..MetaConfig::DEFAULT
                },
                ..base
            },
        ),
        (
            "invalid empty help_heading",
            false,
            CommandSpec {
                fields: &[FieldSpec {
                    name: "a",
                    long: "a",
                    help_heading: Some(""),
                    type_spec: TypeSpec::String,
                    ..FieldSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid empty value_name",
            false,
            CommandSpec {
                fields: &[FieldSpec {
                    name: "a",
                    long: "a",
                    value_name: Some(""),
                    type_spec: TypeSpec::String,
                    ..FieldSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid value_hint on bool field",
            false,
            CommandSpec {
                fields: &[FieldSpec {
                    name: "a",
                    long: "a",
                    value_hint: clic::__private::schema::ValueHint::Path,
                    type_spec: TypeSpec::Bool,
                    ..FieldSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid duplicate print_schema and print_config_diff meta flags",
            false,
            CommandSpec {
                meta: MetaConfig {
                    print_schema: Some("same"),
                    print_config_diff: Some("same"),
                    ..MetaConfig::DEFAULT
                },
                ..base
            },
        ),
        (
            "valid secret_file on Secret<String> with prompt_confirm",
            true,
            CommandSpec {
                fields: &[FieldSpec {
                    name: "token",
                    long: "token",
                    type_spec: TypeSpec::Secret(&TypeSpec::String),
                    secret: true,
                    secret_file: true,
                    prompt: PromptMode::Always(Some("API Token")),
                    prompt_confirm: true,
                    ..FieldSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid secret_file on non-secret String",
            false,
            CommandSpec {
                fields: &[FieldSpec {
                    name: "token",
                    long: "token",
                    type_spec: TypeSpec::String,
                    secret_file: true,
                    ..FieldSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid secret_file on positional secret",
            false,
            CommandSpec {
                fields: &[FieldSpec {
                    name: "token",
                    long: "",
                    type_spec: TypeSpec::Secret(&TypeSpec::String),
                    positional: true,
                    secret: true,
                    secret_file: true,
                    ..FieldSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid secret_file on Secret<bool>",
            false,
            CommandSpec {
                fields: &[FieldSpec {
                    name: "flag",
                    long: "flag",
                    type_spec: TypeSpec::Secret(&TypeSpec::Bool),
                    secret: true,
                    secret_file: true,
                    ..FieldSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid secret_file flag colliding with sibling flag",
            false,
            CommandSpec {
                fields: &[
                    FieldSpec {
                        name: "token",
                        long: "token",
                        type_spec: TypeSpec::Secret(&TypeSpec::String),
                        secret: true,
                        secret_file: true,
                        ..FieldSpec::PLACEHOLDER
                    },
                    FieldSpec {
                        name: "other",
                        long: "token-file",
                        type_spec: TypeSpec::String,
                        ..FieldSpec::PLACEHOLDER
                    },
                ],
                ..base
            },
        ),
        (
            "invalid secret_file flag colliding with built-in meta flag",
            false,
            CommandSpec {
                meta: MetaConfig {
                    config: Some("token-file"),
                    ..MetaConfig::DEFAULT
                },
                fields: &[FieldSpec {
                    name: "token",
                    long: "token",
                    type_spec: TypeSpec::Secret(&TypeSpec::String),
                    secret: true,
                    secret_file: true,
                    ..FieldSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid secret_file flag colliding with boolean --no-<flag> negation",
            false,
            CommandSpec {
                fields: &[
                    FieldSpec {
                        name: "no_key",
                        long: "no-key",
                        type_spec: TypeSpec::Secret(&TypeSpec::String),
                        secret: true,
                        secret_file: true,
                        ..FieldSpec::PLACEHOLDER
                    },
                    FieldSpec {
                        name: "key_file",
                        long: "key-file",
                        type_spec: TypeSpec::Bool,
                        ..FieldSpec::PLACEHOLDER
                    },
                ],
                ..base
            },
        ),
        (
            "invalid secret_file flag colliding with remap alias",
            false,
            CommandSpec {
                fields: &[
                    FieldSpec {
                        name: "token",
                        long: "token",
                        type_spec: TypeSpec::Secret(&TypeSpec::String),
                        secret: true,
                        secret_file: true,
                        ..FieldSpec::PLACEHOLDER
                    },
                    FieldSpec {
                        name: "other",
                        long: "other",
                        type_spec: TypeSpec::String,
                        ..FieldSpec::PLACEHOLDER
                    },
                ],
                remaps: &[RemapSpec {
                    from: &[RemapSegment::Literal("other")],
                    to: &[RemapSegment::Literal("token-file")],
                    short: None,
                    exclusive: false,
                    hidden: false,
                    deprecated: None,
                }],
                ..base
            },
        ),
        (
            "invalid secret_file env colliding with sibling env var",
            false,
            CommandSpec {
                fields: &[
                    FieldSpec {
                        name: "token",
                        long: "token",
                        type_spec: TypeSpec::Secret(&TypeSpec::String),
                        secret: true,
                        secret_file: true,
                        ..FieldSpec::PLACEHOLDER
                    },
                    FieldSpec {
                        name: "token_file",
                        long: "alt",
                        type_spec: TypeSpec::String,
                        ..FieldSpec::PLACEHOLDER
                    },
                ],
                ..base
            },
        ),
        (
            "invalid secret_file custom env colliding with another custom env var",
            false,
            CommandSpec {
                fields: &[
                    FieldSpec {
                        name: "token",
                        long: "token",
                        type_spec: TypeSpec::Secret(&TypeSpec::String),
                        secret: true,
                        secret_file: true,
                        env: EnvBinding::Custom("API_KEY"),
                        ..FieldSpec::PLACEHOLDER
                    },
                    FieldSpec {
                        name: "other",
                        long: "other",
                        type_spec: TypeSpec::String,
                        env: EnvBinding::Custom("API_KEY_FILE"),
                        ..FieldSpec::PLACEHOLDER
                    },
                ],
                ..base
            },
        ),
        (
            "invalid prompt_confirm combined with PromptMode::Never",
            false,
            CommandSpec {
                fields: &[FieldSpec {
                    name: "pw",
                    long: "pw",
                    type_spec: TypeSpec::String,
                    prompt: PromptMode::Never,
                    prompt_confirm: true,
                    ..FieldSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
        (
            "invalid prompt_confirm on Tuple field",
            false,
            CommandSpec {
                fields: &[FieldSpec {
                    name: "pair",
                    long: "pair",
                    type_spec: TypeSpec::Tuple(&[TypeSpec::String, TypeSpec::String]),
                    prompt_confirm: true,
                    ..FieldSpec::PLACEHOLDER
                }],
                ..base
            },
        ),
    ];

    for (label, expected_valid, spec) in cases {
        let const_ok = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            assert_valid_spec(&spec);
        }))
        .is_ok();
        let runtime_res = validate_command_spec(&spec);
        let runtime_ok = runtime_res.is_ok();
        assert_eq!(
            const_ok, runtime_ok,
            "validator parity mismatch on `{label}`: const_ok={const_ok}, runtime_res={runtime_res:?}"
        );
        assert_eq!(
            const_ok, expected_valid,
            "unexpected validity for `{label}`: expected={expected_valid}, got={const_ok}, runtime_res={runtime_res:?}"
        );
    }
}

#[test]
fn kebab_case_matches_shared_corpus_and_invariants() {
    use clic::__private::kebab::to_kebab_case;

    let corpus = include_str!("kebab_cases.tsv");
    let mut count = 0usize;
    for line in corpus.lines() {
        let Some((input, expected)) = line.split_once('\t') else {
            continue;
        };
        let actual = to_kebab_case(input);
        assert_eq!(actual, expected, "input={input:?}");
        assert_eq!(to_kebab_case(&actual), actual, "not idempotent: {input:?}");
        assert!(!actual.contains('_'), "underscore left in {actual:?}");
        assert!(
            !actual.bytes().any(|b| b.is_ascii_uppercase()),
            "ASCII uppercase left in {actual:?}"
        );
        count += 1;
    }
    assert!(count >= 10);

    #[cfg(feature = "derive")]
    {
        #[derive(clic::Clic)]
        enum ParityEnum {
            HTTPServer,
            ParseJSON2YAML,
            ÉcoleServe,
        }
        let clic::__private::schema::TypeSpec::Enum(variants) =
            <ParityEnum as clic::Value>::TYPE_SPEC
        else {
            panic!("expected enum TypeSpec");
        };
        let names: Vec<&str> = variants.iter().map(|v| v.name).collect();
        assert_eq!(names, ["http-server", "parse-json2-yaml", "École-serve"]);
    }
}

#[test]
fn public_api_hygiene_origin_error_source_warnings_and_write_outcome() {
    use std::path::Path;

    use clic::tree::{Origin, SourceKind};
    use clic::{Format, LogLevel, Verbosity, Warning, WarningKind};

    let file_origin = Origin::file(
        "app.toml",
        PathBuf::from("/etc/app"),
        "a = 1\nb = 2\n".into(),
    );
    assert_eq!(file_origin.kind(), SourceKind::File);
    assert_eq!(file_origin.name(), "app.toml");
    assert_eq!(file_origin.folder(), Some(Path::new("/etc/app")));
    assert_eq!(file_origin.text(), Some("a = 1\nb = 2\n"));
    assert_eq!(file_origin.line(6).as_deref(), Some("2 | b = 2"));

    #[cfg(feature = "toml")]
    {
        use std::error::Error as _;

        use clic::ErrorKind;
        use clic::format::FormatRegistry;

        let missing = PathBuf::from("/nonexistent-clic-test-dir/missing.toml");
        let err = FormatRegistry::defaults().parse_file(&missing).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Io);
        let io_err = err
            .source()
            .expect("missing file error should expose io::Error source")
            .downcast_ref::<std::io::Error>()
            .expect("source should downcast to std::io::Error");
        assert_eq!(io_err.kind(), std::io::ErrorKind::NotFound);
        assert_eq!(err, clic::Error::from_issue(err.issues()[0].clone()));
    }

    let w_plain = Warning::new("heads up");
    assert_eq!(w_plain.kind(), WarningKind::Other);
    assert_eq!(w_plain.kind().as_str(), "other");
    assert_eq!(w_plain.to_string(), "warning: heads up");

    let w_dep = Warning::typed(WarningKind::Deprecated, "use `listen` instead")
        .with_origin("app.toml:4")
        .with_path(vec!["server".into(), "bind".into()])
        .with_line("4 | bind = \":80\"");
    assert_eq!(w_dep.kind(), WarningKind::Deprecated);
    assert_eq!(w_dep.kind().as_str(), "deprecated");
    assert_eq!(w_dep.origin(), Some("app.toml:4"));
    assert_eq!(w_dep.path(), ["server", "bind"]);
    assert_eq!(w_dep.line(), Some("4 | bind = \":80\""));
    assert_eq!(
        w_dep.to_string(),
        "warning: app.toml:4: `server.bind`: use `listen` instead\n4 | bind = \":80\""
    );

    let verb = Verbosity::new(LogLevel::Debug);
    assert_eq!(verb.level(), LogLevel::Debug);
    let fmt_label = match Format::Json {
        Format::Text => "text",
        Format::Json => "json",
        _ => "other",
    };
    assert_eq!(fmt_label, "json");

    #[cfg(feature = "derive")]
    {
        use clic::tree::{Entry, Node, Scalar};
        use clic::value::{ReadCtx, Value};
        use clic::{Clic, Outcome, write_outcome};

        #[derive(Debug, Clone, PartialEq)]
        struct Label(String);

        impl Value for Label {
            const TYPE_NAME: &'static str = "label";

            fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
                String::read(entry, ctx).map(Self)
            }

            fn to_node(&self) -> Option<Node> {
                Some(Node::Scalar(Scalar::String(self.0.clone())))
            }
        }

        #[derive(Debug, PartialEq, Clic)]
        #[clic(name = "hygiene", version = "0.1.0")]
        struct HygieneCli {
            #[clic(default = Label("prod".into()))]
            env_label: Label,
        }

        let mut out_buf = Vec::new();
        let mut err_buf = Vec::new();
        let code = write_outcome(
            HygieneCli::parse_from(["--help"], Vec::<(&str, &str)>::new()),
            &mut out_buf,
            &mut err_buf,
        )
        .unwrap_err();
        assert_eq!(code, clic::exit::OK);
        assert!(err_buf.is_empty());
        let help = String::from_utf8(out_buf).unwrap();
        assert!(help.contains("--env-label <label>"), "{help}");
        assert!(help.contains("[default: prod"), "{help}");

        let Outcome::Exit {
            stdout: tpl, code, ..
        } = HygieneCli::parse_from(["--print-default-config"], Vec::<(&str, &str)>::new()).unwrap()
        else {
            panic!("expected Exit");
        };
        assert_eq!(code, clic::exit::OK);
        assert!(tpl.contains("env_label = \"prod\""), "{tpl}");

        let mut out_buf = Vec::new();
        let mut err_buf = Vec::new();
        let parsed = write_outcome(
            HygieneCli::parse_from(Vec::<&str>::new(), [("HYGIENE_ENV_LABL", "staging")]),
            &mut out_buf,
            &mut err_buf,
        )
        .expect("expected Run");
        assert!(out_buf.is_empty());
        assert_eq!(parsed.value.env_label, Label("prod".into()));
        assert_eq!(parsed.warnings.len(), 1);
        assert_eq!(parsed.warnings[0].kind(), WarningKind::UnknownEnv);
        let stderr_str = String::from_utf8(err_buf).unwrap();
        assert!(
            stderr_str.contains("warning: env HYGIENE_ENV_LABL:"),
            "{stderr_str}"
        );

        let mut out_buf = Vec::new();
        let mut err_buf = Vec::new();
        let err_code = write_outcome(
            HygieneCli::parse_from(["--env-labl", "dev"], Vec::<(&str, &str)>::new()),
            &mut out_buf,
            &mut err_buf,
        )
        .unwrap_err();
        assert_eq!(err_code, clic::exit::USAGE);
        assert!(out_buf.is_empty());
        let stderr_str = String::from_utf8(err_buf).unwrap();
        assert!(stderr_str.contains("error: `--env-labl`:"), "{stderr_str}");
        assert!(stderr_str.contains("Usage: hygiene"), "{stderr_str}");
    }
}

#[cfg(feature = "serde")]
#[test]
fn secret_serde_redacts_deserialization_and_syntax_errors() {
    use clic::tree::{Entry, Node, Origin};
    use clic::value::{ReadCtx, Value};
    use clic::{ErrorKind, Secret, Serde};
    use serde::Deserialize;
    use serde::de::{self, Deserializer, Visitor};

    #[derive(Debug)]
    struct CustomSerdeToken;

    impl<'de> Deserialize<'de> for CustomSerdeToken {
        fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            struct V;
            impl Visitor<'_> for V {
                type Value = CustomSerdeToken;
                fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                    f.write_str("a valid mode")
                }
                fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                    if v == "ok" {
                        Ok(CustomSerdeToken)
                    } else {
                        Err(E::custom(format!("unknown mode `{v}`")))
                    }
                }
            }
            deserializer.deserialize_str(V)
        }
    }

    let origin = Origin::env("APP_SECRET", PathBuf::from("/work"));

    let canary_int = "SECRET_CANARY_INT_999";
    let mut ctx = ReadCtx::new();
    let e = Entry::new(Node::typed(canary_int), origin.clone(), None);
    assert!(Secret::<Serde<u16>>::read(&e, &mut ctx).is_none());
    let err = ctx.finish().unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Deserialize);
    assert!(!err.to_string().contains(canary_int), "{err}");

    for (canary, check_fn) in [
        (
            "SECRET_CANARY_BOOL",
            (|e: &Entry, c: &mut ReadCtx| {
                let _ = Secret::<Serde<bool>>::read(e, c);
            }) as fn(&Entry, &mut ReadCtx),
        ),
        ("SECRET_CANARY_F32", |e, c| {
            let _ = Secret::<Serde<f32>>::read(e, c);
        }),
        ("SECRET_CANARY_F64", |e, c| {
            let _ = Secret::<Serde<f64>>::read(e, c);
        }),
        ("SECRET_CANARY_CHAR", |e, c| {
            let _ = Secret::<Serde<char>>::read(e, c);
        }),
        ("SECRET_CANARY_CUSTOM", |e, c| {
            let _ = Secret::<Serde<CustomSerdeToken>>::read(e, c);
        }),
    ] {
        let mut ctx = ReadCtx::new();
        let entry = Entry::new(Node::typed(canary), origin.clone(), None);
        check_fn(&entry, &mut ctx);
        let err = ctx.finish().unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Deserialize, "{canary}: {err}");
        assert!(
            !err.to_string().contains(canary),
            "secret leaked for {canary}: {err}"
        );
    }

    let syntax_canary = "SECRET_CANARY_SYNTAX";
    let mut ctx = ReadCtx::new();
    let bad_inline = Entry::new(
        Node::Typed {
            value: format!("{{ {syntax_canary} = ]"),
            parse_error: Some(format!("unexpected token near `{syntax_canary}`")),
        },
        origin.clone(),
        None,
    );
    assert!(Secret::<Serde<BTreeMap<String, u16>>>::read(&bad_inline, &mut ctx).is_none());
    let syn_err = ctx.finish().unwrap_err();
    assert_eq!(syn_err.kind(), ErrorKind::Syntax);
    assert!(!syn_err.to_string().contains(syntax_canary), "{syn_err}");

    let mut ctx = ReadCtx::new();
    let plain = Entry::new(Node::typed("bogus-mode"), origin, None);
    assert!(Serde::<CustomSerdeToken>::read(&plain, &mut ctx).is_none());
    let plain_err = ctx.finish().unwrap_err();
    assert!(plain_err.to_string().contains("bogus-mode"), "{plain_err}");
}

#[test]
fn std_collections_arc_cow_and_map_keys() {
    use std::borrow::Cow;
    use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
    use std::fmt;
    use std::net::{IpAddr, Ipv6Addr};
    use std::num::NonZeroU16;
    use std::str::FromStr;
    use std::sync::Arc;

    use clic::__private::schema::Constraint;
    use clic::CheckConstraints;
    use clic::tree::{Entry, Node, Origin, Scalar, Table};
    use clic::value::{MapKey, ReadCtx, Value};
    use clic::{ErrorKind, Secret};

    #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
    struct TagKey(String);

    impl FromStr for TagKey {
        type Err = &'static str;
        fn from_str(s: &str) -> Result<Self, Self::Err> {
            if s.starts_with("k-") && s.len() > 2 {
                Ok(Self(s.to_ascii_lowercase()))
            } else {
                Err("expected `k-<name>`")
            }
        }
    }

    impl fmt::Display for TagKey {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str(&self.0)
        }
    }

    clic::impl_map_key_from_str!(TagKey, "tag-key");

    let origin = Origin::file("app.toml", PathBuf::from("/work"), String::new());
    let mk = |n: Node| Entry::new(n, origin.clone(), None);

    // 1. `BTreeSet<u16>` and `HashSet<String>` deduplicate, check `non_empty`, and collect errors.
    let list_entry = mk(Node::List(vec![
        mk(Node::Scalar(Scalar::Int(443))),
        mk(Node::Scalar(Scalar::Int(80))),
        mk(Node::Scalar(Scalar::Int(443))),
    ]));
    let mut ctx = ReadCtx::new();
    let bset = BTreeSet::<u16>::read(&list_entry, &mut ctx).unwrap();
    assert!(ctx.finish().is_ok());
    assert_eq!(bset, BTreeSet::from([80u16, 443u16]));
    assert!(bset.check_constraints(&list_entry, &[Constraint::NonEmpty], &mut ReadCtx::new()));
    assert!(bset.to_node().is_some());

    let str_list = mk(Node::List(vec![
        mk(Node::Scalar(Scalar::String("a".into()))),
        mk(Node::Scalar(Scalar::String("b".into()))),
        mk(Node::Scalar(Scalar::String("a".into()))),
    ]));
    let mut ctx = ReadCtx::new();
    let hset = HashSet::<String>::read(&str_list, &mut ctx).unwrap();
    assert!(ctx.finish().is_ok());
    assert_eq!(hset, HashSet::from(["a".to_owned(), "b".to_owned()]));
    let mut empty_ctx = ReadCtx::new();
    assert!(!HashSet::<String>::new().check_constraints(
        &str_list,
        &[Constraint::NonEmpty],
        &mut empty_ctx
    ));
    assert!(empty_ctx.finish().is_err());

    // 2. Fixed-size array `[u16; 3]` checks exact length, element types, `non_empty`, and `to_node`.
    let mut ctx = ReadCtx::new();
    let arr = <[u16; 3]>::read(&list_entry, &mut ctx).unwrap();
    assert!(ctx.finish().is_ok());
    assert_eq!(arr, [443, 80, 443]);
    assert!(arr.to_node().is_some());

    let mut bad_len_ctx = ReadCtx::new();
    assert!(<[u16; 2]>::read(&list_entry, &mut bad_len_ctx).is_none());
    let len_err = bad_len_ctx.finish().unwrap_err();
    assert_eq!(len_err.kind(), ErrorKind::Deserialize);
    assert!(len_err.to_string().contains("length 2"), "{len_err}");

    const { assert!(<Arc<Option<u16>> as Value>::HAS_IMPLICIT_DEFAULT) };
    assert_eq!(
        <Arc<Option<u16>> as Value>::implicit_default(),
        Some(Arc::new(None))
    );
    let mut ctx = ReadCtx::new();
    let arc_num = Arc::<u16>::read(&mk(Node::Scalar(Scalar::Int(8080))), &mut ctx).unwrap();
    assert_eq!(*arc_num, 8080);
    assert_eq!(arc_num.to_node(), Some(Node::Scalar(Scalar::Uint(8080))));
    let mut bound_ctx = ReadCtx::new();
    assert!(!arc_num.check_constraints(
        &mk(Node::Scalar(Scalar::Int(8080))),
        &[Constraint::MaxI128(1024)],
        &mut bound_ctx
    ));
    assert!(bound_ctx.finish().is_err());

    // 4. `Cow<'static, str>` reads, round-trips `to_node`, enforces `non_empty`, and works as `MapKey`.
    let mut ctx = ReadCtx::new();
    let cow = Cow::<'static, str>::read(&mk(Node::Scalar(Scalar::String("hi".into()))), &mut ctx)
        .unwrap();
    assert_eq!(cow, Cow::Borrowed("hi"));
    assert_eq!(
        cow.to_node(),
        Some(Node::Scalar(Scalar::String("hi".into())))
    );
    assert_eq!(Cow::<'static, str>::parse_key("k").unwrap(), "k");
    assert_eq!(cow.format_key(), "hi");

    let mut tbl = Table::new();
    tbl.insert("80".into(), mk(Node::Scalar(Scalar::String("http".into()))));
    tbl.insert(
        "443".into(),
        mk(Node::Scalar(Scalar::String("https".into()))),
    );
    let mut ctx = ReadCtx::new();
    let port_map = BTreeMap::<u16, String>::read(&mk(Node::Table(tbl)), &mut ctx).unwrap();
    assert!(ctx.finish().is_ok());
    assert_eq!(port_map[&80], "http");
    assert_eq!(port_map[&443], "https");
    assert!(port_map.to_node().is_some());

    let mut ip_tbl = Table::new();
    ip_tbl.insert("127.0.0.1".into(), mk(Node::Scalar(Scalar::Int(1))));
    ip_tbl.insert("::1".into(), mk(Node::Scalar(Scalar::Int(2))));
    let mut ctx = ReadCtx::new();
    let ip_map = HashMap::<IpAddr, u16>::read(&mk(Node::Table(ip_tbl)), &mut ctx).unwrap();
    assert!(ctx.finish().is_ok());
    assert_eq!(ip_map[&"127.0.0.1".parse::<IpAddr>().unwrap()], 1);
    assert_eq!(ip_map[&"::1".parse::<IpAddr>().unwrap()], 2);

    assert_eq!(
        NonZeroU16::parse_key("80").unwrap(),
        NonZeroU16::new(80).unwrap()
    );
    assert!(NonZeroU16::parse_key("0").is_err());
    assert_eq!(char::parse_key("x").unwrap(), 'x');
    assert!(char::parse_key("xy").is_err());

    let mut dup_u16 = Table::new();
    dup_u16.insert("08".into(), mk(Node::Scalar(Scalar::String("a".into()))));
    dup_u16.insert("8".into(), mk(Node::Scalar(Scalar::String("b".into()))));
    let mut ctx = ReadCtx::new();
    assert!(BTreeMap::<u16, String>::read(&mk(Node::Table(dup_u16)), &mut ctx).is_none());
    let dup_err = ctx.finish().unwrap_err();
    assert_eq!(dup_err.kind(), ErrorKind::Deserialize);
    assert!(
        dup_err.to_string().contains("duplicate map key"),
        "{dup_err}"
    );

    let mut dup_v6 = Table::new();
    dup_v6.insert("::1".into(), mk(Node::Scalar(Scalar::Int(1))));
    dup_v6.insert("0:0:0:0:0:0:0:1".into(), mk(Node::Scalar(Scalar::Int(2))));
    let mut ctx = ReadCtx::new();
    assert!(HashMap::<Ipv6Addr, u16>::read(&mk(Node::Table(dup_v6)), &mut ctx).is_none());
    assert_eq!(ctx.finish().unwrap_err().kind(), ErrorKind::Deserialize);

    let mut dup_tag = Table::new();
    dup_tag.insert("k-A".into(), mk(Node::Scalar(Scalar::Int(1))));
    dup_tag.insert("k-a".into(), mk(Node::Scalar(Scalar::Int(2))));
    let mut ctx = ReadCtx::new();
    assert!(BTreeMap::<TagKey, u16>::read(&mk(Node::Table(dup_tag)), &mut ctx).is_none());
    assert_eq!(ctx.finish().unwrap_err().kind(), ErrorKind::Deserialize);

    let mut bad_tbl = Table::new();
    bad_tbl.insert(
        "not-a-port".into(),
        mk(Node::Scalar(Scalar::String("bad-num".into()))),
    );
    let mut ctx = ReadCtx::new();
    assert!(BTreeMap::<u16, u16>::read(&mk(Node::Table(bad_tbl)), &mut ctx).is_none());
    let multi_err = ctx.finish().unwrap_err();
    assert_eq!(multi_err.issues().len(), 2, "{multi_err}");

    let mut sec_tbl = Table::new();
    sec_tbl.insert(
        "SECRET_KEY_CANARY".into(),
        mk(Node::Scalar(Scalar::String("val".into()))),
    );
    let mut sec_ctx = ReadCtx::new();
    assert!(
        Secret::<BTreeMap<u16, String>>::read(&mk(Node::Table(sec_tbl)), &mut sec_ctx).is_none()
    );
    let sec_err = sec_ctx.finish().unwrap_err();
    assert!(
        !sec_err.to_string().contains("SECRET_KEY_CANARY"),
        "{sec_err}"
    );
}

#[test]
fn error_issue_warning_json_and_ansi_diagnostics() {
    use clic::{Error, ErrorKind, Issue, Warning, WarningKind};

    assert_eq!(ErrorKind::Validation.as_str(), "validation");
    assert_eq!(ErrorKind::Usage.as_str(), "usage");

    let issue = Issue::new(ErrorKind::Validation, "bad \"quoted\"\nval\t\x01")
        .with_origin("app.toml:4")
        .with_path(vec!["server".into(), "port".into()])
        .with_line("4 | port = 0");
    let err = Error::from_issue(issue.clone());
    let warn = Warning::typed(WarningKind::Deprecated, "use `listen`")
        .with_origin("app.toml:2")
        .with_path(vec!["bind".into()])
        .with_line("2 | bind = \":80\"");

    let err_json = err.to_json();
    let issue_json = issue.to_json();
    let warn_json = warn.to_json();

    assert!(err_json.contains("\"kind\":\"validation\""), "{err_json}");
    assert!(err_json.contains("\"exit_code\":1"), "{err_json}");
    assert!(
        err_json.contains("\\\"quoted\\\"\\nval\\t\\u0001"),
        "{err_json}"
    );
    assert!(
        issue_json.contains("\"origin\":\"app.toml:4\""),
        "{issue_json}"
    );
    assert!(warn_json.contains("\"kind\":\"deprecated\""), "{warn_json}");
    assert!(warn_json.contains("\"formatted\":"), "{warn_json}");

    #[cfg(feature = "json")]
    {
        use clic::format::ConfigFormat;
        use clic::format::json::JsonFormat;
        use clic::tree::Origin;

        for (label, raw) in [
            ("err", &err_json),
            ("issue", &issue_json),
            ("warn", &warn_json),
        ] {
            let o = Origin::file(label, PathBuf::new(), raw.clone());
            let parsed = JsonFormat
                .parse(&o, raw)
                .unwrap_or_else(|e| panic!("invalid JSON for {label}: {e}\n{raw}"));
            assert!(parsed.contains_key("kind"), "{label}: {raw}");
        }
    }

    #[cfg(feature = "serde")]
    {
        fn assert_serialize<T: serde::Serialize>(_: &T) {}
        assert_serialize(&err);
        assert_serialize(&issue);
        assert_serialize(&warn);
        assert_serialize(&ErrorKind::Validation);
        assert_serialize(&WarningKind::Deprecated);
    }

    let c_err = err.display_colored();
    let c_warn = warn.display_colored();
    assert!(c_err.contains("\x1b[1;31merror:\x1b[0m"), "{c_err}");
    assert!(c_err.contains("\x1b[36mapp.toml:4\x1b[0m"), "{c_err}");
    assert!(c_warn.contains("\x1b[1;33mwarning:\x1b[0m"), "{c_warn}");
    assert!(
        c_warn.contains("\x1b[2m2 | bind = \":80\"\x1b[0m"),
        "{c_warn}"
    );
}

#[test]
fn const_and_runtime_validators_agree_on_grammar_extensions() {
    use clic::__private::schema::{
        CommandSpec, Discover, EnvPrefix, FieldSpec, MetaConfig, OverrideSyntax, RemapSegment,
        RemapSpec, SubcommandSpec, TypeSpec, assert_valid_spec, validate_command_spec,
    };

    fn dummy_trigger(_: &std::ffi::OsStr) -> bool {
        true
    }

    let assert_parity = |label: &str, spec: &CommandSpec, expect_ok: bool| {
        let rt = validate_command_spec(spec);
        let ct = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            assert_valid_spec(spec);
        }));
        assert_eq!(
            rt.is_ok(),
            expect_ok,
            "{label}: runtime validation mismatch: {rt:?}"
        );
        assert_eq!(
            ct.is_ok(),
            expect_ok,
            "{label}: const validation disagreed with runtime ({rt:?})"
        );
    };

    let base = CommandSpec {
        name: "parity",
        version: None,
        about: "",
        before_help: "",
        after_help: "",
        env_prefix: EnvPrefix::Disabled,
        strict_env: false,
        discover: Discover::NONE,
        config_names: &[],
        interactive: false,
        overrides: OverrideSyntax::Flag,
        meta: MetaConfig::DEFAULT,
        redacted: "<redacted>",
        no_cli: false,
        no_config: true,
        no_env: true,
        remaps: &[],
        fields: &[],
        subcommands: &[],
        subcommand_required: false,
    };

    // 1. Field alias colliding with sibling long flag.
    const ALIAS_COLLIDE: &[FieldSpec] = &[
        FieldSpec {
            name: "a",
            long: "alpha",
            aliases: &["beta"],
            type_spec: TypeSpec::Bool,
            ..FieldSpec::PLACEHOLDER
        },
        FieldSpec {
            name: "b",
            long: "beta",
            type_spec: TypeSpec::Bool,
            ..FieldSpec::PLACEHOLDER
        },
    ];
    assert_parity(
        "alias collides with sibling long",
        &CommandSpec {
            fields: ALIAS_COLLIDE,
            ..base
        },
        false,
    );

    // 2. `negate_short` colliding with sibling `short_alias`.
    const NEG_SHORT_COLLIDE: &[FieldSpec] = &[
        FieldSpec {
            name: "a",
            long: "alpha",
            short: Some('a'),
            negate_short: Some('A'),
            type_spec: TypeSpec::Bool,
            ..FieldSpec::PLACEHOLDER
        },
        FieldSpec {
            name: "b",
            long: "beta",
            short_aliases: &['A'],
            type_spec: TypeSpec::Bool,
            ..FieldSpec::PLACEHOLDER
        },
    ];
    assert_parity(
        "negate_short collides with short_alias",
        &CommandSpec {
            fields: NEG_SHORT_COLLIDE,
            ..base
        },
        false,
    );

    // 3. `local` root option allows subcommand reuse; non-`local` forbids it.
    const SUB_FIELDS: &[FieldSpec] = &[FieldSpec {
        name: "dir",
        long: "dir",
        short: Some('C'),
        type_spec: TypeSpec::String,
        ..FieldSpec::PLACEHOLDER
    }];
    const SUBS: &[SubcommandSpec] = &[SubcommandSpec {
        name: "sub",
        aliases: &[],
        hidden_aliases: &[],
        config_key: "sub",
        about: "",
        before_help: "",
        after_help: "",
        hidden: false,
        deprecated: None,
        is_default: false,
        is_external: false,
        no_cli: false,
        no_config: true,
        no_env: true,
        remaps: &[],
        fields: SUB_FIELDS,
        subcommands: &[],
        subcommand_required: false,
    }];
    const ROOT_LOCAL: &[FieldSpec] = &[FieldSpec {
        name: "dir",
        long: "dir",
        short: Some('C'),
        local: true,
        type_spec: TypeSpec::String,
        ..FieldSpec::PLACEHOLDER
    }];
    const ROOT_GLOBAL: &[FieldSpec] = &[FieldSpec {
        name: "dir",
        long: "dir",
        short: Some('C'),
        local: false,
        type_spec: TypeSpec::String,
        ..FieldSpec::PLACEHOLDER
    }];
    assert_parity(
        "local root flag allows subcommand reuse",
        &CommandSpec {
            fields: ROOT_LOCAL,
            subcommands: SUBS,
            ..base
        },
        true,
    );
    assert_parity(
        "non-local root flag forbids subcommand shadowing",
        &CommandSpec {
            fields: ROOT_GLOBAL,
            subcommands: SUBS,
            ..base
        },
        false,
    );

    // 4. Child remap colliding with non-local ancestor is rejected, while ancestor `local` is allowed.
    const NESTED_TARGET: &[FieldSpec] = &[FieldSpec {
        name: "inner",
        long: "inner",
        type_spec: TypeSpec::String,
        ..FieldSpec::PLACEHOLDER
    }];
    const SUB_REMAP_FIELDS: &[FieldSpec] = &[FieldSpec {
        name: "cfg",
        long: "cfg",
        type_spec: TypeSpec::Struct(NESTED_TARGET),
        ..FieldSpec::PLACEHOLDER
    }];
    const SUB_REMAPS: &[RemapSpec] = &[RemapSpec {
        from: &[RemapSegment::Literal("cfg"), RemapSegment::Literal("inner")],
        to: &[RemapSegment::Literal("dir")],
        short: Some('C'),
        exclusive: false,
        hidden: false,
        deprecated: None,
    }];
    const SUBS_WITH_REMAP: &[SubcommandSpec] = &[SubcommandSpec {
        name: "sub",
        aliases: &[],
        hidden_aliases: &[],
        config_key: "sub",
        about: "",
        before_help: "",
        after_help: "",
        hidden: false,
        deprecated: None,
        is_default: false,
        is_external: false,
        no_cli: false,
        no_config: true,
        no_env: true,
        remaps: SUB_REMAPS,
        fields: SUB_REMAP_FIELDS,
        subcommands: &[],
        subcommand_required: false,
    }];
    assert_parity(
        "subcommand remap allowed when ancestor field is local",
        &CommandSpec {
            fields: ROOT_LOCAL,
            subcommands: SUBS_WITH_REMAP,
            ..base
        },
        true,
    );
    assert_parity(
        "subcommand remap rejected when ancestor field is global",
        &CommandSpec {
            fields: ROOT_GLOBAL,
            subcommands: SUBS_WITH_REMAP,
            ..base
        },
        false,
    );

    // 5. Invalid `num_args` (wrong arity on Map, or 0) rejected; valid `num_args = 2` on Map accepted.
    const MAP_STR: TypeSpec = TypeSpec::Map(&TypeSpec::String);
    const BAD_NUM_ARGS: &[FieldSpec] = &[FieldSpec {
        name: "vars",
        long: "vars",
        num_args: 3,
        type_spec: MAP_STR,
        ..FieldSpec::PLACEHOLDER
    }];
    const OK_NUM_ARGS: &[FieldSpec] = &[FieldSpec {
        name: "vars",
        long: "vars",
        num_args: 2,
        type_spec: MAP_STR,
        ..FieldSpec::PLACEHOLDER
    }];
    assert_parity(
        "num_args = 3 on Map rejected",
        &CommandSpec {
            fields: BAD_NUM_ARGS,
            ..base
        },
        false,
    );
    assert_parity(
        "num_args = 2 on Map accepted",
        &CommandSpec {
            fields: OK_NUM_ARGS,
            ..base
        },
        true,
    );

    // 6. Triggered `trailing` positional allowed after a normal variadic positional;
    //    untriggered `trailing` after variadic rejected.
    const LIST_STR: TypeSpec = TypeSpec::List(&TypeSpec::String);
    const VARIADIC_THEN_TRIGGERED: &[FieldSpec] = &[
        FieldSpec {
            name: "paths",
            long: "",
            positional: true,
            variadic: true,
            type_spec: LIST_STR,
            ..FieldSpec::PLACEHOLDER
        },
        FieldSpec {
            name: "expr",
            long: "",
            positional: true,
            trailing: true,
            trigger: Some(dummy_trigger),
            custom_args: true,
            type_spec: LIST_STR,
            ..FieldSpec::PLACEHOLDER
        },
    ];
    const VARIADIC_THEN_UNTRIGGERED: &[FieldSpec] = &[
        FieldSpec {
            name: "paths",
            long: "",
            positional: true,
            variadic: true,
            type_spec: LIST_STR,
            ..FieldSpec::PLACEHOLDER
        },
        FieldSpec {
            name: "expr",
            long: "",
            positional: true,
            trailing: true,
            custom_args: true,
            type_spec: LIST_STR,
            ..FieldSpec::PLACEHOLDER
        },
    ];
    assert_parity(
        "triggered trailing after variadic accepted",
        &CommandSpec {
            fields: VARIADIC_THEN_TRIGGERED,
            ..base
        },
        true,
    );
    assert_parity(
        "untriggered trailing after variadic rejected",
        &CommandSpec {
            fields: VARIADIC_THEN_UNTRIGGERED,
            ..base
        },
        false,
    );
}
