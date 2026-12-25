"""Core data types, option packs, errors, and exit codes for Python `clic`."""

from __future__ import annotations

from dataclasses import dataclass, field
from enum import Enum, StrEnum
import os
import pathlib
from typing import Any, Callable, Generic, Iterable, Mapping, Protocol, Sequence, TypeVar

T = TypeVar("T")


class ErrorKind(StrEnum):
    """Category of a `clic` diagnostic matching Rust `clic::ErrorKind`."""

    USAGE = "usage"
    IO = "io"
    SYNTAX = "syntax"
    DESERIALIZE = "deserialize"
    VALIDATION = "validation"
    ORDER = "order"
    CANCELLED = "cancelled"
    OPERATION = "operation"


class WarningKind(StrEnum):
    """Category of a non-fatal `clic` warning matching Rust `clic::WarningKind`."""

    UNKNOWN_ENV = "unknown_env"
    DEPRECATED = "deprecated"
    OTHER = "other"


def coerce_error_kind(raw: str) -> ErrorKind | str:
    try:
        return ErrorKind(raw)
    except ValueError:
        return raw


def coerce_warning_kind(raw: str) -> WarningKind | str:
    try:
        return WarningKind(raw)
    except ValueError:
        return raw


class ConfigFormat(Protocol):
    """Pluggable configuration file format parser (and optional serializer)
    registered via [`ParseOptions`]."""

    def extensions(self) -> Sequence[str]:
        """Lowercase file extensions handled by this format (without leading dots)."""
        ...

    def parse(self, text: str, *, name: str = "") -> dict[str, Any]:
        """Parses file contents `text` into a JSON-compatible nested dictionary."""
        ...

    def serialize(self, data: dict[str, Any]) -> str:
        """Optional: serializes a configuration dictionary for `--print-config <ext>`."""
        ...


@dataclass(frozen=True)
class PromptRequest:
    """Structured prompt metadata passed to `Prompter.prompt(request)`."""

    prompt: str
    path: tuple[str, ...]
    label: str
    kind: str
    choices: tuple[str, ...] = ()
    default: str | None = None
    required: bool = False
    secret: bool = False


class Prompter(Protocol):
    """Pluggable interactive prompter registered via [`ParseOptions`].

    Implement either `prompt(request)` (to inspect structured `PromptRequest`
    metadata) or `prompt_line(prompt)` (plus `prompt_secret(prompt)` for
    non-echoing secret entry).
    """

    def is_interactive(self) -> bool:
        """Whether this prompter is connected to an interactive session."""
        ...

    def prompt(self, request: PromptRequest) -> str | None:
        """Optional: displays structured `request` and returns input, or `None` on EOF."""
        ...

    def prompt_line(self, prompt: str) -> str | None:
        """Displays `prompt` and returns one line of input, or `None` on EOF."""
        ...

    def prompt_secret(self, prompt: str) -> str | None:
        """Displays `prompt` and reads a secret line without echo (fails closed if omitted)."""
        ...

    def report_error(self, message: str) -> None:
        """Displays a validation or parse error before re-prompting."""
        ...


@dataclass(frozen=True)
class ConfigLayer:
    """Programmatic configuration layer attached to [`ParseOptions`]."""

    kind: str
    before_discovered: bool = False
    format: str | None = None
    text: str | None = None
    name: str | None = None
    path: str | os.PathLike[str] | None = None
    base_dir: str | os.PathLike[str] | None = None

    @staticmethod
    def file(
        path: str | os.PathLike[str],
        *,
        format: str | None = None,
        before_discovered: bool = False,
    ) -> ConfigLayer:
        return ConfigLayer(
            kind="file",
            path=path,
            format=format,
            before_discovered=before_discovered,
        )

    @staticmethod
    def optional_file(
        path: str | os.PathLike[str],
        *,
        format: str | None = None,
        before_discovered: bool = False,
    ) -> ConfigLayer:
        return ConfigLayer(
            kind="optional_file",
            path=path,
            format=format,
            before_discovered=before_discovered,
        )

    @staticmethod
    def str(
        format: str,
        text: str,
        *,
        name: str = "<memory>",
        base_dir: str | os.PathLike[str] | None = None,
        before_discovered: bool = False,
    ) -> ConfigLayer:
        return ConfigLayer(
            kind="str",
            format=format,
            text=text,
            name=name,
            base_dir=base_dir,
            before_discovered=before_discovered,
        )

    def to_request(self) -> dict[str, Any]:
        out: dict[str, Any] = {"kind": self.kind}
        if self.before_discovered:
            out["before_discovered"] = True
        if self.format is not None:
            out["format"] = self.format
        if self.text is not None:
            out["text"] = self.text
        if self.name is not None:
            out["name"] = self.name
        if self.path is not None:
            out["path"] = os.fspath(self.path)
        if self.base_dir is not None:
            out["base_dir"] = os.fspath(self.base_dir)
        return out


