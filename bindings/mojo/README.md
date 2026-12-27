# clic (Mojo)

Zero-dependency Mojo bindings for `clic` driven by compile-time struct reflection (`std.reflection`) and `libclic_ffi`: declare CLI arguments, environment variables, multi-format config files (TOML, JSON, YAML, or custom formats), and TTY-safe interactive prompts in one Mojo `struct`.

## Install

```bash
pip install x-tangent-lab-clic-mojo
```

Install alongside `mojo` or `mojo-compiler`. Platform wheels install `clic`'s Mojo sources and `libclic_ffi` directly into `mojo`'s default import path so `import clic` works without `-I` flags or `CLIC_FFI_LIB` (the standalone `sdist` compiles `libclic_ffi` automatically when a Rust toolchain is available).

## Scope

- **One schema (`@fieldwise_init struct`):** root options, nested structs, generic `Optional[T]` / `List[T]` / `Set[T]`, `Dict[String, V]` / `Map[V]` named collections, variadic `Tup[*Ts]` tuples, all 12 integer widths (`Int`..`Int128`, `UInt`..`UInt128`), `std.pathlib.Path` (literal) vs `clic.Path` (config-relative), unit and payload `ValueEnum[*Variants]`, positionals, unbounded variadic `Subcommand[*Variants]`, defaults, declarative bounds, custom `validate` callbacks, and docs live in one reflected Mojo struct.
- **Shared core engine:** uses `libclic_ffi` for layering, provenance comments (`--print-config`), starter templates (`--print-default-config`), JSON Schema export (`--print-schema`), shell completions (`--completions`), `Secret[T]` redaction and `*_FILE` secret loading, `Path` / `Written` relative resolution, option packs (`Verbosity`/`LogLevel`, `Color`, `Format`), scope/field source controls (`no_cli`, `no_config`, `no_env` + opt-ins), CLI argument remapping (`Remap`), `Meta` / `MetaFlag` prefixing/renames/disables, `overrides="bare"|"both"`, `ArcPointer`-owned `ConfigFormat` / `FormatSpec` and `Prompter` / `PrompterSpec` hooks, live re-prompting custom validators, typed `raises ClicError`, and direct `clic.validate(cli)`.

