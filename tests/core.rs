//! Core property and edge-case tests for `clic` 1.0: errors, warnings,
//! suggestions, exit codes, explicit ordering, and origin-tracked tree merging.

use std::collections::BTreeMap;
use std::path::PathBuf;

use clic::schema::{
    CommandSpec, Discover, EnvBinding, EnvPrefix, FieldSpec, MetaConfig, PromptMode, SourceRule,
    SubcommandSpec, TypeSpec, validate_command_spec,
};
use clic::tree::{
    Entry, Node, Origin, Scalar, Table, format_path, lay, parse_key_path, set_at, unset_at,
    validate_no_table_in_list,
};
use clic::{Error, ErrorKind, Issue, Warning, exit, ordered, suggest};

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
        web["listen"].from.provenance(web["listen"].at),
        "from base.toml:3"
    );

    // Unset removes an existing key and fails on missing or non-table intermediates.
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

    // Lists holding tables (direct or nested) are rejected with full key paths.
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

    // Path formatting & parsing round-trip bare and quoted keys.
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
    };
    const CONFIG_ONLY_INTERACTIVE: FieldSpec = FieldSpec {
        source: SourceRule::ConfigOnly,
        ..INTERACTIVE_FIELD
    };
    const SUB_SHADOW: SubcommandSpec = SubcommandSpec {
        name: "run",
        config_key: "run",
        about: "Run a task.",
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
        }],
        subcommands: &[],
        subcommand_required: false,
    };

    let base = CommandSpec {
        name: "sandbox",
        version: Some("1.0.0"),
        about: "Test tool",
        env_prefix: EnvPrefix::Auto,
        strict_env: false,
        discover: Discover::NONE,
        config_name: None,
        interactive: false,
        meta: MetaConfig::DEFAULT,
        fields: &[INTERACTIVE_FIELD],
        subcommands: &[],
        subcommand_required: false,
    };

    // Plain default meta-flags collide with user's `interactive` field.
    let err = validate_command_spec(&base).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Usage);
    assert!(err.to_string().contains("meta_prefix"), "{err}");

    // Resolution 1: namespace clic's meta-flags (`meta_prefix = Some("clic")`).
    let prefixed = CommandSpec {
        meta: MetaConfig {
            prefix: Some("clic"),
            ..MetaConfig::DEFAULT
        },
        ..base
    };
    assert!(validate_command_spec(&prefixed).is_ok());
    assert_eq!(prefixed.meta.meta_flag("interactive"), "clic-interactive");

    // Resolution 2: config-only field never collides on CLI.
    let cfg_only = CommandSpec {
        fields: &[CONFIG_ONLY_INTERACTIVE],
        ..base
    };
    assert!(validate_command_spec(&cfg_only).is_ok());

    // Resolution 3: disable built-in interactive flag.
    let no_builtin = CommandSpec {
        meta: MetaConfig {
            interactive: false,
            ..MetaConfig::DEFAULT
        },
        ..base
    };
    assert!(validate_command_spec(&no_builtin).is_ok());

    // Subcommand shadowing a global flag is rejected.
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
