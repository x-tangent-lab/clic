# clic (Mojo)

Zero-dependency Mojo bindings for `clic` driven by compile-time struct reflection (`std.reflection`) and `libclic_ffi`: declare CLI arguments, environment variables, multi-format config files (TOML, JSON, YAML, or custom formats), and TTY-safe interactive prompts in one Mojo `struct`.

## Scope

- **One schema (`@fieldwise_init struct`):** root options, nested structs, `Map[V]` named collections, variadic `Tup[*Ts]` tuples, unit and payload `ValueEnum[*Variants]`, positionals, unbounded variadic `Subcommand[*Variants]`, defaults, declarative bounds, custom `validate` callbacks, and docs live in one reflected Mojo struct.
- **Full Rust parity:** shares `clic`'s exact layering engine, provenance comments (`--print-config`), starter templates (`--print-default-config`), shell completions (`--completions`), `Secret[T]` redaction, `Path` / `Written` relative resolution, option packs (`Verbosity`/`LogLevel`, `Color`, `Format`), scope/field source controls (`no_cli`, `no_config`, `no_env` + opt-ins), CLI argument remapping (`Remap`), `Meta` / `MetaFlag` prefixing/renames/disables, `overrides="bare"|"both"`, custom `FormatSpec`, custom `PrompterSpec`, live re-prompting custom validators, typed `ClicError`, and direct `clic.validate(cli)`.

**Precedence (lowest → highest):** schema defaults → opt-in discovered config files (`system` → `user` → `walk_up` → `local`) → explicit `<PREFIX>_CONFIG` and `-c`/`--config` files → environment variables → CLI arguments → TTY interactive prompts.

## Examples

### 1. Multi-format config, env vars, CLI overrides, option packs, secrets, and subcommands

```mojo
import clic
from clic import (
    ClicCommand,
    ClicSubcommand,
    Color,
    Command,
    Discover,
    Map,
    Opt,
    Secret,
    Subcommand,
    SubcommandInfo,
    Verbosity,
)


@fieldwise_init
struct Route(Copyable, Deinitable, Defaultable):
    var target: Opt[String, non_empty=True]  # declarative constraint
    var tls: Bool


@fieldwise_init
struct Serve(Copyable, Deinitable, Defaultable, ClicSubcommand):
    var port: Opt[UInt16, short="p", min=1, max=65535, default=UInt16(8080)]  # short flag, bounds, default
    var mode: Opt[String, choices="fast,safe", default="fast"]  # unit choice enum
    var routes: Opt[Map[Route], default_empty=True]  # named map of nested structs

    @staticmethod
    def clic_subcommand() -> SubcommandInfo:
        return SubcommandInfo(about="Run the server.")


@fieldwise_init
struct Status(Copyable, Deinitable, Defaultable, ClicSubcommand):
    @staticmethod
    def clic_subcommand() -> SubcommandInfo:
        return SubcommandInfo(about="Check service status.")


@fieldwise_init
struct Cli(Copyable, Deinitable, Defaultable, ClicCommand):
    var verbosity: Verbosity  # standard option pack (-v/-q/--verbosity)
    var color: Color  # standard color pack (--color auto|always|never)
    var token: Opt[Secret[String], env="API_TOKEN"]  # redacted secret bound to env
    var cmd: Subcommand[Serve, Status]  # variadic typed subcommand dispatch

    @staticmethod
    def clic_command() -> Command:
        return Command(
            name="svc",
            version="1.0.0",
            about="Example service CLI.",
            discover=Discover(user=True, local=True),  # opt-in config discovery
        )


def main() raises:
    var cli = clic.parse[Cli]()
    if cli.cmd.is_a[Serve]():
        var serve = cli.cmd.get[Serve]()
        print(cli.verbosity.level, cli.token.value, serve.port.value, serve.mode.value)
```

```text
$ API_TOKEN=secret mojo -I mojo svc.mojo -vv serve -p 9000 --mode safe --routes.web.target=127.0.0.1:80
debug "<redacted>" 9000 safe
$ mojo -I mojo svc.mojo --print-default-config > svc.toml
$ mojo -I mojo svc.mojo --completions bash
```

### 2. Payload value enums, tuples, and live custom validation

```mojo
import clic
from clic import ClicCommand, ClicVariant, Command, Opt, Tup, ValueEnum, VariantInfo


@fieldwise_init
struct Local(Copyable, Deinitable, Defaultable):  # unit variant (0 fields)
    pass


@fieldwise_init
struct Remote(Copyable, Deinitable, Defaultable, ClicVariant):  # single-value newtype variant
    var url: String

    @staticmethod
    def clic_variant() -> VariantInfo:
        return VariantInfo(newtype=True)


@fieldwise_init
struct Ssh(Copyable, Deinitable, Defaultable):  # multi-field struct variant
    var host: Opt[String, non_empty=True]
    var port: Opt[UInt16, min=1, max=65535, default=UInt16(22)]


def must_be_even(n: Int) raises:
    if n % 2 != 0:
        raise Error(String(n) + " must be even")


@fieldwise_init
struct Job(Copyable, Deinitable, Defaultable, ClicCommand):
    var workers: Opt[Int, min=2, max=16, validate=must_be_even]  # bounds + live custom validator
    var target: ValueEnum[Local, Remote, Ssh]  # algebraic payload value enum
    var pair: Opt[Tup[String, Int], default=Tup[String, Int]((String("a"), 1))]  # fixed-length tuple

    @staticmethod
    def clic_command() -> Command:
        return Command(name="job", interactive=True)  # TTY-safe interactive prompting
```

