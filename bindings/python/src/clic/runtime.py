"""Command decorators and parsing / validation runtime entrypoints for Python `clic`."""

from __future__ import annotations

from dataclasses import dataclass, is_dataclass
import inspect
import os
import pathlib
import sys
from typing import (
    Any,
    Callable,
    Iterable,
    Mapping,
    Sequence,
    TypeVar,
    dataclass_transform,
)

from .ffi import (
    CompiledSchema,
    ffi_compile_schema,
    ffi_run_compiled,
    ffi_validate_compiled,
)
from .schema import (
    ParserMap,
    ScopePlan,
    ValidatorMap,
    build_command_schema,
    materialize_scope,
    materialize_value,
    serialize_scope,
)
from .types import (
    ClicError,
    ConfigFormat,
    Discover,
    Exit,
    Issue,
    Meta,
    Outcome,
    ParseOptions,
    Parsed,
    Prompter,
    PromptRequest,
    Remap,
    Run,
    Warning,
)

C = TypeVar("C", bound=type[Any])
T = TypeVar("T")


def _normalize_validators(
    validate: Callable[[Any], Any] | Sequence[Callable[[Any], Any]] | None,
) -> tuple[Callable[[Any], Any], ...]:
    if validate is None:
        return ()
    if callable(validate):
        return (validate,)
    return tuple(validate)


@dataclass_transform()
def subcommand(
    *,
    name: str | None = None,
    aliases: Sequence[str] = (),
    hidden_aliases: Sequence[str] = (),
    default: bool = False,
    external: bool = False,
    hidden: bool = False,
    before_help: str | None = None,
    after_help: str | None = None,
    no_cli: bool = False,
    no_config: bool = False,
    no_env: bool = False,
    remaps: Sequence[Remap] = (),
    deprecated: bool | str = False,
    validate: Callable[[Any], Any] | Sequence[Callable[[Any], Any]] | None = None,
) -> Callable[[C], C]:
    """Optional decorator configuring a subcommand (or nested section) dataclass's
    CLI name, aliases, default/external/hidden flags, help text, source disables,
    remaps, deprecation notice, and container validators."""

    def decorator(cls: C) -> C:
        if not is_dataclass(cls):
            cls = dataclass(cls)
        frame = inspect.currentframe()
        if frame is not None and frame.f_back is not None:
            setattr(cls, "__clic_localns__", dict(frame.f_back.f_locals))
        if name is not None:
            setattr(cls, "__clic_subcommand_name__", name)
        if aliases:
            setattr(cls, "__clic_subcommand_aliases__", tuple(aliases))
        if hidden_aliases:
            setattr(cls, "__clic_subcommand_hidden_aliases__", tuple(hidden_aliases))
        if default:
            setattr(cls, "__clic_subcommand_default__", True)
        if external:
            setattr(cls, "__clic_subcommand_external__", True)
        if hidden:
            setattr(cls, "__clic_subcommand_hidden__", True)
        if before_help is not None:
            setattr(cls, "__clic_before_help__", before_help)
        if after_help is not None:
            setattr(cls, "__clic_after_help__", after_help)
        if no_cli:
            setattr(cls, "__clic_no_cli__", True)
        if no_config:
            setattr(cls, "__clic_no_config__", True)
        if no_env:
            setattr(cls, "__clic_no_env__", True)
        if remaps:
            setattr(cls, "__clic_remaps__", tuple(remaps))
        if deprecated is not False:
            setattr(cls, "__clic_deprecated__", deprecated)
        fns = _normalize_validators(validate)
        if fns:
            existing = tuple(getattr(cls, "__clic_validators__", ()))
            setattr(cls, "__clic_validators__", (*existing, *fns))
        return cls

    return decorator


