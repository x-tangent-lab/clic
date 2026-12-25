"""Dataclass schema introspection, materialization, serialization, and validator
registration for Python `clic`."""

from __future__ import annotations

from dataclasses import MISSING, dataclass, fields, is_dataclass
import copy
import datetime
from decimal import Decimal, InvalidOperation
from enum import Enum
import inspect
import ipaddress
import json
import math
import pathlib
import re
import sys
import types
import typing
from typing import (
    Annotated,
    Any,
    Callable,
    Literal,
    Sequence,
    Union,
    get_args,
    get_origin,
    get_type_hints,
)
import uuid

from .types import (
    ClicError,
    Color,
    Discover,
    ErrorKind,
    Format,
    Issue,
    LogLevel,
    Meta,
    Opt,
    Path,
    Remap,
    Secret,
    Verbosity,
    Written,
    exit as clic_exit,
)

ValidatorMap = dict[str, tuple["TypePlan", Callable[[Any], Any]]]
ParserMap = dict[str, Callable[[str], Any]]

_TYPE_ALIAS_TYPE: Any = getattr(typing, "TypeAliasType", None)
_DEFAULT_OPT = Opt()
_OPT_FIELDS = tuple(f.name for f in fields(Opt))

_DURATION_TOKEN_RE = re.compile(r"(\d+(?:\.\d+)?)\s*(ms|us|µs|s|m|h|d)")


def _parse_decimal(raw: str) -> Decimal:
    try:
        return Decimal(raw)
    except InvalidOperation as exc:
        raise ValueError(f"invalid decimal {raw!r}") from exc


def _parse_timedelta(raw: str) -> datetime.timedelta:
    s = raw.strip()
    if not s:
        raise ValueError("duration must not be empty")
    sign = -1 if s.startswith("-") else 1
    body = s[1:].strip() if sign < 0 else s
    if not body:
        raise ValueError(f"invalid duration {raw!r}")
    secs: float | None
    try:
        secs = float(body)
    except ValueError:
        secs = None
    if secs is not None:
        if not math.isfinite(secs):
            raise ValueError(f"duration must be finite, got {raw!r}")
        try:
            return datetime.timedelta(seconds=sign * secs)
        except OverflowError as exc:
            raise ValueError(f"duration out of range: {raw!r}") from exc
    pos = 0
    total_secs = 0.0
    for m in _DURATION_TOKEN_RE.finditer(body):
        if body[pos : m.start()].strip():
            raise ValueError(
                f"invalid duration {raw!r} (expected e.g. `30s`, `5m`, `1h30m`, `500ms`, `2d`)"
            )
        amount = float(m.group(1))
        unit = m.group(2)
        mult = {
            "us": 1e-6,
            "µs": 1e-6,
            "ms": 1e-3,
            "s": 1.0,
            "m": 60.0,
            "h": 3600.0,
            "d": 86400.0,
        }[unit]
        total_secs += amount * mult
        pos = m.end()
    if pos == 0 or body[pos:].strip():
        raise ValueError(
            f"invalid duration {raw!r} (expected e.g. `30s`, `5m`, `1h30m`, `500ms`, `2d`)"
        )
    try:
        return datetime.timedelta(seconds=sign * total_secs)
    except OverflowError as exc:
        raise ValueError(f"duration out of range: {raw!r}") from exc


def _format_timedelta(val: datetime.timedelta) -> str:
    total = val.total_seconds()
    if total == int(total):
        return f"{int(total)}s"
    return f"{total:g}s"


_STDLIB_LEAVES: dict[
    type[Any], tuple[str, Callable[[str], Any], Callable[[Any], str]]
] = {
    uuid.UUID: ("uuid", uuid.UUID, str),
    Decimal: ("decimal", _parse_decimal, str),
    ipaddress.IPv4Address: ("ipv4-address", ipaddress.IPv4Address, str),
    ipaddress.IPv6Address: ("ipv6-address", ipaddress.IPv6Address, str),
    ipaddress.IPv4Network: ("ipv4-network", ipaddress.IPv4Network, str),
    ipaddress.IPv6Network: ("ipv6-network", ipaddress.IPv6Network, str),
    ipaddress.IPv4Interface: ("ipv4-interface", ipaddress.IPv4Interface, str),
    ipaddress.IPv6Interface: ("ipv6-interface", ipaddress.IPv6Interface, str),
    datetime.date: ("date", datetime.date.fromisoformat, lambda d: d.isoformat()),
    datetime.time: ("time", datetime.time.fromisoformat, lambda t: t.isoformat()),
    datetime.datetime: (
        "datetime",
        datetime.datetime.fromisoformat,
        lambda dt: dt.isoformat(),
    ),
    datetime.timedelta: ("duration", _parse_timedelta, _format_timedelta),
}


def _is_ascii_upper(ch: str) -> bool:
    return "A" <= ch <= "Z"


def _is_ascii_lower(ch: str) -> bool:
    return "a" <= ch <= "z"


def _is_ascii_digit(ch: str) -> bool:
    return "0" <= ch <= "9"


def to_kebab_case(name: str) -> str:
    """Converts `PascalCase` or `snake_case` to `kebab-case` (matching `clic`)."""
    out: list[str] = []
    for i, ch in enumerate(name):
        if ch == "_":
            out.append("-")
        elif _is_ascii_upper(ch):
            if i > 0:
                prev = name[i - 1]
                next_lower = i + 1 < len(name) and _is_ascii_lower(name[i + 1])
                if (
                    _is_ascii_lower(prev)
                    or _is_ascii_digit(prev)
                    or (_is_ascii_upper(prev) and next_lower)
                ):
                    out.append("-")
            out.append(chr(ord(ch) + 32))
        else:
            out.append(ch)
    return "".join(out)


def clean_class_doc(cls: type[Any]) -> str:
    """Returns a class's explicit docstring, ignoring dataclass-synthesized signatures."""
    raw = cls.__dict__.get("__doc__")
    if not raw or not isinstance(raw, str):
        return ""
    cleaned = inspect.cleandoc(raw).strip()
    if cleaned.startswith(f"{cls.__name__}(") and cleaned.endswith(")"):
        return ""
    return cleaned


@dataclass(frozen=True)
class EnumVariantPlan:
    """One variant inside a Python algebraic value enum (unit, newtype, or struct)."""

    name: str
    cls: type[Any]
    kind: str  # "unit" | "newtype" | "struct"
    payload_plan: TypePlan | None = None
    newtype_attr: str | None = None
    struct_plan: ScopePlan | None = None


@dataclass(frozen=True)
class TypePlan:
    kind: str
    py_type: Any
    inner: TypePlan | None = None
    elems: tuple[TypePlan, ...] = ()
    enum_map: dict[str, Enum] | None = None
    enum_rev: dict[Enum, str] | None = None
    literal_values: tuple[str, ...] = ()
    union_variants: tuple[EnumVariantPlan, ...] = ()
    struct_plan: ScopePlan | None = None
    parser_id: str | None = None
    parser_fn: Callable[[str], Any] | None = None
    formatter: Callable[[Any], str] | None = None


@dataclass(frozen=True)
class FieldBinding:
    attr_name: str
    key_name: str
    type_plan: TypePlan


@dataclass(frozen=True)
class FlattenedBinding:
    attr_name: str
    sub_plan: ScopePlan


@dataclass(frozen=True)
class PackBinding:
    attr_name: str
    pack_kind: str


@dataclass(frozen=True)
class SubcommandVariant:
    cli_name: str
    config_key: str
    cls: type[Any]
    scope: ScopePlan


@dataclass(frozen=True)
class ScopePlan:
    cls: type[Any]
    fields: tuple[FieldBinding, ...]
    flattened: tuple[FlattenedBinding, ...]
    packs: tuple[PackBinding, ...]
    subcommand_attr: str | None
    subcommand_optional: bool
    subcommands: tuple[SubcommandVariant, ...]
    subcommand_nullable: bool = True
    subcommand_default: Any = None
    subcommand_default_factory: Callable[[], Any] | None = None


