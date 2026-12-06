# clic

What commands share: reading the description that a command is given, from files and from its own arguments, and the status that a command ends with.

This describes the crate as it is on `main` on 5 December 2026.

## Scope

- It reads the description that a chain of arguments gives, into the type that the caller names: any type that `serde` reads.
- It tells a description where each of its paths was written, so that a path with no root starts there.
- It finds the verb of a command and the chain that follows it among its arguments, and says how the command is used when they are anything else.
- It says which arguments of a chain are files.
- It puts the things of a table in the order that a list of their names gives, for a description whose order matters.
- It says what is wrong after the file or the argument that wrote it, with the keys that lead to it and the line of a file.
- It gives the status that a command ends with when it runs a program.
- It does not decide what a description means, or which keys it has. The type of the caller does.
- It does not read another format than TOML.
- It does not take options: every argument of a chain is a file or an operation.
- It must not know any command that uses it. It is given a name, verbs, arguments and a type.

## Rules

### A chain of arguments

A command takes its description as a chain: any number of arguments, each a TOML file or an operation, applied from left to right.

```text
greet say base.toml friends.toml word=hello
```

- The arguments are applied, one after the other, to one tree of keys that starts empty.
- An argument finds only what the arguments before it left.
- The description is read once, from what the whole chain leaves. A file may then leave out what another argument gives.
- A chain may hold no argument. The description is then read from nothing, and every key it must have is missing.

### File or operation

- An argument is an operation when what stands before its first `=`, or after its `-`, is a path. Anything else is a file.
- A `+` or a `~` at the start of an argument is a sign, and the path starts after it.
- A path is the keys that lead to a value, joined by dots as TOML joins them, such as `people.ann.title`.
- A key is made of ASCII letters, digits, `_` and `-`, and holds at least one of them.
- A key that holds anything else stands between quotes, double or single. It ends at the next quote of the same kind, and nothing in it is escaped. Between quotes a key may be empty.
- No space stands in a path outside quotes: an argument written `key = value` is a file.
- A file whose name looks like an operation is given as `./name`.
- An argument such as `-path=value` is a file: what follows its `-` is not a path.
- An argument that holds no `=` and does not start with `-` is a file, with or without a sign.
- An argument such as `--word` is the operation that removes the key `-word`. It is refused when nothing is at that key, like any removal.
- An argument that is not UTF-8 is a file.

### A file

- A file is laid over what came before it.
- A table is merged with the table that has its key, key by key, as deep as the tables go.
- Anything else takes the place of what was there: a value, or a list.
- A table takes the place of a value or a list, and a value or a list takes the place of a table.
- A file holds plain TOML. The signs `+`, `~` and `-` exist in arguments only.
- A file that cannot be read is an error: the path of the file as it was given, then what the system says.
- A file that is not TOML is an error: the path of the file, then what TOML says, which shows the line.

### An operation

An operation changes what one path holds.

| Written | What it does | It is an error when |
|---|---|---|
| `path=value` | Puts the value at the path | a key on the way holds a value |
| `+path=value` | Puts it there as something new | something is at the path already, or a key on the way holds a value |
| `~path=value` | Puts it there as a change | nothing is at the path, or a key on the way holds a value |
| `-path` | Removes what is at the path | nothing is at the path, or a key on the way holds a value |

- `path=value` and `+path=value` make the tables on the way to the path when they are not there.
- `~path=value` and `-path` make nothing. When a key on the way is not there, they say `nothing is at` and the whole path, as they do when the last key is not there.
- `+path=value` on a path that holds something says `something is at` and the path, then `already`.
- A key on the way that holds a value or a list cannot hold another key. With `listen.inside=x` where `listen` is a text, the operation says: `listen` is a value, and `listen.inside` cannot be in it.
- The value of an operation takes the place of what was at the path, whole. A table that an operation gives is not merged with the table that was there. Only files merge.
- `~path=value` needs the exact path to be there. It refuses a key that no argument before it wrote, even when the description has a default for that key.
- `-path` removes whatever the path holds: a value, a list, or a table with all that is in it.
- An operation needs the folder that the command works in. When the system cannot say which it is, the operation is an error.
- Every error of an operation starts with the argument as it was typed, between backticks.

