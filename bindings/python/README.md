# clic (Python)

Zero-dependency Python bindings for `clic` backed by `libclic_ffi`: declare CLI arguments, environment variables, multi-format config files (TOML, JSON, YAML, or custom formats), and TTY-safe interactive prompts in one Python `@dataclass`.

## Install

```bash
pip install x-tangent-lab-clic
```

The package imports as `import clic` and bundles `libclic_ffi` inside platform wheels (and compiles it automatically from the standalone `sdist` when a Rust toolchain is available).

## Scope

- **One schema (`@clic.command`):** root options, nested dataclasses, `dict[str, T]` named collections, `set[T]` / `frozenset[T]`, fixed-length and variadic `tuple[T, ...]`, string `Literal[...]`, PEP 695 `type` aliases, built-in stdlib leaf types (`UUID`, `Decimal`, `ipaddress.*`, `datetime.*` including duration strings for `timedelta`), unit and payload value enums, positionals, arbitrarily nested subcommands, defaults, declarative constraints, custom validators, and docstrings live in one dataclass.
- **Typed & packaged:** ships PEP 561 `py.typed`, `@dataclass_transform` metadata, optional `ClicCommand` typed base mixin, `ErrorKind` / `WarningKind` `StrEnum`s, standalone `sdist` builds, and editable installs (`pip install -e`).
- **Shared core engine:** uses `libclic_ffi` for layering, provenance comments (`--print-config`), starter templates (`--print-default-config`), shell completions (`--completions`), `Secret[T]` redaction, `Path` / `Written` relative resolution, option packs (`Verbosity`, `Color`, `Format`), scope/field source controls (`no_cli`, `no_config`, `no_env` + opt-ins), collision-checked CLI argument remapping (`Remap`), `Meta` flag prefixing/renames/disables, `overrides="bare"|"both"`, custom `ConfigFormat`, custom `Prompter`, live re-prompting custom validators, and direct `.validate()`.