@dataclass_transform()
def variant(
    *,
    name: str | None = None,
    newtype: bool = False,
    deprecated: bool | str = False,
    validate: Callable[[Any], Any] | Sequence[Callable[[Any], Any]] | None = None,
) -> Callable[[C], C]:
    """Optional decorator configuring a value-enum variant dataclass's CLI name,
    newtype mode, deprecation notice, and variant validators."""

    def decorator(cls: C) -> C:
        if not is_dataclass(cls):
            cls = dataclass(cls)
        frame = inspect.currentframe()
        if frame is not None and frame.f_back is not None:
            setattr(cls, "__clic_localns__", dict(frame.f_back.f_locals))
        if name is not None:
            setattr(cls, "__clic_variant_name__", name)
        if newtype:
            setattr(cls, "__clic_variant_newtype__", True)
        if deprecated is not False:
            setattr(cls, "__clic_variant_deprecated__", deprecated)
        fns = _normalize_validators(validate)
        if fns:
            existing = tuple(getattr(cls, "__clic_variant_validators__", ()))
            setattr(cls, "__clic_variant_validators__", (*existing, *fns))
        return cls

    return decorator


@dataclass_transform(kw_only_default=True)
def command(
    *,
    name: str | None = None,
    version: str | None = None,
    about: str | None = None,
    before_help: str | None = None,
    after_help: str | None = None,
    env_prefix: str | None = None,
    no_env: bool = False,
    no_cli: bool = False,
    no_config: bool = False,
    remaps: Sequence[Remap] = (),
    strict_env: bool = False,
    discover: Discover | tuple[str, ...] | list[str] | None = None,
    config_name: str | Sequence[str] | None = None,
    interactive: bool = False,
    overrides: str = "flag",
    meta: Meta | None = None,
    redacted: str | None = None,
    validate: Callable[[Any], Any] | Sequence[Callable[[Any], Any]] | None = None,
) -> Callable[[C], C]:
    """Marks a dataclass as a `clic` root command and attaches `.parse()`,
    `.parse_details()`, `.parse_from()`, and `.validate()`."""

    def decorator(cls: C) -> C:
        if not is_dataclass(cls):
            cls = dataclass(cls, kw_only=True)

        caller_locals: dict[str, Any] | None = None
        frame = inspect.currentframe()
        if frame is not None and frame.f_back is not None:
            caller_locals = dict(frame.f_back.f_locals)

        schema_dict, scope_plan, validators, parsers, default_pool = build_command_schema(
            cls,
            name=name,
            version=version,
            about=about,
            before_help=before_help,
            after_help=after_help,
            env_prefix=env_prefix,
            no_env=no_env,
            no_cli=no_cli,
            no_config=no_config,
            remaps=remaps,
            strict_env=strict_env,
            discover=discover,
            config_name=config_name,
            interactive=interactive,
            overrides=overrides,
            meta=meta,
            redacted=redacted,
            validate=_normalize_validators(validate),
            localns=caller_locals,
        )

        compiled_schema, compile_resp = ffi_compile_schema(schema_dict)
        if compiled_schema is None:
            raise _parse_error_response(compile_resp)

        setattr(cls, "__clic_schema__", schema_dict)
        setattr(cls, "__clic_compiled__", compiled_schema)
        setattr(cls, "__clic_plan__", scope_plan)
        setattr(cls, "__clic_validators__", validators)
        setattr(cls, "__clic_parsers__", parsers)
        setattr(cls, "__clic_default_pool__", default_pool)

        @classmethod
        def parse_from(
            sub_cls: type[Any],
            args: Sequence[str],
            env: Mapping[str, str] | Iterable[tuple[str, str]] = (),
            *,
            options: ParseOptions | None = None,
            cwd: str | os.PathLike[str] | None = None,
            system_config_dir: str | os.PathLike[str] | None = None,
            formats: Sequence[ConfigFormat] | None = None,
            prompter: Prompter | None = None,
            mock_prompts: Sequence[str | None] | None = None,
        ) -> Outcome[Any]:
            opts = _merge_options(
                options,
                cwd=cwd,
                system_config_dir=system_config_dir,
                formats=formats,
                prompter=prompter,
                mock_prompts=mock_prompts,
            )
            return _run_pure(
                compiled_schema,
                scope_plan,
                validators,
                parsers,
                default_pool,
                args,
                env,
                opts,
                interactive_tty=False,
            )

        @classmethod
        def parse_details(
            sub_cls: type[Any], *, options: ParseOptions | None = None
        ) -> Parsed[Any]:
            return _run_process(
                compiled_schema,
                scope_plan,
                validators,
                parsers,
                default_pool,
                options if options is not None else ParseOptions(),
            )

        @classmethod
        def parse(sub_cls: type[Any], *, options: ParseOptions | None = None) -> Any:
            return _run_process(
                compiled_schema,
                scope_plan,
                validators,
                parsers,
                default_pool,
                options if options is not None else ParseOptions(),
            ).value

        def _validate(self: Any) -> None:
            _validate_instance(
                compiled_schema, scope_plan, validators, default_pool, self
            )

        setattr(cls, "parse_from", parse_from)
        setattr(cls, "parse_details", parse_details)
        setattr(cls, "parse", parse)
        setattr(cls, "validate", _validate)
        return cls

    return decorator