### The value of an operation

- The value is all that follows the first `=`. It may be empty, and it may hold another `=`.
- A value that starts with `"`, `'`, `[` or `{` and that is one whole TOML value is read as TOML: a text between quotes, a list between brackets, a table between braces.
- A value that starts with one of these and is not TOML is kept as it was typed.
- Any other value is kept as it was typed, and is read as what its key takes:
  - a text, as it is typed;
  - a number, whole or not, of the kind that the key takes;
  - `true` or `false`;
  - one character;
  - the name of one of the choices that the key takes.
- A typed value that is not what its key takes is refused with what the key takes, as in `invalid value: string "many", expected u32`, or `unknown variant` with the names that are expected.
- A key that takes any kind of value gets a typed value as a text.
- A key that takes a list or a table refuses a typed value. A list is written between brackets and a table between braces.
- So a text that is itself written like a TOML value, such as `[1]`, is given as a TOML text, between quotes.

### Lists and things that have keys

- A list holds plain values, and a later one replaces it whole.
- A list may hold lists.
- Things that have keys of their own are not written as a list, which a chain could not merge. Each is a table under a name, such as `[people.ann]`.
- A later file or operation then changes one of them, adds one or removes one.
- A list that holds a table, itself or in a list that it holds, is refused. That holds in a file, where tables written between double brackets are such a list, in the value of an operation, and in a table that an operation gives.
- The refusal says: a list holds plain values. Things that have keys are each written as a table with a name, such as `[forwards.web]`.
- In a file, the refusal names the key of the list and shows its line.

### Reading the description

- What the chain leaves is read into the type of the caller, as `serde` reads any format.
- A table gives a table of names and values, or a thing that has keys.
- Where the description takes a list, a table gives what its keys hold, in the order of the keys. The keys are sorted as texts are, byte by byte.
- That order says nothing. A description for which the order of its things matters has a key that gives it.
- A list gives its values, each read on its own.
- A key that takes one of several forms is given as a text, which names a form that holds nothing, or as a table that holds one key, which names the form and holds what the form takes. A table that holds no key or several is refused: a table that holds one key was expected.
- A key that the description does not have is an error when the type of the caller refuses unknown keys, as the `deny_unknown_fields` of `serde` does. A type that does not refuse them leaves such a key unread.
- A key that the description must have and that the chain does not give is an error.

### A path of the file system

- A path that has no root starts where it is written: at the folder of the file that gives it, whichever file of the chain that is, or at the folder that the command works in when an operation gives it.
- That holds for a path in a list too, and in a list that a list holds.
- A path that has a root is left as it is.
- The folder of a file has a root, even when the file was given without one. So has the path that comes out.
- The path is joined to the folder and nothing more: a `..` stays in it, and links are not looked at.
- A description marks such a key with `clic::path`. For a list of paths, it marks the type of what the list holds.
- `clic::written` gives the text and the folder apart, for a key that may hold a path or something else. The caller then decides.
- A marked key holds a text. Anything else there is refused.
- When the description is read from anything but a chain, the folder is not known. `clic::path` then gives the text as the path, and `clic::written` gives no folder.

### What is wrong

- An error is one text.
- It starts with where the wrong thing was written: the path of a file as it was given, or an argument between backticks.
- Then come the keys that lead to it, joined by dots and between backticks, then what is wrong.
- For a file, a second line shows the number of the line and the line itself, as in `5 | [people.ann]`.
- A key that the description does not have is shown where it is written. The keys before the message are those of the table that holds it.
- A value that is not what its key takes is shown where it is written, with its own key last. A value of a list has the line where that value starts.
- A key that is missing from a table is shown where the table was written: its line in a file, or the operation that made it. When several arguments wrote the table, that is the first of them.
- A key that is missing at the top of the description has no place: the error is the message alone, as in ``missing field `listen` ``.
- Three errors, as they are said:
  - `` `time=2`: unknown field `time`, expected one of `word`, `times`, `people`, `log` ``
  - `` `+times=3`: something is at `times` already ``
  - `` base.toml: `people.ann`: missing field `name` ``, then the line `5 | [people.ann]`