def build_command_schema(
    cls: type[Any],
    *,
    name: str | None,
    version: str | None,
    about: str | None,
    before_help: str | None = None,
    after_help: str | None = None,
    env_prefix: str | None,
    no_env: bool,
    no_cli: bool = False,
    no_config: bool = False,
    remaps: Sequence[Remap] = (),
    strict_env: bool,
    discover: Discover | tuple[str, ...] | list[str] | None,
    config_name: str | Sequence[str] | None,
    interactive: bool,
    overrides: str,
    meta: Meta | None,
    redacted: str | None = None,
    validate: Sequence[Callable[[Any], Any]] = (),
    localns: dict[str, Any] | None = None,
) -> tuple[dict[str, Any], ScopePlan, ValidatorMap, ParserMap, list[Any]]:
    if not is_dataclass(cls):
        raise TypeError(f"@clic.command requires a dataclass, got {cls!r}")

    validators: ValidatorMap = {}
    parsers: ParserMap = {}
    default_pool: list[Any] = []
    scope_schema, scope_plan = _build_scope(
        cls,
        localns=localns,
        validators=validators,
        parsers=parsers,
        default_pool=default_pool,
        extra_validators=validate,
    )
    cmd_name = name if name is not None else to_kebab_case(cls.__name__)
    cmd_about = about if about is not None else clean_class_doc(cls)

    if env_prefix is not None:
        env_prefix_schema: dict[str, Any] = {"mode": "custom", "value": env_prefix}
    elif no_env:
        env_prefix_schema = {"mode": "disabled"}
    else:
        env_prefix_schema = {"mode": "auto"}

    discover_obj = _normalize_discover(discover)

    schema: dict[str, Any] = {
        "name": cmd_name,
        "about": cmd_about,
        "env_prefix": env_prefix_schema,
        "strict_env": strict_env,
        "discover": discover_obj.to_schema(),
        "interactive": interactive,
        "overrides": overrides,
        "fields": scope_schema["fields"],
        "subcommands": scope_schema["subcommands"],
        "subcommand_required": scope_schema["subcommand_required"],
    }
    if no_cli:
        schema["no_cli"] = True
    if before_help is not None:
        schema["before_help"] = before_help
    if after_help is not None:
        schema["after_help"] = after_help
    if no_config:
        schema["no_config"] = True
    if no_env:
        schema["no_env"] = True
    if remaps:
        schema["remaps"] = [r.to_schema() for r in remaps]
    if version is not None:
        schema["version"] = version
    if config_name is not None:
        if isinstance(config_name, str):
            schema["config_name"] = config_name
        else:
            schema["config_names"] = list(config_name)
    if meta is not None:
        schema["meta"] = meta.to_schema()
    if redacted is not None:
        schema["redacted"] = redacted
    if scope_schema.get("validators"):
        schema["validators"] = scope_schema["validators"]

    return schema, scope_plan, validators, parsers, default_pool


def _normalize_discover(
    discover: Discover | tuple[str, ...] | list[str] | None,
) -> Discover:
    if discover is None:
        return Discover()
    if isinstance(discover, Discover):
        return discover
    allowed = {"system", "user", "walk_up", "local"}
    chosen = set(discover)
    unknown = chosen - allowed
    if unknown:
        raise ValueError(
            f"unknown discover layer(s): {', '.join(sorted(unknown))} "
            "(expected system, user, walk_up, local)"
        )
    return Discover(
        system="system" in chosen,
        user="user" in chosen,
        walk_up="walk_up" in chosen,
        local="local" in chosen,
    )


def _unwrap_alias(tp: Any) -> Any:
    while _TYPE_ALIAS_TYPE is not None and isinstance(tp, _TYPE_ALIAS_TYPE):
        tp = tp.__value__
    return tp


def _merge_opt(outer: Opt, inner: Opt) -> Opt:
    kwargs: dict[str, Any] = {}
    for fname in _OPT_FIELDS:
        ov = getattr(outer, fname)
        dv = getattr(_DEFAULT_OPT, fname)
        kwargs[fname] = ov if ov != dv else getattr(inner, fname)
    return Opt(**kwargs)


def _unwrap_annotated(tp: Any) -> tuple[Any, Opt]:
    accum_opt: Opt | None = None
    cur = tp
    while True:
        unaliased = _unwrap_alias(cur)
        if unaliased is not cur:
            cur = unaliased
            continue
        if get_origin(cur) is Annotated:
            args = get_args(cur)
            cur = args[0]
            for meta in args[1:]:
                if isinstance(meta, Opt):
                    accum_opt = (
                        meta if accum_opt is None else _merge_opt(accum_opt, meta)
                    )
            continue
        break
    return cur, (accum_opt if accum_opt is not None else _DEFAULT_OPT)


def _resolve_type_hints(
    cls: type[Any],
    localns: dict[str, Any] | None = None,
) -> dict[str, Any]:
    merged_globals: dict[str, Any] = {}
    merged_locals: dict[str, Any] = {}
    for base in reversed(cls.__mro__):
        mod = sys.modules.get(base.__module__)
        if mod is not None:
            merged_globals.update(vars(mod))
        saved = getattr(base, "__clic_localns__", None)
        if isinstance(saved, dict):
            merged_locals.update(saved)
    if localns:
        merged_locals.update(localns)
    merged_locals.setdefault(cls.__name__, cls)
    return get_type_hints(
        cls,
        globalns=merged_globals,
        localns=merged_locals,
        include_extras=True,
    )


def _build_constraints(field_name: str, opt_meta: Opt) -> list[dict[str, Any]]:
    constraints: list[dict[str, Any]] = []
    for attr_name, int_kind, float_kind in (
        ("min", "min_int", "min_float"),
        ("max", "max_int", "max_float"),
        ("gt", "gt_int", "gt_float"),
        ("lt", "lt_int", "lt_float"),
    ):
        bound = getattr(opt_meta, attr_name)
        if bound is not None:
            if isinstance(bound, bool):
                raise TypeError(f"field `{field_name}` `{attr_name}` cannot be a bool")
            if isinstance(bound, float):
                constraints.append({"kind": float_kind, "value": bound})
            else:
                constraints.append({"kind": int_kind, "value": bound})
    if opt_meta.non_empty:
        constraints.append({"kind": "non_empty"})
    if opt_meta.min_len is not None:
        if isinstance(opt_meta.min_len, bool) or opt_meta.min_len < 0:
            raise ValueError(
                f"field `{field_name}` `min_len` must be a non-negative int"
            )
        constraints.append({"kind": "min_len", "value": opt_meta.min_len})
    if opt_meta.max_len is not None:
        if isinstance(opt_meta.max_len, bool) or opt_meta.max_len < 0:
            raise ValueError(
                f"field `{field_name}` `max_len` must be a non-negative int"
            )
        constraints.append({"kind": "max_len", "value": opt_meta.max_len})
    if opt_meta.unique:
        constraints.append({"kind": "unique"})
    return constraints


def _type_uses_custom_leaf(plan: TypePlan) -> bool:
    if plan.kind == "custom":
        return True
    if plan.inner is not None and _type_uses_custom_leaf(plan.inner):
        return True
    return any(_type_uses_custom_leaf(e) for e in plan.elems)


def _format_default_display(plan: TypePlan, value: Any) -> str | None:
    if value is None:
        return None
    if plan.kind == "optional":
        assert plan.inner is not None
        return _format_default_display(plan.inner, value)
    if plan.kind == "custom":
        if plan.formatter is not None:
            return plan.formatter(value)
        return str(value)
    if plan.kind in ("list", "set", "frozenset", "var_tuple"):
        assert plan.inner is not None
        if len(value) == 0:
            return None
        items = [
            _format_default_display(plan.inner, x) or str(x) for x in value
        ]
        if plan.kind in ("set", "frozenset"):
            items.sort()
        return f"[{', '.join(items)}]"
    if plan.kind == "tuple":
        items = [
            _format_default_display(ep, x) or str(x)
            for ep, x in zip(plan.elems, value)
        ]
        return f"({', '.join(items)})"
    if plan.kind == "map":
        assert plan.inner is not None
        if len(value) == 0:
            return None
        pairs = [
            f"{k}={_format_default_display(plan.inner, v) or str(v)}"
            for k, v in value.items()
        ]
        return "{" + ", ".join(pairs) + "}"
    return str(value)