def parse(cls: type[T], *, options: ParseOptions | None = None) -> T:
    """Process entrypoint equivalent to `cls.parse(options=options)`."""
    return cls.parse(options=options)  # type: ignore[attr-defined,no-any-return]


def parse_details(
    cls: type[T], *, options: ParseOptions | None = None
) -> Parsed[T]:
    """Process entrypoint equivalent to `cls.parse_details(options=options)`."""
    return cls.parse_details(options=options)  # type: ignore[attr-defined,no-any-return]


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
    """Pure, non-exiting parse equivalent to `cls.parse_from(...)`."""
    return cls.parse_from(  # type: ignore[attr-defined,no-any-return]
        args,
        env,
        options=options,
        cwd=cwd,
        system_config_dir=system_config_dir,
        formats=formats,
        prompter=prompter,
        mock_prompts=mock_prompts,
    )


def validate(instance: Any) -> None:
    """Runs declarative Rust and custom Python validators on an instantiated command."""
    compiled_schema = getattr(type(instance), "__clic_compiled__", None)
    scope_plan = getattr(type(instance), "__clic_plan__", None)
    validators = getattr(type(instance), "__clic_validators__", None)
    default_pool = getattr(type(instance), "__clic_default_pool__", None)
    if (
        compiled_schema is None
        or scope_plan is None
        or validators is None
        or default_pool is None
    ):
        raise TypeError(
            f"{type(instance).__name__} is not decorated with @clic.command"
        )
    _validate_instance(compiled_schema, scope_plan, validators, default_pool, instance)


def _merge_options(
    base: ParseOptions | None,
    *,
    cwd: str | os.PathLike[str] | None,
    system_config_dir: str | os.PathLike[str] | None,
    formats: Sequence[ConfigFormat] | None,
    prompter: Prompter | None,
    mock_prompts: Sequence[str | None] | None,
) -> ParseOptions:
    opts = base if base is not None else ParseOptions()
    return opts._replace(
        cwd=cwd if cwd is not None else opts.cwd,
        system_config_dir=(
            system_config_dir
            if system_config_dir is not None
            else opts.system_config_dir
        ),
        formats=tuple(formats) if formats is not None else opts.formats,
        prompter=prompter if prompter is not None else opts.prompter,
        mock_prompts=(
            tuple(mock_prompts) if mock_prompts is not None else opts.mock_prompts
        ),
    )


def _normalize_env(
    env: Mapping[str, str] | Iterable[tuple[str, str]],
) -> list[list[str]]:
    if isinstance(env, Mapping):
        return [[str(k), str(v)] for k, v in env.items()]
    return [[str(k), str(v)] for k, v in env]


def _parse_error_response(resp: dict[str, Any]) -> ClicError:
    issues = [
        Issue(
            kind=item["kind"],
            message=item["message"],
            origin=item.get("origin"),
            path=tuple(item.get("path", ())),
            line=item.get("line"),
        )
        for item in resp.get("issues", ())
    ]
    return ClicError(
        kind=resp["kind"],
        exit_code=int(resp["exit_code"]),
        message=resp["message"],
        issues=issues,
        help=resp.get("help"),
    )


def _make_validate_handler(
    validators: ValidatorMap,
    *,
    custom_pool: list[Any],
    default_pool: list[Any],
) -> Callable[[dict[str, Any]], dict[str, Any]] | None:
    if not validators:
        return None

    def _handle(req: dict[str, Any]) -> dict[str, Any]:
        vid = req["id"]
        plan, fn = validators[vid]
        typed = materialize_value(
            plan, req["value"], custom_pool=custom_pool, default_pool=default_pool
        )
        res = fn(typed)
        if isinstance(res, str) and res:
            return {"err": res}
        return {"ok": True}

    return _handle