### The verb of a command

- `chain` is given the name of a command, its verbs, and its arguments without its own name.
- The first argument is one of the verbs, written exactly. `chain` gives that verb and the arguments that follow it, which are the chain.
- Anything else is an error that says how the command is used: no argument, or a first argument that is not a verb.
- For a command `greet` with the verbs `say` and `wave`, the error is `usage: greet say|wave [<file> | <operation>]...`.
- `files` gives the arguments of a chain that are files, in its order and as they were given. It does not look whether they are there.
- A command that goes on after it has read its description finds in `files` what to watch for a change.

### Things in an order

- A table has no order. `ordered` takes a table of things under names and a list of names, which may be absent.
- With a list, it gives the things in the order of the list.
- A thing that the list does not name is left out, and nothing says so.
- A name that is in the list twice is refused: it is in the order twice.
- A name that no thing has is refused: it is in the order, and nothing has that name.
- Without a list, a table of one thing gives it, and a table of none gives none.
- Without a list, a table of several things is refused: the names, then `are several, and nothing says their order`.

### The status of a command

- A command that runs a program ends with the code of the program.
- When a signal ended the program, the command ends with 128 plus the number of the signal, as a shell says it.
- When the command could not do what it was asked, it ends with 125, as `timeout` and `env` do.
- `exited` gives the status for a code. A code that is not between 0 and 255 gives 255.
- `signaled` gives the status for a signal. It is never more than 255.
- `FAILED` is 125.

## The library

A program that uses the crate can:

- Read a description from a chain into a type of its own, with `described`. What is wrong comes back as a text.
- Mark a key of its description as a path of the file system, with `path`, or ask for the text and the folder where it was written, with `written`. Both are named in the `deserialize_with` of `serde`.
- Find its verb and its chain among its arguments, with `chain`, and get the text that says how it is used.
- Get the files of a chain, with `files`.
- Put named things in the order that a list of names gives, with `ordered`.
- End as a shell would, with `exited`, `signaled` and `FAILED`.

The crate has one feature in `Cargo.toml`:

- `chain`, which is on by default: reading a description from files and arguments. It turns on `described` and `files`, and the dependency on `toml`.
- Without it, the crate depends on `serde` alone, and keeps `path`, `written`, the function `chain`, `ordered`, `exited`, `signaled` and `FAILED`.

## The command

The crate has no command.

## Requirements and limits

- The host needs nothing beyond the standard library.
- A key that holds a `=` cannot be written in an operation that gives a value: the path ends at the first `=`, quotes or not, and the argument is taken for a file. `-path` can remove such a key.
- A number that is typed in an operation is not read as TOML. A form that only TOML has, such as `1_000`, is refused there and read in a file.

## Files

- `src/lib.rs`: what a program calls. Its documentation is the README. It holds `described`, `chain`, `files`, `ordered` and the statuses.
- `src/chain.rs`: what a chain of arguments says. Each argument is a TOML file or an operation on one key, and they are applied in order to one tree.
- `src/reader.rs`: reads the tree that a chain leaves into a description, and says where what is wrong was written.
- `src/placed.rs`: a text with the place where it was written, for a description that holds a path.
- `tests/chain.rs`: a description read from a chain of files and operations.

## Tests

The README holds the example that the tests run: `cargo test` runs it with the documentation.

`tests/chain.rs` needs the feature `chain`. It checks these properties:

- **Read the same whichever way it is written.** One description holds one of each thing that a description is made of: texts, numbers, one of two words, a choice of names, a key that may be absent, a list of plain values, a table of names and values, a table in a table, a list of pairs, things that have keys, a form that holds keys, and a path. Its texts could be taken for something else: a number, a word of TOML, a list, a table, a quoted text. It is read the same as one file, as operations alone, and at every place where it can be cut in two, the start in a file and the rest in operations.
- **A chain is applied in order.** Two files are laid in one order, then in the other, and the last has the last word. A thing that has a name is changed where both files have it and added where one has it. A list of plain values is replaced whole. Things come in the order of their names. Each of the four operations does what it says, and each refusal has its exact text. An operation that comes before the file it needs finds nothing.
- **A list of things that have keys is refused.** In a file, with the key and the line. In an operation, with the argument.
- **A path starts where it is written.** In the first file, in a second file of another folder, in an operation, and in a list that a list holds, from a file and from an operation. A path that has a root is left as it is.
- **What is wrong is said with its place.** An unknown key with its line. A missing key with the line of its table, and with no place at the top. An unknown choice in an operation. A typed value that is not what its key takes. A value of the wrong kind in a file, with its line. A file that is not there, whose name holds a `=` and is given with `./`. A file that is not TOML, with its line.

## Decisions

- **A repository of its own, named `clic`.** On 5 December 2026 the owner moved the library to a repository of its own, "to make sure they are developped independently, with their initial spec", and named it: "clic (CLI + Config)". Until then the crate was named `cli-support`.
- **The library is frozen.** Nothing in the crate changes without the owner's yes: not to fix a bug, not to add a feature. Whoever finds something wrong or missing says what it is and what the change would be, and waits. The owner's rule of 26 November 2026: "those libraries should be stable from now on. do not make a change to those libraries without my approval (bug fixing, adding feature, etc)".
- **A command does its job from a description.** A crate that does a job is a library and a command, and the command does the job from a description that holds what the library is given, under the same names. The owner's decision of 25 November 2026. This crate is the one place where such a description is read.
- **The description is a chain.** The owner's design of 26 November 2026, because one TOML file for each call does not suit what changes at each call. The owner approved changing this crate for it.
- **Arguments are plain.** They are "just a list of strings, multiple toml / override can be chained". No `--` stands before a key. A `--` shorthand to give a command line was refused: "no, don't".
- **A file is laid over what came before.** Tables merge by key, and anything else replaces. The owner's choice of 26 November 2026.
- **The operations.** The owner's choices of 26 November 2026. `path=value` sets. `+path=value` "HAS TO create (otherwise error)". One operation only changes what is there, at the owner's request. `-path` removes, and removing what is not there is an error. The signs exist in arguments only, not inside a file.
- **No list of things that have keys.** Each is a table under a name, so that merging has one rule. With a list, "should we override ? or extend ?" has no answer. A list of plain values stays a list and is replaced whole. The owner's decision of 26 November 2026.
- **An order is written.** No order comes by a trick: "if there is an order to have, we have to make it explicit in the config file". A key lists the names in their order, such as a key `order` that holds "build" then "test". The owner's word on it: "fine".
- **Where a path starts.** The owner's words of 26 November 2026: "relative to the file it is in (or the working dir when passed as argument)".
- **A path in a list starts there too.** Since 29 November 2026, at the owner's "fix the bugs": each value of a list keeps where it was written, so a path in a list, or in a list that a list holds, starts at the folder of its file.

Not confirmed by the owner:

- The sign of the operation that only changes is `~`. The owner asked for the operation, and has not objected to the sign.
- The value of an operation is read as what its key takes, and as TOML when it is written as TOML.
- Things under names reach a description that takes a list in the order of their names.
- `~path=value` needs the exact path to be there, so it refuses a key that an earlier file left to its default.
- Without a list of names, one thing alone needs no order.

## Not built

Nothing is planned. All that the owner decided about the chain is built.

## Open

Nothing is open.
