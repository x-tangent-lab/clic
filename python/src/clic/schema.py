"""Dataclass schema introspection, materialization, serialization, and custom
Python validator execution for `clic`."""

from __future__ import annotations

from dataclasses import MISSING, dataclass, fields, is_dataclass
from enum import Enum
import inspect
import pathlib
import types
from typing import Annotated, Any, Callable, Union, get_args, get_origin, get_type_hints

from .types import (
    Color,
    Discover,
    Format,
    Issue,
    LogLevel,
    Meta,
    Opt,
    Path,
    Secret,
    Verbosity,
    Written,
)


def to_kebab_case(name: str) -> str:
    """Converts `PascalCase` or `snake_case` to `kebab-case` (matching `clic-derive`)."""
    out: list[str] = []
    for i, ch in enumerate(name):
        if ch == "_":
            out.append("-")
        elif ch.isupper():
            if i > 0:
                prev = name[i - 1]
                next_lower = i + 1 < len(name) and name[i + 1].islower()
                if prev.islower() or prev.isdigit() or (prev.isupper() and next_lower):
                    out.append("-")
            out.append(ch.lower())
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
class TypePlan:
    kind: str
    py_type: Any
    inner: TypePlan | None = None
    elems: tuple[TypePlan, ...] = ()
    enum_map: dict[str, Enum] | None = None
    enum_rev: dict[Enum, str] | None = None
    struct_plan: ScopePlan | None = None


@dataclass(frozen=True)
class FieldBinding:
    attr_name: str
    key_name: str
    type_plan: TypePlan
    validator: Callable[[Any], Any] | None = None
    is_secret: bool = False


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


def build_command_schema(
    cls: type[Any],
    *,
    name: str | None,
    version: str | None,
    about: str | None,
    env_prefix: str | None,
    no_env: bool,
    strict_env: bool,
    discover: Discover | tuple[str, ...] | list[str] | None,
    config_name: str | None,
    interactive: bool,
    overrides: str,
    meta: Meta | None,
    localns: dict[str, Any] | None = None,
) -> tuple[dict[str, Any], ScopePlan]:
    if not is_dataclass(cls):
        raise TypeError(f"@clic.command requires a dataclass, got {cls!r}")

    scope_schema, scope_plan = _build_scope(cls, localns=localns)
    cmd_name = name if name is not None else to_kebab_case(cls.__name__)
    cmd_about = about if about is not None else clean_class_doc(cls)

    if no_env:
        env_prefix_schema: dict[str, Any] = {"mode": "disabled"}
    elif env_prefix is not None:
        env_prefix_schema = {"mode": "custom", "value": env_prefix}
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
    if version is not None:
        schema["version"] = version
    if config_name is not None:
        schema["config_name"] = config_name
    if meta is not None:
        schema["meta"] = meta.to_schema()

    return schema, scope_plan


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


def _unwrap_annotated(tp: Any) -> tuple[Any, Opt]:
    if get_origin(tp) is Annotated:
        args = get_args(tp)
        base = args[0]
        found_opt: Opt | None = None
        for meta in args[1:]:
            if isinstance(meta, Opt):
                found_opt = meta
        return base, (found_opt if found_opt is not None else Opt())
    return tp, Opt()