def _build_scope(
    cls: type[Any],
    *,
    localns: dict[str, Any] | None = None,
    validators: ValidatorMap,
    parsers: ParserMap,
    default_pool: list[Any],
    allow_auto_flatten_packs: bool = True,
    extra_validators: Sequence[Callable[[Any], Any]] = (),
) -> tuple[dict[str, Any], ScopePlan]:
    hints = _resolve_type_hints(cls, localns=localns)
    schema_fields: list[dict[str, Any]] = []
    field_bindings: list[FieldBinding] = []
    flattened_bindings: list[FlattenedBinding] = []
    pack_bindings: list[PackBinding] = []
    lifted_validator_ids: list[Any] = []
    subcommand_attr: str | None = None
    subcommand_optional = False
    subcommand_nullable = True
    subcommand_default: Any = None
    subcommand_default_factory: Callable[[], Any] | None = None
    subcommand_variants: list[SubcommandVariant] = []
    schema_subcommands: list[dict[str, Any]] = []

    for f in fields(cls):
        if not f.init:
            continue
        raw_tp = hints.get(f.name, Any)
        base_tp, opt_meta = _unwrap_annotated(raw_tp)

        if opt_meta.subcommand:
            if opt_meta.parse is not None:
                raise ValueError(
                    f"field `{f.name}` cannot combine `subcommand=True` with `parse`"
                )
            if subcommand_attr is not None:
                raise ValueError(
                    f"{cls.__name__} can have at most one `subcommand=True` field"
                )
            subcommand_attr = f.name
            sub_classes, is_opt = _extract_subcommand_classes(
                base_tp, cls.__name__, f.name
            )
            has_sub_default = (
                f.default is not MISSING or f.default_factory is not MISSING
            )
            if has_sub_default:
                raw_sub_default = (
                    f.default_factory()
                    if f.default_factory is not MISSING
                    else f.default
                )
                if raw_sub_default is not None and not isinstance(
                    raw_sub_default, tuple(sub_classes)
                ):
                    raise TypeError(
                        f"{cls.__name__}.{f.name}: subcommand default must be an instance of "
                        f"{tuple(c.__name__ for c in sub_classes)}, got {raw_sub_default!r}"
                    )
                if f.default_factory is not MISSING:
                    subcommand_default_factory = f.default_factory
                else:
                    subcommand_default = raw_sub_default
            subcommand_optional = is_opt or has_sub_default
            subcommand_nullable = is_opt
            for sub_cls in sub_classes:
                explicit = getattr(sub_cls, "__clic_subcommand_name__", None)
                cli_name = explicit if explicit else to_kebab_case(sub_cls.__name__)
                config_key = cli_name.replace("-", "_")
                sub_schema, sub_plan = _build_scope(
                    sub_cls,
                    localns=localns,
                    validators=validators,
                    parsers=parsers,
                    default_pool=default_pool,
                )
                sub_entry: dict[str, Any] = {
                    "name": cli_name,
                    "config_key": config_key,
                    "about": clean_class_doc(sub_cls),
                    "fields": sub_schema["fields"],
                    "subcommands": sub_schema["subcommands"],
                    "subcommand_required": sub_schema["subcommand_required"],
                }
                if sub_schema.get("no_cli"):
                    sub_entry["no_cli"] = True
                if sub_schema.get("no_config"):
                    sub_entry["no_config"] = True
                if sub_schema.get("no_env"):
                    sub_entry["no_env"] = True
                if sub_schema.get("remaps"):
                    sub_entry["remaps"] = sub_schema["remaps"]
                sub_aliases = getattr(sub_cls, "__clic_subcommand_aliases__", ())
                if sub_aliases:
                    sub_entry["aliases"] = list(sub_aliases)
                sub_hidden_aliases = getattr(
                    sub_cls, "__clic_subcommand_hidden_aliases__", ()
                )
                if sub_hidden_aliases:
                    sub_entry["hidden_aliases"] = list(sub_hidden_aliases)
                if getattr(sub_cls, "__clic_subcommand_default__", False):
                    sub_entry["default"] = True
                if getattr(sub_cls, "__clic_subcommand_external__", False):
                    sub_entry["external"] = True
                if getattr(sub_cls, "__clic_subcommand_hidden__", False):
                    sub_entry["hidden"] = True
                sub_before = getattr(sub_cls, "__clic_before_help__", None)
                if sub_before is not None:
                    sub_entry["before_help"] = sub_before
                sub_after = getattr(sub_cls, "__clic_after_help__", None)
                if sub_after is not None:
                    sub_entry["after_help"] = sub_after
                sub_deprecated = getattr(sub_cls, "__clic_deprecated__", False)
                if sub_deprecated is not False:
                    sub_entry["deprecated"] = sub_deprecated
                if sub_schema.get("validators"):
                    sub_entry["validators"] = sub_schema["validators"]
                schema_subcommands.append(sub_entry)
                subcommand_variants.append(
                    SubcommandVariant(
                        cli_name=cli_name,
                        config_key=config_key,
                        cls=sub_cls,
                        scope=sub_plan,
                    )
                )
            continue

        is_pack = base_tp in (Verbosity, Color, Format)
        should_flatten_pack = is_pack and (
            opt_meta.flatten is True
            or (opt_meta.flatten is None and allow_auto_flatten_packs)
        )
        if should_flatten_pack:
            pack_kind = (
                "verbosity"
                if base_tp is Verbosity
                else "color"
                if base_tp is Color
                else "format"
            )
            pack_schema: dict[str, Any] = {"name": f.name, "pack": pack_kind}
            if f.default is not MISSING or f.default_factory is not MISSING:
                raw_pack_def = (
                    f.default_factory()
                    if f.default_factory is not MISSING
                    else f.default
                )
                pack_schema["default_value"] = _serialize_pack_default(
                    f.name, pack_kind, raw_pack_def
                )
            pack_source = _resolve_source_rule(f.name, opt_meta)
            if pack_source != "any":
                pack_schema["source"] = pack_source
            if opt_meta.cli:
                pack_schema["opt_in_cli"] = True
            if opt_meta.config:
                pack_schema["opt_in_config"] = True
            if opt_meta.env is True:
                pack_schema["opt_in_env"] = True
            if opt_meta.deprecated is not False:
                pack_schema["deprecated"] = opt_meta.deprecated
            schema_fields.append(pack_schema)
            pack_bindings.append(PackBinding(f.name, pack_kind))
            continue

        if opt_meta.flatten is True:
            if opt_meta.parse is not None:
                raise ValueError(
                    f"field `{f.name}` cannot combine `flatten=True` with `parse`"
                )
            if is_dataclass(base_tp):
                sub_schema, sub_plan = _build_scope(
                    base_tp,
                    localns=localns,
                    validators=validators,
                    parsers=parsers,
                    default_pool=default_pool,
                )
                if sub_schema["subcommands"]:
                    raise ValueError(
                        f"cannot flatten dataclass `{base_tp.__name__}` containing a subcommand"
                    )
                if sub_schema.get("remaps"):
                    raise ValueError(
                        f"cannot flatten dataclass `{base_tp.__name__}` containing `remaps`; "
                        "declare remaps on the enclosing command or subcommand instead"
                    )
                flat_defaults: dict[str, Any] | None = None
                if f.default is not MISSING or f.default_factory is not MISSING:
                    raw_flat_def = (
                        f.default_factory()
                        if f.default_factory is not MISSING
                        else f.default
                    )
                    if not isinstance(raw_flat_def, base_tp):
                        raise TypeError(
                            f"default for flattened field `{f.name}` must be `{base_tp.__name__}`, "
                            f"got {type(raw_flat_def).__name__}"
                        )
                    flat_defaults, _ = serialize_scope(
                        sub_plan, raw_flat_def, default_pool=default_pool
                    )
                flat_source = _resolve_source_rule(f.name, opt_meta)
                flat_no_cli = bool(sub_schema.get("no_cli"))
                flat_no_config = bool(sub_schema.get("no_config"))
                flat_no_env = bool(sub_schema.get("no_env"))
                for sub_f in sub_schema["fields"]:
                    copied = dict(sub_f)
                    if flat_defaults is not None and copied["name"] in flat_defaults:
                        if "pack" in copied:
                            copied["default_value"] = flat_defaults[copied["name"]]
                        else:
                            copied["has_default"] = True
                            copied["default_value"] = flat_defaults[copied["name"]]
                    if flat_source != "any":
                        copied["source"] = _intersect_source_rules(
                            copied.get("source", "any"), flat_source
                        )
                    if opt_meta.no_env:
                        copied["env"] = {"mode": "disabled"}
                    if opt_meta.cli:
                        copied["opt_in_cli"] = True
                    elif flat_no_cli and not copied.get("opt_in_cli"):
                        copied["default_no_cli"] = True
                    if opt_meta.config:
                        copied["opt_in_config"] = True
                    elif flat_no_config and not copied.get("opt_in_config"):
                        copied["default_no_config"] = True
                    if opt_meta.env is True:
                        copied["opt_in_env"] = True
                    elif flat_no_env and not copied.get("opt_in_env"):
                        copied["default_no_env"] = True
                    if opt_meta.deprecated is not False and "deprecated" not in copied:
                        copied["deprecated"] = opt_meta.deprecated
                    schema_fields.append(copied)
                flat_field_names = [sf["name"] for sf in sub_schema["fields"]]
                for sub_v in sub_schema.get("validators", ()):
                    if isinstance(sub_v, str):
                        lifted_validator_ids.append(
                            {"id": sub_v, "fields": flat_field_names}
                        )
                    else:
                        lifted_validator_ids.append(sub_v)
                flattened_bindings.append(FlattenedBinding(f.name, sub_plan))
                continue
            raise TypeError(
                f"field `{f.name}` with `flatten=True` must be a dataclass or option pack"
            )

        if opt_meta.count and opt_meta.parse is not None:
            raise ValueError(
                f"field `{f.name}` cannot combine `count=True` with `parse`"
            )

        type_schema, type_plan = _build_type(
            base_tp,
            opt_meta.bits,
            localns=localns,
            validators=validators,
            parsers=parsers,
            default_pool=default_pool,
            leaf_parser=opt_meta.parse,
        )
        f_schema: dict[str, Any] = {
            "name": f.name,
            "doc": opt_meta.doc,
            "type": type_schema,
            "positional": opt_meta.positional,
            "countable": opt_meta.count,
            "allow_cli": opt_meta.allow_cli,
            "hidden": opt_meta.hidden,
        }
        if opt_meta.secret_file:
            f_schema["secret_file"] = True
        if opt_meta.prompt_confirm:
            f_schema["prompt_confirm"] = True
        if opt_meta.trailing:
            f_schema["trailing"] = True
        if opt_meta.last:
            f_schema["last"] = True
        if opt_meta.default_missing_value is not None:
            f_schema["default_missing_value"] = opt_meta.default_missing_value
        if opt_meta.delimiter is not None:
            f_schema["delimiter"] = opt_meta.delimiter
        if opt_meta.no_negate:
            f_schema["no_negate"] = True
        if opt_meta.deprecated is not False:
            f_schema["deprecated"] = opt_meta.deprecated
        if opt_meta.short is not None:
            f_schema["short"] = opt_meta.short
        if opt_meta.short_aliases:
            f_schema["short_aliases"] = list(opt_meta.short_aliases)
        if opt_meta.long is not None:
            f_schema["long"] = opt_meta.long
        if opt_meta.aliases:
            f_schema["aliases"] = list(opt_meta.aliases)
        if opt_meta.hidden_aliases:
            f_schema["hidden_aliases"] = list(opt_meta.hidden_aliases)
        if opt_meta.negate_short is not None:
            f_schema["negate_short"] = opt_meta.negate_short
        if opt_meta.negate_long is not None:
            f_schema["negate_long"] = opt_meta.negate_long
        if opt_meta.local:
            f_schema["local"] = True
        if opt_meta.num_args is not None:
            if isinstance(opt_meta.num_args, bool) or opt_meta.num_args < 1:
                raise ValueError(
                    f"field `{f.name}` `num_args` must be a positive int"
                )
            f_schema["num_args"] = opt_meta.num_args
        if opt_meta.help_heading is not None:
            f_schema["help_heading"] = opt_meta.help_heading
        if opt_meta.value_name is not None:
            f_schema["value_name"] = opt_meta.value_name
        if opt_meta.value_hint is not None:
            f_schema["value_hint"] = opt_meta.value_hint

        has_default = f.default is not MISSING or f.default_factory is not MISSING
        if has_default:
            raw_def = (
                f.default_factory() if f.default_factory is not MISSING else f.default
            )
            f_schema["has_default"] = True
            f_schema["default_value"] = serialize_value(
                type_plan, raw_def, default_pool=default_pool
            )
            if (
                (opt_meta.parse is not None or _type_uses_custom_leaf(type_plan))
                and raw_def is not None
                and not _type_contains_secret(type_plan)
                and not (
                    isinstance(raw_def, (list, dict, set, frozenset, tuple))
                    and len(raw_def) == 0
                )
            ):
                disp = _format_default_display(type_plan, raw_def)
                if disp is not None:
                    f_schema["default_display"] = disp

        if opt_meta.env is True:
            if opt_meta.no_env or opt_meta.cli_only or opt_meta.config_only:
                raise ValueError(
                    f"field `{f.name}` cannot combine `env=True` with `no_env`, `cli_only`, or `config_only`"
                )
            f_schema["opt_in_env"] = True
        elif isinstance(opt_meta.env, str):
            if opt_meta.no_env or opt_meta.cli_only or opt_meta.config_only:
                raise ValueError(
                    f"field `{f.name}` cannot combine `env=...` with `no_env`, `cli_only`, or `config_only`"
                )
            f_schema["env"] = {"mode": "custom", "value": opt_meta.env}
        elif isinstance(opt_meta.env, tuple):
            if opt_meta.no_env or opt_meta.cli_only or opt_meta.config_only:
                raise ValueError(
                    f"field `{f.name}` cannot combine `env=...` with `no_env`, `cli_only`, or `config_only`"
                )
            f_schema["env"] = {"mode": "custom", "value": list(opt_meta.env)}
        elif opt_meta.no_env:
            f_schema["env"] = {"mode": "disabled"}

        if opt_meta.cli:
            if opt_meta.no_cli or opt_meta.config_only or opt_meta.env_only:
                raise ValueError(
                    f"field `{f.name}` cannot combine `cli=True` with `no_cli`, `config_only`, or `env_only`"
                )
            f_schema["opt_in_cli"] = True
        if opt_meta.config:
            if opt_meta.no_config or opt_meta.cli_only or opt_meta.env_only:
                raise ValueError(
                    f"field `{f.name}` cannot combine `config=True` with `no_config`, `cli_only`, or `env_only`"
                )
            f_schema["opt_in_config"] = True

        source = _resolve_source_rule(f.name, opt_meta)
        if source != "any":
            f_schema["source"] = source

        if opt_meta.no_prompt:
            f_schema["prompt"] = {"mode": "never"}
        elif isinstance(opt_meta.prompt, str):
            f_schema["prompt"] = {"mode": "always", "label": opt_meta.prompt}
        elif opt_meta.prompt:
            f_schema["prompt"] = {"mode": "always", "label": None}

        constraints = _build_constraints(f.name, opt_meta)
        if constraints:
            f_schema["constraints"] = constraints

        if opt_meta.conflicts_with:
            f_schema["conflicts_with"] = list(opt_meta.conflicts_with)
        if opt_meta.requires:
            f_schema["requires"] = list(opt_meta.requires)

        if opt_meta.validate is not None:
            fns = (
                (opt_meta.validate,)
                if callable(opt_meta.validate)
                else tuple(opt_meta.validate)
            )
            f_vids: list[str] = []
            for fn in fns:
                vid = f"v{len(validators)}"
                validators[vid] = (type_plan, fn)
                f_vids.append(vid)
            if len(f_vids) == 1:
                f_schema["validator"] = f_vids[0]
            elif f_vids:
                f_schema["validators"] = f_vids

        schema_fields.append(f_schema)
        field_bindings.append(
            FieldBinding(
                attr_name=f.name,
                key_name=f.name,
                type_plan=type_plan,
            )
        )

    scope_schema: dict[str, Any] = {
        "fields": schema_fields,
        "subcommands": schema_subcommands,
        "subcommand_required": subcommand_attr is not None and not subcommand_optional,
    }
    if getattr(cls, "__clic_no_cli__", False):
        scope_schema["no_cli"] = True
    if getattr(cls, "__clic_no_config__", False):
        scope_schema["no_config"] = True
    if getattr(cls, "__clic_no_env__", False):
        scope_schema["no_env"] = True
    cls_remaps = getattr(cls, "__clic_remaps__", ())
    if cls_remaps:
        scope_schema["remaps"] = [r.to_schema() for r in cls_remaps]
    scope_plan = ScopePlan(
        cls=cls,
        fields=tuple(field_bindings),
        flattened=tuple(flattened_bindings),
        packs=tuple(pack_bindings),
        subcommand_attr=subcommand_attr,
        subcommand_optional=subcommand_optional,
        subcommands=tuple(subcommand_variants),
        subcommand_nullable=subcommand_nullable,
        subcommand_default=subcommand_default,
        subcommand_default_factory=subcommand_default_factory,
    )
    scope_validator_ids = list(lifted_validator_ids)
    cls_validators = (
        *tuple(getattr(cls, "__clic_validators__", ())),
        *tuple(extra_validators),
    )
    if cls_validators:
        scope_type_plan = TypePlan(kind="struct", py_type=cls, struct_plan=scope_plan)
        for fn in cls_validators:
            vid = f"v{len(validators)}"
            validators[vid] = (scope_type_plan, fn)
            scope_validator_ids.append(vid)
    if scope_validator_ids:
        scope_schema["validators"] = scope_validator_ids
    return scope_schema, scope_plan