@dataclass(frozen=True)
class ParseOptions:
    """Options controlling parsing via `parse`, `parse_details`, and `parse_from`."""

    cwd: str | os.PathLike[str] | None = None
    system_config_dir: str | os.PathLike[str] | None = None
    formats: tuple[ConfigFormat, ...] = ()
    default_format: str | None = None
    config_layers: tuple[ConfigLayer, ...] = ()
    stdin: str | None = None
    help_width: int | None = None
    prompter: Prompter | None = None
    mock_prompts: tuple[str | None, ...] | None = None

    def _replace(self, **changes: Any) -> ParseOptions:
        return ParseOptions(
            cwd=changes.get("cwd", self.cwd),
            system_config_dir=changes.get(
                "system_config_dir", self.system_config_dir
            ),
            formats=changes.get("formats", self.formats),
            default_format=changes.get("default_format", self.default_format),
            config_layers=changes.get("config_layers", self.config_layers),
            stdin=changes.get("stdin", self.stdin),
            help_width=changes.get("help_width", self.help_width),
            prompter=changes.get("prompter", self.prompter),
            mock_prompts=changes.get("mock_prompts", self.mock_prompts),
        )

    def with_cwd(self, cwd: str | os.PathLike[str]) -> ParseOptions:
        return self._replace(cwd=cwd)

    def with_system_config_dir(self, path: str | os.PathLike[str]) -> ParseOptions:
        return self._replace(system_config_dir=path)

    def with_format(self, fmt: ConfigFormat) -> ParseOptions:
        return self._replace(formats=(*self.formats, fmt))

    def with_default_format(self, extension: str) -> ParseOptions:
        return self._replace(default_format=extension)

    def with_config_layer(self, layer: ConfigLayer) -> ParseOptions:
        return self._replace(config_layers=(*self.config_layers, layer))

    def with_config_str(
        self,
        format: str,
        text: str,
        *,
        name: str = "<memory>",
        base_dir: str | os.PathLike[str] | None = None,
    ) -> ParseOptions:
        return self.with_config_layer(
            ConfigLayer.str(format, text, name=name, base_dir=base_dir)
        )

    def with_base_config_str(
        self,
        format: str,
        text: str,
        *,
        name: str = "<memory>",
        base_dir: str | os.PathLike[str] | None = None,
    ) -> ParseOptions:
        return self.with_config_layer(
            ConfigLayer.str(
                format, text, name=name, base_dir=base_dir, before_discovered=True
            )
        )

    def with_config_file(
        self,
        path: str | os.PathLike[str],
        *,
        format: str | None = None,
    ) -> ParseOptions:
        return self.with_config_layer(ConfigLayer.file(path, format=format))

    def with_optional_config_file(
        self,
        path: str | os.PathLike[str],
        *,
        format: str | None = None,
    ) -> ParseOptions:
        return self.with_config_layer(ConfigLayer.optional_file(path, format=format))

    def with_stdin(self, text: str) -> ParseOptions:
        return self._replace(stdin=text)

    def with_help_width(self, width: int) -> ParseOptions:
        if isinstance(width, bool) or not isinstance(width, int) or width < 0:
            raise ValueError("`help_width` must be a non-negative integer")
        return self._replace(help_width=width)

    def with_prompter(self, prompter: Prompter) -> ParseOptions:
        return self._replace(prompter=prompter, mock_prompts=None)

    def with_mock_prompts(self, answers: Sequence[str | None]) -> ParseOptions:
        return self._replace(prompter=None, mock_prompts=tuple(answers))


