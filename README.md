# clic

Reading the description that a command is given, from TOML files and from its own arguments.

## Scope

- Read the description that a chain of arguments gives, into the type that the caller names: any type that `serde` reads. The chain is made of TOML files and of operations on single keys, as the next section says.
- Tell a description where each of its paths was written, so that a path with no root starts there.
- Find the verb of a command and the chain that follows it among its arguments, and say how the command is used when they are anything else. Say which arguments of a chain are files.
- Put the things of a table in the order that a list of their names gives, for a description whose order matters.
- Say what is wrong after the file or the argument that wrote it, with the keys that lead to it and the line of a file.

## A chain of arguments

A command takes its description as a chain: any number of arguments, each a TOML file or an operation, applied from left to right.

```text
greet say base.toml friends.toml word=hello
```

**A file** is laid over what came before it. A table is merged with the table that has its key, key by key. Anything else takes the place of what was there: a value, or a list.

**An operation** changes what one path holds. A path is the keys that lead to a value, joined by dots as TOML joins them, such as `people.ann.title`. A key that holds anything but letters, digits, `_` and `-` stands between quotes.

| Written | What it does | It is an error when |
|---|---|---|
| `path=value` | Puts the value at the path | never |
| `+path=value` | Puts it there as something new | something is at the path already |
| `~path=value` | Puts it there as a change | nothing is at the path |
| `-path` | Removes what is at the path | nothing is at the path |

- **File or operation.** An argument is an operation when it starts with a path (after an optional `+` or `~`) followed by `=`, or starts with `-` followed by a path. Anything else is a file. A file whose name looks like an operation is given as `./name`.
- **The value of an operation** is read as what its key takes: a text as it is typed, a number, `true` or `false`. A value that is written in TOML is read as TOML: a text between quotes, a list between brackets, a table between braces.
- **A list holds plain values**, and a later one replaces it whole. Things that have keys of their own are not written as a list, which a chain could not merge: each is a table under a name, such as `[people.ann]`, read into a `BTreeMap`. A later file or operation then changes one of them, adds one or removes one. A description for which their order matters also has a key that lists their names, passed to `clic::ordered`.
- **A path of the file system** that has no root starts where it is written: at the folder of the file that gives it, whichever file of the chain that is, or at the folder that the command works in when an operation gives it. That holds for paths inside `Option`, lists, and maps too. Use `clic::Path` directly as the field or element type, or mark a `PathBuf` field with `clic::path` (`clic::written` returns the raw string and folder apart).
- **Read once.** The description is read from what the whole chain leaves, so a file may leave out what another argument gives. A key that the description does not have is an error.

## What it does not do

- Decide what a description means, or which keys it has. The type of the caller does.
- Read another format than TOML.
- Take options: every argument of a chain is a file or an operation.
- Preserve typed CLI scalars or `clic::Path`/`clic::path`/`clic::written` base folders across `serde` attributes that buffer via `deserialize_any` (`#[serde(flatten)]`, internally tagged, and untagged enums).

## What it must not know

Any command or project that uses it. It is given a name, verbs, arguments and a type.

## Requirements

- **Dependencies:** `serde`, and `toml` when the default `chain` feature is enabled.
- **Host:** None beyond the Rust standard library.

## Examples

`cargo test` runs this example.

```rust
use std::collections::BTreeMap;
use std::error::Error;
use std::fs;
use std::path::PathBuf;

use serde::Deserialize;

/// What a command named `greet` is given.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Greeting {
    word: String,
    times: u32,
    /// The people to greet, each under a name in a file.
    people: BTreeMap<String, Person>,
    /// Where it writes what it said.
    log: clic::Path,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Person {
    name: String,
    title: Option<String>,
}

fn main() -> Result<(), Box<dyn Error>> {
    let folder = std::env::temp_dir().join(format!("clic-{}", std::process::id()));
    fs::create_dir_all(&folder)?;
    let base = folder.join("base.toml");
    let file = "word = \"hello\"\ntimes = 1\nlog = \"said.log\"\n\n\
                [people.ann]\nname = \"Ann\"\n\n[people.bob]\nname = \"Bob\"\n";
    fs::write(&base, file)?;
    let base = base.to_str().ok_or("the folder has a name that is not text")?;

    // The command was started as
    // `greet say base.toml times=2 ~people.ann.name=Anna -people.bob ...`.
    let chain = [
        base,
        "times=2",
        // A change: Ann is there. Her title is new, which `~` would refuse.
        "~people.ann.name=Anna",
        "people.ann.title=Dr",
        "-people.bob",
        "+people.cy={ name = \"Cy\" }",
    ];
    let greeting: Greeting = clic::described(chain)?;
    assert_eq!((greeting.word.as_str(), greeting.times), ("hello", 2));
    let greeted: Vec<_> = greeting
        .people
        .iter()
        .map(|(id, one)| (id.as_str(), one.name.as_str(), one.title.as_deref()))
        .collect();
    assert_eq!(
        greeted,
        [("ann", "Anna", Some("Dr")), ("cy", "Cy", None)]
    );
    // The file gave the path, which starts at the folder of that file.
    assert_eq!(greeting.log, folder.join("said.log"));

    // What is wrong is said after the argument or the file that wrote it.
    let wrong = clic::described::<Greeting>([base, "time=2"]).unwrap_err();
    let said = "`time=2`: unknown field `time`, expected one of `word`, `times`, `people`, `log`";
    assert_eq!(wrong.kind(), clic::ErrorKind::Deserialize);
    assert_eq!(wrong.message(), said);
    let wrong = clic::described::<Greeting>([base, "+times=3"]).unwrap_err();
    assert_eq!(wrong.kind(), clic::ErrorKind::Operation);
    assert_eq!(wrong.message(), "`+times=3`: something is at `times` already");
    let wrong = clic::described::<Greeting>([base, "-people.ann.name"]).unwrap_err();
    let said = format!("{base}: `people.ann`: missing field `name`\n5 | [people.ann]");
    assert_eq!(wrong.kind(), clic::ErrorKind::Deserialize);
    assert_eq!(wrong.to_string(), said);
    fs::remove_dir_all(&folder)?;

    // A command finds which of its verbs it is given and the chain after
    // it, and the files that it may watch for a change.
    let (verb, chain) = clic::chain("greet", &["say", "wave"], ["say", base, "times=2"])?;
    assert_eq!(verb, "say");
    assert_eq!(clic::files(&chain), [PathBuf::from(base)]);
    let usage = clic::chain("greet", &["say", "wave"], ["shout"]).unwrap_err();
    assert_eq!(usage.kind(), clic::ErrorKind::Usage);
    assert_eq!(usage.message(), "usage: greet say|wave [<file> | <operation>]...");

    // Things whose order matters come as a table and a list of their names.
    let steps = [("wave", 1), ("bow", 2)].map(|(name, step)| (name.to_owned(), step));
    let order = Some(vec!["wave".to_owned(), "bow".to_owned()]);
    assert_eq!(clic::ordered(steps.into(), order)?, [1, 2]);
    Ok(())
}
```