def _serialize_pack_default(field_name: str, pack_kind: str, value: Any) -> str:
    if pack_kind == "verbosity":
        if not isinstance(value, Verbosity) or not isinstance(value.level, LogLevel):
            raise TypeError(
                f"default for `{field_name}` must be `Verbosity`, got {type(value).__name__}"
            )
        return value.level.value
    if pack_kind == "color":
        if not isinstance(value, Color):
            raise TypeError(
                f"default for `{field_name}` must be `Color`, got {type(value).__name__}"
            )
        return value.value
    if pack_kind == "format":
        if not isinstance(value, Format):
            raise TypeError(
                f"default for `{field_name}` must be `Format`, got {type(value).__name__}"
            )
        return value.value
    raise ValueError(f"unknown pack kind `{pack_kind}`")


def _source_flags(rule: str | dict[str, bool]) -> tuple[bool, bool, bool, bool]:
    if isinstance(rule, dict):
        return (
            bool(rule.get("cli", True)),
            bool(rule.get("config", True)),
            bool(rule.get("env", True)),
            bool(rule.get("prompt", True)),
        )
    mapping = {
        "any": (True, True, True, True),
        "cli_only": (True, False, False, False),
        "config_only": (False, True, False, False),
        "env_only": (False, False, True, False),
        "no_cli": (False, True, True, True),
        "no_env": (True, True, False, True),
        "no_config": (True, False, True, True),
    }
    return mapping[rule]


