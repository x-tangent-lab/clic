//! A description read from a chain of files and operations: whatever way
//! it is written, it is read the same, the chain is applied in order, a
//! path starts where it is written, and what is wrong is said with its
//! place.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::{env, fs, process};

use clic::{ErrorKind, described};
use serde::{Deserialize, Serialize};
use toml::Value;

/// A description that has one of each thing that a description is made of.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Described {
    name: String,
    count: u32,
    ratio: f64,
    on: bool,
    kind: Kind,
    #[serde(default)]
    limit: Option<String>,
    /// A list of plain values.
    words: Vec<String>,
    #[serde(default)]
    env: BTreeMap<String, String>,
    inner: Inner,
    /// Things that have keys, each under a name.
    things: BTreeMap<String, Thing>,
    input: Input,
    #[serde(deserialize_with = "clic::path")]
    folder: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Inner {
    depth: i64,
    pairs: Vec<(String, u8)>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Thing {
    listen: String,
    to: String,
    #[serde(default)]
    kind: Kind,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Kind {
    #[default]
    ReadOnly,
    ReadWrite,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Input {
    Nothing,
    Terminal { rows: u16, columns: u16 },
}

/// A description whose texts are ones that could be taken for something
/// else: a number, a word of TOML, a list, a table, a quoted text.
fn tricky(folder: &Path) -> Described {
    let thing = |listen: &str, to: &str, kind| Thing {
        listen: listen.into(),
        to: to.into(),
        kind,
    };
    Described {
        name: "123".into(),
        count: 7,
        ratio: 0.5,
        on: true,
        kind: Kind::ReadWrite,
        limit: Some("true".into()),
        words: vec!["/bin/sh".into(), "-c".into(), "echo \"hi\" [x] {y}".into()],
        env: [
            ("PATH", "/usr/bin:/bin"),
            ("EMPTY", ""),
            ("A.B", "'quoted'"),
        ]
        .map(|(name, value)| (name.into(), value.into()))
        .into(),
        inner: Inner {
            depth: -3,
            pairs: vec![("10.0.0.2".into(), 24), ("::".into(), 0)],
        },
        things: [
            ("one", thing("127.0.0.1:8739", "[::1]:80", Kind::ReadOnly)),
            ("two", thing("{not a table}", "\"said\"", Kind::ReadWrite)),
        ]
        .map(|(name, one)| (name.into(), one))
        .into(),
        input: Input::Terminal {
            rows: 24,
            columns: 80,
        },
        folder: folder.into(),
    }
}

/// The lines of a TOML file that say a value: one for each plain value,
/// with the path of its key.
fn lines(value: &Value, path: &str, lines: &mut Vec<(String, String)>) {
    let key = |key: &str| {
        let bare = |one: char| one.is_ascii_alphanumeric() || one == '_' || one == '-';
        let key = if !key.is_empty() && key.chars().all(bare) {
            key.to_owned()
        } else {
            format!("{key:?}")
        };
        match path {
            "" => key,
            path => format!("{path}.{key}"),
        }
    };
    match value {
        Value::Table(table) => {
            for (name, value) in table {
                self::lines(value, &key(name), lines);
            }
        }
        plain => lines.push((path.to_owned(), written(plain))),
    }
}

/// A plain value as TOML writes it.
fn written(plain: &Value) -> String {
    match plain {
        Value::String(text) => format!("{text:?}"),
        Value::Array(list) => {
            let items: Vec<String> = list.iter().map(written).collect();
            format!("[{}]", items.join(", "))
        }
        Value::Integer(number) => number.to_string(),
        Value::Float(number) => format!("{number:?}"),
        Value::Boolean(word) => word.to_string(),
        other => panic!("{other:?} is not in these descriptions"),
    }
}

/// The operation that sets a line of a file. A text is typed as it is,
/// unless it would then be read as TOML.
fn operation((path, value): &(String, String), described: &Value) -> String {
    let mut held = described;
    let mut keys = path.clone();
    // The value that the line holds, to know whether it is a text.
    while let Some((key, rest)) = split(&keys) {
        held = held.get(&key).unwrap();
        keys = rest;
    }
    match held {
        Value::String(text) if !text.starts_with(['{', '[', '"', '\'']) => {
            format!("{path}={text}")
        }
        _ => format!("{path}={value}"),
    }
}

/// The first key of a path, without its quotes, and the rest of the path.
fn split(path: &str) -> Option<(String, String)> {
    if path.is_empty() {
        return None;
    }
    let (key, rest) = match path.strip_prefix('"') {
        Some(quoted) => {
            let (key, rest) = quoted.split_once('"').unwrap();
            (key.to_owned(), rest.strip_prefix('.').unwrap_or(rest))
        }
        None => {
            let (key, rest) = path.split_once('.').unwrap_or((path, ""));
            (key.to_owned(), rest)
        }
    };
    Some((key, rest.to_owned()))
}

/// The folder of one test, which is removed with it.
struct Case(PathBuf);

impl Case {
    fn new(name: &str) -> Case {
        let folder = env::temp_dir().join(format!("clic-{name}-{}", process::id()));
        fs::create_dir_all(folder.join("sub")).unwrap();
        Case(folder)
    }

    /// Writes a file of the folder, and returns its path as an argument.
    fn file(&self, name: &str, text: &str) -> String {
        let file = self.0.join(name);
        fs::write(&file, text).unwrap();
        file.to_str().unwrap().to_owned()
    }
}

impl Drop for Case {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A description is read the same whichever way it is written: as a file,
/// as operations, or as a file for a part of it and operations for the
/// rest. That holds for texts that look like something else, for a list of
/// plain values, for a table of names and values, and for things that have
/// keys, each under a name.
#[test]
fn a_description_is_read_the_same_whichever_way_it_is_written() {
    let case = Case::new("same");
    let described = tricky(&case.0);
    let value = Value::try_from(&described).unwrap();
    let mut said = Vec::new();
    lines(&value, "", &mut said);
    let line = |(path, value): &(String, String)| format!("{path} = {value}\n");
    let operations: Vec<String> = said.iter().map(|line| operation(line, &value)).collect();

    let read: Described = clic::described(&operations).unwrap();
    assert_eq!(read, described);

    let whole: String = said.iter().map(line).collect();
    let file = case.file("whole.toml", &whole);
    let read: Described = clic::described([&file]).unwrap();
    assert_eq!(read, described);

    // Each way of cutting it in two: the start in a file, the rest after.
    for cut in 0..said.len() {
        let start: String = said[..cut].iter().map(line).collect();
        let mut chain = vec![case.file("start.toml", &start)];
        chain.extend(operations[cut..].iter().cloned());
        let read: Described = clic::described(&chain).unwrap();
        assert_eq!(read, described, "cut at {cut}");
    }
}

/// What a chain is made of, for the tests of its order.
#[derive(Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Served {
    listen: String,
    #[serde(default)]
    allow: Vec<String>,
    #[serde(default)]
    forwards: BTreeMap<String, Thing>,
}

/// A chain is applied in order. A file is laid over what came before: a
/// thing that has a name is changed where both have it and added where the
/// later one alone has it, and a list of plain values is replaced whole.
/// An operation sets one value, creates it where nothing may be, updates it
/// where something must be, or removes it.
#[test]
fn a_chain_is_applied_in_order() {
    let case = Case::new("order");
    let base = case.file(
        "base.toml",
        "listen = '127.0.0.1:1'\nallow = ['a:1', 'b:2']\n\n\
         [forwards.web]\nlisten = 'web:1'\nto = 'web:2'\n",
    );
    let site = case.file(
        "site.toml",
        "allow = ['c:3']\n\n[forwards.web]\nto = 'web:9'\n\n\
         [forwards.db]\nlisten = 'db:1'\nto = 'db:2'\n",
    );
    let thing = |listen: &str, to: &str| Thing {
        listen: listen.into(),
        to: to.into(),
        kind: Kind::ReadOnly,
    };
    let read = |chain: &[&str]| described::<Served>(chain);

    let served = read(&[&base, &site, "listen=127.0.0.1:2"]).unwrap();
    let expected = Served {
        listen: "127.0.0.1:2".into(),
        allow: vec!["c:3".into()],
        forwards: [
            ("db".into(), thing("db:1", "db:2")),
            ("web".into(), thing("web:1", "web:9")),
        ]
        .into(),
    };
    assert_eq!(served, expected);
    // The other way round, the first file has the last word.
    let served = read(&[&site, &base, "forwards.db.to=db:2"]).unwrap();
    assert_eq!(served.allow, ["a:1", "b:2"]);
    assert_eq!(served.forwards["web"], thing("web:1", "web:2"));

    let served = read(&[
        &base,
        "-forwards.web",
        "+forwards.cache={listen='c:1',to='c:2'}",
        "~forwards.cache.to=c:3",
        "allow=[\"only:1\"]",
        "-allow",
    ]);
    let expected = Served {
        listen: "127.0.0.1:1".into(),
        allow: Vec::new(),
        forwards: [("cache".into(), thing("c:1", "c:3"))].into(),
    };
    assert_eq!(served.unwrap(), expected);

    // Each of these says what it found, after the argument that asked.
    for (wrong, said) in [
        ("+listen=x", "`+listen=x`: something is at `listen` already"),
        (
            "~forwards.wbe.to=x",
            "`~forwards.wbe.to=x`: nothing is at `forwards.wbe.to`",
        ),
        ("~missing=x", "`~missing=x`: nothing is at `missing`"),
        (
            "-forwards.db",
            "`-forwards.db`: nothing is at `forwards.db`",
        ),
        (
            "listen.inside=x",
            "`listen.inside=x`: `listen` is a value, and `listen.inside` cannot be in it",
        ),
    ] {
        let error = read(&[&base, wrong]).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Operation);
        assert_eq!(error.message(), said);
    }
    // An operation that comes too early finds nothing.
    assert_eq!(
        read(&["~listen=x", &base]).unwrap_err().kind(),
        ErrorKind::Operation
    );
}

/// A list holds plain values. Things that have keys cannot be merged as a
/// list, so a file or an operation that gives them as one is refused, and
/// is told how they are written.
#[test]
fn a_list_of_things_that_have_keys_is_refused() {
    let case = Case::new("list");
    let listed = case.file(
        "listed.toml",
        "listen = 'x'\n\n[[forwards]]\nlisten = 'a'\nto = 'b'\n",
    );
    let wrong = described::<Served>([&listed]).unwrap_err();
    assert_eq!(wrong.kind(), ErrorKind::Deserialize);
    assert!(
        wrong
            .message()
            .starts_with(&format!("{listed}: `forwards`: a list holds plain values"))
    );
    assert!(wrong.message().ends_with("\n3 | [[forwards]]"), "{wrong}");
    let inline = "forwards=[{listen='a',to='b'}]";
    let wrong = described::<Served>(["listen=x", inline]).unwrap_err();
    assert_eq!(wrong.kind(), ErrorKind::Deserialize);
    assert!(
        wrong
            .message()
            .starts_with(&format!("`{inline}`: a list holds plain values")),
        "{wrong}"
    );

    // Nested tables keep their full parent key path in the refusal.
    let nested = case.file("nested.toml", "[outer.inner]\nitems = [{ a = 1 }]\n");
    let wrong = described::<Served>([&nested]).unwrap_err();
    assert_eq!(wrong.kind(), ErrorKind::Deserialize);
    assert!(
        wrong.message().starts_with(&format!(
            "{nested}: `outer.inner.items`: a list holds plain values"
        )),
        "{wrong}"
    );
    assert!(
        wrong.message().ends_with("\n2 | items = [{ a = 1 }]"),
        "{wrong}"
    );
    let nested_op = "outer={inner={items=[{a=1}]}}";
    let wrong = described::<Served>([nested_op]).unwrap_err();
    assert_eq!(wrong.kind(), ErrorKind::Deserialize);
    assert!(
        wrong.message().starts_with(&format!(
            "`{nested_op}`: `outer.inner.items`: a list holds plain values"
        )),
        "{wrong}"
    );

    // A struct cannot be read from a positional list either.
    let positional = case.file("positional.toml", "listen = 'x'\nforwards.a = ['a', 'b']\n");
    let wrong = described::<Served>([&positional]).unwrap_err();
    assert_eq!(wrong.kind(), ErrorKind::Deserialize);
    assert!(
        wrong.message().starts_with(&format!(
            "{positional}: `forwards.a`: invalid type: sequence"
        )),
        "{wrong}"
    );
    let wrong = described::<Described>(["inner=[-3, []]"]).unwrap_err();
    assert_eq!(wrong.kind(), ErrorKind::Deserialize);
    assert!(
        wrong
            .message()
            .starts_with("`inner=[-3, []]`: `inner`: invalid type: sequence"),
        "{wrong}"
    );

    // Conversely, a table cannot be read as a list or tuple.
    let table_as_list = case.file("table_as_list.toml", "listen = 'x'\n[allow]\na = 'y'\n");
    let wrong = described::<Served>([&table_as_list]).unwrap_err();
    assert_eq!(wrong.kind(), ErrorKind::Deserialize);
    assert!(
        wrong
            .message()
            .starts_with(&format!("{table_as_list}: `allow`: invalid type: map")),
        "{wrong}"
    );
}

/// A path that has no root starts where it is written: at the folder of
/// the file that gives it, whichever file of the chain that is, or at the
/// folder that the command works in when an operation gives it, alone or
/// in a list, which may be in a list. A path that has a root is left as it
/// is.
#[test]
fn a_path_starts_where_it_is_written() {
    #[derive(Debug, Deserialize)]
    struct Paths {
        #[serde(deserialize_with = "clic::path")]
        first: PathBuf,
        second: clic::Path,
        typed: clic::Path,
        rooted: clic::Path,
        optional: Option<clic::Path>,
        listed: Vec<Vec<clic::Path>>,
        #[serde(default)]
        mapped: BTreeMap<String, clic::Path>,
    }
    let case = Case::new("paths");
    let first = case.file(
        "first.toml",
        "first = 'here'\nsecond = 'replaced'\nmapped.a = 'in-first'\n",
    );
    let second = case.file(
        "sub/second.toml",
        "second = '../up/there'\nrooted = '/etc/hosts'\noptional = 'opt'\n\
         listed = [['near', '/far'], []]\nmapped.b = 'in-second'\n",
    );
    let read: Paths = described([&first, &second, "typed=work/out", "mapped.c=in-op"]).unwrap();
    assert_eq!(read.first, case.0.join("here"));
    assert_eq!(read.second, case.0.join("sub/../up/there"));
    assert_eq!(read.typed, env::current_dir().unwrap().join("work/out"));
    assert_eq!(read.rooted, Path::new("/etc/hosts"));
    assert_eq!(
        read.optional,
        Some(clic::Path::from(case.0.join("sub/opt")))
    );
    let listed = [
        clic::Path::from(case.0.join("sub/near")),
        clic::Path::from("/far"),
    ];
    assert_eq!(read.listed, [listed.into(), Vec::new()]);
    assert_eq!(read.mapped["a"], case.0.join("in-first"));
    assert_eq!(read.mapped["b"], case.0.join("sub/in-second"));
    assert_eq!(read.mapped["c"], env::current_dir().unwrap().join("in-op"));
    let read: Paths =
        described([&first, &second, "typed=x", "listed=[['out']]", "-optional"]).unwrap();
    assert_eq!(read.optional, None);
    let out = clic::Path::from(env::current_dir().unwrap().join("out"));
    assert_eq!(read.listed, [[out]]);

    // `clic::written` exposes the raw string and base folder apart, and rejects non-strings.
    #[derive(Debug, PartialEq, Deserialize)]
    struct Written {
        #[serde(deserialize_with = "clic::written")]
        from_file: (String, Option<PathBuf>),
        #[serde(deserialize_with = "clic::written")]
        from_op: (String, Option<PathBuf>),
    }
    let notes = case.file("sub/notes.toml", "from_file = 'rel/item'\n");
    let read: Written = described([&notes, "from_op=arg/item"]).unwrap();
    assert_eq!(
        read.from_file,
        ("rel/item".into(), Some(case.0.join("sub")))
    );
    assert_eq!(
        read.from_op,
        ("arg/item".into(), Some(env::current_dir().unwrap()))
    );
    let bad = case.file(
        "bad_written.toml",
        "from_file = ['a', '/etc']\nfrom_op = 'x'\n",
    );
    assert!(described::<Written>([&bad]).is_err());

    // Non-UTF-8 directory paths pass through losslessly on Unix.
    #[cfg(unix)]
    {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        let dir = case.0.join(OsStr::from_bytes(b"dir-\xff-raw"));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("cfg.toml");
        fs::write(&file, "from_file = 'leaf'\nfrom_op = 'x'\n").unwrap();
        let read: Written = described([&file]).unwrap();
        assert_eq!(read.from_file, ("leaf".into(), Some(dir.clone())));

        #[derive(Debug, Deserialize)]
        struct OnePath {
            #[serde(deserialize_with = "clic::path")]
            from_file: PathBuf,
            #[serde(rename = "from_op")]
            _ignored: String,
        }
        let read: OnePath = described([&file]).unwrap();
        assert_eq!(read.from_file, dir.join("leaf"));
    }
}

/// What is wrong is said after the file or the argument that wrote it,
/// with the keys that lead to it, and the line of a file. An operation
/// whose value is not what its key takes says what the key takes. A file
/// whose name looks like an operation is given with its folder.
#[test]
fn what_is_wrong_is_said_with_its_place() {
    let case = Case::new("wrong");
    let file = case.file(
        "served.toml",
        "listen = 'x'\n\n[forwards.web]\nlisten = 'a'\ntoo = 'b'\n",
    );
    let read = |chain: &[&str]| described::<Served>(chain).unwrap_err();

    let unknown = read(&[&file]);
    assert_eq!(unknown.kind(), ErrorKind::Deserialize);
    let _: &dyn std::error::Error = &unknown;
    assert!(
        unknown
            .message()
            .starts_with(&format!("{file}: `forwards.web`: unknown field `too`"))
    );
    assert!(unknown.message().ends_with("\n5 | too = 'b'"), "{unknown}");
    let missing = read(&[&file, "-forwards.web.too"]);
    assert_eq!(missing.kind(), ErrorKind::Deserialize);
    assert_eq!(
        missing.to_string(),
        format!("{file}: `forwards.web`: missing field `to`\n3 | [forwards.web]")
    );
    let top_missing = read(&["allow=[]"]);
    assert_eq!(top_missing.kind(), ErrorKind::Deserialize);
    assert_eq!(top_missing.message(), "missing field `listen`");
    assert_eq!(
        read(&["listen=x", "forwards.web.kind=rw"]).message(),
        "`forwards.web.kind=rw`: `forwards.web.kind`: unknown variant `rw`, expected \
         `read-only` or `read-write`"
    );
    let typed = described::<Described>(["count=many"]).unwrap_err();
    assert_eq!(typed.kind(), ErrorKind::Deserialize);
    assert_eq!(
        typed.message(),
        "`count=many`: `count`: invalid value: string \"many\", expected u32"
    );
    let in_file = case.file("typed.toml", "listen = 5\n");
    let typed = read(&[&in_file]);
    assert_eq!(typed.kind(), ErrorKind::Deserialize);
    assert!(
        typed
            .message()
            .starts_with(&format!("{in_file}: `listen`: invalid type: integer `5`"))
    );
    assert!(typed.message().ends_with("\n1 | listen = 5"), "{typed}");

    // Keys containing dots are quoted in error paths so nesting stays unambiguous.
    let dotted = case.file("dotted.toml", "[env]\n\"A.B\" = 1\n");
    let wrong = described::<Described>([&dotted]).unwrap_err();
    assert_eq!(wrong.kind(), ErrorKind::Deserialize);
    assert!(
        wrong.message().starts_with(&format!(
            "{dotted}: `env.\"A.B\"`: invalid type: integer `1`"
        )),
        "{wrong}"
    );

    // A file that is not there, and one whose name has a `=`.
    let nowhere = read(&["./listen=x"]);
    assert_eq!(nowhere.kind(), ErrorKind::Io);
    assert!(nowhere.message().starts_with("./listen=x: "), "{nowhere}");
    let broken = case.file("broken.toml", "listen = \n");
    let syntax = read(&[&broken]);
    assert_eq!(syntax.kind(), ErrorKind::Syntax);
    assert!(
        syntax.message().starts_with(&format!("{broken}: "))
            && syntax.message().contains("1 | listen =")
    );
}

/// Enum variants given as a table validate unit payloads and keep the variant
/// key and origin in errors.
#[test]
fn enum_variants_validate_payloads_and_report_their_place() {
    #[derive(Debug, PartialEq, Deserialize)]
    struct WithInput {
        input: Input,
    }
    let case = Case::new("enum");

    // Unit variant accepts a string or an empty table.
    let empty = case.file("empty.toml", "[input.nothing]\n");
    assert_eq!(
        described::<WithInput>([&empty]).unwrap().input,
        Input::Nothing
    );
    assert_eq!(
        described::<WithInput>(["input=nothing"]).unwrap().input,
        Input::Nothing
    );

    // Unit variant refuses non-empty tables, lists, and scalars.
    let populated = case.file("populated.toml", "[input.nothing]\nbogus = 1\n");
    let wrong = described::<WithInput>([&populated]).unwrap_err();
    assert_eq!(wrong.kind(), ErrorKind::Deserialize);
    assert_eq!(
        wrong.to_string(),
        format!("{populated}: `input.nothing`: expected empty table\n1 | [input.nothing]")
    );
    let scalar = case.file("scalar.toml", "input = { nothing = 42 }\n");
    let wrong = described::<WithInput>([&scalar]).unwrap_err();
    assert_eq!(wrong.kind(), ErrorKind::Deserialize);
    assert!(
        wrong.message().starts_with(&format!(
            "{scalar}: `input.nothing`: invalid type: integer `42`"
        )),
        "{wrong}"
    );
    let wrong = described::<WithInput>(["input.nothing=extra"]).unwrap_err();
    assert_eq!(wrong.kind(), ErrorKind::Deserialize);
    assert!(
        wrong
            .message()
            .starts_with("`input.nothing=extra`: `input.nothing`: invalid type: string"),
        "{wrong}"
    );
    let wrong = described::<WithInput>(["input={nothing=[1]}"]).unwrap_err();
    assert_eq!(wrong.kind(), ErrorKind::Deserialize);
    assert!(
        wrong
            .message()
            .starts_with("`input={nothing=[1]}`: `input.nothing`: invalid type: sequence"),
        "{wrong}"
    );

    // Variant errors keep the variant key and blame the file that wrote the variant.
    let bad_field = case.file(
        "bad_field.toml",
        "[input.terminal]\nrows = 'bad'\ncolumns = 80\n",
    );
    let wrong = described::<WithInput>([&bad_field]).unwrap_err();
    assert_eq!(wrong.kind(), ErrorKind::Deserialize);
    assert!(
        wrong.message().starts_with(&format!(
            "{bad_field}: `input.terminal.rows`: invalid type: string \"bad\""
        )),
        "{wrong}"
    );
    assert!(wrong.message().ends_with("\n2 | rows = 'bad'"), "{wrong}");

    let base = case.file("base.toml", "[input]\n");
    let missing = case.file("missing.toml", "[input.terminal]\nrows = 24\n");
    let wrong = described::<WithInput>([&base, &missing]).unwrap_err();
    assert_eq!(wrong.kind(), ErrorKind::Deserialize);
    assert_eq!(
        wrong.to_string(),
        format!("{missing}: `input.terminal`: missing field `columns`\n1 | [input.terminal]")
    );

    let unknown = case.file("unknown.toml", "[input.bogus]\n");
    let wrong = described::<WithInput>([&base, &unknown]).unwrap_err();
    assert_eq!(wrong.kind(), ErrorKind::Deserialize);
    assert!(
        wrong
            .message()
            .starts_with(&format!("{unknown}: `input`: unknown variant `bogus`")),
        "{wrong}"
    );
    assert!(wrong.message().ends_with("\n1 | [input.bogus]"), "{wrong}");
}

/// A visitor that requests raw bytes receives `visit_bytes` for typed values.
#[test]
fn typed_values_visit_bytes_for_byte_deserializers() {
    #[derive(Debug, PartialEq)]
    struct BytesOnly(Vec<u8>);

    impl<'de> Deserialize<'de> for BytesOnly {
        fn deserialize<D: serde::Deserializer<'de>>(data: D) -> Result<Self, D::Error> {
            struct BytesVisitor;
            impl serde::de::Visitor<'_> for BytesVisitor {
                type Value = BytesOnly;

                fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                    f.write_str("raw bytes")
                }

                fn visit_bytes<E: serde::de::Error>(self, v: &[u8]) -> Result<Self::Value, E> {
                    Ok(BytesOnly(v.to_vec()))
                }
            }
            data.deserialize_bytes(BytesVisitor)
        }
    }

    #[derive(Debug, PartialEq, Deserialize)]
    struct Raw {
        data: BytesOnly,
    }

    let read: Raw = described(["data=hello"]).unwrap();
    assert_eq!(read.data, BytesOnly(b"hello".to_vec()));
}