Directly instantiated structs run all declarative, enum, cross-field, and custom checks via `clic.validate(job)`.

## API Reference

### Entrypoints & command configuration
- **`ClicCommand` / `Command(...)`**: Optional trait declaring command metadata in one place on the CLI struct (`name`, `version`, `about`, `env_prefix`, `no_env`, `no_cli`, `no_config`, `remaps`, `strict_env`, `discover`, `config_name`, `interactive`, `redacted`, `overrides`, `meta`).
- **`ClicSubcommand` / `SubcommandInfo(name=..., about=..., no_cli=..., no_config=..., no_env=..., remaps=...)`**: Optional trait configuring a subcommand (or nested section) struct's CLI name, help summary, default source disables, and CLI remaps.
- **`ClicVariant` / `VariantInfo(name=..., about=..., newtype=...)`**: Optional trait configuring a value-enum variant struct.
- **`clic.parse[Cli](*, command=None, options=ParseOptions()) -> Cli`**: Process entrypoint reading `sys.argv[1:]`, process env, and config files; handles meta-actions (`--help`, `--version`, `--print-config`, `--print-default-config`, `--completions`), prints warnings/errors to `stderr`, and exits with standardized `clic` exit codes.
- **`clic.parse_details[Cli](*, command=None, options=ParseOptions()) -> Parsed[Cli]`**: Same as `parse`, returning `Parsed[Cli]` (`value`, `files`, `warnings`).
- **`clic.parse_from[Cli](args, env=..., *, command=None, options=ParseOptions(), cwd="", system_config_dir="", mock_prompts=None) -> Outcome[Cli]`**: Pure, non-exiting parse returning a 3-state `Outcome[Cli]` (`is_run()`, `is_exit()`, `is_err()`, `.err: ClicError`, `.unwrap() raises`).
- **`clic.check(cli, *, command=None) -> Optional[ClicError]`**: Non-throwing validation of a directly instantiated struct, returning structured `ClicError` (`kind`, `exit_code`, `message`, `issues`) on failure.
- **`clic.validate(cli, *, command=None) raises`**: Runs all declarative bounds, enum checks, cross-field relations, and custom `validate` callbacks on a directly instantiated struct, raising `Error` on failure.

### Field wrapper `Opt[T, ...]`
- **CLI & naming:** `short`, `long`, `doc`, `positional`, `count`, `hidden`, `choices` (comma-separated unit choice enum shorthand).
- **Environment & sources:** `cli`, `config`, `env`, `env_opt_in`, `no_env`, `cli_only`, `config_only`, `env_only`, `no_cli`, `no_config`, `allow_cli` (opt-in CLI secret passing); individual disables combine freely.
- **Prompting:** `prompt=True` (default label), `prompt_label="..."`, `no_prompt=True`.
- **Defaults & validation:** `default`, `default_empty`, `min`, `max`, `min_float`, `max_float`, `non_empty`, `validate=my_fn` (`def(T) raises -> None`; runs live during interactive prompting, parsing, and `clic.validate`), `conflicts_with`, `requires`.

### Core types, packs, and hooks
- **Wrappers & containers:** `Secret[T]` (`.expose()`, redacted `Writable`), `Path`, `Written` (`.text`, `.folder`, `.resolve()`), `Map[V]`, `Seq[T]`, `Maybe[T]`, `Tup[*Ts]`, `ValueEnum[*Variants]`, `Subcommand[*Variants, required=True]`, `Flatten[S]`, `ordered(map, order)`.
- **Option packs:** `Verbosity` + ordered `LogLevel` (`QUIET`..`TRACE`), `Color` (`.use_color(is_terminal, env)`), `Format` (`TEXT`, `JSON`).
- **Config & hooks:** `Discover`, `Remap(source, target, *, short="", exclusive=False)`, `Meta` + `MetaFlag` (`MetaFlag.default()`, `MetaFlag.disabled()`, `MetaFlag.rename("...")`), `ParseOptions`, `FormatSpec`, `PrompterSpec`.
- **Errors & exit codes:** `ClicError` (`.kind`, `.exit_code`, `.message`, `.issues`), `Issue`, `EXIT_OK`, `EXIT_ERROR`, `EXIT_USAGE`, `EXIT_FAILED`, `exit_exited(code)`, `exit_signaled(sig)`.

## Build & test

```bash
cargo build -p clic-ffi --all-features
mojo -I mojo mojo/tests/test_clic.mojo
```