def _encode_source_flags(
    cli: bool, config: bool, env: bool, prompt: bool
) -> str | dict[str, bool]:
    named = {
        (True, True, True, True): "any",
        (True, False, False, False): "cli_only",
        (False, True, False, False): "config_only",
        (False, False, True, False): "env_only",
        (False, True, True, True): "no_cli",
        (True, True, False, True): "no_env",
        (True, False, True, True): "no_config",
    }
    key = (cli, config, env, prompt)
    if key in named:
        return named[key]
    return {"cli": cli, "config": config, "env": env, "prompt": prompt}


def _intersect_source_rules(
    a: str | dict[str, bool], b: str | dict[str, bool]
) -> str | dict[str, bool]:
    c1, f1, e1, p1 = _source_flags(a)
    c2, f2, e2, p2 = _source_flags(b)
    return _encode_source_flags(c1 and c2, f1 and f2, e1 and e2, p1 and p2)


def _resolve_source_rule(field_name: str, opt_meta: Opt) -> str | dict[str, bool]:
    only = [
        name
        for name, enabled in (
            ("cli_only", opt_meta.cli_only),
            ("config_only", opt_meta.config_only),
            ("env_only", opt_meta.env_only),
        )
        if enabled
    ]
    if len(only) > 1:
        raise ValueError(f"conflicting source rules on field `{field_name}`: {only}")
    if only:
        kind = only[0]
        if kind == "cli_only" and opt_meta.no_cli:
            raise ValueError(f"field `{field_name}` cannot combine `cli_only` and `no_cli`")
        if kind == "config_only" and opt_meta.no_config:
            raise ValueError(f"field `{field_name}` cannot combine `config_only` and `no_config`")
        if kind == "env_only" and opt_meta.no_env:
            raise ValueError(f"field `{field_name}` cannot combine `env_only` and `no_env`")
        return kind
    cli = not opt_meta.no_cli
    config = not opt_meta.no_config
    env = not opt_meta.no_env
    prompt = not opt_meta.no_prompt
    return _encode_source_flags(cli, config, env, prompt)


def _extract_subcommand_classes(
    tp: Any, owner_name: str, field_name: str
) -> tuple[list[type[Any]], bool]:
    origin = get_origin(tp)
    if origin in (Union, types.UnionType):
        args = get_args(tp)
        is_opt = type(None) in args
        classes = [a for a in args if a is not type(None)]
    else:
        is_opt = False
        classes = [tp]
    for sub_cls in classes:
        if not (isinstance(sub_cls, type) and is_dataclass(sub_cls)):
            raise TypeError(
                f"{owner_name}.{field_name}: subcommand variant must be a dataclass, got {sub_cls!r}"
            )
    if not classes:
        raise ValueError(f"{owner_name}.{field_name}: subcommand union cannot be empty")
    return classes, is_opt


def _build_union_value_enum(
    variant_classes: list[type[Any]],
    *,
    localns: dict[str, Any] | None,
    validators: ValidatorMap,
    parsers: ParserMap,
    default_pool: list[Any],
) -> tuple[dict[str, Any], TypePlan]:
    schema_variants: list[dict[str, Any]] = []
    variant_plans: list[EnumVariantPlan] = []
    pending_variant_validators: list[tuple[dict[str, Any], tuple[Callable[[Any], Any], ...]]] = []
    for vcls in variant_classes:
        explicit = getattr(vcls, "__clic_variant_name__", None)
        vname = explicit if explicit else to_kebab_case(vcls.__name__)
        vdoc = clean_class_doc(vcls)
        vdep = getattr(vcls, "__clic_variant_deprecated__", False)
        vvals = tuple(getattr(vcls, "__clic_variant_validators__", ()))
        vfields = [f for f in fields(vcls) if f.init]
        is_newtype_marked = bool(getattr(vcls, "__clic_variant_newtype__", False))

        if len(vfields) == 0:
            v_entry: dict[str, Any] = {"name": vname, "doc": vdoc, "payload": None}
            variant_plans.append(EnumVariantPlan(name=vname, cls=vcls, kind="unit"))
        elif len(vfields) == 1 and (is_newtype_marked or vfields[0].name == "value"):
            f0 = vfields[0]
            hints = _resolve_type_hints(vcls, localns=localns)
            base_tp, opt_meta = _unwrap_annotated(hints.get(f0.name, Any))
            p_schema, p_plan = _build_type(
                base_tp,
                opt_meta.bits,
                localns=localns,
                validators=validators,
                parsers=parsers,
                default_pool=default_pool,
                leaf_parser=opt_meta.parse,
            )
            v_entry = {"name": vname, "doc": vdoc, "payload": p_schema}
            newtype_constraints = _build_constraints(f0.name, opt_meta)
            if newtype_constraints:
                v_entry["constraints"] = newtype_constraints
            if opt_meta.validate is not None:
                field_fns = (
                    (opt_meta.validate,)
                    if callable(opt_meta.validate)
                    else tuple(opt_meta.validate)
                )
                wrapped_field_fns = tuple(
                    (
                        lambda variant_inst, _fn=fn, _attr=f0.name: _fn(
                            getattr(variant_inst, _attr)
                        )
                    )
                    for fn in field_fns
                )
                vvals = (*wrapped_field_fns, *vvals)
            variant_plans.append(
                EnumVariantPlan(
                    name=vname,
                    cls=vcls,
                    kind="newtype",
                    payload_plan=p_plan,
                    newtype_attr=f0.name,
                )
            )
        else:
            s_schema, s_plan = _build_scope(
                vcls,
                localns=localns,
                validators=validators,
                parsers=parsers,
                default_pool=default_pool,
                allow_auto_flatten_packs=False,
            )
            if s_schema["subcommands"]:
                raise TypeError(
                    f"value enum variant `{vcls.__name__}` cannot declare a subcommand"
                )
            payload_obj: dict[str, Any] = {"kind": "struct", "fields": s_schema["fields"]}
            if s_schema.get("validators"):
                payload_obj["validators"] = s_schema["validators"]
            v_entry = {"name": vname, "doc": vdoc, "payload": payload_obj}
            variant_plans.append(
                EnumVariantPlan(
                    name=vname,
                    cls=vcls,
                    kind="struct",
                    struct_plan=s_plan,
                )
            )
        if vdep is not False:
            v_entry["deprecated"] = vdep
        if vvals:
            pending_variant_validators.append((v_entry, vvals))
        schema_variants.append(v_entry)

    enum_plan = TypePlan(
        kind="union_enum",
        py_type=Union[tuple(variant_classes)],
        union_variants=tuple(variant_plans),
    )
    for v_entry, fns in pending_variant_validators:
        v_ids: list[str] = []
        for fn in fns:
            vid = f"v{len(validators)}"
            validators[vid] = (enum_plan, fn)
            v_ids.append(vid)
        v_entry["validators"] = v_ids

    return (
        {"kind": "enum", "variants": schema_variants},
        enum_plan,
    )


def _type_contains_secret(plan: TypePlan) -> bool:
    if plan.kind == "secret":
        return True
    if plan.inner is not None and _type_contains_secret(plan.inner):
        return True
    if any(_type_contains_secret(e) for e in plan.elems):
        return True
    if plan.struct_plan is not None:
        return any(_type_contains_secret(f.type_plan) for f in plan.struct_plan.fields)
    return False