def _make_parse_handler(
    parsers: ParserMap,
    *,
    custom_pool: list[Any],
) -> Callable[[dict[str, Any]], dict[str, Any]] | None:
    if not parsers:
        return None

    def _handle(req: dict[str, Any]) -> dict[str, Any]:
        pid = req["id"]
        fn = parsers[pid]
        parsed = fn(req["value"])
        idx = len(custom_pool)
        custom_pool.append(parsed)
        return {"ok": {"__clic_obj__": idx}}

    return _handle


def _make_prompter_handler(
    prompter: Prompter | None,
) -> Callable[[dict[str, Any]], dict[str, Any]] | None:
    if prompter is None:
        return None

    def _handle(req: dict[str, Any]) -> dict[str, Any]:
        op = req["op"]
        if op == "is_interactive":
            return {"ok": bool(prompter.is_interactive())}
        if op in ("prompt_line", "prompt_secret"):
            structured = getattr(prompter, "prompt", None)
            raw_req = req.get("request")
            if callable(structured) and isinstance(raw_req, dict):
                prompt_req = PromptRequest(
                    prompt=str(raw_req.get("prompt", req["prompt"])),
                    path=tuple(str(seg) for seg in raw_req.get("path", ())),
                    label=str(raw_req.get("label", "")),
                    kind=str(raw_req.get("kind", "text")),
                    choices=tuple(str(c) for c in raw_req.get("choices", ())),
                    default=(
                        None
                        if raw_req.get("default") is None
                        else str(raw_req["default"])
                    ),
                    required=bool(raw_req.get("required", False)),
                    secret=bool(raw_req.get("secret", op == "prompt_secret")),
                )
                return {"ok": structured(prompt_req)}
            if op == "prompt_line":
                return {"ok": prompter.prompt_line(req["prompt"])}
            fn = getattr(prompter, "prompt_secret", None)
            if fn is None:
                return {
                    "err": (
                        "secret prompting is not supported by this prompter; "
                        "implement `prompt_secret(prompt)` without echo or supply the value via "
                        "environment variable or config file"
                    )
                }
            return {"ok": fn(req["prompt"])}
        if op == "report_error":
            fn = getattr(prompter, "report_error", None)
            if fn is not None:
                fn(req["message"])
            return {}
        return {}

    return _handle


def _make_format_handler(
    formats: Sequence[ConfigFormat],
) -> tuple[list[dict[str, Any]], Callable[[dict[str, Any]], dict[str, Any]] | None]:
    if not formats:
        return [], None
    by_id: dict[str, ConfigFormat] = {}
    descs: list[dict[str, Any]] = []
    for i, fmt in enumerate(formats):
        fid = f"fmt{i}"
        by_id[fid] = fmt
        desc: dict[str, Any] = {
            "id": fid,
            "extensions": [str(e) for e in fmt.extensions()],
        }
        if callable(getattr(fmt, "serialize", None)):
            desc["can_serialize"] = True
        descs.append(desc)

    def _handle(req: dict[str, Any]) -> dict[str, Any]:
        fmt = by_id[req["id"]]
        if req.get("op") == "serialize":
            ser_fn = getattr(fmt, "serialize", None)
            if not callable(ser_fn):
                return {"err": "custom format does not support serialize()"}
            rendered = ser_fn(req.get("table", {}))
            if not isinstance(rendered, str):
                return {"err": "custom format serialize() must return a str"}
            return {"ok": rendered}
        parsed = fmt.parse(req["text"], name=req.get("name", ""))
        if not isinstance(parsed, dict):
            return {"err": "custom format parse() must return a dict"}
        return {"ok": parsed}

    return descs, _handle