For the full specification, layer precedence order, and config discovery rules, see [`docs/spec.md`](https://github.com/x-tangent-lab/clic/blob/main/docs/spec.md) and [`docs/reference/cli-and-env.md`](https://github.com/x-tangent-lab/clic/blob/main/docs/reference/cli-and-env.md).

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
$ API_TOKEN=secret mojo svc.mojo -vv serve -p 9000 --mode safe --routes.web.target=127.0.0.1:80
debug "<redacted>" 9000 safe
$ mojo svc.mojo --print-default-config > svc.toml
$ mojo svc.mojo --completions bash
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
- **`clic.parse_from[Cli](args, env=..., *, command=None, options=ParseOptions(), cwd="", system_config_dir="", mock_prompts=None) -> Outcome[Cli]`**: Pure, non-exiting parse returning a 3-state `Outcome[Cli]` (`is_run()`, `is_exit()`, `is_err()`, `.value()`, `.err: ClicError`, `.unwrap() raises ClicError`).
- **`clic.check(cli, *, command=None) -> Optional[ClicError]`**: Non-throwing validation of a directly instantiated struct, returning structured `ClicError` (`kind`, `exit_code`, `message`, `issues`) on failure.
- **`clic.validate(cli, *, command=None) raises ClicError`**: Runs all declarative bounds, enum checks, cross-field relations, and custom `validate` callbacks on a directly instantiated struct, raising typed `ClicError` on failure.

### Field wrapper `Opt[T, ...]`
- **Traits & ergonomics:** conditionally conforms to `Equatable`, `Comparable`, `Writable`, and `Boolable` whenever `T` does; supports option packs (`Opt[Verbosity, ...]`, `Opt[Color, ...]`, `Opt[Format, ...]`) and `ValueEnum` newtype payloads.
- **CLI & naming:** `short`, `long`, `doc`, `help_heading`, `value_name`, `value_hint`, `positional`, `trailing`, `last`, `count`, `default_missing_value`, `delimiter`, `hidden`, `no_negate`, `choices` (comma-separated unit choice enum shorthand, compatible with `Optional`/`Secret`/`List`/`Set` wrappers).
- **Environment & sources:** `cli`, `config`, `env`, `env_opt_in`, `no_env`, `cli_only`, `config_only`, `env_only`, `no_cli`, `no_config`, `allow_cli`, `secret_file`; conflicting combinations are rejected at compile time.
- **Prompting:** `prompt=True`, `prompt_label="..."`, `prompt_confirm=True`, `no_prompt=True`.
- **Defaults & validation:** `default`, `default_empty`, `min`/`max`/`gt`/`lt`, `min_i128`/`max_i128`/`gt_i128`/`lt_i128`, `min_u128`/`max_u128`/`gt_u128`/`lt_u128`, `min_float`/`max_float`/`gt_float`/`lt_float`, `non_empty`, `min_len`/`max_len`, `unique`, `parse=my_parser`, `validate=my_fn`, `conflicts_with`, `requires`.

### Core types, packs, and hooks
- **Wrappers & containers:** `Secret[T]` (`.expose()`, redacted `Writable`), `clic.Path` (config-file-relative, `.as_os_path()`) vs `std.pathlib.Path` (literal), `Written` (`.text`, `.folder`, `.resolve()`), generic `Optional[T]` / `List[T]` / `Set[T]`, `Dict[String, V]`, `Map[V]` (`m[k]`, `k in m`, `get_ref`), `Seq[T]`, `Maybe[T]`, `Tup[*Ts]`, `ValueEnum[*Variants]` (`get_ref`), `Subcommand[*Variants, required=True]` (`get_ref`), `Flatten[S, no_cli=..., no_config=..., no_env=...]`, `ordered(map_or_dict, order) raises ClicError`.
- **Option packs:** `Verbosity` + ordered `LogLevel` (`QUIET`..`TRACE`), `Color` (`.use_color(is_terminal, env)`), `Format` (`TEXT`, `JSON`).
- **Config & hooks:** `Discover`, `Remap(...)`, `Meta` + `MetaFlag`, `ParseOptions`, `ConfigFormat` trait / `FormatSpec` (`FormatSpec(...)`, `.with_state(exts, ArcPointer(...), ...)`, `.from_format(ArcPointer(...))`), `Prompter` trait / `PrompterSpec` (`PrompterSpec(...)`, `.with_state(ArcPointer(...), ...)`, `.from_prompter(ArcPointer(...))`).
- **Errors & exit codes:** `ClicError` (`Equatable`, `Writable`), `Issue` (`Equatable`, `Writable`), `Warning`, `EXIT_OK`, `EXIT_ERROR`, `EXIT_USAGE`, `EXIT_FAILED`, `exit_exited(code)`, `exit_signaled(sig)`.

## Build, test & distribution

```bash
cargo build -p x-tangent-lab-clic-ffi --all-features
mojo -I bindings/mojo bindings/mojo/tests/test_clic.mojo
```

Compiled Mojo binaries (`mojo build -I bindings/mojo app.mojo -o dist/bin/app`) resolve `libclic_ffi` in this order (never checking CWD) and cache the loaded handle for the process lifetime:

1. `CLIC_FFI_LIB` environment variable (if set)
2. Statically linked / preloaded process symbols (`libclic_ffi.a` via `cargo build -p x-tangent-lab-clic-ffi --release`)
3. Executable-relative `<exe_dir>/libclic_ffi.{so,dylib}` and `<exe_dir>/../lib/libclic_ffi.{so,dylib}`
4. Package-relative directory beside `clic/ffi.mojo` (development runs)