def _custom_type_label(tp: Any) -> str:
    if isinstance(tp, type):
        kebab = to_kebab_case(tp.__name__)
        if kebab and kebab != "value":
            return kebab
    return "custom"


def _build_type(
    tp: Any,
    bits: str | None = None,
    *,
    localns: dict[str, Any] | None = None,
    validators: ValidatorMap,
    parsers: ParserMap,
    default_pool: list[Any],
    leaf_parser: Callable[[str], Any] | None = None,
) -> tuple[dict[str, Any], TypePlan]:
    tp = _unwrap_alias(tp)
    if get_origin(tp) is Annotated:
        tp, inner_opt = _unwrap_annotated(tp)
        if bits is None:
            bits = inner_opt.bits
        if leaf_parser is None:
            leaf_parser = inner_opt.parse
    origin = get_origin(tp)
    args = get_args(tp)

    if origin is Literal:
        if not args:
            raise TypeError("Literal[...] requires at least one string choice")
        vals: list[str] = []
        for a in args:
            if not isinstance(a, str):
                raise TypeError(
                    f"clic Literal[...] only supports string choices, got {a!r}"
                )
            if a not in vals:
                vals.append(a)
        return (
            {
                "kind": "enum",
                "variants": [{"name": v, "doc": "", "payload": None} for v in vals],
            },
            TypePlan(kind="literal", py_type=tp, literal_values=tuple(vals)),
        )

    if origin in (Union, types.UnionType):
        has_none = type(None) in args
        non_none = [a for a in args if a is not type(None)]
        if has_none and len(non_none) == 1:
            inner_schema, inner_plan = _build_type(
                non_none[0],
                bits,
                localns=localns,
                validators=validators,
                parsers=parsers,
                default_pool=default_pool,
                leaf_parser=leaf_parser,
            )
            return (
                {"kind": "optional", "inner": inner_schema},
                TypePlan(kind="optional", py_type=tp, inner=inner_plan),
            )
        if (
            leaf_parser is None
            and len(non_none) >= 2
            and all(isinstance(a, type) and is_dataclass(a) for a in non_none)
        ):
            enum_schema, enum_plan = _build_union_value_enum(
                non_none,
                localns=localns,
                validators=validators,
                parsers=parsers,
                default_pool=default_pool,
            )
            if has_none:
                return (
                    {"kind": "optional", "inner": enum_schema},
                    TypePlan(kind="optional", py_type=tp, inner=enum_plan),
                )
            return enum_schema, enum_plan
        if leaf_parser is None:
            raise TypeError(
                f"unsupported Union type {tp!r}; use `Optional[T]`, a union of dataclasses "
                "for a value enum, or mark subcommand unions with `clic.opt(subcommand=True)`"
            )

    if origin is Secret or tp is Secret:
        inner_tp = args[0] if args else str
        inner_schema, inner_plan = _build_type(
            inner_tp,
            bits,
            localns=localns,
            validators=validators,
            parsers=parsers,
            default_pool=default_pool,
            leaf_parser=leaf_parser,
        )
        return (
            {"kind": "secret", "inner": inner_schema},
            TypePlan(kind="secret", py_type=Secret, inner=inner_plan),
        )

    if origin is list or tp is list:
        elem_tp = args[0] if args else str
        inner_schema, inner_plan = _build_type(
            elem_tp,
            None,
            localns=localns,
            validators=validators,
            parsers=parsers,
            default_pool=default_pool,
            leaf_parser=leaf_parser,
        )
        return (
            {"kind": "list", "inner": inner_schema},
            TypePlan(kind="list", py_type=list, inner=inner_plan),
        )

    if origin in (set, frozenset) or tp in (set, frozenset):
        kind_name = (
            "frozenset" if (origin is frozenset or tp is frozenset) else "set"
        )
        py_cls = frozenset if kind_name == "frozenset" else set
        elem_tp = args[0] if args else str
        inner_schema, inner_plan = _build_type(
            elem_tp,
            None,
            localns=localns,
            validators=validators,
            parsers=parsers,
            default_pool=default_pool,
            leaf_parser=leaf_parser,
        )
        return (
            {"kind": "list", "inner": inner_schema},
            TypePlan(kind=kind_name, py_type=py_cls, inner=inner_plan),
        )

    if origin is dict or tp is dict:
        if len(args) == 2 and _unwrap_alias(args[0]) is not str:
            raise TypeError(f"clic map keys must be `str`, got {args[0]!r}")
        val_tp = args[1] if len(args) == 2 else str
        inner_schema, inner_plan = _build_type(
            val_tp,
            None,
            localns=localns,
            validators=validators,
            parsers=parsers,
            default_pool=default_pool,
            leaf_parser=leaf_parser,
        )
        return (
            {"kind": "map", "inner": inner_schema},
            TypePlan(kind="map", py_type=dict, inner=inner_plan),
        )

    if origin is tuple:
        if not args:
            raise TypeError(f"typed tuple required, got {tp!r}")
        if len(args) == 2 and args[1] is Ellipsis:
            inner_schema, inner_plan = _build_type(
                args[0],
                None,
                localns=localns,
                validators=validators,
                parsers=parsers,
                default_pool=default_pool,
                leaf_parser=leaf_parser,
            )
            return (
                {"kind": "list", "inner": inner_schema},
                TypePlan(kind="var_tuple", py_type=tuple, inner=inner_plan),
            )
        elem_schemas = []
        elem_plans = []
        for elem in args:
            es, ep = _build_type(
                elem,
                None,
                localns=localns,
                validators=validators,
                parsers=parsers,
                default_pool=default_pool,
                leaf_parser=leaf_parser,
            )
            elem_schemas.append(es)
            elem_plans.append(ep)
        return (
            {"kind": "tuple", "elems": elem_schemas},
            TypePlan(kind="tuple", py_type=tuple, elems=tuple(elem_plans)),
        )

    if leaf_parser is not None:
        pid = f"p{len(parsers)}"
        parsers[pid] = leaf_parser
        label = _custom_type_label(tp)
        return (
            {"kind": "custom", "name": label, "parser": pid},
            TypePlan(
                kind="custom",
                py_type=tp,
                parser_id=pid,
                parser_fn=leaf_parser,
            ),
        )

    if isinstance(tp, type) and tp in _STDLIB_LEAVES:
        label, std_parser, std_formatter = _STDLIB_LEAVES[tp]
        pid = f"p{len(parsers)}"
        parsers[pid] = std_parser
        return (
            {"kind": "custom", "name": label, "parser": pid},
            TypePlan(
                kind="custom",
                py_type=tp,
                parser_id=pid,
                parser_fn=std_parser,
                formatter=std_formatter,
            ),
        )

    if tp is bool:
        return {"kind": "bool"}, TypePlan(kind="bool", py_type=bool)
    if tp is int:
        width = bits if bits is not None else "i64"
        return {"kind": "int", "bits": width}, TypePlan(kind="int", py_type=int)
    if tp is float:
        width = bits if bits is not None else "f64"
        return {"kind": "float", "bits": width}, TypePlan(kind="float", py_type=float)
    if tp is str:
        return {"kind": "string"}, TypePlan(kind="string", py_type=str)
    if tp is Path:
        return {"kind": "path"}, TypePlan(kind="clic_path", py_type=Path)
    if tp is pathlib.Path:
        return {"kind": "path", "resolve": False}, TypePlan(
            kind="pathlib_path", py_type=pathlib.Path
        )
    if tp is Written:
        return {"kind": "written"}, TypePlan(kind="written", py_type=Written)
    if tp is Verbosity:
        return {"kind": "verbosity"}, TypePlan(kind="verbosity", py_type=Verbosity)
    if tp is Color:
        return {"kind": "color"}, TypePlan(kind="color", py_type=Color)
    if tp is Format:
        return {"kind": "format"}, TypePlan(kind="format", py_type=Format)

    if isinstance(tp, type) and issubclass(tp, Enum):
        enum_map: dict[str, Enum] = {}
        enum_rev: dict[Enum, str] = {}
        variants: list[dict[str, Any]] = []
        for member in tp:
            vname = (
                member.value
                if isinstance(member.value, str)
                else to_kebab_case(member.name)
            )
            enum_map[vname] = member
            enum_rev[member] = vname
            variants.append({"name": vname, "doc": "", "payload": None})
        return (
            {"kind": "enum", "variants": variants},
            TypePlan(
                kind="enum",
                py_type=tp,
                enum_map=enum_map,
                enum_rev=enum_rev,
            ),
        )

    if isinstance(tp, type) and is_dataclass(tp):
        sub_schema, sub_plan = _build_scope(
            tp,
            localns=localns,
            validators=validators,
            parsers=parsers,
            default_pool=default_pool,
            allow_auto_flatten_packs=False,
        )
        if sub_schema["subcommands"]:
            raise TypeError(
                f"nested table dataclass `{tp.__name__}` cannot declare a subcommand"
            )
        struct_obj: dict[str, Any] = {"kind": "struct", "fields": sub_schema["fields"]}
        if sub_schema.get("no_cli"):
            struct_obj["no_cli"] = True
        if sub_schema.get("no_config"):
            struct_obj["no_config"] = True
        if sub_schema.get("no_env"):
            struct_obj["no_env"] = True
        if sub_schema.get("remaps"):
            struct_obj["remaps"] = sub_schema["remaps"]
        if sub_schema.get("validators"):
            struct_obj["validators"] = sub_schema["validators"]
        return (
            struct_obj,
            TypePlan(kind="struct", py_type=tp, struct_plan=sub_plan),
        )

    raise TypeError(f"unsupported clic field type: {tp!r}")


