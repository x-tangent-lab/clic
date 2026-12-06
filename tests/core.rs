//! Tests for the crate surface that works without the `chain` feature:
//! `path` and `written` read outside a chain, `chain`, `files`, and `ordered`.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::PathBuf;

use clic::ErrorKind;
use serde::{Deserialize, Serialize};

#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct Outside {
    #[serde(deserialize_with = "clic::path")]
    path: PathBuf,
    wrapped: clic::Path,
    optional: Option<clic::Path>,
    #[serde(deserialize_with = "clic::written")]
    #[serde(skip_serializing)]
    written: (String, Option<PathBuf>),
}

/// Outside a chain, `clic::Path`, `clic::path`, and `clic::written` read plain
/// strings with no base folder and refuse non-string values such as arrays.
#[test]
fn placed_outside_a_chain_refuses_non_strings() {
    let read: Outside = toml::from_str(
        "path = 'rel/file'\nwrapped = 'wrap/file'\noptional = 'opt'\nwritten = 'name'\n",
    )
    .unwrap();
    assert_eq!(read.path, PathBuf::from("rel/file"));
    assert_eq!(read.wrapped, PathBuf::from("wrap/file"));
    assert_eq!(read.wrapped.file_name().unwrap(), "file");
    assert_eq!(read.optional, Some(clic::Path::from("opt")));
    assert_eq!(read.written, ("name".into(), None));
    assert_eq!(
        PathBuf::from(read.wrapped.clone()),
        PathBuf::from("wrap/file")
    );
    assert_eq!(
        read.wrapped.clone().into_inner(),
        PathBuf::from("wrap/file")
    );
    let serialized = toml::Value::try_from(&read).unwrap();
    assert_eq!(serialized["wrapped"].as_str(), Some("wrap/file"));

    // A sequence must not be mistaken for `(text, folder)`.
    for bad in [
        "path = ['evil', '/etc']\nwrapped = 'ok'\nwritten = 'ok'\n",
        "path = ['only']\nwrapped = 'ok'\nwritten = 'ok'\n",
        "path = []\nwrapped = 'ok'\nwritten = 'ok'\n",
        "path = 42\nwrapped = 'ok'\nwritten = 'ok'\n",
        "path = 'ok'\nwrapped = ['evil', '/etc']\nwritten = 'ok'\n",
        "path = 'ok'\nwrapped = 'ok'\nwritten = ['evil', '/etc']\n",
        "path = 'ok'\nwrapped = 'ok'\nwritten = { a = 'b' }\n",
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

    let err = clic::ordered(make(), None).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Order);
    let _: &dyn std::error::Error = &err;
    assert_eq!(
        err.message(),
        "`a`, `b`, `c` are several, and nothing says their order"
    );
    assert_eq!(
        clic::ordered(make(), Some(vec!["c".into(), "a".into()])).unwrap(),
        [3, 1]
    );
    assert_eq!(clic::ordered(make(), Some(Vec::new())).unwrap(), []);
    let dup = clic::ordered(make(), Some(vec!["a".into(), "b".into(), "a".into()])).unwrap_err();
    assert_eq!(dup.kind(), ErrorKind::Order);
    assert_eq!(dup.message(), "`a` is in the order twice");
    let unknown = clic::ordered(make(), Some(vec!["a".into(), "missing".into()])).unwrap_err();
    assert_eq!(unknown.kind(), ErrorKind::Order);
    assert_eq!(
        unknown.message(),
        "`missing` is in the order, and nothing has that name"
    );
}

/// `chain` splits a verb from its chain arguments and `files` returns only file
/// arguments in order across bare, quoted, malformed-operation, and non-UTF-8
/// inputs.
#[test]
fn chain_finds_verb_and_files_skips_operations() {
    let usage = "usage: greet say|wave [<file> | <operation>]...";
    let err = clic::chain("greet", &["say", "wave"], Vec::<OsString>::new()).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Usage);
    assert_eq!(err.message(), usage);
    let err = clic::chain("greet", &["say", "wave"], ["shout"]).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Usage);
    assert_eq!(String::from(err), usage);

    let (verb, rest) =
        clic::chain("greet", &["say", "wave"], ["wave", "base.toml", "word=hi"]).unwrap();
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
        let err = clic::chain("greet", &["say"], [raw.clone()]).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Usage);
        assert_eq!(err.message(), "usage: greet say [<file> | <operation>]...");
        let (verb, rest) =
            clic::chain("greet", &["say"], [OsString::from("say"), raw.clone()]).unwrap();
        assert_eq!(verb, "say");
        assert_eq!(clic::files(&rest), [PathBuf::from(&raw)]);
        assert_eq!(rest, [raw]);
    }
}
