//! Tests for multi-format config file parsing (TOML, JSON, optional YAML, and
//! custom pluggable formats), cross-format merging, inline structured values,
//! and config file auto-discovery.

use std::path::PathBuf;
use std::rc::Rc;
use std::{env, fs, process};

use clic::tree::{Entry, Node, Origin, Scalar, Table};
use clic::value::ReadCtx;
use clic::{ConfigFormat, Error, ErrorKind, FormatRegistry, Value};

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let dir = env::temp_dir().join(format!("clic-fmt-{name}-{}", process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn write(&self, rel: &str, text: &str) -> PathBuf {
        let path = self.0.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&path, text).unwrap();
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(all(feature = "toml", feature = "json"))]
#[test]
fn cross_format_toml_and_json_merge_preserve_paths_and_null_unsets() {
    use clic::tree::lay;
    let dir = TempDir::new("merge");
    let base = dir.write(
        "base.toml",
        "port = 8080\nratio = 0.5\nlog = \"base.log\"\nallow = [\"a\", \"b\"]\n\n\
         [forwards.web]\nlisten = \"0.0.0.0:80\"\nto = \"127.0.0.1:8080\"\n\n\
         [forwards.old]\nlisten = \"0.0.0.0:81\"\nto = \"127.0.0.1:8081\"\n",
    );
    let over = dir.write(
        "sub/override.json",
        "{\n  \"port\": 9090,\n  \"log\": \"sub.log\",\n  \"allow\": [\"only\"],\n  \
         \"emoji\": \"\\uD83D\\uDE00\\n\\t\",\n  \"forwards\": {\n    \
         \"web\": { \"to\": \"127.0.0.1:9090\" },\n    \"old\": null\n  }\n}\n",
    );

    let registry = FormatRegistry::defaults();
    let mut tree = registry.parse_file(&base).unwrap();
    let over_tree = registry.parse_file(&over).unwrap();
    lay(&mut tree, over_tree);

    let mut ctx = ReadCtx::new();
    assert_eq!(u16::read(&tree["port"], &mut ctx), Some(9090));
    assert_eq!(f64::read(&tree["ratio"], &mut ctx), Some(0.5));
    assert_eq!(
        clic::Path::read(&tree["log"], &mut ctx),
        Some(clic::Path::from(dir.0.join("sub/sub.log")))
    );
    assert_eq!(
        Vec::<String>::read(&tree["allow"], &mut ctx),
        Some(vec!["only".into()])
    );
    assert_eq!(
        String::read(&tree["emoji"], &mut ctx),
        Some("😀\n\t".into())
    );
    let Node::Table(forwards) = &tree["forwards"].node else {
        panic!("expected forwards table");
    };
    assert!(!forwards.contains_key("old"), "JSON null must unset key");
    let Node::Table(web) = &forwards["web"].node else {
        panic!("expected web table");
    };
    assert_eq!(
        String::read(&web["listen"], &mut ctx),
        Some("0.0.0.0:80".into())
    );
    assert_eq!(
        String::read(&web["to"], &mut ctx),
        Some("127.0.0.1:9090".into())
    );
    assert!(ctx.finish().is_ok());
}

#[cfg(feature = "json")]
#[test]
fn json_parser_reports_lines_rejects_malformed_inputs_and_table_lists() {
    let dir = TempDir::new("json-err");
    let registry = FormatRegistry::defaults();

    // Exact line reporting on syntax errors.
    let bad = dir.write("bad.json", "{\n  \"a\": 1,\n  \"b\": 01\n}\n");
    let err = registry.parse_file(&bad).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Syntax);
    assert!(err.to_string().contains("3 |   \"b\": 01"), "{err}");

    // Reject non-object top level, trailing garbage, control chars, bad surrogates, and lists of tables.
    for (name, content, kind) in [
        ("array.json", "[1, 2, 3]", ErrorKind::Syntax),
        ("trailing.json", "{} true", ErrorKind::Syntax),
        ("control.json", "{\"a\": \"hi\n\"}", ErrorKind::Syntax),
        ("surrogate.json", "{\"a\": \"\\uD800\"}", ErrorKind::Syntax),
        ("overflow.json", "{\"a\": 1e500}", ErrorKind::Syntax),
        (
            "list_tables.json",
            "{\n  \"items\": [{\"a\": 1}]\n}\n",
            ErrorKind::Deserialize,
        ),
    ] {
        let path = dir.write(name, content);
        let err = registry.parse_file(&path).unwrap_err();
        assert_eq!(err.kind(), kind, "{name}: {err}");
    }

    // Deep nesting hits recursion limit instead of overflowing the stack.
    let deep = format!("{}{}", "[".repeat(200), "]".repeat(200));
    let deep_path = dir.write("deep.json", &format!("{{\"a\": {deep}}}"));
    let err = registry.parse_file(&deep_path).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Syntax);
}