class exit:
    """Standardized exit codes matching Rust `clic::exit`."""

    OK: int = 0
    ERROR: int = 1
    USAGE: int = 2
    FAILED: int = 125

    @staticmethod
    def exited(code: int) -> int:
        return code if 0 <= code <= 255 else 255

    @staticmethod
    def signaled(signal: int) -> int:
        if signal <= 0:
            return 255
        return exit.exited(128 + signal)


class Secret(Generic[T]):
    """Sensitive value wrapper that redacts itself in `repr`, `str`, and `--print-config`."""

    __slots__ = ("_value",)

    def __init__(self, value: T) -> None:
        self._value = value

    def expose(self) -> T:
        return self._value

    def into_inner(self) -> T:
        return self._value

    def __repr__(self) -> str:
        return '"<redacted>"'

    def __str__(self) -> str:
        return "<redacted>"

    def __eq__(self, other: object) -> bool:
        if isinstance(other, Secret):
            return bool(self._value == other._value)
        return False

    def __hash__(self) -> int:
        return hash(self._value)


class Path(os.PathLike[str]):
    """Filesystem path resolved relative to the config file or cwd where it was written."""

    __slots__ = ("_path",)

    def __init__(self, path: str | os.PathLike[str]) -> None:
        self._path = pathlib.Path(path)

    def as_path(self) -> pathlib.Path:
        return self._path

    def __fspath__(self) -> str:
        return os.fspath(self._path)

    def __str__(self) -> str:
        return str(self._path)

    def __repr__(self) -> str:
        return f"Path({str(self._path)!r})"

    def __eq__(self, other: object) -> bool:
        if isinstance(other, Path):
            return self._path == other._path
        if isinstance(other, pathlib.Path):
            return self._path == other
        return NotImplemented

    def __hash__(self) -> int:
        return hash(self._path)


@dataclass(frozen=True)
class Written:
    """Raw string paired with the base folder where it was written."""

    text: str
    folder: pathlib.Path | None = None

    def resolve(self) -> pathlib.Path:
        if self.folder is not None:
            return self.folder / self.text
        return pathlib.Path(self.text)


class LogLevel(Enum):
    """Standard verbosity / log level ordered from silent to trace."""

    QUIET = "quiet"
    ERROR = "error"
    WARN = "warn"
    INFO = "info"
    DEBUG = "debug"
    TRACE = "trace"

    def _rank(self) -> int:
        return _LOG_ORDER[self]

    def __lt__(self, other: LogLevel) -> bool:
        return self._rank() < other._rank()

    def __le__(self, other: LogLevel) -> bool:
        return self._rank() <= other._rank()

    def __gt__(self, other: LogLevel) -> bool:
        return self._rank() > other._rank()

    def __ge__(self, other: LogLevel) -> bool:
        return self._rank() >= other._rank()


_LOG_ORDER = {
    LogLevel.QUIET: 0,
    LogLevel.ERROR: 1,
    LogLevel.WARN: 2,
    LogLevel.INFO: 3,
    LogLevel.DEBUG: 4,
    LogLevel.TRACE: 5,
}


@dataclass(frozen=True)
class Verbosity:
    """Standard verbosity option pack (`-v`/`--verbose`, `-q`/`--quiet`, `--verbosity`)."""

    level: LogLevel = LogLevel.WARN


class Color(Enum):
    """Standard terminal color preference (`auto`, `always`, `never`)."""

    AUTO = "auto"
    ALWAYS = "always"
    NEVER = "never"

    def use_color(
        self,
        is_terminal: bool,
        env: Mapping[str, str] | None = None,
    ) -> bool:
        if self is Color.ALWAYS:
            return True
        if self is Color.NEVER:
            return False
        lookup = os.environ if env is None else env
        if lookup.get("NO_COLOR"):
            return False
        if lookup.get("CLICOLOR_FORCE") not in (None, "", "0"):
            return True
        if lookup.get("CLICOLOR") == "0":
            return False
        if lookup.get("TERM") == "dumb":
            return False
        return is_terminal


class Format(Enum):
    """Standard output format preference (`text`, `json`)."""

    TEXT = "text"
    JSON = "json"