def materialize_scope(
    plan: ScopePlan,
    values: dict[str, Any],
    active_subcommands: list[str],
    *,
    custom_pool: list[Any] | None = None,
    default_pool: list[Any] | None = None,
) -> Any:
    kwargs: dict[str, Any] = {}
    for pack in plan.packs:
        raw = values[pack.attr_name]
        if pack.pack_kind == "verbosity":
            kwargs[pack.attr_name] = Verbosity(LogLevel(raw))
        elif pack.pack_kind == "color":
            kwargs[pack.attr_name] = Color(raw)
        elif pack.pack_kind == "format":
            kwargs[pack.attr_name] = Format(raw)

    for flat in plan.flattened:
        kwargs[flat.attr_name] = materialize_scope(
            flat.sub_plan,
            values,
            [],
            custom_pool=custom_pool,
            default_pool=default_pool,
        )

    for binding in plan.fields:
        kwargs[binding.attr_name] = materialize_value(
            binding.type_plan,
            values[binding.key_name],
            custom_pool=custom_pool,
            default_pool=default_pool,
        )

    if plan.subcommand_attr is not None:
        if active_subcommands:
            head, tail = active_subcommands[0], active_subcommands[1:]
            variant = next(v for v in plan.subcommands if v.config_key == head)
            sub_values = values.get(variant.config_key, {})
            kwargs[plan.subcommand_attr] = materialize_scope(
                variant.scope,
                sub_values,
                tail,
                custom_pool=custom_pool,
                default_pool=default_pool,
            )
        else:
            if plan.subcommand_default_factory is not None:
                kwargs[plan.subcommand_attr] = plan.subcommand_default_factory()
            else:
                kwargs[plan.subcommand_attr] = plan.subcommand_default

    return plan.cls(**kwargs)


def materialize_value(
    plan: TypePlan,
    raw: Any,
    *,
    custom_pool: list[Any] | None = None,
    default_pool: list[Any] | None = None,
) -> Any:
    if plan.kind == "optional":
        if raw is None:
            return None
        assert plan.inner is not None
        return materialize_value(
            plan.inner, raw, custom_pool=custom_pool, default_pool=default_pool
        )
    if plan.kind == "secret":
        assert plan.inner is not None
        return Secret(
            materialize_value(
                plan.inner, raw, custom_pool=custom_pool, default_pool=default_pool
            )
        )
    if plan.kind == "custom":
        if isinstance(raw, dict):
            if "__clic_obj__" in raw and custom_pool is not None:
                return custom_pool[int(raw["__clic_obj__"])]
            if "__clic_def__" in raw and default_pool is not None:
                return copy.deepcopy(default_pool[int(raw["__clic_def__"])])
        if isinstance(raw, str) and plan.parser_fn is not None:
            return plan.parser_fn(raw)
        return raw
    if plan.kind == "bool":
        return bool(raw)
    if plan.kind == "int":
        return int(raw)
    if plan.kind == "float":
        return float(raw)
    if plan.kind == "string":
        return str(raw)
    if plan.kind == "clic_path":
        return Path(raw)
    if plan.kind == "pathlib_path":
        return pathlib.Path(raw)
    if plan.kind == "written":
        folder = pathlib.Path(raw["folder"]) if raw.get("folder") is not None else None
        return Written(text=raw["text"], folder=folder)
    if plan.kind == "verbosity":
        return Verbosity(LogLevel(raw))
    if plan.kind == "color":
        return Color(raw)
    if plan.kind == "format":
        return Format(raw)
    if plan.kind == "enum":
        assert plan.enum_map is not None
        return plan.enum_map[raw]
    if plan.kind == "literal":
        return str(raw)
    if plan.kind == "union_enum":
        if isinstance(raw, str):
            v = next(x for x in plan.union_variants if x.name == raw)
            return v.cls()
        vname = raw["variant"]
        vval = raw["value"]
        v = next(x for x in plan.union_variants if x.name == vname)
        if v.kind == "newtype":
            assert v.payload_plan is not None and v.newtype_attr is not None
            return v.cls(
                **{
                    v.newtype_attr: materialize_value(
                        v.payload_plan,
                        vval,
                        custom_pool=custom_pool,
                        default_pool=default_pool,
                    )
                }
            )
        assert v.struct_plan is not None
        return materialize_scope(
            v.struct_plan,
            vval,
            [],
            custom_pool=custom_pool,
            default_pool=default_pool,
        )
    if plan.kind == "list":
        assert plan.inner is not None
        return [
            materialize_value(
                plan.inner, item, custom_pool=custom_pool, default_pool=default_pool
            )
            for item in raw
        ]
    if plan.kind == "set":
        assert plan.inner is not None
        return {
            materialize_value(
                plan.inner, item, custom_pool=custom_pool, default_pool=default_pool
            )
            for item in raw
        }
    if plan.kind == "frozenset":
        assert plan.inner is not None
        return frozenset(
            materialize_value(
                plan.inner, item, custom_pool=custom_pool, default_pool=default_pool
            )
            for item in raw
        )
    if plan.kind == "var_tuple":
        assert plan.inner is not None
        return tuple(
            materialize_value(
                plan.inner, item, custom_pool=custom_pool, default_pool=default_pool
            )
            for item in raw
        )
    if plan.kind == "map":
        assert plan.inner is not None
        return {
            k: materialize_value(
                plan.inner, v, custom_pool=custom_pool, default_pool=default_pool
            )
            for k, v in raw.items()
        }
    if plan.kind == "tuple":
        return tuple(
            materialize_value(
                ep, item, custom_pool=custom_pool, default_pool=default_pool
            )
            for ep, item in zip(plan.elems, raw, strict=True)
        )
    if plan.kind == "struct":
        assert plan.struct_plan is not None
        active = _infer_active_subcommands(plan.struct_plan, raw)
        return materialize_scope(
            plan.struct_plan,
            raw,
            active,
            custom_pool=custom_pool,
            default_pool=default_pool,
        )
    return raw


def _infer_active_subcommands(plan: ScopePlan, values: dict[str, Any]) -> list[str]:
    if plan.subcommand_attr is None:
        return []
    for variant in plan.subcommands:
        sub_val = values.get(variant.config_key)
        if isinstance(sub_val, dict):
            return [
                variant.config_key,
                *_infer_active_subcommands(variant.scope, sub_val),
            ]
    return []