#[cfg(feature = "yaml")]
#[test]
fn yaml_parser_supports_anchors_null_unsets_and_line_errors() {
    let dir = TempDir::new("yaml");
    let registry = FormatRegistry::defaults();

    let cfg = dir.write(
        "app.yaml",
        "base: &base\n  host: 127.0.0.1\nport: 8080\nremoved: null\n\
         web: *base\nallow:\n  - a\n  - b\n",
    );
    let tree = registry.parse_file(&cfg).unwrap();
    let mut ctx = ReadCtx::new();
    assert_eq!(u16::read(&tree["port"], &mut ctx), Some(8080));
    assert_eq!(tree["removed"].node, Node::Scalar(Scalar::Null));
    assert_eq!(
        Vec::<String>::read(&tree["allow"], &mut ctx),
        Some(vec!["a".into(), "b".into()])
    );
    let Node::Table(web) = &tree["web"].node else {
        panic!("expected aliased table");
    };
    assert_eq!(
        String::read(&web["host"], &mut ctx),
        Some("127.0.0.1".into())
    );
    assert!(ctx.finish().is_ok());

    let bad = dir.write("bad.yml", "a: [1, 2\n");
    let err = registry.parse_file(&bad).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Syntax);

    let list_tables = dir.write("tables.yaml", "items:\n  - a: 1\n");
    let err = registry.parse_file(&list_tables).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Deserialize);

    // Duplicate YAML keys (identical, mixed scalar/string types, and nested) are rejected.
    for (name, doc) in [
        ("dup_same.yaml", "port: 80\nport: 90\n"),
        ("dup_mixed_int.yaml", "\"1\": a\n1: b\n"),
        ("dup_mixed_bool.yaml", "\"true\": a\ntrue: b\n"),
        ("dup_nested.yaml", "nested:\n  k: 1\n  k: 2\n"),
    ] {
        let dup_path = dir.write(name, doc);
        let dup_err = registry.parse_file(&dup_path).unwrap_err();
        assert_eq!(dup_err.kind(), ErrorKind::Syntax, "{name}: {dup_err}");
        assert!(
            dup_err.to_string().contains("duplicate"),
            "{name}: {dup_err}"
        );
    }
}

#[test]
fn custom_config_format_can_be_registered() {
    struct KvFormat;
    impl ConfigFormat for KvFormat {
        fn extensions(&self) -> &[&str] {
            &["kv"]
        }

        fn parse(&self, origin: &Rc<Origin>, text: &str) -> Result<Table, Error> {
            let mut table = Table::new();
            for line in text.lines() {
                if let Some((k, v)) = line.split_once('=') {
                    table.insert(
                        k.trim().to_owned(),
                        Entry::new(
                            Node::Scalar(Scalar::String(v.trim().to_owned())),
                            Rc::clone(origin),
                            None,
                        ),
                    );
                }
            }
            Ok(table)
        }
    }

    let dir = TempDir::new("custom");
    let file = dir.write("app.kv", "word = hello\n");
    let mut registry = FormatRegistry::empty();
    registry.register(Box::new(KvFormat));
    let tree = registry.parse_file(&file).unwrap();
    let mut ctx = ReadCtx::new();
    assert_eq!(String::read(&tree["word"], &mut ctx), Some("hello".into()));
    assert!(ctx.finish().is_ok());

    let unknown = dir.write("app.unknown", "x");
    let err = registry.parse_file(&unknown).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Usage);
}