@dataclass(frozen=True)
class Discover:
    """Opt-in configuration file auto-discovery layers."""

    system: bool = False
    user: bool = False
    walk_up: bool = False
    local: bool = False
    stop_at: str | Sequence[str] = ()

    def to_schema(self) -> dict[str, Any]:
        out: dict[str, Any] = {
            "system": self.system,
            "user": self.user,
            "walk_up": self.walk_up,
            "local": self.local,
        }
        if isinstance(self.stop_at, str):
            out["stop_at"] = [self.stop_at]
        elif self.stop_at:
            out["stop_at"] = list(self.stop_at)
        return out


@dataclass(frozen=True)
class Meta:
    """Built-in CLI meta-flag customization (prefix, renames, disables)."""

    prefix: str | bool | None = None
    help: str | None = None
    short_help: bool = True
    version: str | None = None
    short_version: bool = True
    config: str | bool | None = None
    short_config: bool = True
    no_config: str | bool | None = None
    unset: str | bool | None = None
    interactive: str | bool | None = None
    no_interactive: str | bool | None = None
    print_config: str | bool | None = None
    print_config_diff: str | bool | None = None
    print_default_config: str | bool | None = None
    print_schema: str | bool | None = None
    completions: str | bool | None = None
    help_subcommand: str | bool | None = None

    def to_schema(self) -> dict[str, Any]:
        out: dict[str, Any] = {
            "short_help": self.short_help,
            "short_version": self.short_version,
            "short_config": self.short_config,
        }
        for key in (
            "prefix",
            "help",
            "version",
            "config",
            "no_config",
            "unset",
            "interactive",
            "no_interactive",
            "print_config",
            "print_config_diff",
            "print_default_config",
            "print_schema",
            "completions",
            "help_subcommand",
        ):
            val = getattr(self, key)
            if val is not None:
                out[key] = val
        return out


@dataclass(frozen=True)
class Remap:
    """CLI argument remapping rule mapping a canonical path pattern to a CLI alias."""

    source: str
    target: str
    short: str | None = None
    exclusive: bool = False
    hidden: bool = False
    deprecated: bool | str = False

    def to_schema(self) -> dict[str, Any]:
        out: dict[str, Any] = {
            "from": self.source,
            "to": self.target,
            "exclusive": self.exclusive,
        }
        if self.short is not None:
            out["short"] = self.short
        if self.hidden:
            out["hidden"] = True
        if self.deprecated is not False:
            out["deprecated"] = self.deprecated
        return out


@dataclass(frozen=True)
class Opt:
    """Field-level `clic` metadata attached via `Annotated[T, clic.opt(...)]`."""

    short: str | None = None
    short_aliases: tuple[str, ...] = ()
    long: str | None = None
    aliases: tuple[str, ...] = ()
    hidden_aliases: tuple[str, ...] = ()
    negate_short: str | None = None
    negate_long: str | None = None
    local: bool = False
    num_args: int | None = None
    doc: str = ""
    help_heading: str | None = None
    value_name: str | None = None
    value_hint: str | None = None
    positional: bool = False
    trailing: bool = False
    last: bool = False
    subcommand: bool = False
    flatten: bool | None = None
    count: bool = False
    default_missing_value: str | None = None
    delimiter: str | None = None
    cli: bool = False
    config: bool = False
    env: str | tuple[str, ...] | bool | None = None
    no_env: bool = False
    prompt: bool | str = False
    prompt_confirm: bool = False
    no_prompt: bool = False
    cli_only: bool = False
    config_only: bool = False
    env_only: bool = False
    no_cli: bool = False
    no_config: bool = False
    allow_cli: bool = False
    secret_file: bool = False
    min: int | float | None = None
    max: int | float | None = None
    gt: int | float | None = None
    lt: int | float | None = None
    non_empty: bool = False
    min_len: int | None = None
    max_len: int | None = None
    unique: bool = False
    validate: Callable[[Any], Any] | tuple[Callable[[Any], Any], ...] | None = None
    parse: Callable[[str], Any] | None = None
    conflicts_with: tuple[str, ...] = ()
    requires: tuple[str, ...] = ()
    hidden: bool = False
    deprecated: bool | str = False
    no_negate: bool = False
    bits: str | None = None