def _run_pure(
    compiled_schema: CompiledSchema,
    scope_plan: ScopePlan,
    validators: ValidatorMap,
    parsers: ParserMap,
    default_pool: list[Any],
    args: Sequence[str],
    env: Mapping[str, str] | Iterable[tuple[str, str]],
    options: ParseOptions,
    *,
    interactive_tty: bool,
    use_process_env: bool = False,
) -> Outcome[Any]:
    custom_pool: list[Any] = []
    fmt_descs, fmt_handler = _make_format_handler(options.formats)
    prompt_handler = _make_prompter_handler(options.prompter)
    validate_handler = _make_validate_handler(
        validators, custom_pool=custom_pool, default_pool=default_pool
    )
    parse_handler = _make_parse_handler(parsers, custom_pool=custom_pool)

    req: dict[str, Any] = {
        "args": [str(a) for a in args],
        "interactive_tty": interactive_tty,
    }
    if use_process_env:
        req["use_process_env"] = True
    else:
        req["env"] = _normalize_env(env)
    if options.cwd is not None:
        req["cwd"] = os.fspath(options.cwd)
    if options.system_config_dir is not None:
        req["system_config_dir"] = os.fspath(options.system_config_dir)
    if options.default_format is not None:
        req["default_format"] = options.default_format
    if options.stdin is not None:
        req["stdin"] = options.stdin
    if options.help_width is not None:
        req["help_width"] = options.help_width
    if options.config_layers:
        req["config_layers"] = [layer.to_request() for layer in options.config_layers]
    if fmt_descs:
        req["custom_formats"] = fmt_descs
    if options.prompter is not None:
        req["custom_prompter"] = True
    elif options.mock_prompts is not None:
        req["mock_prompts"] = list(options.mock_prompts)

    resp = ffi_run_compiled(
        compiled_schema,
        req,
        prompt_handler=prompt_handler,
        format_handler=fmt_handler,
        validate_handler=validate_handler,
        parse_handler=parse_handler,
    )
    status = resp["status"]
    if status == "exit":
        return Exit(stdout=resp["stdout"], code=int(resp["code"]))
    if status == "error":
        raise _parse_error_response(resp)

    instance = materialize_scope(
        scope_plan,
        resp["values"],
        list(resp.get("subcommands", ())),
        custom_pool=custom_pool,
        default_pool=default_pool,
    )
    files = tuple(pathlib.Path(p) for p in resp.get("files", ()))
    warnings = tuple(
        Warning(
            kind=item["kind"],
            message=item["message"],
            origin=item.get("origin"),
            path=tuple(item.get("path", ())),
            line=item.get("line"),
            formatted=item.get("formatted"),
        )
        for item in resp.get("warnings", ())
    )
    return Run(Parsed(value=instance, files=files, warnings=warnings))


def _run_process(
    compiled_schema: CompiledSchema,
    scope_plan: ScopePlan,
    validators: ValidatorMap,
    parsers: ParserMap,
    default_pool: list[Any],
    options: ParseOptions,
) -> Parsed[Any]:
    try:
        outcome = _run_pure(
            compiled_schema,
            scope_plan,
            validators,
            parsers,
            default_pool,
            sys.argv[1:],
            (),
            options,
            interactive_tty=True,
            use_process_env=True,
        )
    except ClicError as err:
        print(f"error: {err}", file=sys.stderr)
        if err.help:
            sys.stderr.write(f"\n{err.help}")
            if not err.help.endswith("\n"):
                sys.stderr.write("\n")
            sys.stderr.flush()
        raise SystemExit(err.exit_code) from None

    if isinstance(outcome, Exit):
        sys.stdout.write(outcome.stdout)
        sys.stdout.flush()
        raise SystemExit(outcome.code)

    for warning in outcome.warnings:
        print(warning, file=sys.stderr)
    return outcome.parsed


def _validate_instance(
    compiled_schema: CompiledSchema,
    scope_plan: ScopePlan,
    validators: ValidatorMap,
    default_pool: list[Any],
    instance: Any,
) -> None:
    custom_pool: list[Any] = []
    values, active_subs = serialize_scope(
        scope_plan, instance, custom_pool=custom_pool
    )
    resp = ffi_validate_compiled(
        compiled_schema,
        {
            "values": values,
            "subcommands": active_subs,
        },
        validate_handler=_make_validate_handler(
            validators, custom_pool=custom_pool, default_pool=default_pool
        ),
    )
    if resp["status"] == "error":
        raise _parse_error_response(resp)