#[cfg(feature = "toml")]
#[test]
fn inline_value_parser_handles_toml_fallback_and_rejects_table_lists() {
    use clic::format::parse_inline_value;
    let cli = Origin::cli("--x", PathBuf::from("/work"));
    // Valid inline table and list parse cleanly.
    assert!(matches!(
        parse_inline_value("{a = 1, b = 'two'}", &cli).unwrap(),
        Node::Table(_)
    ));
    assert!(matches!(
        parse_inline_value("['a', 'b']", &cli).unwrap(),
        Node::List(_)
    ));
    // Malformed inline TOML falls back to Typed carrying the parse error.
    match parse_inline_value("[::1]:80", &cli).unwrap() {
        Node::Typed { value, parse_error } => {
            assert_eq!(value, "[::1]:80");
            assert!(parse_error.is_some());
        }
        other => panic!("expected Typed fallback, got {other:?}"),
    }
    // Inline list of tables is rejected immediately.
    let err = parse_inline_value("[{a = 1}]", &cli).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Deserialize);
}

#[cfg(all(feature = "toml", feature = "json"))]
#[test]
fn auto_discovery_respects_precedence_and_rejects_ambiguous_formats() {
    use std::ffi::OsString;

    use clic::__private::schema::{CommandSpec, Discover, EnvPrefix, MetaConfig, OverrideSyntax};
    use clic::format::discover_files_in;

    let dir = TempDir::new("discover");
    let sys = dir.0.join("etc");
    let xdg = dir.0.join("xdg");
    let root = dir.0.join("repo");
    let sub = root.join("packages/cli");
    fs::create_dir_all(&sub).unwrap();

    let f_sys = dir.write("etc/myapp/config.toml", "layer = 'system'\n");
    let f_user = dir.write("xdg/myapp/config.json", "{\"layer\": \"user\"}");
    let f_anc = dir.write("repo/myapp.toml", "layer = 'ancestor'\n");
    let f_local = dir.write("repo/packages/cli/myapp.json", "{\"layer\": \"local\"}");

    let spec = CommandSpec {
        name: "myapp",
        version: None,
        about: "",
        before_help: "",
        after_help: "",
        env_prefix: EnvPrefix::Auto,
        strict_env: false,
        discover: Discover {
            system: true,
            user: true,
            walk_up: true,
            local: true,
            stop_at: &[],
        },
        config_names: &[],
        interactive: false,
        overrides: OverrideSyntax::Flag,
        meta: MetaConfig::DEFAULT,
        redacted: clic::__private::schema::DEFAULT_REDACTED,
        no_cli: false,
        no_config: false,
        no_env: false,
        remaps: &[],
        fields: &[],
        subcommands: &[],
        subcommand_required: false,
    };
    let registry = FormatRegistry::defaults();
    let env_fn = |k: &str| {
        if k == "XDG_CONFIG_HOME" {
            Some(OsString::from(&xdg))
        } else {
            None
        }
    };

    let found = discover_files_in(&spec, &registry, &sub, env_fn, &sys).unwrap();
    assert_eq!(found, vec![f_sys, f_user, f_anc, f_local]);

    // Ambiguity: adding `myapp.toml` alongside `myapp.json` in cwd errors explicitly.
    dir.write("repo/packages/cli/myapp.toml", "layer = 'conflict'\n");
    let err = discover_files_in(&spec, &registry, &sub, env_fn, &sys).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Usage);
    assert!(
        err.to_string().contains("multiple config files found"),
        "{err}"
    );

    // Discovery disabled returns empty even when files exist.
    let disabled = CommandSpec {
        discover: Discover::NONE,
        ..spec
    };
    assert!(
        discover_files_in(&disabled, &registry, &sub, env_fn, &sys)
            .unwrap()
            .is_empty()
    );

    // XDG Base Directory Spec: relative `XDG_CONFIG_HOME` must be ignored in
    // favor of `$HOME/.config`.
    let home = dir.0.join("home");
    let home_cfg = dir.write("home/.config/myapp/config.toml", "layer = 'home'\n");
    let user_only = CommandSpec {
        discover: Discover {
            system: false,
            user: true,
            walk_up: false,
            local: false,
            stop_at: &[],
        },
        ..spec
    };
    let rel_xdg = discover_files_in(
        &user_only,
        &registry,
        &sub,
        |k| match k {
            "XDG_CONFIG_HOME" => Some(OsString::from("relative/path")),
            "HOME" => Some(OsString::from(&home)),
            _ => None,
        },
        &sys,
    )
    .unwrap();
    assert_eq!(rel_xdg, vec![home_cfg]);
}