def opt(
    *,
    short: str | None = None,
    short_aliases: str | Sequence[str] = (),
    long: str | None = None,
    aliases: str | Sequence[str] = (),
    hidden_aliases: str | Sequence[str] = (),
    negate_short: str | None = None,
    negate_long: str | None = None,
    local: bool = False,
    num_args: int | None = None,
    doc: str = "",
    help_heading: str | None = None,
    value_name: str | None = None,
    value_hint: str | None = None,
    positional: bool = False,
    trailing: bool = False,
    last: bool = False,
    subcommand: bool = False,
    flatten: bool | None = None,
    count: bool = False,
    default_missing_value: str | None = None,
    delimiter: str | None = None,
    cli: bool = False,
    config: bool = False,
    env: str | Sequence[str] | bool | None = None,
    no_env: bool = False,
    prompt: bool | str = False,
    prompt_confirm: bool = False,
    no_prompt: bool = False,
    cli_only: bool = False,
    config_only: bool = False,
    env_only: bool = False,
    no_cli: bool = False,
    no_config: bool = False,
    allow_cli: bool = False,
    secret_file: bool = False,
    min: int | float | None = None,
    max: int | float | None = None,
    gt: int | float | None = None,
    lt: int | float | None = None,
    non_empty: bool = False,
    min_len: int | None = None,
    max_len: int | None = None,
    unique: bool = False,
    validate: Callable[[Any], Any] | Sequence[Callable[[Any], Any]] | None = None,
    parse: Callable[[str], Any] | None = None,
    conflicts_with: str | Sequence[str] = (),
    requires: str | Sequence[str] = (),
    hidden: bool = False,
    deprecated: bool | str = False,
    no_negate: bool = False,
    bits: str | None = None,
) -> Opt:
    """Constructs field metadata for `Annotated[T, clic.opt(...)]`."""

    def _norm(items: str | Sequence[str]) -> tuple[str, ...]:
        if isinstance(items, str):
            return (items,)
        return tuple(items)

    norm_validate: Callable[[Any], Any] | tuple[Callable[[Any], Any], ...] | None
    if validate is None or callable(validate):
        norm_validate = validate
    else:
        norm_validate = tuple(validate)

    norm_env: str | tuple[str, ...] | bool | None
    if env is None or isinstance(env, (bool, str)):
        norm_env = env
    else:
        norm_env = tuple(env)

    return Opt(
        short=short,
        short_aliases=_norm(short_aliases),
        long=long,
        aliases=_norm(aliases),
        hidden_aliases=_norm(hidden_aliases),
        negate_short=negate_short,
        negate_long=negate_long,
        local=local,
        num_args=num_args,
        doc=doc,
        help_heading=help_heading,
        value_name=value_name,
        value_hint=value_hint,
        positional=positional,
        trailing=trailing,
        last=last,
        subcommand=subcommand,
        flatten=flatten,
        count=count,
        default_missing_value=default_missing_value,
        delimiter=delimiter,
        cli=cli,
        config=config,
        env=norm_env,
        no_env=no_env,
        prompt=prompt,
        prompt_confirm=prompt_confirm,
        no_prompt=no_prompt,
        cli_only=cli_only,
        config_only=config_only,
        env_only=env_only,
        no_cli=no_cli,
        no_config=no_config,
        allow_cli=allow_cli,
        secret_file=secret_file,
        min=min,
        max=max,
        gt=gt,
        lt=lt,
        non_empty=non_empty,
        min_len=min_len,
        max_len=max_len,
        unique=unique,
        validate=norm_validate,
        parse=parse,
        conflicts_with=_norm(conflicts_with),
        requires=_norm(requires),
        hidden=hidden,
        deprecated=deprecated,
        no_negate=no_negate,
        bits=bits,
    )


@dataclass(frozen=True)
class Issue:
    """One diagnostic collected during parsing or validation."""

    kind: ErrorKind | str
    message: str
    origin: str | None = None
    path: tuple[str, ...] = ()
    line: str | None = None

    def __post_init__(self) -> None:
        object.__setattr__(self, "kind", coerce_error_kind(self.kind))

    def __str__(self) -> str:
        parts: list[str] = []
        if self.origin:
            parts.append(f"{self.origin}:")
        if self.path:
            parts.append(f"`{'.'.join(self.path)}`:")
        parts.append(self.message)
        out = " ".join(parts)
        if self.line:
            out += f"\n  {self.line}"
        return out