def _build_scope(
    cls: type[Any], *, localns: dict[str, Any] | None = None
) -> tuple[dict[str, Any], ScopePlan]:
    hints = get_type_hints(cls, localns=localns, include_extras=True)
    schema_fields: list[dict[str, Any]] = []
    field_bindings: list[FieldBinding] = []
    flattened_bindings: list[FlattenedBinding] = []
    pack_bindings: list[PackBinding] = []
    subcommand_attr: str | None = None
    subcommand_optional = False
    subcommand_variants: list[SubcommandVariant] = []
    schema_subcommands: list[dict[str, Any]] = []

    for f in fields(cls):
        raw_tp = hints.get(f.name, Any)
        base_tp, opt_meta = _unwrap_annotated(raw_tp)

        if opt_meta.subcommand:
            if subcommand_attr is not None:
                raise ValueError(
                    f"{cls.__name__} can have at most one `subcommand=True` field"
                )
            subcommand_attr = f.name
            sub_classes, is_opt = _extract_subcommand_classes(base_tp, cls.__name__, f.name)
            subcommand_optional = is_opt or (
                f.default is not MISSING and f.default is None
            )
            for sub_cls in sub_classes:
                explicit = getattr(sub_cls, "__clic_subcommand_name__", None)
                cli_name = explicit if explicit else to_kebab_case(sub_cls.__name__)
                config_key = cli_name.replace("-", "_")
                sub_schema, sub_plan = _build_scope(sub_cls, localns=localns)
                schema_subcommands.append(
                    {
                        "name": cli_name,
                        "config_key": config_key,
                        "about": clean_class_doc(sub_cls),
                        "fields": sub_schema["fields"],
                        "subcommands": sub_schema["subcommands"],
                        "subcommand_required": sub_schema["subcommand_required"],
                    }
                )
                subcommand_variants.append(
                    SubcommandVariant(
                        cli_name=cli_name,
                        config_key=config_key,
                        cls=sub_cls,
                        scope=sub_plan,
                    )
                )
            continue

        if opt_meta.flatten:
            if base_tp is Verbosity:
                schema_fields.append({"name": f.name, "pack": "verbosity"})
                pack_bindings.append(PackBinding(f.name, "verbosity"))
                continue
            if base_tp is Color:
                schema_fields.append({"name": f.name, "pack": "color"})
                pack_bindings.append(PackBinding(f.name, "color"))
                continue
            if base_tp is Format:
                schema_fields.append({"name": f.name, "pack": "format"})
                pack_bindings.append(PackBinding(f.name, "format"))
                continue
            if is_dataclass(base_tp):
                sub_schema, sub_plan = _build_scope(base_tp, localns=localns)
                if sub_schema["subcommands"]:
                    raise ValueError(
                        f"cannot flatten dataclass `{base_tp.__name__}` containing a subcommand"
                    )
                schema_fields.extend(sub_schema["fields"])
                flattened_bindings.append(FlattenedBinding(f.name, sub_plan))
                continue
            raise TypeError(
                f"field `{f.name}` with `flatten=True` must be a dataclass or option pack"
            )

        type_schema, type_plan = _build_type(base_tp, opt_meta.bits, localns=localns)
        f_schema: dict[str, Any] = {
            "name": f.name,
            "doc": opt_meta.doc,
            "type": type_schema,
            "positional": opt_meta.positional,
            "countable": opt_meta.count,
            "allow_cli": opt_meta.allow_cli,
            "hidden": opt_meta.hidden,
        }
        if opt_meta.short is not None:
            f_schema["short"] = opt_meta.short
        if opt_meta.long is not None:
            f_schema["long"] = opt_meta.long

        has_default = f.default is not MISSING or f.default_factory is not MISSING
        if has_default:
            raw_def = f.default_factory() if f.default_factory is not MISSING else f.default
            f_schema["has_default"] = True
            f_schema["default_value"] = serialize_value(type_plan, raw_def)

        if opt_meta.env is not None and opt_meta.no_env:
            raise ValueError(f"field `{f.name}` cannot combine `env` and `no_env`")
        if opt_meta.no_env:
            f_schema["env"] = {"mode": "disabled"}
        elif opt_meta.env is not None:
            f_schema["env"] = {"mode": "custom", "value": opt_meta.env}

        source = _resolve_source_rule(f.name, opt_meta)
        if source != "any":
            f_schema["source"] = source

        if opt_meta.no_prompt:
            f_schema["prompt"] = {"mode": "never"}
        elif isinstance(opt_meta.prompt, str):
            f_schema["prompt"] = {"mode": "always", "label": opt_meta.prompt}
        elif opt_meta.prompt:
            f_schema["prompt"] = {"mode": "always", "label": None}

        constraints: list[dict[str, Any]] = []
        if opt_meta.min is not None:
            if isinstance(opt_meta.min, float):
                constraints.append({"kind": "min_float", "value": opt_meta.min})
            else:
                constraints.append({"kind": "min_int", "value": opt_meta.min})
        if opt_meta.max is not None:
            if isinstance(opt_meta.max, float):
                constraints.append({"kind": "max_float", "value": opt_meta.max})
            else:
                constraints.append({"kind": "max_int", "value": opt_meta.max})
        if opt_meta.non_empty:
            constraints.append({"kind": "non_empty"})
        if constraints:
            f_schema["constraints"] = constraints

        if opt_meta.conflicts_with:
            f_schema["conflicts_with"] = list(opt_meta.conflicts_with)
        if opt_meta.requires:
            f_schema["requires"] = list(opt_meta.requires)

        schema_fields.append(f_schema)
        field_bindings.append(
            FieldBinding(
                attr_name=f.name,
                key_name=f.name,
                type_plan=type_plan,
                validator=opt_meta.validate,
                is_secret=_type_is_secret(type_plan),
            )
        )

    scope_schema = {
        "fields": schema_fields,
        "subcommands": schema_subcommands,
        "subcommand_required": subcommand_attr is not None and not subcommand_optional,
    }
    scope_plan = ScopePlan(
        cls=cls,
        fields=tuple(field_bindings),
        flattened=tuple(flattened_bindings),
        packs=tuple(pack_bindings),
        subcommand_attr=subcommand_attr,
        subcommand_optional=subcommand_optional,
        subcommands=tuple(subcommand_variants),
    )
    return scope_schema, scope_plan


