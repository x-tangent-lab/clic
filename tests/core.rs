//! Tests for the crate surface that works without the `chain` feature:
//! `path` and `written` read outside a chain, `chain`, `files`, `ordered`, and
//! exit statuses.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::PathBuf;

use serde::Deserialize;

#[derive(Debug, PartialEq, Deserialize)]
struct Outside {
    #[serde(deserialize_with = "clic::path")]
    path: PathBuf,
    #[serde(deserialize_with = "clic::written")]
    written: (String, Option<PathBuf>),
}

/// Outside a chain, `clic::path` and `clic::written` read plain strings with no
/// base folder and refuse non-string values such as arrays.
#[test]
fn placed_outside_a_chain_refuses_non_strings() {
    let read: Outside = toml::from_str("path = 'rel/file'\nwritten = 'name'\n").unwrap();
    assert_eq!(read.path, PathBuf::from("rel/file"));
    assert_eq!(read.written, ("name".into(), None));

    // A sequence must not be mistaken for `(text, folder)`.
    for bad in [
        "path = ['evil', '/etc']\nwritten = 'ok'\n",
        "path = ['only']\nwritten = 'ok'\n",
        "path = []\nwritten = 'ok'\n",
        "path = 42\nwritten = 'ok'\n",
        "path = 'ok'\nwritten = ['evil', '/etc']\n",
        "path = 'ok'\nwritten = { a = 'b' }\n",
    ] {
        assert!(toml::from_str::<Outside>(bad).is_err(), "accepted: {bad}");
    }
}

/// `ordered` returns values in the requested order, drops unmentioned entries,
/// allows omitting the order for zero or one entry, and refuses duplicates,
/// unknown names, and unordered multi-entry maps.
#[test]
fn ordered_sorts_omits_and_refuses_invalid_orders() {
    let empty: BTreeMap<String, u8> = BTreeMap::new();
    assert_eq!(clic::ordered(empty, None).unwrap(), Vec::<u8>::new());

    let one: BTreeMap<String, u8> = [("only".into(), 1)].into();
    assert_eq!(clic::ordered(one, None).unwrap(), [1]);

    let make = || -> BTreeMap<String, u8> {
        [("c", 3), ("a", 1), ("b", 2)]
            .map(|(k, v)| (k.into(), v))
            .into()
    };

    assert_eq!(
        clic::ordered(make(), None).unwrap_err(),
        "`a`, `b`, `c` are several, and nothing says their order"
    );
    assert_eq!(
        clic::ordered(make(), Some(vec!["c".into(), "a".into()])).unwrap(),
        [3, 1]
    );
    assert_eq!(clic::ordered(make(), Some(Vec::new())).unwrap(), []);
    assert_eq!(
        clic::ordered(make(), Some(vec!["a".into(), "b".into(), "a".into()])).unwrap_err(),
        "`a` is in the order twice"
    );
    assert_eq!(
        clic::ordered(make(), Some(vec!["a".into(), "missing".into()])).unwrap_err(),
        "`missing` is in the order, and nothing has that name"
    );
}

/// `chain` splits a verb from its chain arguments and `files` returns only file
/// arguments in order across bare, quoted, malformed-operation, and non-UTF-8
/// inputs.
#[test]
fn chain_finds_verb_and_files_skips_operations() {
    let usage = "usage: greet say|wave [<file> | <operation>]...";
    assert_eq!(
        clic::chain("greet", &["say", "wave"], Vec::new()).unwrap_err(),
        usage
    );
    assert_eq!(
        clic::chain("greet", &["say", "wave"], [OsString::from("shout")]).unwrap_err(),
        usage
    );

    let (verb, rest) = clic::chain(
        "greet",
        &["say", "wave"],
        ["wave", "base.toml", "word=hi"].map(OsString::from),
    )
    .unwrap();
    assert_eq!(verb, "wave");
    assert_eq!(
        rest,
        [OsString::from("base.toml"), OsString::from("word=hi")]
    );

    let args = [
        "base.toml",
        "word=hi",
        "+times=2",
        "~word=bye",
        "-times",
        "--flag",
        r#""a=b"=1"#,
        r#"+'c=d'=2"#,
        r#"-"a=b""#,
        r#"""=empty"#,
        "./a=b",
        "-path=value",
        "key = value",
        "+base.toml",
        "~base.toml",
        "-",
        "=1",
        ".a=1",
        "a.=1",
        "\"unclosed=1",
    ];
    let expected = [
        "base.toml",
        "./a=b",
        "-path=value",
        "key = value",
        "+base.toml",
        "~base.toml",
        "-",
        "=1",
        ".a=1",
        "a.=1",
        "\"unclosed=1",
    ]
    .map(PathBuf::from);
    assert_eq!(clic::files(args), expected);

    #[cfg(unix)]
    {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        let raw = OsStr::from_bytes(b"cfg-\xff.toml").to_os_string();
        assert_eq!(
            clic::chain("greet", &["say"], [raw.clone()]).unwrap_err(),
            "usage: greet say [<file> | <operation>]..."
        );
        let (verb, rest) =
            clic::chain("greet", &["say"], [OsString::from("say"), raw.clone()]).unwrap();
        assert_eq!(verb, "say");
        assert_eq!(clic::files(&rest), [PathBuf::from(&raw)]);
        assert_eq!(rest, [raw]);
    }
}

/// Exit status helpers stay within shell bounds and never map invalid codes or
/// signals to success.
#[test]
fn exit_statuses_clamp_out_of_range_values() {
    assert_eq!(clic::FAILED, 125);
    for code in 0..=255 {
        assert_eq!(clic::exited(code), code as u8);
    }
    for out_of_range in [i32::MIN, -128, -1, 256, 1000, i32::MAX] {
        assert_eq!(clic::exited(out_of_range), u8::MAX);
    }
    for signal in 1..=127 {
        assert_eq!(clic::signaled(signal), 128 + signal as u8);
    }
    for out_of_range in [i32::MIN, -128, -1, 0, 128, 1000, i32::MAX] {
        assert_eq!(clic::signaled(out_of_range), u8::MAX);
    }
}
