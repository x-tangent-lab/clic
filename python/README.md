# clic (Python)

Zero-dependency Python bindings for `clic` backed by `libclic_ffi`: declare CLI arguments, environment variables, multi-format config files (TOML, JSON, YAML, or custom formats), and TTY-safe interactive prompts in one Python `@dataclass`.

## Scope

- **One schema (`@clic.command`):** root options, nested dataclasses, `dict[str, T]` named collections, fixed-length tuples, unit and payload value enums, positionals, arbitrarily nested subcommands, defaults, declarative constraints, custom validators, and docstrings live in one dataclass.
- **Full Rust parity:** shares `clic`'s exact layering engine, provenance comments (`--print-config`), starter templates (`--print-default-config`), shell completions (`--completions`), `Secret[T]` redaction, `Path` / `Written` relative resolution, option packs (`Verbosity`, `Color`, `Format`), scope/field source controls (`no_cli`, `no_config`, `no_env` + opt-ins), compile-checked CLI argument remapping (`Remap`), `Meta` flag prefixing/renames/disables, `overrides="bare"|"both"`, custom `ConfigFormat`, custom `Prompter`, live re-prompting custom validators, and direct `.validate()`.

**Precedence (lowest → highest):** schema defaults → opt-in discovered config files (`system` → `user` → `walk_up` → `local`) → explicit `<PREFIX>_CONFIG` and `-c`/`--config` files → environment variables → CLI arguments → TTY interactive prompts.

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
class Local:
    """Unit variant (0 fields)."""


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
- **`Cli.parse(*, options=None)` / `clic.parse(Cli, ...)`**: Process entrypoint reading `sys.argv[1:]`, `os.environ`, and config files; handles meta-actions (`--help`, `--version`, `--print-config`, `--print-default-config`, `--completions`), prints warnings/errors to `stderr`, and exits with standardized `clic.exit` codes.
- **`Cli.parse_details(*, options=None)` / `clic.parse_details(Cli, ...)`**: Same as `parse`, returning `Parsed[Cli]` (`value`, `files`, `warnings`).
- **`Cli.parse_from(args, env=(), *, options=None, cwd=None, system_config_dir=None, formats=None, prompter=None, mock_prompts=None)`**: Pure, non-exiting parse returning `Run(parsed)` or `Exit(stdout, code)`.
- **`cli.validate()` / `clic.validate(cli)`**: Runs all declarative bounds, enum checks, cross-field relations, and custom `validate` callbacks on a directly instantiated command.

### Field options (`Annotated[T, clic.opt(...)]`)
- **CLI & naming:** `short`, `long`, `doc`, `positional`, `subcommand`, `flatten` (`Verbosity`/`Color`/`Format` auto-flatten unless `flatten=False`), `count`, `hidden`, `bits` (`"u8"`..`"u128"`, `"i8"`..`"i128"`, `"f32"`, `"f64"`).
- **Environment & sources:** `cli`, `config`, `env` (`True` to opt into prefixed env or `"VAR"` for a custom name), `no_env`, `cli_only`, `config_only`, `env_only`, `no_cli`, `no_config`, `allow_cli` (opt-in CLI secret passing); individual disables combine freely.
- **Prompting:** `prompt` (`True` or custom label string), `no_prompt`.
- **Validation & relations:** `min`, `max`, `non_empty`, `validate` (`fn(value)` raising or returning an error string; runs live during interactive prompting, parsing, and `.validate()`), `conflicts_with`, `requires`.

### Core types, packs, and hooks
- **Wrappers:** `Secret[T]` (`.expose()`, redacted `str`/`repr`/`--print-config`), `Path` (relative to the config file or cwd where written), `Written` (`.text`, `.folder`, `.resolve()`).
- **Option packs:** `Verbosity` + ordered `LogLevel` (`QUIET`..`TRACE`), `Color` (`.use_color(is_terminal, env)`), `Format` (`TEXT`, `JSON`).
- **Config & hooks:** `Discover`, `Remap(source, target, short=None, exclusive=False)`, `Meta(prefix=..., help=..., version=..., config=..., no_config=..., unset=..., interactive=..., no_interactive=..., print_config=..., print_default_config=..., completions=..., short_help=..., short_version=..., short_config=...)`, `ParseOptions`, `ConfigFormat` protocol, `Prompter` protocol, `ordered(mapping, order)`.
- **Errors & exit codes:** `ClicError` (`.kind`, `.exit_code`, `.message`, `.issues`), `Issue`, `clic.exit` (`OK`, `ERROR`, `USAGE`, `FAILED`, `exited(code)`, `signaled(sig)`).

## Build & test

```bash
cargo build -p clic-ffi --all-features
cd python && uv run --frozen pytest -v
```