def _resolve_source_rule(field_name: str, opt_meta: Opt) -> str:
    chosen: list[str] = []
    if opt_meta.cli_only:
        chosen.append("cli_only")
    if opt_meta.config_only:
        chosen.append("config_only")
    if opt_meta.env_only:
        chosen.append("env_only")
    if opt_meta.no_cli:
        chosen.append("no_cli")
    if opt_meta.no_config:
        chosen.append("no_config")
    if opt_meta.no_env and not chosen:
        chosen.append("no_env")
    elif opt_meta.no_env and "env_only" in chosen:
        raise ValueError(f"field `{field_name}` cannot combine `no_env` and `env_only`")
    if len(chosen) > 1:
        raise ValueError(f"conflicting source rules on field `{field_name}`: {chosen}")
    return chosen[0] if chosen else "any"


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


def _build_type(
    tp: Any, bits: str | None = None, *, localns: dict[str, Any] | None = None
) -> tuple[dict[str, Any], TypePlan]:
    origin = get_origin(tp)
    args = get_args(tp)

    if origin in (Union, types.UnionType):
        non_none = [a for a in args if a is not type(None)]
        if type(None) in args and len(non_none) == 1:
            inner_schema, inner_plan = _build_type(non_none[0], bits, localns=localns)
            return (
                {"kind": "optional", "inner": inner_schema},
                TypePlan(kind="optional", py_type=tp, inner=inner_plan),
            )
        raise TypeError(
            f"unsupported Union type {tp!r}; use `Optional[T]` or mark subcommand unions with `clic.opt(subcommand=True)`"
        )

    if origin is Secret or tp is Secret:
        inner_tp = args[0] if args else str
        inner_schema, inner_plan = _build_type(inner_tp, bits, localns=localns)
        return (
            {"kind": "secret", "inner": inner_schema},
            TypePlan(kind="secret", py_type=Secret, inner=inner_plan),
        )

    if origin is list:
        elem_tp = args[0] if args else str
        inner_schema, inner_plan = _build_type(elem_tp, None, localns=localns)
        return (
            {"kind": "list", "inner": inner_schema},
            TypePlan(kind="list", py_type=list, inner=inner_plan),
        )

    if origin is dict:
        if len(args) == 2 and args[0] is not str:
            raise TypeError(f"clic map keys must be `str`, got {args[0]!r}")
        val_tp = args[1] if len(args) == 2 else str
        inner_schema, inner_plan = _build_type(val_tp, None, localns=localns)
        return (
            {"kind": "map", "inner": inner_schema},
            TypePlan(kind="map", py_type=dict, inner=inner_plan),
        )

    if origin is tuple:
        if not args or (len(args) == 2 and args[1] is Ellipsis):
            raise TypeError(f"fixed-length tuple required, got {tp!r}")
        elem_schemas = []
        elem_plans = []
        for elem in args:
            es, ep = _build_type(elem, None, localns=localns)
            elem_schemas.append(es)
            elem_plans.append(ep)
        return (
            {"kind": "tuple", "elems": elem_schemas},
            TypePlan(kind="tuple", py_type=tuple, elems=tuple(elem_plans)),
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
        return {"kind": "path"}, TypePlan(kind="pathlib_path", py_type=pathlib.Path)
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
        sub_schema, sub_plan = _build_scope(tp, localns=localns)
        if sub_schema["subcommands"]:
            raise TypeError(
                f"nested table dataclass `{tp.__name__}` cannot declare a subcommand"
            )
        return (
            {"kind": "struct", "fields": sub_schema["fields"]},
            TypePlan(kind="struct", py_type=tp, struct_plan=sub_plan),
        )

    raise TypeError(f"unsupported clic field type: {tp!r}")


def _type_is_secret(plan: TypePlan) -> bool:
    if plan.kind == "secret":
        return True
    if plan.kind == "optional" and plan.inner is not None:
        return _type_is_secret(plan.inner)
    return False


def materialize_scope(
    plan: ScopePlan,
    values: dict[str, Any],
    active_subcommands: list[str],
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
        kwargs[flat.attr_name] = materialize_scope(flat.sub_plan, values, [])

    for binding in plan.fields:
        kwargs[binding.attr_name] = materialize_value(
            binding.type_plan, values[binding.key_name]
        )

    if plan.subcommand_attr is not None:
        if active_subcommands:
            head, tail = active_subcommands[0], active_subcommands[1:]
            variant = next(v for v in plan.subcommands if v.config_key == head)
            sub_values = values.get(variant.config_key, {})
            kwargs[plan.subcommand_attr] = materialize_scope(
                variant.scope, sub_values, tail
            )
        else:
            kwargs[plan.subcommand_attr] = None

    return plan.cls(**kwargs)


def materialize_value(plan: TypePlan, raw: Any) -> Any:
    if plan.kind == "optional":
        if raw is None:
            return None
        assert plan.inner is not None
        return materialize_value(plan.inner, raw)
    if plan.kind == "secret":
        assert plan.inner is not None
        return Secret(materialize_value(plan.inner, raw))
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
    if plan.kind == "list":
        assert plan.inner is not None
        return [materialize_value(plan.inner, item) for item in raw]
    if plan.kind == "map":
        assert plan.inner is not None
        return {k: materialize_value(plan.inner, v) for k, v in raw.items()}
    if plan.kind == "tuple":
        return tuple(
            materialize_value(ep, item) for ep, item in zip(plan.elems, raw, strict=True)
        )
    if plan.kind == "struct":
        assert plan.struct_plan is not None
        return materialize_scope(plan.struct_plan, raw, [])
    return raw


def serialize_scope(plan: ScopePlan, instance: Any) -> tuple[dict[str, Any], list[str]]:
    out: dict[str, Any] = {}
    for pack in plan.packs:
        val = getattr(instance, pack.attr_name)
        if pack.pack_kind == "verbosity":
            out[pack.attr_name] = val.level.value if isinstance(val, Verbosity) else val.value
        else:
            out[pack.attr_name] = val.value

    for flat in plan.flattened:
        sub_inst = getattr(instance, flat.attr_name)
        flat_vals, _ = serialize_scope(flat.sub_plan, sub_inst)
        out.update(flat_vals)

    for binding in plan.fields:
        val = getattr(instance, binding.attr_name)
        out[binding.key_name] = serialize_value(binding.type_plan, val)

    active_subs: list[str] = []
    if plan.subcommand_attr is not None:
        sub_inst = getattr(instance, plan.subcommand_attr)
        if sub_inst is not None:
            for variant in plan.subcommands:
                if type(sub_inst) is variant.cls or isinstance(sub_inst, variant.cls):
                    sub_vals, tail = serialize_scope(variant.scope, sub_inst)
                    out[variant.config_key] = sub_vals
                    active_subs = [variant.config_key, *tail]
                    break

    return out, active_subs


def serialize_value(plan: TypePlan, value: Any) -> Any:
    if value is None:
        return None
    if plan.kind == "optional":
        assert plan.inner is not None
        return serialize_value(plan.inner, value)
    if plan.kind == "secret":
        assert plan.inner is not None
        inner = value.expose() if isinstance(value, Secret) else value
        return serialize_value(plan.inner, inner)
    if plan.kind in ("clic_path", "pathlib_path"):
        return str(value)
    if plan.kind == "written":
        return {
            "text": value.text,
            "folder": str(value.folder) if value.folder is not None else None,
        }
    if plan.kind == "verbosity":
        return value.level.value if isinstance(value, Verbosity) else value.value
    if plan.kind in ("color", "format"):
        return value.value
    if plan.kind == "enum":
        assert plan.enum_rev is not None
        return plan.enum_rev[value]
    if plan.kind == "list":
        assert plan.inner is not None
        return [serialize_value(plan.inner, item) for item in value]
    if plan.kind == "map":
        assert plan.inner is not None
        return {k: serialize_value(plan.inner, v) for k, v in value.items()}
    if plan.kind == "tuple":
        return [
            serialize_value(ep, item) for ep, item in zip(plan.elems, value, strict=True)
        ]
    if plan.kind == "struct":
        assert plan.struct_plan is not None
        vals, _ = serialize_scope(plan.struct_plan, value)
        return vals
    return value


def run_python_validators(
    plan: ScopePlan,
    instance: Any,
    path: list[str] | None = None,
) -> list[Issue]:
    """Recursively executes Python-side custom `validate` callbacks on `instance`."""
    cur_path = [] if path is None else path
    issues: list[Issue] = []

    for flat in plan.flattened:
        sub_inst = getattr(instance, flat.attr_name)
        issues.extend(run_python_validators(flat.sub_plan, sub_inst, cur_path))

    for binding in plan.fields:
        val = getattr(instance, binding.attr_name)
        field_path = [*cur_path, binding.key_name]
        if binding.validator is not None:
            try:
                res = binding.validator(val)
                if isinstance(res, str) and res:
                    issues.append(Issue("validation", res, path=tuple(field_path)))
            except Exception as exc:  # noqa: BLE001
                issues.append(Issue("validation", str(exc), path=tuple(field_path)))
        issues.extend(_validate_nested_value(binding.type_plan, val, field_path))

    if plan.subcommand_attr is not None:
        sub_inst = getattr(instance, plan.subcommand_attr)
        if sub_inst is not None:
            for variant in plan.subcommands:
                if type(sub_inst) is variant.cls or isinstance(sub_inst, variant.cls):
                    issues.extend(
                        run_python_validators(
                            variant.scope, sub_inst, [*cur_path, variant.config_key]
                        )
                    )
                    break

    return issues


def _validate_nested_value(
    plan: TypePlan, value: Any, path: list[str]
) -> list[Issue]:
    if value is None:
        return []
    if plan.kind == "optional":
        assert plan.inner is not None
        return _validate_nested_value(plan.inner, value, path)
    if plan.kind == "secret":
        assert plan.inner is not None
        inner = value.expose() if isinstance(value, Secret) else value
        return _validate_nested_value(plan.inner, inner, path)
    if plan.kind == "list":
        assert plan.inner is not None
        out: list[Issue] = []
        for idx, item in enumerate(value):
            out.extend(_validate_nested_value(plan.inner, item, [*path, str(idx)]))
        return out
    if plan.kind == "map":
        assert plan.inner is not None
        out = []
        for k, v in value.items():
            out.extend(_validate_nested_value(plan.inner, v, [*path, str(k)]))
        return out
    if plan.kind == "tuple":
        out = []
        for idx, (ep, item) in enumerate(zip(plan.elems, value, strict=True)):
            out.extend(_validate_nested_value(ep, item, [*path, str(idx)]))
        return out
    if plan.kind == "struct":
        assert plan.struct_plan is not None
        return run_python_validators(plan.struct_plan, value, path)
    return []