For the full specification, layer precedence order, and config discovery rules, see [`docs/spec.md`](https://github.com/x-tangent-lab/clic/blob/main/docs/spec.md) and [`docs/reference/cli-and-env.md`](https://github.com/x-tangent-lab/clic/blob/main/docs/reference/cli-and-env.md).

## Examples

### 1. Multi-format config, env vars, CLI overrides, auto-flattened packs, secrets, and subcommands

```python
from dataclasses import dataclass, field
from enum import Enum
from typing import Annotated
import clic


class Mode(Enum):
    FAST = "fast"
    SAFE = "safe"


@dataclass
class Route:
    target: Annotated[str, clic.opt(non_empty=True)]  # declarative constraint
    tls: bool = False


@dataclass
class Serve:
    """Run the server."""

    port: Annotated[int, clic.opt(short="p", min=1, max=65535, bits="u16")] = 8080  # short, bounds, default
    mode: Mode = Mode.FAST  # unit value enum
    routes: dict[str, Route] = field(default_factory=dict)  # named map of nested structs
    order: list[str] | None = None  # explicit order for `clic.ordered`


@dataclass
class Status:
    """Check service status."""


@clic.command(
    name="svc",
    version="1.0.0",
    discover=("user", "local"),  # opt-in config auto-discovery
)
@dataclass(kw_only=True)
class Cli:
    """Example service CLI."""

    verbosity: clic.Verbosity = field(default_factory=clic.Verbosity)  # auto-flattened (-v/-q/--verbosity)
    color: clic.Color = clic.Color.AUTO  # auto-flattened (--color auto|always|never)
    token: Annotated[clic.Secret[str], clic.opt(env="API_TOKEN")]  # redacted secret bound to env
    cmd: Annotated[Serve | Status, clic.opt(subcommand=True)]  # typed subcommand dispatch


if __name__ == "__main__":
    cli = Cli.parse()
    if isinstance(cli.cmd, Serve):
        print(cli.verbosity.level.value, cli.token, cli.cmd.port, cli.cmd.mode.value)
```

```text
$ API_TOKEN=secret python svc.py -vv serve -p 9000 --mode safe --routes.web.target=127.0.0.1:80
debug <redacted> 9000 safe
$ python svc.py --print-default-config > svc.toml
$ python svc.py --completions bash
```

### 2. Payload value enums, custom formats, custom prompter, and live custom validation

```python
from dataclasses import dataclass, field
from typing import Annotated
import clic


@dataclass
class Local:  # unit variant (0 fields)
    pass


@clic.variant(newtype=True)  # single-value newtype variant
@dataclass
class Remote:
    url: str


@dataclass
class Ssh:  # multi-field struct variant
    host: Annotated[str, clic.opt(non_empty=True)]
    port: Annotated[int, clic.opt(min=1, max=65535)] = 22


def must_be_even(n: int) -> None:
    if n % 2 != 0:
        raise ValueError(f"{n} must be even")


@clic.command(name="job", interactive=True)  # TTY-safe interactive prompting
@dataclass
class Job:
    workers: Annotated[int, clic.opt(min=2, max=16, validate=must_be_even)]  # bounds + live custom validator
    target: Local | Remote | Ssh = field(default_factory=Local)  # algebraic payload value enum
```

Directly instantiated dataclasses run the exact same declarative, enum, cross-field, and custom checks via `job.validate()`.

## API Reference

### Decorators & entrypoints
- **`@clic.command(...)`**: Marks a dataclass as a root command and attaches `.parse()`, `.parse_details()`, `.parse_from()`, and `.validate()`.
  - Keyword options: `name`, `version`, `about`, `env_prefix`, `no_env`, `no_cli`, `no_config`, `remaps` (sequence of `Remap(...)`), `strict_env`, `discover` (`Discover(...)` or tuple of `"system"`, `"user"`, `"walk_up"`, `"local"`), `config_name`, `interactive`, `redacted` (non-empty secret placeholder marker, default `"<redacted>"`), `overrides` (`"flag"` | `"bare"` | `"both"`), `meta` (`Meta(...)`).
- **`@clic.subcommand(name=..., no_cli=False, no_config=False, no_env=False, remaps=())`**: Configures a subcommand (or nested section) dataclass's kebab-case CLI name, default source disables, and CLI argument remaps.
- **`@clic.variant(name=..., newtype=False)`**: Configures a value-enum variant's CLI name or marks a 1-field dataclass as a newtype payload variant.
- **`ClicCommand`**: Optional typed base mixin for `@clic.command` dataclasses so static type checkers (mypy, pyright) see `.parse()`, `.parse_details()`, `.parse_from()`, and `.validate()` directly on the class.
- **`Cli.parse(*, options=None)` / `clic.parse(Cli, ...)`**: Process entrypoint reading `sys.argv[1:]`, `os.environ`, and config files; handles meta-actions (`--help`, `--version`, `--print-config`, `--print-default-config`, `--completions`), prints warnings/errors to `stderr`, and exits with standardized `clic.exit` codes.
- **`Cli.parse_details(*, options=None)` / `clic.parse_details(Cli, ...)`**: Same as `parse`, returning `Parsed[Cli]` (`value`, `files`, `warnings`).
- **`Cli.parse_from(...)` / `clic.parse_from(Cli, ...)`**: Pure, non-exiting parse returning `Run(parsed)` or `Exit(stdout, code)`.
- **`cli.validate()` / `clic.validate(cli)`**: Runs all declarative bounds, enum checks, cross-field relations, and custom `validate` callbacks on a directly instantiated command.

### Field options (`Annotated[T, clic.opt(...)]`)
- **CLI & naming:** `short`, `long`, `aliases`, `hidden_aliases`, `short_aliases`, `negate_short`, `negate_long`, `local`, `num_args`, `doc`, `positional`, `subcommand`, `flatten` (`Verbosity`/`Color`/`Format` auto-flatten unless `flatten=False`), `count`, `hidden`, `no_negate` (disable `--no-<flag>` on a `bool` field), `bits` (`"u8"`..`"u128"`, `"i8"`..`"i128"`, `"f32"`, `"f64"`).
- **Environment & sources:** `cli`, `config`, `env` (`True` to opt into prefixed env or `"VAR"` for a custom name), `no_env`, `cli_only`, `config_only`, `env_only`, `no_cli`, `no_config`, `allow_cli` (opt-in CLI secret passing); individual disables combine freely.
- **Prompting:** `prompt` (`True` or custom label string), `no_prompt`.
- **Validation & relations:** `min`, `max`, `non_empty`, `validate` (`fn(value)` raising or returning an error string; runs live during interactive prompting, parsing, and `.validate()`), `conflicts_with`, `requires`.

### Core types, packs, and hooks
- **Wrappers & paths:** `Secret[T]` (`.expose()`, redacted `str`/`repr`/`--print-config`), `clic.Path` (resolved relative to the config file or cwd where written) vs `pathlib.Path` (literal path string preserved without config-dir joining), `Written` (`.text`, `.folder`, `.resolve()`).
- **Option packs:** `Verbosity` + ordered `LogLevel` (`QUIET`..`TRACE`), `Color` (`.use_color(is_terminal, env)`), `Format` (`TEXT`, `JSON`).
- **Config & hooks:** `Discover`, `Remap(source, target, short=None, exclusive=False)`, `Meta(...)`, `ParseOptions`, `ConfigFormat` protocol, `Prompter` protocol, `ordered(mapping, order)`.
- **Errors & exit codes:** `ErrorKind` / `WarningKind` (`StrEnum`), `ClicError` (`.kind`, `.exit_code`, `.message`, `.issues`, `.help`), `Issue`, `Warning` (`.kind`, `.message`, `.origin`, `.path`, `.line`), `clic.exit` (`OK`, `ERROR`, `USAGE`, `FAILED`, `exited(code)`, `signaled(sig)`).

## Build & test

```bash
cargo build -p x-tangent-lab-clic-ffi --all-features
cd bindings/python && uv run --frozen pytest -v
```