/// Quoted keys may contain `=`, `.`, spaces, or be empty in all four
/// operations.
#[test]
fn quoted_keys_work_in_operations() {
    #[derive(Debug, PartialEq, Deserialize)]
    struct Map {
        env: BTreeMap<String, String>,
    }

    let read: Map = described([
        r#"env."a=b"=first"#,
        r#"+env.'c=d'=second"#,
        r#"~env."a=b"=updated"#,
        r#"env.""=empty"#,
        r#"env."x.y"=dot"#,
        r#"-env.'c=d'"#,
    ])
    .unwrap();
    let expected: BTreeMap<String, String> = [("a=b", "updated"), ("", "empty"), ("x.y", "dot")]
        .map(|(k, v)| (k.into(), v.into()))
        .into();
    assert_eq!(read.env, expected);
}

/// Malformed inline TOML in an operation still falls back to a string when a
/// string is expected, but surfaces the actual TOML syntax error when a map,
/// struct, list, or table-form enum is expected.
#[test]
fn malformed_toml_operations_report_syntax_errors_for_tables_and_lists() {
    // Unquoted values starting with `[` or `{` keep working as strings.
    let served: Served = described(["listen=[::1]:80"]).unwrap();
    assert_eq!(served.listen, "[::1]:80");
    let served: Served = described(["listen={not a table}"]).unwrap();
    assert_eq!(served.listen, "{not a table}");

    // A malformed inline table targeting a struct surfaces the TOML syntax error.
    let bad_table = "forwards.web={listen='a' to='b'}";
    let wrong = described::<Served>(["listen=x", bad_table]).unwrap_err();
    assert_eq!(wrong.kind(), ErrorKind::Syntax);
    assert!(
        wrong
            .message()
            .starts_with(&format!("`{bad_table}`: `forwards.web`: ")),
        "{wrong}"
    );
    assert!(!wrong.message().contains("invalid type: string"), "{wrong}");

    // A malformed inline array targeting a list surfaces the TOML syntax error.
    let bad_list = "allow=['a', 'b'";
    let wrong = described::<Served>(["listen=x", bad_list]).unwrap_err();
    assert_eq!(wrong.kind(), ErrorKind::Syntax);
    assert!(
        wrong
            .message()
            .starts_with(&format!("`{bad_list}`: `allow`: ")),
        "{wrong}"
    );
    assert!(!wrong.message().contains("invalid type: string"), "{wrong}");

    // A malformed inline table targeting an enum surfaces the TOML syntax error.
    #[derive(Debug, Deserialize)]
    struct WithInput {
        #[allow(dead_code)]
        input: Input,
    }
    let bad_enum = "input={terminal={rows=24 columns=80}}";
    let wrong = described::<WithInput>([bad_enum]).unwrap_err();
    assert_eq!(wrong.kind(), ErrorKind::Syntax);
    assert!(
        wrong
            .message()
            .starts_with(&format!("`{bad_enum}`: `input`: ")),
        "{wrong}"
    );
    assert!(!wrong.message().contains("unknown variant"), "{wrong}");

    // An IPv6-like value passed where a struct is expected still reports type mismatch.
    let wrong = described::<Served>(["listen=x", "forwards.web=[::1]:80"]).unwrap_err();
    assert_eq!(wrong.kind(), ErrorKind::Deserialize);
    assert!(
        wrong
            .message()
            .starts_with("`forwards.web=[::1]:80`: `forwards.web`: invalid type: string"),
        "{wrong}"
    );
}
