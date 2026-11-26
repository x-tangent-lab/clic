# cli-support

What the commands of the libraries share: reading the description that a command is given in a TOML file, and the status that a command ends with.

## Scope

A command that does its job from a file is started as `<name> <verb> <file>`, such as `greet say greeting.toml`. This is what every such command does before its job.

- Find the file among the arguments of the command, and say how the command is used when they are anything else.
- Read the file into the description that the caller names: any type that `serde` reads.
- Say which folder holds the file, from the root: where a path that the description gives without a root starts.
- Say what is wrong with a file, starting with its name: it cannot be read, or one of its lines is not what the description takes. That line is shown, with the key or the value that is wrong.
- Give the status that a command ends with when it runs a program: the code of the program, 128 plus the number of the signal that ended it, as in a shell, and 125 when the command could not do what it was asked, as `timeout` and `env` do.

## What it does not do

- Decide what a description means, or which keys it has. The type of the caller does.
- Read another format than TOML.
- Take options.

## What it must not know

Lane, or any command that uses it. It is given a name, a verb, arguments and a type.

## Requirements

None beyond the standard library.

## Examples

`cargo test` runs this example.

```rust
use std::error::Error;
use std::fs;

use serde::Deserialize;

/// What the file of a command named `greet` describes.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Greeting {
    word: String,
    times: u32,
}

fn main() -> Result<(), Box<dyn Error>> {
    let file = std::env::temp_dir().join("cli-support-greeting.toml");
    fs::write(&file, "word = \"hello\"\ntimes = 2\n")?;

    // The command was started as `greet say <file>`.
    let arguments = ["say".into(), file.clone().into_os_string()];
    let named = cli_support::file("greet", "say", arguments)?;
    let greeting: Greeting = cli_support::read(&named)?;
    assert_eq!((greeting.word.as_str(), greeting.times), ("hello", 2));

    // A path that the file gives without a root starts at its folder.
    assert_eq!(cli_support::folder(&named)?, std::env::temp_dir());

    // Started in another way, it says how it is used.
    let usage = cli_support::file("greet", "say", ["shout".into()]).unwrap_err();
    assert_eq!(usage, "usage: greet say <file>");

    // A key spelled wrong is shown with its line.
    fs::write(&file, "word = \"hello\"\ntime = 2\n")?;
    let wrong = cli_support::read::<Greeting>(&file).err().unwrap();
    assert!(wrong.starts_with(&format!("{}: ", file.display())));
    assert!(wrong.contains("2 | time = 2"));
    assert!(wrong.contains("unknown field `time`"));
    fs::remove_file(file)?;

    // A command that runs a program ends as a shell would.
    assert_eq!(cli_support::exited(3), 3);
    assert_eq!(cli_support::signaled(9), 137);
    assert_eq!(cli_support::FAILED, 125);
    Ok(())
}
```