#[test]
fn json_and_yaml_unicode_escape_and_depth_edge_cases() {
    #[cfg(feature = "json")]
    {
        use clic::format::json::JsonFormat;

        // Multi-byte UTF-8 inside `\uXXXX` window must return Syntax error, never panic.
        let origin_utf8 = Origin::file(
            "utf8.json",
            PathBuf::from("/cfg"),
            "{\"a\": \"\\u000é\"}".into(),
        );
        let err = JsonFormat
            .parse(&origin_utf8, "{\"a\": \"\\u000é\"}")
            .unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Syntax);

        // Leading `+` inside `\uXXXX` must be rejected per RFC 8259.
        let origin_plus = Origin::file(
            "plus.json",
            PathBuf::from("/cfg"),
            "{\"a\": \"\\u+041\"}".into(),
        );
        let err = JsonFormat
            .parse(&origin_plus, "{\"a\": \"\\u+041\"}")
            .unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Syntax);

        // Lone low surrogate rejected; valid surrogate pair decodes to emoji.
        let origin_lo = Origin::file(
            "lo.json",
            PathBuf::from("/cfg"),
            "{\"a\": \"\\uDC00\"}".into(),
        );
        assert_eq!(
            JsonFormat
                .parse(&origin_lo, "{\"a\": \"\\uDC00\"}")
                .unwrap_err()
                .kind(),
            ErrorKind::Syntax
        );

        let origin_ok = Origin::file(
            "emoji.json",
            PathBuf::from("/cfg"),
            "{\"face\": \"\\uD83D\\uDE00\", \"line\": \"ok\"}\r\n".into(),
        );
        let tbl = JsonFormat
            .parse(
                &origin_ok,
                "{\"face\": \"\\uD83D\\uDE00\", \"line\": \"ok\"}\r\n",
            )
            .unwrap();
        assert_eq!(tbl["face"].node, Node::Scalar(Scalar::String("😀".into())));

        // JSON inline value fallback when compiled with `--no-default-features --features json`.
        #[cfg(not(feature = "toml"))]
        {
            use clic::format::parse_inline_value;
            let cli = Origin::cli("--x", PathBuf::from("/work"));
            assert_eq!(
                parse_inline_value("true", &cli).unwrap(),
                Node::typed("true")
            );
            assert_eq!(
                parse_inline_value("\"hi\"", &cli).unwrap(),
                Node::Scalar(Scalar::String("hi".into()))
            );
            assert!(matches!(
                parse_inline_value("[1, \"a\"]", &cli).unwrap(),
                Node::List(_)
            ));
            assert!(matches!(
                parse_inline_value("{\"a\": 1}", &cli).unwrap(),
                Node::Table(_)
            ));
            assert!(matches!(
                parse_inline_value("[1, 2] extra", &cli).unwrap(),
                Node::Typed {
                    parse_error: Some(_),
                    ..
                }
            ));
            assert!(matches!(
                parse_inline_value("[1, 2", &cli).unwrap(),
                Node::Typed {
                    parse_error: Some(_),
                    ..
                }
            ));
        }
    }

    #[cfg(feature = "yaml")]
    {
        use clic::format::yaml::YamlFormat;

        // Multi-byte UTF-8 before a YAML syntax error must not panic or misreport line numbers.
        let src = "greeting: \"héllo 🌍\"\nbad: [1, 2\n";
        let origin = Origin::file("utf8.yaml", PathBuf::from("/cfg"), src.into());
        let err = YamlFormat.parse(&origin, src).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Syntax);
        let rendered = err.to_string();
        assert!(rendered.contains("utf8.yaml"), "{rendered}");

        // Deeply nested YAML exceeds recursion guard cleanly instead of overflowing stack.
        let mut deep = String::new();
        for _ in 0..140 {
            deep.push_str("{a: ");
        }
        deep.push('1');
        for _ in 0..140 {
            deep.push('}');
        }
        let origin = Origin::file("deep.yaml", PathBuf::from("/cfg"), deep.clone());
        let err = YamlFormat.parse(&origin, &deep).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Syntax);
        assert!(err.to_string().contains("depth"), "{err}");
    }
}

