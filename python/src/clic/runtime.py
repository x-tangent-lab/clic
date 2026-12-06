"""Command decorators and parsing / validation runtime entrypoints for Python `clic`."""

from __future__ import annotations

from dataclasses import dataclass, is_dataclass
import inspect
import os
import pathlib
import sys
from typing import Any, Callable, Iterable, Mapping, Sequence, TypeVar

from .ffi import ffi_run, ffi_validate
from .schema import (
    ScopePlan,
    build_command_schema,
    materialize_scope,
    run_python_validators,
    serialize_scope,
)
from .types import ClicError, Discover, Exit, Issue, Meta, Outcome, Parsed, Run, exit

C = TypeVar("C", bound=type[Any])


def subcommand(*, name: str | None = None) -> Callable[[C], C]:
    """Optional decorator overriding a subcommand dataclass's kebab-case CLI name."""

    def decorator(cls: C) -> C:
        if not is_dataclass(cls):
            cls = dataclass(cls)
        if name is not None:
            setattr(cls, "__clic_subcommand_name__", name)
        return cls

    return decorator


def command(
    *,
    name: str | None = None,
    version: str | None = None,
    about: str | None = None,
    env_prefix: str | None = None,
    no_env: bool = False,
    strict_env: bool = False,
    discover: Discover | tuple[str, ...] | list[str] | None = None,
    config_name: str | None = None,
    interactive: bool = False,
    overrides: str = "flag",
    meta: Meta | None = None,
) -> Callable[[C], C]:
    """Marks a dataclass as a `clic` root command and attaches `.parse()`,
    `.parse_details()`, `.parse_from()`, `.parse_with()`, and `.validate()`."""

    def decorator(cls: C) -> C:
        if not is_dataclass(cls):
            cls = dataclass(cls, kw_only=True)

        caller_locals: dict[str, Any] | None = None
        frame = inspect.currentframe()
        if frame is not None and frame.f_back is not None:
            caller_locals = dict(frame.f_back.f_locals)

        schema_dict, scope_plan = build_command_schema(
            cls,
            name=name,
            version=version,
            about=about,
            env_prefix=env_prefix,
            no_env=no_env,
            strict_env=strict_env,
            discover=discover,
            config_name=config_name,
            interactive=interactive,
            overrides=overrides,
            meta=meta,
            localns=caller_locals,
        )

        setattr(cls, "__clic_schema__", schema_dict)
        setattr(cls, "__clic_plan__", scope_plan)

        @classmethod
        def parse_with(
            sub_cls: type[Any],
            args: Sequence[str],
            env: Mapping[str, str] | Iterable[tuple[str, str]] = (),
            *,
            cwd: str | os.PathLike[str] | None = None,
            system_config_dir: str | os.PathLike[str] | None = None,
            interactive_tty: bool = False,
            mock_prompts: Sequence[str | None] | None = None,
        ) -> Outcome[Any]:
            return _parse_with(
                schema_dict,
                scope_plan,
                args,
                env,
                cwd=cwd,
                system_config_dir=system_config_dir,
                interactive_tty=interactive_tty,
                mock_prompts=mock_prompts,
            )

        @classmethod
        def parse_from(
            sub_cls: type[Any],
            args: Sequence[str],
            env: Mapping[str, str] | Iterable[tuple[str, str]] = (),
        ) -> Outcome[Any]:
            return _parse_with(schema_dict, scope_plan, args, env)

        @classmethod
        def parse_details(sub_cls: type[Any]) -> Parsed[Any]:
            return _parse_process(schema_dict, scope_plan)

        @classmethod
        def parse(sub_cls: type[Any]) -> Any:
            return _parse_process(schema_dict, scope_plan).value

        def validate(self: Any) -> None:
            _validate_instance(schema_dict, scope_plan, self)

        setattr(cls, "parse_with", parse_with)
        setattr(cls, "parse_from", parse_from)
        setattr(cls, "parse_details", parse_details)
        setattr(cls, "parse", parse)
        setattr(cls, "validate", validate)
        return cls

    return decorator


def parse(cls: type[Any]) -> Any:
    """Process entrypoint equivalent to `cls.parse()`."""
    return cls.parse()


def validate(instance: Any) -> None:
    """Runs declarative Rust and custom Python validators on an instantiated command."""
    schema_dict = getattr(type(instance), "__clic_schema__", None)
    scope_plan = getattr(type(instance), "__clic_plan__", None)
    if schema_dict is None or scope_plan is None:
        raise TypeError(f"{type(instance).__name__} is not decorated with @clic.command")
    _validate_instance(schema_dict, scope_plan, instance)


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
    )


def _parse_with(
    schema_dict: dict[str, Any],
    scope_plan: ScopePlan,
    args: Sequence[str],
    env: Mapping[str, str] | Iterable[tuple[str, str]],
    *,
    cwd: str | os.PathLike[str] | None = None,
    system_config_dir: str | os.PathLike[str] | None = None,
    interactive_tty: bool = False,
    mock_prompts: Sequence[str | None] | None = None,
) -> Outcome[Any]:
    req: dict[str, Any] = {
        "schema": schema_dict,
        "args": [str(a) for a in args],
        "env": _normalize_env(env),
        "interactive_tty": interactive_tty,
    }
    if cwd is not None:
        req["cwd"] = os.fspath(cwd)
    if system_config_dir is not None:
        req["system_config_dir"] = os.fspath(system_config_dir)
    if mock_prompts is not None:
        req["mock_prompts"] = list(mock_prompts)

    resp = ffi_run(req)
    status = resp["status"]
    if status == "exit":
        return Exit(stdout=resp["stdout"], code=int(resp["code"]))
    if status == "error":
        raise _parse_error_response(resp)

    instance = materialize_scope(
        scope_plan, resp["values"], list(resp.get("subcommands", ()))
    )
    py_issues = run_python_validators(scope_plan, instance)
    if py_issues:
        msg = "\n".join(i.format_display() for i in py_issues)
        raise ClicError("validation", exit.ERROR, msg, py_issues)

    files = tuple(pathlib.Path(p) for p in resp.get("files", ()))
    warnings = tuple(resp.get("warnings", ()))
    return Run(Parsed(value=instance, files=files, warnings=warnings))


def _parse_process(schema_dict: dict[str, Any], scope_plan: ScopePlan) -> Parsed[Any]:
    try:
        outcome = _parse_with(
            schema_dict,
            scope_plan,
            sys.argv[1:],
            os.environ,
            interactive_tty=True,
        )
    except ClicError as err:
        print(f"error: {err}", file=sys.stderr)
        raise SystemExit(err.exit_code) from None

    if isinstance(outcome, Exit):
        sys.stdout.write(outcome.stdout)
        sys.stdout.flush()
        raise SystemExit(outcome.code)

    for warning in outcome.warnings:
        print(warning, file=sys.stderr)
    return outcome.parsed


def _validate_instance(
    schema_dict: dict[str, Any],
    scope_plan: ScopePlan,
    instance: Any,
) -> None:
    values, active_subs = serialize_scope(scope_plan, instance)
    resp = ffi_validate(
        {
            "schema": schema_dict,
            "values": values,
            "subcommands": active_subs,
        }
    )

    issues: list[Issue] = []
    if resp["status"] == "error":
        err = _parse_error_response(resp)
        issues.extend(err.issues)

    issues.extend(run_python_validators(scope_plan, instance))
    if issues:
        msg = "\n".join(i.format_display() for i in issues)
        raise ClicError("validation", exit.ERROR, msg, issues)