class ClicError(Exception):
    """Structured error raised by `clic` parsing and validation."""

    def __init__(
        self,
        kind: ErrorKind | str,
        exit_code: int,
        message: str,
        issues: Sequence[Issue] = (),
        help: str | None = None,
    ) -> None:
        super().__init__(message)
        self.kind: ErrorKind | str = coerce_error_kind(kind)
        self.exit_code = exit_code
        self.message = message
        self.issues = tuple(issues)
        self.help = help


@dataclass(frozen=True)
class Warning:
    """One non-fatal diagnostic emitted during parsing."""

    kind: WarningKind | str
    message: str
    origin: str | None = None
    path: tuple[str, ...] = ()
    line: str | None = None
    formatted: str | None = None

    def __post_init__(self) -> None:
        object.__setattr__(self, "kind", coerce_warning_kind(self.kind))

    def __str__(self) -> str:
        if self.formatted is not None:
            return self.formatted
        keys = f"`{'.'.join(self.path)}`: " if self.path else ""
        if self.origin:
            out = f"warning: {self.origin}: {keys}{self.message}"
        else:
            out = f"warning: {keys}{self.message}"
        if self.line:
            out = f"{out}\n{self.line}"
        return out


@dataclass(frozen=True)
class Parsed(Generic[T]):
    """Successful parse result containing the typed value, loaded files, and warnings."""

    value: T
    files: tuple[pathlib.Path, ...] = ()
    warnings: tuple[Warning, ...] = ()


@dataclass(frozen=True)
class Run(Generic[T]):
    """Pure outcome indicating parsing succeeded and the application should run."""

    parsed: Parsed[T]

    @property
    def value(self) -> T:
        return self.parsed.value

    @property
    def files(self) -> tuple[pathlib.Path, ...]:
        return self.parsed.files

    @property
    def warnings(self) -> tuple[Warning, ...]:
        return self.parsed.warnings


@dataclass(frozen=True)
class Exit:
    """Pure outcome for built-in meta-actions (`--help`, `--version`, `--print-config`, etc.)."""

    stdout: str
    code: int = exit.OK


Outcome = Run[T] | Exit


class ClicCommand:
    """Optional typed base mixin for `@clic.command` dataclasses so static type
    checkers (mypy, pyright) see `.parse()`, `.parse_details()`, `.parse_from()`,
    and `.validate()` directly on the command class."""

    @classmethod
    def parse(cls: type[T], *, options: ParseOptions | None = None) -> T:
        raise TypeError(f"{cls.__name__} must be decorated with @clic.command")

    @classmethod
    def parse_details(
        cls: type[T], *, options: ParseOptions | None = None
    ) -> Parsed[T]:
        raise TypeError(f"{cls.__name__} must be decorated with @clic.command")

    @classmethod
    def parse_from(
        cls: type[T],
        args: Sequence[str],
        env: Mapping[str, str] | Iterable[tuple[str, str]] = (),
        *,
        options: ParseOptions | None = None,
        cwd: str | os.PathLike[str] | None = None,
        system_config_dir: str | os.PathLike[str] | None = None,
        formats: Sequence[ConfigFormat] | None = None,
        prompter: Prompter | None = None,
        mock_prompts: Sequence[str | None] | None = None,
    ) -> Outcome[T]:
        raise TypeError(f"{cls.__name__} must be decorated with @clic.command")

    def validate(self) -> None:
        raise TypeError(
            f"{type(self).__name__} must be decorated with @clic.command"
        )


def ordered(named: Mapping[str, T], order: Sequence[str] | None) -> list[T]:
    """Orders entries from `named` according to `order`, omitting unlisted entries."""
    if order is None:
        if len(named) > 1:
            names = "`, `".join(sorted(named.keys()))
            msg = f"`{names}` are several, and nothing says their order"
            raise ClicError("order", exit.ERROR, msg, [Issue("order", msg)])
        return list(named.values())

    remaining = dict(named)
    seen: set[str] = set()
    out: list[T] = []
    for name in order:
        if name in remaining:
            out.append(remaining.pop(name))
            seen.add(name)
        elif name in seen:
            msg = f"`{name}` is in the order twice"
            raise ClicError("order", exit.ERROR, msg, [Issue("order", msg)])
        else:
            msg = f"`{name}` is in the order, and nothing has that name"
            raise ClicError("order", exit.ERROR, msg, [Issue("order", msg)])
    return out