#[cfg(feature = "json")]
#[test]
fn json_parser_invariants_cover_escapes_numbers_depth_and_error_lines() {
    use clic::format::json::JsonFormat;

    // 1. Escape sequences, surrogate pairs, boundary integers, scientific floats, and null.
    let src = r#"{
  "escapes": "\"\\\/\b\f\n\r\t\u00e9\uD83D\uDE80",
  "zero_neg": -0.0,
  "sci_small": 1.25e-4,
  "sci_big": 2.5E+3,
  "i64_min": -9223372036854775808,
  "u64_max": 18446744073709551615,
  "cleared": null
}"#;
    let origin = Origin::file("inv.json", PathBuf::from("/cfg"), src.into());
    let table = JsonFormat.parse(&origin, src).unwrap();
    let mut ctx = ReadCtx::new();
    assert_eq!(
        String::read(&table["escapes"], &mut ctx),
        Some("\"\\/\u{0008}\u{000C}\n\r\t\u{00e9}🚀".into())
    );
    assert_eq!(f64::read(&table["zero_neg"], &mut ctx), Some(0.0));
    assert_eq!(f64::read(&table["sci_small"], &mut ctx), Some(1.25e-4));
    assert_eq!(f64::read(&table["sci_big"], &mut ctx), Some(2500.0));
    assert_eq!(i64::read(&table["i64_min"], &mut ctx), Some(i64::MIN));
    assert_eq!(u64::read(&table["u64_max"], &mut ctx), Some(u64::MAX));
    assert_eq!(table["cleared"].node, Node::Scalar(Scalar::Null));
    assert!(ctx.finish().is_ok());

    // 2. Malformed edge cases report `ErrorKind::Syntax` with accurate line numbers.
    let bad_cases = [
        (
            "unpaired high surrogate",
            "{\n  \"s\": \"\\uD83D\"\n}",
            "\n2 |",
        ),
        (
            "unpaired low surrogate",
            "{\n  \"s\": \"\\uDE80\"\n}",
            "\n2 |",
        ),
        ("float overflow", "{\n  \"n\": 1e9999\n}", "\n2 |"),
        ("trailing comma", "{\n  \"a\": 1,\n}", "\n3 |"),
        ("trailing garbage", "{\n  \"a\": 1\n}\nextra", "\n4 |"),
        (
            "unescaped control char",
            "{\n  \"a\": \"bad\tchar\"\n}",
            "\n2 |",
        ),
        ("leading zero number", "{\n  \"n\": 01\n}", "\n2 |"),
        (
            "duplicate top-level key",
            "{\n  \"a\": 1,\n  \"a\": 2\n}",
            "\n3 |",
        ),
        (
            "duplicate nested key",
            "{\n  \"obj\": {\n    \"k\": 1,\n    \"k\": 2\n  }\n}",
            "\n4 |",
        ),
    ];
    for (label, doc, expected_line) in bad_cases {
        let origin = Origin::file("bad.json", PathBuf::from("/cfg"), doc.into());
        let err = JsonFormat
            .parse(&origin, doc)
            .expect_err(&format!("expected JSON error for `{label}`"));
        assert_eq!(err.kind(), ErrorKind::Syntax, "{label}: {err}");
        let rendered = err.to_string();
        assert!(
            rendered.contains(expected_line),
            "{label}: expected `{expected_line}` in `{rendered}`"
        );
    }

    // 2b. Huge integer literals fall back to finite `f64`, while `f64` overflow still fails.
    let big_int = format!("{{\"n\": 1{}}}", "0".repeat(300));
    let big_origin = Origin::file("big.json", PathBuf::from("/cfg"), big_int.clone());
    let big_table = JsonFormat.parse(&big_origin, &big_int).unwrap();
    let mut big_ctx = ReadCtx::new();
    assert_eq!(f64::read(&big_table["n"], &mut big_ctx), Some(1e300));
    assert!(big_ctx.finish().is_ok());

    let huge_int = format!("{{\"n\": 1{}}}", "0".repeat(400));
    let huge_origin = Origin::file("huge.json", PathBuf::from("/cfg"), huge_int.clone());
    let huge_err = JsonFormat.parse(&huge_origin, &huge_int).unwrap_err();
    assert_eq!(huge_err.kind(), ErrorKind::Syntax);

    // 3. Nesting depth boundary: moderate nesting succeeds, >128 fails cleanly.
    let make_nested = |depth: usize| -> String {
        let mut s = String::new();
        for _ in 0..depth {
            s.push_str("{\"a\":");
        }
        s.push('1');
        for _ in 0..depth {
            s.push('}');
        }
        s
    };
    let ok_deep = make_nested(64);
    let ok_origin = Origin::file("ok.json", PathBuf::from("/cfg"), ok_deep.clone());
    assert!(JsonFormat.parse(&ok_origin, &ok_deep).is_ok());

    let too_deep = make_nested(140);
    let bad_origin = Origin::file("deep.json", PathBuf::from("/cfg"), too_deep.clone());
    let err = JsonFormat.parse(&bad_origin, &too_deep).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Syntax);
    assert!(err.to_string().contains("depth"), "{err}");
}