def serialize_scope(
    plan: ScopePlan,
    instance: Any,
    *,
    custom_pool: list[Any] | None = None,
    default_pool: list[Any] | None = None,
) -> tuple[dict[str, Any], list[str]]:
    out: dict[str, Any] = {}
    for pack in plan.packs:
        val = getattr(instance, pack.attr_name)
        if pack.pack_kind == "verbosity":
            out[pack.attr_name] = (
                val.level.value if isinstance(val, Verbosity) else val.value
            )
        else:
            out[pack.attr_name] = val.value

    for flat in plan.flattened:
        sub_inst = getattr(instance, flat.attr_name)
        flat_vals, _ = serialize_scope(
            flat.sub_plan,
            sub_inst,
            custom_pool=custom_pool,
            default_pool=default_pool,
        )
        out.update(flat_vals)

    for binding in plan.fields:
        val = getattr(instance, binding.attr_name)
        out[binding.key_name] = serialize_value(
            binding.type_plan,
            val,
            custom_pool=custom_pool,
            default_pool=default_pool,
        )

    active_subs: list[str] = []
    if plan.subcommand_attr is not None:
        sub_inst = getattr(instance, plan.subcommand_attr)
        if sub_inst is not None:
            matched_sub = False
            for variant in plan.subcommands:
                if type(sub_inst) is variant.cls or isinstance(sub_inst, variant.cls):
                    sub_vals, tail = serialize_scope(
                        variant.scope,
                        sub_inst,
                        custom_pool=custom_pool,
                        default_pool=default_pool,
                    )
                    out[variant.config_key] = sub_vals
                    active_subs = [variant.config_key, *tail]
                    matched_sub = True
                    break
            if not matched_sub:
                expected = ", ".join(v.cls.__name__ for v in plan.subcommands)
                msg = (
                    f"invalid subcommand value of type `{type(sub_inst).__name__}` "
                    f"(expected one of: {expected})"
                )
                raise ClicError(
                    ErrorKind.VALIDATION,
                    clic_exit.ERROR,
                    msg,
                    [Issue(ErrorKind.VALIDATION, msg, path=(plan.subcommand_attr,))],
                )
        elif plan.subcommand_optional and not plan.subcommand_nullable:
            msg = "missing required subcommand"
            raise ClicError(
                ErrorKind.VALIDATION,
                clic_exit.ERROR,
                msg,
                [Issue(ErrorKind.VALIDATION, msg, path=(plan.subcommand_attr,))],
            )

    return out, active_subs


def serialize_value(
    plan: TypePlan,
    value: Any,
    *,
    custom_pool: list[Any] | None = None,
    default_pool: list[Any] | None = None,
) -> Any:
    if plan.kind == "optional":
        if value is None:
            return None
        assert plan.inner is not None
        return serialize_value(
            plan.inner, value, custom_pool=custom_pool, default_pool=default_pool
        )
    if value is None:
        raise TypeError(f"expected `{plan.kind}`, got None")
    if plan.kind == "secret":
        assert plan.inner is not None
        if not isinstance(value, Secret):
            raise TypeError(f"expected `Secret`, got {type(value).__name__}")
        return serialize_value(
            plan.inner,
            value.expose(),
            custom_pool=custom_pool,
            default_pool=default_pool,
        )
    if plan.kind == "custom":
        if isinstance(plan.py_type, type) and plan.py_type in _STDLIB_LEAVES:
            if not isinstance(value, plan.py_type) or (
                plan.py_type is datetime.date
                and isinstance(value, datetime.datetime)
            ):
                raise TypeError(
                    f"expected `{plan.py_type.__name__}`, got {type(value).__name__}"
                )
        if default_pool is not None:
            idx = len(default_pool)
            default_pool.append(value)
            return {"__clic_def__": idx}
        if custom_pool is not None:
            idx = len(custom_pool)
            custom_pool.append(value)
            return {"__clic_obj__": idx}
        if plan.formatter is not None:
            return plan.formatter(value)
        return str(value)
    if plan.kind == "bool":
        if not isinstance(value, bool):
            raise TypeError(f"expected `bool`, got {type(value).__name__}")
        return value
    if plan.kind == "int":
        if not isinstance(value, int) or isinstance(value, bool):
            raise TypeError(f"expected `int`, got {type(value).__name__}")
        return value
    if plan.kind == "float":
        if not isinstance(value, (int, float)) or isinstance(value, bool):
            raise TypeError(f"expected `float`, got {type(value).__name__}")
        fval = float(value)
        if math.isnan(fval):
            return "NaN"
        if math.isinf(fval):
            return "Infinity" if fval > 0 else "-Infinity"
        return fval
    if plan.kind == "string":
        if not isinstance(value, str):
            raise TypeError(f"expected `str`, got {type(value).__name__}")
        return value
    if plan.kind == "clic_path":
        if not isinstance(value, (Path, pathlib.Path)):
            raise TypeError(f"expected `clic.Path`, got {type(value).__name__}")
        return str(value)
    if plan.kind == "pathlib_path":
        if not isinstance(value, pathlib.Path):
            raise TypeError(f"expected `pathlib.Path`, got {type(value).__name__}")
        return str(value)
    if plan.kind == "written":
        if not isinstance(value, Written):
            raise TypeError(f"expected `Written`, got {type(value).__name__}")
        return {
            "text": value.text,
            "folder": str(value.folder) if value.folder is not None else None,
        }
    if plan.kind == "verbosity":
        if not isinstance(value, Verbosity) or not isinstance(value.level, LogLevel):
            raise TypeError(f"expected `Verbosity`, got {type(value).__name__}")
        return value.level.value
    if plan.kind == "color":
        if not isinstance(value, Color):
            raise TypeError(f"expected `Color`, got {type(value).__name__}")
        return value.value
    if plan.kind == "format":
        if not isinstance(value, Format):
            raise TypeError(f"expected `Format`, got {type(value).__name__}")
        return value.value
    if plan.kind == "enum":
        assert plan.enum_rev is not None
        if not isinstance(value, plan.py_type) or value not in plan.enum_rev:
            raise TypeError(
                f"expected `{plan.py_type.__name__}`, got {type(value).__name__}"
            )
        return plan.enum_rev[value]
    if plan.kind == "literal":
        if not isinstance(value, str):
            expected = ", ".join(repr(v) for v in plan.literal_values)
            raise TypeError(
                f"expected one of {expected}, got {type(value).__name__}"
            )
        return value
    if plan.kind == "union_enum":
        for v in plan.union_variants:
            if type(value) is v.cls or isinstance(value, v.cls):
                if v.kind == "unit":
                    return v.name
                if v.kind == "newtype":
                    assert v.payload_plan is not None and v.newtype_attr is not None
                    return {
                        "variant": v.name,
                        "value": serialize_value(
                            v.payload_plan,
                            getattr(value, v.newtype_attr),
                            custom_pool=custom_pool,
                            default_pool=default_pool,
                        ),
                    }
                assert v.struct_plan is not None
                s_vals, _ = serialize_scope(
                    v.struct_plan,
                    value,
                    custom_pool=custom_pool,
                    default_pool=default_pool,
                )
                return {"variant": v.name, "value": s_vals}
        raise TypeError(f"unexpected variant instance {value!r}")
    if plan.kind == "list":
        assert plan.inner is not None
        if not isinstance(value, list):
            raise TypeError(f"expected `list`, got {type(value).__name__}")
        return [
            serialize_value(
                plan.inner, item, custom_pool=custom_pool, default_pool=default_pool
            )
            for item in value
        ]
    if plan.kind in ("set", "frozenset"):
        assert plan.inner is not None
        expected_cls = frozenset if plan.kind == "frozenset" else set
        if not isinstance(value, expected_cls):
            raise TypeError(
                f"expected `{plan.kind}`, got {type(value).__name__}"
            )
        serialized = [
            serialize_value(
                plan.inner, item, custom_pool=custom_pool, default_pool=default_pool
            )
            for item in value
        ]
        serialized.sort(key=lambda x: json.dumps(x, sort_keys=True, allow_nan=False))
        return serialized
    if plan.kind == "var_tuple":
        assert plan.inner is not None
        if not isinstance(value, tuple):
            raise TypeError(f"expected `tuple`, got {type(value).__name__}")
        return [
            serialize_value(
                plan.inner, item, custom_pool=custom_pool, default_pool=default_pool
            )
            for item in value
        ]
    if plan.kind == "map":
        assert plan.inner is not None
        if not isinstance(value, dict):
            raise TypeError(f"expected `dict`, got {type(value).__name__}")
        out_map: dict[str, Any] = {}
        for k, v in value.items():
            if not isinstance(k, str):
                raise TypeError(f"expected `str` dict key, got {type(k).__name__}")
            out_map[k] = serialize_value(
                plan.inner, v, custom_pool=custom_pool, default_pool=default_pool
            )
        return out_map
    if plan.kind == "tuple":
        if not isinstance(value, tuple):
            raise TypeError(f"expected `tuple`, got {type(value).__name__}")
        if len(value) != len(plan.elems):
            raise TypeError(
                f"expected tuple of length {len(plan.elems)}, got {len(value)}"
            )
        return [
            serialize_value(
                ep, item, custom_pool=custom_pool, default_pool=default_pool
            )
            for ep, item in zip(plan.elems, value, strict=True)
        ]
    if plan.kind == "struct":
        assert plan.struct_plan is not None
        if not isinstance(value, plan.py_type):
            raise TypeError(
                f"expected `{plan.py_type.__name__}`, got {type(value).__name__}"
            )
        vals, _ = serialize_scope(
            plan.struct_plan,
            value,
            custom_pool=custom_pool,
            default_pool=default_pool,
        )
        return vals
    return value