#[test]
fn config_format_serialize_roundtrips_and_enforces_format_invariants() {
    use std::rc::Rc;

    use clic::format::ConfigFormat;

    // Read-only custom format defaults `serialize` to `None`.
    struct ReadOnlyFmt;
    impl ConfigFormat for ReadOnlyFmt {
        fn extensions(&self) -> &[&str] {
            &["ro"]
        }
        fn parse(&self, _origin: &Rc<Origin>, _text: &str) -> Result<Table, clic::Error> {
            Ok(Table::new())
        }
    }
    assert!(ReadOnlyFmt.serialize(&Table::new()).is_none());

    let origin = Origin::file("mem", PathBuf::new(), String::new());
    let entry = |node: Node| Entry::new(node, Rc::clone(&origin), None);

    let mut nested = Table::new();
    nested.insert(
        "yes".into(),
        entry(Node::Scalar(Scalar::String("no".into()))),
    );
    nested.insert(
        "ctrl".into(),
        entry(Node::Scalar(Scalar::String("a\nb\t\"c\\d\x1b[31m".into()))),
    );
    nested.insert(
        "nums".into(),
        entry(Node::List(vec![
            entry(Node::Scalar(Scalar::Int(-7))),
            entry(Node::Scalar(Scalar::Int(42))),
        ])),
    );

    let mut table = Table::new();
    table.insert("port".into(), entry(Node::Scalar(Scalar::Int(8080))));
    table.insert("ratio".into(), entry(Node::Scalar(Scalar::Float(2.5))));
    table.insert("enabled".into(), entry(Node::Scalar(Scalar::Bool(true))));
    table.insert(
        "ambiguous".into(),
        entry(Node::Scalar(Scalar::String("null".into()))),
    );
    table.insert("empty_map".into(), entry(Node::Table(Table::new())));
    table.insert("nested".into(), entry(Node::Table(nested)));

    #[cfg(feature = "toml")]
    {
        use clic::format::toml::TomlFormat;
        let rendered = TomlFormat.serialize(&table).unwrap().unwrap();
        let o = Origin::file("out.toml", PathBuf::new(), rendered.clone());
        let reparsed = TomlFormat.parse(&o, &rendered).unwrap();
        assert_eq!(reparsed["port"].node, Node::Scalar(Scalar::Int(8080)));
        assert_eq!(
            reparsed["ambiguous"].node,
            Node::Scalar(Scalar::String("null".into()))
        );
        let Node::Table(rn) = &reparsed["nested"].node else {
            panic!("expected nested table");
        };
        assert_eq!(rn["yes"].node, Node::Scalar(Scalar::String("no".into())));
        assert_eq!(
            rn["ctrl"].node,
            Node::Scalar(Scalar::String("a\nb\t\"c\\d\x1b[31m".into()))
        );
        assert!(matches!(&reparsed["empty_map"].node, Node::Table(m) if m.is_empty()));

        // TOML explicitly rejects `Scalar::Null`.
        let mut with_null = Table::new();
        with_null.insert("x".into(), entry(Node::Scalar(Scalar::Null)));
        let err = TomlFormat.serialize(&with_null).unwrap().unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Operation);
    }

    #[cfg(feature = "json")]
    {
        use clic::format::json::JsonFormat;
        let rendered = JsonFormat.serialize(&table).unwrap().unwrap();
        let o = Origin::file("out.json", PathBuf::new(), rendered.clone());
        let reparsed = JsonFormat.parse(&o, &rendered).unwrap();
        assert_eq!(reparsed["port"].node, Node::Scalar(Scalar::Int(8080)));
        assert_eq!(
            reparsed["ambiguous"].node,
            Node::Scalar(Scalar::String("null".into()))
        );
        assert!(matches!(&reparsed["empty_map"].node, Node::Table(m) if m.is_empty()));

        // JSON explicitly rejects non-finite floats.
        let mut with_nan = Table::new();
        with_nan.insert("x".into(), entry(Node::Scalar(Scalar::Float(f64::NAN))));
        let err = JsonFormat.serialize(&with_nan).unwrap().unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Operation);
    }

    #[cfg(feature = "yaml")]
    {
        use clic::format::yaml::YamlFormat;
        let mut yaml_table = table.clone();
        yaml_table.insert(
            "ls_sep".into(),
            entry(Node::Scalar(Scalar::String("before\u{2028}after".into()))),
        );
        yaml_table.insert(
            "pos_inf".into(),
            entry(Node::Scalar(Scalar::Float(f64::INFINITY))),
        );
        yaml_table.insert(
            "neg_inf".into(),
            entry(Node::Scalar(Scalar::Float(f64::NEG_INFINITY))),
        );
        yaml_table.insert(
            "nan_val".into(),
            entry(Node::Scalar(Scalar::Float(f64::NAN))),
        );
        yaml_table.insert("unset_val".into(), entry(Node::Scalar(Scalar::Null)));

        let rendered = YamlFormat.serialize(&yaml_table).unwrap().unwrap();
        let o = Origin::file("out.yaml", PathBuf::new(), rendered.clone());
        let reparsed = YamlFormat.parse(&o, &rendered).unwrap();
        assert_eq!(reparsed["port"].node, Node::Scalar(Scalar::Int(8080)));
        assert_eq!(reparsed["enabled"].node, Node::Scalar(Scalar::Bool(true)));
        assert_eq!(
            reparsed["ambiguous"].node,
            Node::Scalar(Scalar::String("null".into()))
        );
        assert_eq!(
            reparsed["ls_sep"].node,
            Node::Scalar(Scalar::String("before\u{2028}after".into()))
        );
        assert_eq!(reparsed["unset_val"].node, Node::Scalar(Scalar::Null));
        assert!(
            matches!(reparsed["pos_inf"].node, Node::Scalar(Scalar::Float(v)) if v.is_infinite() && v.is_sign_positive())
        );
        assert!(
            matches!(reparsed["neg_inf"].node, Node::Scalar(Scalar::Float(v)) if v.is_infinite() && v.is_sign_negative())
        );
        assert!(matches!(reparsed["nan_val"].node, Node::Scalar(Scalar::Float(v)) if v.is_nan()));
        assert!(matches!(&reparsed["empty_map"].node, Node::Table(m) if m.is_empty()));
        let Node::Table(rn) = &reparsed["nested"].node else {
            panic!("expected nested table");
        };
        assert_eq!(rn["yes"].node, Node::Scalar(Scalar::String("no".into())));
        assert_eq!(
            rn["ctrl"].node,
            Node::Scalar(Scalar::String("a\nb\t\"c\\d\x1b[31m".into()))
        );
    }
}

#[test]
fn discovery_xdg_dirs_multi_stem_stop_at_extensionless_and_yaml_inline() {
    #[cfg(all(feature = "toml", feature = "json"))]
    {
        use std::ffi::OsString;

        use clic::__private::schema::{
            CommandSpec, Discover, EnvPrefix, MetaConfig, OverrideSyntax,
        };
        use clic::format::discover_files_in;

        let dir = TempDir::new("discover_pr32");
        let sys = dir.0.join("etc");
        let xdg_hi = dir.0.join("xdg_hi");
        let xdg_lo = dir.0.join("xdg_lo");
        let outer = dir.0.join("outer");
        let repo = outer.join("repo");
        let sub = repo.join("crates/app");
        fs::create_dir_all(&sub).unwrap();
        fs::create_dir_all(repo.join(".git")).unwrap();

        let f_sys = dir.write("etc/myapp/config.toml", "layer = 'etc'\n");
        let f_xdg_lo = dir.write("xdg_lo/myapp/config.toml", "layer = 'xdg_lo'\n");
        let f_xdg_hi = dir.write("xdg_hi/myapp/config.json", "{\"layer\": \"xdg_hi\"}");
        // Outer config above `.git` must NOT be discovered when `stop_at = [".git"]`.
        let _f_outer = dir.write("outer/.myapprc.toml", "layer = 'outer'\n");
        // Repo-root config alongside `.git` MUST be discovered.
        let f_repo = dir.write("outer/repo/.myapprc.toml", "layer = 'repo'\n");
        let f_local = dir.write("outer/repo/crates/app/myapp.json", "{\"layer\": \"local\"}");

        let spec = CommandSpec {
            name: "myapp",
            version: None,
            about: "",
            before_help: "",
            after_help: "",
            env_prefix: EnvPrefix::Auto,
            strict_env: false,
            discover: Discover {
                system: true,
                user: false,
                walk_up: true,
                local: true,
                stop_at: &[".git"],
            },
            config_names: &[".myapprc", "myapp"],
            interactive: false,
            overrides: OverrideSyntax::Flag,
            meta: MetaConfig::DEFAULT,
            redacted: clic::__private::schema::DEFAULT_REDACTED,
            no_cli: false,
            no_config: false,
            no_env: false,
            remaps: &[],
            fields: &[],
            subcommands: &[],
            subcommand_required: false,
        };
        let registry = FormatRegistry::defaults();
        let xdg_dirs_val = format!("{}:relative/ignored:{}", xdg_hi.display(), xdg_lo.display());
        let found = discover_files_in(
            &spec,
            &registry,
            &sub,
            |k| (k == "XDG_CONFIG_DIRS").then(|| OsString::from(&xdg_dirs_val)),
            &sys,
        )
        .unwrap();
        // Order: system_root -> XDG_CONFIG_DIRS (lowest to highest) -> repo root -> local.
        assert_eq!(found, vec![f_sys, f_xdg_lo, f_xdg_hi, f_repo, f_local]);

        // Multi-stem ambiguity in the same directory errors explicitly.
        dir.write("outer/repo/crates/app/.myapprc.toml", "layer = 'dup'\n");
        let ambig = discover_files_in(&spec, &registry, &sub, |_| None, &sys).unwrap_err();
        assert_eq!(ambig.kind(), ErrorKind::Usage);
        assert!(
            ambig.to_string().contains("multiple config files found"),
            "{ambig}"
        );

        // Extensionless file parses using registry default format; explicit unknown ext still fails.
        let rc_path = dir.write("outer/.myapprc", "{\"port\": 9191}\n");
        let mut json_def_reg = FormatRegistry::defaults();
        json_def_reg.set_default_format("json");
        let parsed = json_def_reg.parse_file(&rc_path).unwrap();
        assert_eq!(parsed["port"].node, Node::Scalar(Scalar::Int(9191)));

        let bad_ext = dir.write("outer/bad.xml", "<cfg/>");
        let err = json_def_reg.parse_file(&bad_ext).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Usage);
        assert!(
            err.to_string().contains("unsupported config extension"),
            "{err}"
        );
    }

    // YAML-only inline parsing (`--no-default-features --features yaml`).
    #[cfg(all(feature = "yaml", not(feature = "toml"), not(feature = "json")))]
    {
        use clic::format::parse_inline_value;

        let origin = Origin::env("APP_TAGS", PathBuf::from("/work"));
        let Node::List(items) = parse_inline_value("[\"a,b\", c]", &origin).unwrap() else {
            panic!("expected YAML inline list");
        };
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].node, Node::Scalar(Scalar::String("a,b".into())));
        assert_eq!(items[1].node, Node::Scalar(Scalar::String("c".into())));

        let Node::Table(map) =
            parse_inline_value("{ host: \"127.0.0.1\", port: 8080 }", &origin).unwrap()
        else {
            panic!("expected YAML inline mapping");
        };
        assert_eq!(
            map["host"].node,
            Node::Scalar(Scalar::String("127.0.0.1".into()))
        );
        assert_eq!(map["port"].node, Node::Scalar(Scalar::Int(8080)));

        let bad = parse_inline_value("[unclosed", &origin).unwrap();
        assert!(matches!(
            bad,
            Node::Typed {
                parse_error: Some(_),
                ..
            }
        ));
    }
}
