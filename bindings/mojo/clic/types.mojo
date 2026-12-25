"""Core Mojo `clic` types, option packs, errors, parse options, variadic
`Subcommand` / `ValueEnum` / `Tup`, reflection codec, `Opt`, `Secret`, `Path`,
`Written`, `Map`, `Seq`, `Maybe`, `Flatten`, and `ordered`."""

from std.collections import Dict, List, Optional, Set
from std.memory import ArcPointer, Pointer
from std.memory.alloc import unsafe_alloc
from std.os import getenv
from std.pathlib import Path as OsPath
from std.reflection import reflect
from std.utils import Variant

from .json import JsonDoc, json_encode_float64, json_quote

comptime EXIT_OK: Int = 0
comptime EXIT_ERROR: Int = 1
comptime EXIT_USAGE: Int = 2
comptime EXIT_FAILED: Int = 125


def exit_exited(code: Int) -> Int:
    """Clamps an application exit code to `0..=255`; out-of-range codes return `255`."""
    if code < 0 or code > 255:
        return 255
    return code


def exit_signaled(signal: Int) -> Int:
    """Computes POSIX signal exit code `128 + signal`; non-positive or overflowing signals return `255`."""
    if signal <= 0:
        return 255
    return exit_exited(128 + signal)


def to_kebab_case(raw: String) -> String:
    """Converts `PascalCase` or `snake_case` (stripping module prefixes) to `kebab-case`.
    """
    var bytes = raw.as_bytes()
    var start = 0
    for i in range(len(bytes)):
        if Int(bytes[i]) == ord("."):
            start = i + 1
    var out = List[UInt8]()
    for i in range(start, len(bytes)):
        var b = Int(bytes[i])
        if b == ord("_"):
            out.append(UInt8(ord("-")))
        elif b >= ord("A") and b <= ord("Z"):
            if i > start:
                var prev = Int(bytes[i - 1])
                var next_lower = (i + 1 < len(bytes)) and (
                    Int(bytes[i + 1]) >= ord("a")
                    and Int(bytes[i + 1]) <= ord("z")
                )
                var prev_lower = prev >= ord("a") and prev <= ord("z")
                var prev_digit = prev >= ord("0") and prev <= ord("9")
                var prev_upper = prev >= ord("A") and prev <= ord("Z")
                if prev_lower or prev_digit or (prev_upper and next_lower):
                    out.append(UInt8(ord("-")))
            out.append(UInt8(b + 32))
        else:
            out.append(bytes[i])
    return String(unsafe_from_utf8=Span(out))


def to_config_key(cli_name: String) -> String:
    var out = List[UInt8]()
    var bytes = cli_name.as_bytes()
    for i in range(len(bytes)):
        if Int(bytes[i]) == ord("-"):
            out.append(UInt8(ord("_")))
        else:
            out.append(bytes[i])
    return String(unsafe_from_utf8=Span(out))


def _join(items: List[String], sep: String) -> String:
    var out = String()
    for i in range(len(items)):
        if i > 0:
            out += sep
        out += items[i]
    return out


def _split_csv_json(csv: String) -> String:
    var out = String("[")
    var bytes = csv.as_bytes()
    var start = 0
    var count = 0
    for i in range(len(bytes) + 1):
        if i == len(bytes) or Int(bytes[i]) == ord(","):
            var tok = String(csv[byte=start:i].strip())
            if tok.byte_length() > 0:
                if count > 0:
                    out += ","
                out += json_quote(tok)
                count += 1
            start = i + 1
    out += "]"
    return out


def _split_csv_variants_json(csv: String) -> String:
    var out = String("[")
    var bytes = csv.as_bytes()
    var start = 0
    var count = 0
    for i in range(len(bytes) + 1):
        if i == len(bytes) or Int(bytes[i]) == ord(","):
            var tok = String(csv[byte=start:i].strip())
            if tok.byte_length() > 0:
                if count > 0:
                    out += ","
                out += '{"name":' + json_quote(tok) + "}"
                count += 1
            start = i + 1
    out += "]"
    return out


# ---------------------------------------------------------------------------
# Diagnostics, errors, parsed results, and pure outcomes
# ---------------------------------------------------------------------------


struct Issue(Copyable, Defaultable, Deinitable, Equatable, Writable):
    """One diagnostic collected during parsing or validation."""

    var kind: String
    var message: String
    var origin: Optional[String]
    var path: List[String]
    var line: Optional[String]

    def __init__(out self):
        self.kind = String()
        self.message = String()
        self.origin = None
        self.path = List[String]()
        self.line = None

    def __init__(
        out self,
        var kind: String,
        var message: String,
        var origin: Optional[String] = None,
        var path: List[String] = List[String](),
        var line: Optional[String] = None,
    ):
        self.kind = kind^
        self.message = message^
        self.origin = origin^
        self.path = path^
        self.line = line^

    def __eq__(self, other: Self) -> Bool:
        if self.kind != other.kind or self.message != other.message:
            return False
        if Bool(self.origin) != Bool(other.origin):
            return False
        if self.origin and self.origin.value() != other.origin.value():
            return False
        if Bool(self.line) != Bool(other.line):
            return False
        if self.line and self.line.value() != other.line.value():
            return False
        if len(self.path) != len(other.path):
            return False
        for i in range(len(self.path)):
            if self.path[i] != other.path[i]:
                return False
        return True

    def write_to[W: Writer](self, mut writer: W):
        if self.origin:
            writer.write(self.origin.value(), ": ")
        if len(self.path) > 0:
            writer.write("`", _join(self.path, "."), "`: ")
        writer.write(self.message)
        if self.line:
            writer.write("\n", self.line.value())


struct ClicError(Copyable, Defaultable, Deinitable, Equatable, Writable):
    """Structured error returned or raised by `clic` parsing and validation."""

    var kind: String
    var exit_code: Int
    var message: String
    var issues: List[Issue]
    var help: Optional[String]

    def __init__(out self):
        self.kind = String()
        self.exit_code = EXIT_OK
        self.message = String()
        self.issues = List[Issue]()
        self.help = None

    def __init__(
        out self,
        var kind: String,
        exit_code: Int,
        var message: String,
        var issues: List[Issue] = List[Issue](),
        var help: Optional[String] = None,
    ):
        self.kind = kind^
        self.exit_code = exit_code
        self.message = message^
        self.issues = issues^
        self.help = help^

    def __eq__(self, other: Self) -> Bool:
        if (
            self.kind != other.kind
            or self.exit_code != other.exit_code
            or self.message != other.message
        ):
            return False
        if Bool(self.help) != Bool(other.help):
            return False
        if self.help and self.help.value() != other.help.value():
            return False
        if len(self.issues) != len(other.issues):
            return False
        for i in range(len(self.issues)):
            if self.issues[i] != other.issues[i]:
                return False
        return True

    def write_to[W: Writer](self, mut writer: W):
        writer.write(self.message)


struct Warning(Copyable, Defaultable, Deinitable, Writable):
    """One non-fatal diagnostic emitted during parsing."""

    var kind: String
    var message: String
    var origin: Optional[String]
    var path: List[String]
    var line: Optional[String]
    var formatted: String

    def __init__(out self):
        self.kind = String()
        self.message = String()
        self.origin = None
        self.path = List[String]()
        self.line = None
        self.formatted = String()

    def __init__(
        out self,
        var kind: String,
        var message: String,
        var origin: Optional[String] = None,
        var path: List[String] = List[String](),
        var line: Optional[String] = None,
        var formatted: String = String(),
    ):
        self.kind = kind^
        self.message = message^
        self.origin = origin^
        self.path = path^
        self.line = line^
        self.formatted = formatted^

    def write_to[W: Writer](self, mut writer: W):
        if self.formatted.byte_length() > 0:
            writer.write(self.formatted)
            return
        writer.write("warning: ")
        if self.origin:
            writer.write(self.origin.value(), ": ")
        if len(self.path) > 0:
            writer.write("`", _join(self.path, "."), "`: ")
        writer.write(self.message)
        if self.line:
            writer.write("\n", self.line.value())


struct Parsed[T: Copyable & Deinitable](Copyable, Deinitable):
    """Successful parse result containing the typed value, loaded files, and warnings.
    """

    var value: Self.T
    var files: List[String]
    var warnings: List[Warning]

    def __init__(
        out self,
        var value: Self.T,
        var files: List[String] = List[String](),
        var warnings: List[Warning] = List[Warning](),
    ):
        self.value = value^
        self.files = files^
        self.warnings = warnings^


struct Outcome[T: Copyable & Deinitable](Copyable, Deinitable):
    """Pure outcome returned by `parse_from`: `Run(value)`, `Exit(stdout, code)`, or `Err(ClicError)`.
    """

    var _state: Int  # 0=run, 1=exit, 2=err
    var _value: Optional[Self.T]
    var stdout: String
    var code: Int
    var files: List[String]
    var warnings: List[Warning]
    var err: ClicError

    def __init__(
        out self,
        var value: Self.T,
        var files: List[String],
        var warnings: List[Warning],
    ):
        self._state = 0
        self._value = Optional[Self.T](value^)
        self.stdout = String()
        self.code = EXIT_OK
        self.files = files^
        self.warnings = warnings^
        self.err = ClicError()

    def __init__(out self, *, _state: Int, var _stdout: String, _code: Int, var _err: ClicError):
        self._state = _state
        self._value = None
        self.stdout = _stdout^
        self.code = _code
        self.files = List[String]()
        self.warnings = List[Warning]()
        self.err = _err^

    @staticmethod
    def exit(var stdout: String, code: Int) -> Self:
        return Self(_state=1, _stdout=stdout^, _code=code, _err=ClicError())

    @staticmethod
    def error(var err: ClicError) -> Self:
        var code = err.exit_code
        return Self(_state=2, _stdout=String(), _code=code, _err=err^)

    def is_run(self) -> Bool:
        return self._state == 0

    def is_exit(self) -> Bool:
        return self._state == 1

    def is_err(self) -> Bool:
        return self._state == 2

    def value(ref self) -> ref[self._value.value()] Self.T:
        """Returns a zero-copy reference to the parsed value (valid when `is_run()`)."""
        return self._value.value()

    def unwrap_ref(ref self) raises ClicError -> ref[self._value.value()] Self.T:
        """Returns a zero-copy reference to the parsed value, raising typed `ClicError` otherwise."""
        if self._state == 0:
            return self._value.value()
        if self._state == 2:
            raise self.err.copy()
        raise ClicError(
            "error",
            EXIT_ERROR,
            "expected Run outcome, got Exit(" + String(self.code) + ")",
        )

    def unwrap(self) raises ClicError -> Self.T:
        """Returns a copy of the parsed value, raising typed `ClicError` on `Err` or `Exit`."""
        if self._state == 0:
            return self._value.value().copy()
        if self._state == 2:
            raise self.err.copy()
        raise ClicError(
            "error",
            EXIT_ERROR,
            "expected Run outcome, got Exit(" + String(self.code) + ")",
        )


# ---------------------------------------------------------------------------
# Internal validator registry & reflection codec traits
# ---------------------------------------------------------------------------

comptime _ValidatorThunk = def(JsonDoc, Int) raises thin -> None
comptime _ParserThunk = def(String) raises thin -> None


struct _ValidatorRegistry(Copyable, Defaultable, Deinitable):
    """Collects field validator and custom leaf parser thunks during schema
    emission for one FFI call."""

    var fns: List[Int]
    var parse_fns: List[Int]

    def __init__(out self):
        self.fns = List[Int]()
        self.parse_fns = List[Int]()

    def register(mut self, thunk: _ValidatorThunk) -> String:
        var copy = thunk
        var addr = Pointer(to=copy).unsafe_bitcast[Int]()[]
        var idx = len(self.fns)
        self.fns.append(addr)
        return "v" + String(idx)

    def invoke(self, id_str: String, doc: JsonDoc, val_idx: Int) raises:
        if not id_str.startswith("v"):
            raise Error("unknown validator id `" + id_str + "`")
        var num = Int(atol(String(id_str[byte=1:])))
        if num < 0 or num >= len(self.fns):
            raise Error("validator index out of range")
        var addr = self.fns[num]
        var thunk = Pointer(to=addr).unsafe_bitcast[_ValidatorThunk]()[]
        thunk(doc, val_idx)

    def register_parser(mut self, thunk: _ParserThunk) -> String:
        var copy = thunk
        var addr = Pointer(to=copy).unsafe_bitcast[Int]()[]
        var idx = len(self.parse_fns)
        self.parse_fns.append(addr)
        return "p" + String(idx)

    def invoke_parser(self, id_str: String, raw: String) raises:
        if not id_str.startswith("p"):
            raise Error("unknown parser id `" + id_str + "`")
        var num = Int(atol(String(id_str[byte=1:])))
        if num < 0 or num >= len(self.parse_fns):
            raise Error("parser index out of range")
        var addr = self.parse_fns[num]
        var thunk = Pointer(to=addr).unsafe_bitcast[_ParserThunk]()[]
        thunk(raw)


def _noop_validate[T: AnyType](v: T) raises:
    pass


def _noop_parse[T: Copyable & Deinitable](raw: String) raises -> T:
    return _default_of[T]()


def _run_typed_parser[
    T: Copyable & Deinitable,
    fn_parse: def(String) raises thin -> T,
](raw: String) raises:
    var _ = fn_parse(raw)


def _run_typed_validator[
    T: Copyable & Deinitable,
    fn_val: def(T) raises thin -> None,
](doc: JsonDoc, idx: Int) raises:
    var v = _default_of[T]()
    decode_value(v, doc, idx)
    fn_val(v)


def _run_parsed_validator[
    T: Copyable & Deinitable,
    fn_parse: def(String) raises thin -> T,
    fn_val: def(T) raises thin -> None,
    default_val: Optional[T],
](doc: JsonDoc, idx: Int) raises:
    var v = _default_of[T]()
    if doc.is_string(idx):
        v = fn_parse(doc.as_string(idx))
    elif doc.is_object(idx) and doc.has_key(idx, "__clic_default__"):
        comptime if default_val:
            var d = materialize[default_val]()
            v = d.take()
    else:
        decode_value(v, doc, idx)
    fn_val(v)


trait ClicType:
    """Any Mojo type that describes its own `clic` schema and JSON codec."""

    @staticmethod
    def _clic_type_schema(mut validators: _ValidatorRegistry) -> String:
        ...

    def _clic_decode(mut self, doc: JsonDoc, idx: Int) raises:
        ...

    def _clic_encode(self) -> String:
        ...


trait ClicField:
    """Field-level `clic` wrapper (e.g. `Opt`, `Flatten`, `Subcommand`, packs).
    """

    @staticmethod
    def _clic_is_subcommand() -> Bool:
        ...

    @staticmethod
    def _clic_field_json(
        name: String,
        mut validators: _ValidatorRegistry,
        default_no_cli: Bool = False,
        default_no_config: Bool = False,
        default_no_env: Bool = False,
        allow_packs: Bool = True,
    ) -> String:
        ...

    @staticmethod
    def _clic_newtype_payload_json(mut validators: _ValidatorRegistry) -> String:
        ...

    @staticmethod
    def _clic_newtype_constraints_json() -> String:
        ...

    @staticmethod
    def _clic_newtype_validator_id(mut validators: _ValidatorRegistry) -> String:
        ...

    def _clic_decode_value(mut self, jdoc: JsonDoc, val_idx: Int) raises:
        ...

    def _clic_encode_value(self) -> String:
        ...

    @staticmethod
    def _clic_subcommands_json(mut validators: _ValidatorRegistry) -> String:
        ...

    @staticmethod
    def _clic_subcommand_required() -> Bool:
        ...

    @staticmethod
    def _clic_infer_subcommands(
        jdoc: JsonDoc, scope_idx: Int, mut out: List[String]
    ):
        ...

    @staticmethod
    def _clic_collect_scope_validators(
        mut ids: List[String], mut validators: _ValidatorRegistry
    ):
        ...

    @staticmethod
    def _clic_collect_field_names(name: String, mut out: List[String]):
        ...

    def _clic_decode_from_scope(
        mut self,
        jdoc: JsonDoc,
        scope_idx: Int,
        active_subs: List[String],
        name: String,
    ) raises:
        ...

    def _clic_encode_into_scope(
        self,
        name: String,
        mut entries: List[String],
        mut active_subs: List[String],
    ):
        ...


trait ClicValidate:
    """Optional trait implemented by any Mojo command, nested struct, flattened
    struct, subcommand, or value-enum variant struct to run container-level
    validation during both `parse*` and `validate`/`check`."""

    def validate(self) raises:
        ...


def _run_scope_validator[
    S: Copyable & Deinitable & Defaultable,
](doc: JsonDoc, idx: Int) raises:
    comptime if conforms_to(S, ClicValidate):
        var obj = S()
        var active_subs = List[String]()
        infer_scope_subcommands[S](doc, idx, active_subs)
        decode_struct(obj, doc, idx, active_subs)
        obj.validate()


def _run_variant_validator[
    V: Copyable & Deinitable & Defaultable,
](doc: JsonDoc, idx: Int) raises:
    comptime if conforms_to(V, ClicValidate):
        var inst = V()
        comptime if reflect[V].field_count() == 1:
            if _variant_is_newtype[V]():
                var val_idx = doc.get(idx, "value")
                comptime F0 = reflect[V].field_types()[0]
                comptime if conforms_to(F0, ClicField):
                    reflect[V].field_ref[0](inst)._clic_decode_value(
                        doc, val_idx
                    )
                else:
                    decode_value(
                        reflect[V].field_ref[0](inst), doc, val_idx
                    )
            else:
                decode_struct(inst, doc, doc.get(idx, "value"), List[String]())
        elif reflect[V].field_count() > 0:
            decode_struct(inst, doc, doc.get(idx, "value"), List[String]())
        inst.validate()


def _run_newtype_field_validator[
    V: Copyable & Deinitable & Defaultable,
    F0: ClicField & Copyable & Deinitable & Defaultable,
    fn_val: def(JsonDoc, Int) raises thin -> None,
](doc: JsonDoc, idx: Int) raises:
    fn_val(doc, doc.get(idx, "value"))


trait ClicCommand:
    """Optional trait implemented by a Mojo CLI struct to declare command-level
    `clic` metadata in one place."""

    @staticmethod
    def clic_command() -> Command:
        ...


trait ClicSubcommand:
    """Optional trait implemented by a Mojo subcommand struct to override its
    CLI name, description, source defaults, or remaps."""

    @staticmethod
    def clic_subcommand() -> SubcommandInfo:
        ...


trait ClicVariant:
    """Optional trait implemented by a value-enum variant struct to customize its
    CLI name, description, or single-field newtype payload representation."""

    @staticmethod
    def clic_variant() -> VariantInfo:
        ...


# ---------------------------------------------------------------------------
# Command metadata, meta-flag config, and parse options / hooks
# ---------------------------------------------------------------------------


struct Remap(Copyable, Deinitable):
    """CLI argument remapping rule mapping a canonical path pattern to a CLI alias.
    """

    var source: String
    var target: String
    var short: String
    var exclusive: Bool
    var hidden: Bool
    var deprecated: String
    var is_deprecated: Bool

    def __init__(
        out self,
        source: String,
        target: String,
        *,
        short: String = "",
        exclusive: Bool = False,
        hidden: Bool = False,
        deprecated: String = "",
        is_deprecated: Bool = False,
    ):
        self.source = source
        self.target = target
        self.short = short
        self.exclusive = exclusive
        self.hidden = hidden
        self.deprecated = deprecated
        self.is_deprecated = is_deprecated

    def to_json(self) -> String:
        var parts = List[String]()
        parts.append('"from":' + json_quote(self.source))
        parts.append('"to":' + json_quote(self.target))
        if self.short.byte_length() > 0:
            parts.append('"short":' + json_quote(self.short))
        parts.append('"exclusive":' + ("true" if self.exclusive else "false"))
        if self.hidden:
            parts.append('"hidden":true')
        if self.deprecated.byte_length() > 0:
            parts.append('"deprecated":' + json_quote(self.deprecated))
        elif self.is_deprecated:
            parts.append('"deprecated":true')
        return "{" + _join(parts, ",") + "}"


def _remaps_to_json(remaps: List[Remap]) -> String:
    var items = List[String]()
    for i in range(len(remaps)):
        items.append(remaps[i].to_json())
    return "[" + _join(items, ",") + "]"


struct SubcommandInfo(Copyable, Deinitable):
    """Custom CLI name, aliases, default/external toggles, help summary,
    default source disables, deprecation notice, and remaps for a subcommand
    (or nested section) struct."""

    var name: String
    var about: String
    var before_help: String
    var after_help: String
    var hidden: Bool
    var aliases: List[String]
    var hidden_aliases: List[String]
    var default: Bool
    var external: Bool
    var deprecated: String
    var is_deprecated: Bool
    var no_cli: Bool
    var no_config: Bool
    var no_env: Bool
    var remaps: List[Remap]

    def __init__(
        out self,
        *,
        name: String = "",
        about: String = "",
        before_help: String = "",
        after_help: String = "",
        hidden: Bool = False,
        aliases: List[String] = List[String](),
        hidden_aliases: List[String] = List[String](),
        default: Bool = False,
        external: Bool = False,
        deprecated: String = "",
        is_deprecated: Bool = False,
        no_cli: Bool = False,
        no_config: Bool = False,
        no_env: Bool = False,
        remaps: List[Remap] = List[Remap](),
    ):
        self.name = name
        self.about = about
        self.before_help = before_help
        self.after_help = after_help
        self.hidden = hidden
        self.aliases = aliases.copy()
        self.hidden_aliases = hidden_aliases.copy()
        self.default = default
        self.external = external
        self.deprecated = deprecated
        self.is_deprecated = is_deprecated
        self.no_cli = no_cli
        self.no_config = no_config
        self.no_env = no_env
        self.remaps = remaps.copy()


struct VariantInfo(Copyable, Deinitable):
    """Custom CLI name, help summary, deprecation notice, and newtype toggle
    for a value-enum variant."""

    var name: String
    var about: String
    var newtype: Bool
    var deprecated: String
    var is_deprecated: Bool

    def __init__(
        out self,
        *,
        name: String = "",
        about: String = "",
        newtype: Bool = False,
        deprecated: String = "",
        is_deprecated: Bool = False,
    ):
        self.name = name
        self.about = about
        self.newtype = newtype
        self.deprecated = deprecated
        self.is_deprecated = is_deprecated


struct Discover(Copyable, Deinitable):
    """Opt-in configuration file auto-discovery layers."""

    var system: Bool
    var user: Bool
    var walk_up: Bool
    var local: Bool
    var stop_at: List[String]

    def __init__(
        out self,
        *,
        system: Bool = False,
        user: Bool = False,
        walk_up: Bool = False,
        local: Bool = False,
        var stop_at: List[String] = List[String](),
    ):
        self.system = system
        self.user = user
        self.walk_up = walk_up
        self.local = local
        self.stop_at = stop_at^

    def to_json(self) -> String:
        var out = (
            '{"system":'
            + ("true" if self.system else "false")
            + ',"user":'
            + ("true" if self.user else "false")
            + ',"walk_up":'
            + ("true" if self.walk_up else "false")
            + ',"local":'
            + ("true" if self.local else "false")
        )
        if len(self.stop_at) > 0:
            var items = List[String]()
            for i in range(len(self.stop_at)):
                items.append(json_quote(self.stop_at[i]))
            out += ',"stop_at":[' + _join(items, ",") + "]"
        out += "}"
        return out


struct MetaFlag(Copyable, Deinitable):
    """Configuration for a single built-in CLI meta-flag: default, renamed, or disabled.
    """

    var _mode: Int  # 0=default, 1=disabled, 2=renamed
    var _name: String

    def __init__(out self):
        self._mode = 0
        self._name = String()

    @implicit
    def __init__(out self, var name: String):
        self._mode = 2 if name.byte_length() > 0 else 0
        self._name = name^

    @staticmethod
    def default() -> Self:
        return Self()

    @staticmethod
    def disabled() -> Self:
        var m = Self()
        m._mode = 1
        return m^

    @staticmethod
    def rename(var name: String) -> Self:
        var m = Self()
        m._mode = 2
        m._name = name^
        return m^


struct Meta(Copyable, Deinitable):
    """Built-in CLI meta-flag customization (prefix, individual renames, disables).
    """

    var prefix: String
    var help: String
    var short_help: Bool
    var version: String
    var short_version: Bool
    var config: MetaFlag
    var short_config: Bool
    var no_config: MetaFlag
    var unset: MetaFlag
    var interactive: MetaFlag
    var no_interactive: MetaFlag
    var print_config: MetaFlag
    var print_config_diff: MetaFlag
    var print_default_config: MetaFlag
    var print_schema: MetaFlag
    var completions: MetaFlag
    var help_subcommand: MetaFlag

    def __init__(
        out self,
        *,
        prefix: String = "",
        help: String = "",
        short_help: Bool = True,
        version: String = "",
        short_version: Bool = True,
        config: MetaFlag = MetaFlag.default(),
        short_config: Bool = True,
        no_config: MetaFlag = MetaFlag.default(),
        unset: MetaFlag = MetaFlag.default(),
        interactive: MetaFlag = MetaFlag.default(),
        no_interactive: MetaFlag = MetaFlag.default(),
        print_config: MetaFlag = MetaFlag.default(),
        print_config_diff: MetaFlag = MetaFlag.default(),
        print_default_config: MetaFlag = MetaFlag.default(),
        print_schema: MetaFlag = MetaFlag.default(),
        completions: MetaFlag = MetaFlag.default(),
        help_subcommand: MetaFlag = MetaFlag.default(),
    ):
        self.prefix = prefix
        self.help = help
        self.short_help = short_help
        self.version = version
        self.short_version = short_version
        self.config = config.copy()
        self.short_config = short_config
        self.no_config = no_config.copy()
        self.unset = unset.copy()
        self.interactive = interactive.copy()
        self.no_interactive = no_interactive.copy()
        self.print_config = print_config.copy()
        self.print_config_diff = print_config_diff.copy()
        self.print_default_config = print_default_config.copy()
        self.print_schema = print_schema.copy()
        self.completions = completions.copy()
        self.help_subcommand = help_subcommand.copy()

    def to_json(self) -> String:
        var parts = List[String]()
        parts.append('"short_help":' + ("true" if self.short_help else "false"))
        parts.append(
            '"short_version":' + ("true" if self.short_version else "false")
        )
        parts.append(
            '"short_config":' + ("true" if self.short_config else "false")
        )
        if self.prefix.byte_length() > 0:
            parts.append('"prefix":' + json_quote(self.prefix))
        if self.help.byte_length() > 0:
            parts.append('"help":' + json_quote(self.help))
        if self.version.byte_length() > 0:
            parts.append('"version":' + json_quote(self.version))
        _push_meta_flag(parts, "config", self.config)
        _push_meta_flag(parts, "no_config", self.no_config)
        _push_meta_flag(parts, "unset", self.unset)
        _push_meta_flag(parts, "interactive", self.interactive)
        _push_meta_flag(parts, "no_interactive", self.no_interactive)
        _push_meta_flag(parts, "print_config", self.print_config)
        _push_meta_flag(parts, "print_config_diff", self.print_config_diff)
        _push_meta_flag(
            parts, "print_default_config", self.print_default_config
        )
        _push_meta_flag(parts, "print_schema", self.print_schema)
        _push_meta_flag(parts, "completions", self.completions)
        _push_meta_flag(parts, "help_subcommand", self.help_subcommand)
        return "{" + _join(parts, ",") + "}"


def _push_meta_flag(mut parts: List[String], key: String, flag: MetaFlag):
    if flag._mode == 1:
        parts.append(json_quote(key) + ":false")
    elif flag._mode == 2:
        parts.append(json_quote(key) + ":" + json_quote(flag._name))


struct Command(Copyable, Deinitable):
    """Command-level `clic` configuration (name, version, discovery, meta,
    overrides, default source disables, and CLI remaps)."""

    var name: String
    var version: String
    var about: String
    var before_help: String
    var after_help: String
    var env_prefix: String
    var no_env: Bool
    var no_cli: Bool
    var no_config: Bool
    var remaps: List[Remap]
    var strict_env: Bool
    var discover: Discover
    var config_name: String
    var config_names: List[String]
    var interactive: Bool
    var overrides: String
    var meta: Meta
    var redacted: Optional[String]

    def __init__(
        out self,
        *,
        name: String = "",
        version: String = "",
        about: String = "",
        before_help: String = "",
        after_help: String = "",
        env_prefix: String = "",
        no_env: Bool = False,
        no_cli: Bool = False,
        no_config: Bool = False,
        remaps: List[Remap] = List[Remap](),
        strict_env: Bool = False,
        discover: Discover = Discover(),
        config_name: String = "",
        var config_names: List[String] = List[String](),
        interactive: Bool = False,
        overrides: String = "flag",
        meta: Meta = Meta(),
        redacted: Optional[String] = None,
    ):
        self.name = name
        self.version = version
        self.about = about
        self.before_help = before_help
        self.after_help = after_help
        self.env_prefix = env_prefix
        self.no_env = no_env
        self.no_cli = no_cli
        self.no_config = no_config
        self.remaps = remaps.copy()
        self.strict_env = strict_env
        self.discover = discover.copy()
        self.config_name = config_name
        self.config_names = config_names^
        self.interactive = interactive
        self.overrides = overrides
        self.meta = meta.copy()
        self.redacted = redacted.copy()


struct PromptRequest(Copyable, Deinitable):
    """Structured prompt metadata passed to structured `PrompterSpec` handlers."""

    var prompt: String
    var path: List[String]
    var label: String
    var kind: String
    var choices: List[String]
    var default: Optional[String]
    var required: Bool
    var secret: Bool

    def __init__(
        out self,
        var prompt: String,
        var path: List[String],
        var label: String,
        var kind: String,
        var choices: List[String],
        var default: Optional[String],
        required: Bool,
        secret: Bool,
    ):
        self.prompt = prompt^
        self.path = path^
        self.label = label^
        self.kind = kind^
        self.choices = choices^
        self.default = default^
        self.required = required
        self.secret = secret


struct _OwnedState(Copyable, Deinitable):
    """Type-erased reference-counted owner keeping an `ArcPointer[S]` alive
    across `PrompterSpec` / `FormatSpec` copies so Mojo ASAP destruction can
    never invalidate callback state."""

    var _box_ptr: Int
    var data_ptr: Int
    var _clone_fn: Int
    var _drop_fn: Int

    def __init__(out self):
        self._box_ptr = 0
        self.data_ptr = 0
        self._clone_fn = 0
        self._drop_fn = 0

    @staticmethod
    def _clone[S: Copyable & Deinitable](raw: Int) -> Int:
        var src = Pointer[ArcPointer[S], MutAnyOrigin](unsafe_from_address=raw)
        var dst = unsafe_alloc[ArcPointer[S]](1)
        dst.unsafe_write(src[])
        return Int(dst)

    @staticmethod
    def _drop[S: Copyable & Deinitable](raw: Int):
        var p = Pointer[ArcPointer[S], MutAnyOrigin](unsafe_from_address=raw)
        p.unsafe_deinit_pointee()
        p.unsafe_free()

    @staticmethod
    def from_arc[S: Copyable & Deinitable](arc: ArcPointer[S]) -> Self:
        var dst = unsafe_alloc[ArcPointer[S]](1)
        dst.unsafe_write(arc)
        var out = Self()
        out._box_ptr = Int(dst)
        out.data_ptr = Int(Pointer(to=dst[][]))
        var cf: def(Int) thin -> Int = Self._clone[S]
        var df: def(Int) thin -> None = Self._drop[S]
        out._clone_fn = Pointer(to=cf).unsafe_bitcast[Int]()[]
        out._drop_fn = Pointer(to=df).unsafe_bitcast[Int]()[]
        return out^

    def __init__(out self, *, copy: Self):
        if copy._box_ptr != 0:
            var cf_addr = copy._clone_fn
            var cf = Pointer(to=cf_addr).unsafe_bitcast[def(Int) thin -> Int]()[]
            self._box_ptr = cf(copy._box_ptr)
            self.data_ptr = copy.data_ptr
            self._clone_fn = copy._clone_fn
            self._drop_fn = copy._drop_fn
        else:
            self._box_ptr = 0
            self.data_ptr = 0
            self._clone_fn = 0
            self._drop_fn = 0

    def __deinit__(deinit self):
        if self._box_ptr != 0:
            var df_addr = self._drop_fn
            var df = Pointer(to=df_addr).unsafe_bitcast[
                def(Int) thin -> None
            ]()[]
            df(self._box_ptr)


trait Prompter(Copyable, Deinitable):
    """Interactive prompter trait wrapped via
    `PrompterSpec.from_prompter(ArcPointer(my_prompter))`."""

    def is_interactive(self) -> Bool:
        ...

    def prompt(mut self, req: PromptRequest) raises -> Optional[String]:
        ...

    def report_error(mut self, message: String):
        ...


trait ConfigFormat(Copyable, Deinitable):
    """Custom configuration format trait wrapped via
    `FormatSpec.from_format(ArcPointer(my_format))`."""

    def extensions(self) -> List[String]:
        ...

    def parse(mut self, text: String, name: String) raises -> String:
        ...

    def can_serialize(self) -> Bool:
        ...

    def serialize(mut self, table_json: String) raises -> String:
        ...


comptime FormatParseFn = def(String, String) raises thin -> String
comptime FormatSerializeFn = def(String) raises thin -> String
comptime PromptIsInteractiveFn = def() thin -> Bool
comptime PromptLineFn = def(String) raises thin -> Optional[String]
comptime PromptRequestFn = def(PromptRequest) raises thin -> Optional[String]
comptime PromptReportErrorFn = def(String) thin -> None

comptime _FmtParseTramp = def(Int, Int, String, String) raises thin -> String
comptime _FmtSerTramp = def(Int, Int, String) raises thin -> String
comptime _PromptIsIntTramp = def(Int, Int) thin -> Bool
comptime _PromptReqTramp = def(Int, Int, PromptRequest) raises thin -> Optional[String]
comptime _PromptLineTramp = def(Int, Int, String) raises thin -> Optional[String]
comptime _PromptErrTramp = def(Int, Int, String) thin -> None


def _default_is_interactive() -> Bool:
    return True


def _default_report_error(msg: String):
    pass


def _stateless_fmt_parse(
    _state: Int, fn_addr: Int, text: String, name: String
) raises -> String:
    var addr = fn_addr
    var f = Pointer(to=addr).unsafe_bitcast[FormatParseFn]()[]
    return f(text, name)


def _stateless_fmt_ser(
    _state: Int, fn_addr: Int, table_json: String
) raises -> String:
    var addr = fn_addr
    var f = Pointer(to=addr).unsafe_bitcast[FormatSerializeFn]()[]
    return f(table_json)


def _stateful_fmt_parse[
    S: Copyable & Deinitable
](state_ptr: Int, fn_addr: Int, text: String, name: String) raises -> String:
    var addr = fn_addr
    var f = Pointer(to=addr).unsafe_bitcast[
        def(mut S, String, String) raises thin -> String
    ]()[]
    var st = Pointer[S, MutAnyOrigin](unsafe_from_address=state_ptr)
    return f(st[], text, name)


def _stateful_fmt_ser[
    S: Copyable & Deinitable
](state_ptr: Int, fn_addr: Int, table_json: String) raises -> String:
    var addr = fn_addr
    var f = Pointer(to=addr).unsafe_bitcast[
        def(mut S, String) raises thin -> String
    ]()[]
    var st = Pointer[S, MutAnyOrigin](unsafe_from_address=state_ptr)
    return f(st[], table_json)


def _trait_fmt_parse[
    F: ConfigFormat
](state_ptr: Int, _fn_addr: Int, text: String, name: String) raises -> String:
    var st = Pointer[F, MutAnyOrigin](unsafe_from_address=state_ptr)
    return st[].parse(text, name)


def _trait_fmt_ser[
    F: ConfigFormat
](state_ptr: Int, _fn_addr: Int, table_json: String) raises -> String:
    var st = Pointer[F, MutAnyOrigin](unsafe_from_address=state_ptr)
    return st[].serialize(table_json)


def _stateless_is_int(_state: Int, fn_addr: Int) -> Bool:
    var addr = fn_addr
    var f = Pointer(to=addr).unsafe_bitcast[PromptIsInteractiveFn]()[]
    return f()


def _stateless_prompt_req(
    _state: Int, fn_addr: Int, req: PromptRequest
) raises -> Optional[String]:
    var addr = fn_addr
    var f = Pointer(to=addr).unsafe_bitcast[PromptRequestFn]()[]
    return f(req)


def _stateless_prompt_line(
    _state: Int, fn_addr: Int, prompt: String
) raises -> Optional[String]:
    var addr = fn_addr
    var f = Pointer(to=addr).unsafe_bitcast[PromptLineFn]()[]
    return f(prompt)


def _stateless_report_err(_state: Int, fn_addr: Int, msg: String):
    var addr = fn_addr
    var f = Pointer(to=addr).unsafe_bitcast[PromptReportErrorFn]()[]
    f(msg)


def _stateful_is_int[S: Copyable & Deinitable](state_ptr: Int, fn_addr: Int) -> Bool:
    var addr = fn_addr
    var f = Pointer(to=addr).unsafe_bitcast[def(S) thin -> Bool]()[]
    var st = Pointer[S, ImmutAnyOrigin](unsafe_from_address=state_ptr)
    return f(st[])


def _stateful_prompt_req[
    S: Copyable & Deinitable
](state_ptr: Int, fn_addr: Int, req: PromptRequest) raises -> Optional[String]:
    var addr = fn_addr
    var f = Pointer(to=addr).unsafe_bitcast[
        def(mut S, PromptRequest) raises thin -> Optional[String]
    ]()[]
    var st = Pointer[S, MutAnyOrigin](unsafe_from_address=state_ptr)
    return f(st[], req)


def _stateful_prompt_line[
    S: Copyable & Deinitable
](state_ptr: Int, fn_addr: Int, prompt: String) raises -> Optional[String]:
    var addr = fn_addr
    var f = Pointer(to=addr).unsafe_bitcast[
        def(mut S, String) raises thin -> Optional[String]
    ]()[]
    var st = Pointer[S, MutAnyOrigin](unsafe_from_address=state_ptr)
    return f(st[], prompt)


def _stateful_report_err[
    S: Copyable & Deinitable
](state_ptr: Int, fn_addr: Int, msg: String):
    var addr = fn_addr
    var f = Pointer(to=addr).unsafe_bitcast[def(mut S, String) thin -> None]()[]
    var st = Pointer[S, MutAnyOrigin](unsafe_from_address=state_ptr)
    f(st[], msg)


def _trait_is_int[P: Prompter](state_ptr: Int, _fn_addr: Int) -> Bool:
    var st = Pointer[P, ImmutAnyOrigin](unsafe_from_address=state_ptr)
    return st[].is_interactive()


def _trait_prompt_req[
    P: Prompter
](state_ptr: Int, _fn_addr: Int, req: PromptRequest) raises -> Optional[String]:
    var st = Pointer[P, MutAnyOrigin](unsafe_from_address=state_ptr)
    return st[].prompt(req)


def _trait_report_err[P: Prompter](state_ptr: Int, _fn_addr: Int, msg: String):
    var st = Pointer[P, MutAnyOrigin](unsafe_from_address=state_ptr)
    st[].report_error(msg)


struct FormatSpec(Copyable, Deinitable):
    """Pluggable configuration file format registered on [`ParseOptions`].

    Supports stateless callbacks (`FormatSpec(exts, parse_fn, serialize_fn)`),
    `ArcPointer`-owned state (`FormatSpec.with_state(...)`), and
    `ConfigFormat` trait implementations (`FormatSpec.from_format(ArcPointer(...))`).
    """

    var extensions: List[String]
    var _state: _OwnedState
    var _parse_tramp: Int
    var _parse_fn: Int
    var _ser_tramp: Int
    var _ser_fn: Int

    def __init__(
        out self,
        var extensions: List[String],
        parse_fn: FormatParseFn,
        serialize_fn: Optional[FormatSerializeFn] = None,
    ):
        self.extensions = extensions^
        self._state = _OwnedState()
        var pt: _FmtParseTramp = _stateless_fmt_parse
        self._parse_tramp = Pointer(to=pt).unsafe_bitcast[Int]()[]
        var pf = parse_fn
        self._parse_fn = Pointer(to=pf).unsafe_bitcast[Int]()[]
        if serialize_fn:
            var st: _FmtSerTramp = _stateless_fmt_ser
            self._ser_tramp = Pointer(to=st).unsafe_bitcast[Int]()[]
            var sf = serialize_fn.value()
            self._ser_fn = Pointer(to=sf).unsafe_bitcast[Int]()[]
        else:
            self._ser_tramp = 0
            self._ser_fn = 0

    def __init__(
        out self,
        *,
        var _extensions: List[String],
        var _state: _OwnedState,
        _parse_tramp: Int,
        _parse_fn: Int,
        _ser_tramp: Int,
        _ser_fn: Int,
    ):
        self.extensions = _extensions^
        self._state = _state^
        self._parse_tramp = _parse_tramp
        self._parse_fn = _parse_fn
        self._ser_tramp = _ser_tramp
        self._ser_fn = _ser_fn

    @staticmethod
    def with_state[
        S: Copyable & Deinitable
    ](
        var extensions: List[String],
        state: ArcPointer[S],
        parse_fn: def(mut S, String, String) raises thin -> String,
        serialize_fn: Optional[
            def(mut S, String) raises thin -> String
        ] = None,
    ) -> Self:
        var pt: _FmtParseTramp = _stateful_fmt_parse[S]
        var pf = parse_fn
        var ser_tramp = 0
        var ser_fn = 0
        if serialize_fn:
            var st: _FmtSerTramp = _stateful_fmt_ser[S]
            ser_tramp = Pointer(to=st).unsafe_bitcast[Int]()[]
            var sf = serialize_fn.value()
            ser_fn = Pointer(to=sf).unsafe_bitcast[Int]()[]
        return Self(
            _extensions=extensions^,
            _state=_OwnedState.from_arc(state),
            _parse_tramp=Pointer(to=pt).unsafe_bitcast[Int]()[],
            _parse_fn=Pointer(to=pf).unsafe_bitcast[Int]()[],
            _ser_tramp=ser_tramp,
            _ser_fn=ser_fn,
        )

    @staticmethod
    def from_format[F: ConfigFormat](fmt: ArcPointer[F]) -> Self:
        var exts = fmt[].extensions()
        var pt: _FmtParseTramp = _trait_fmt_parse[F]
        var ser_tramp = 0
        if fmt[].can_serialize():
            var st: _FmtSerTramp = _trait_fmt_ser[F]
            ser_tramp = Pointer(to=st).unsafe_bitcast[Int]()[]
        return Self(
            _extensions=exts^,
            _state=_OwnedState.from_arc(fmt),
            _parse_tramp=Pointer(to=pt).unsafe_bitcast[Int]()[],
            _parse_fn=0,
            _ser_tramp=ser_tramp,
            _ser_fn=0,
        )

    def can_serialize(self) -> Bool:
        return self._ser_tramp != 0

    def invoke(self, text: String, name: String) raises -> String:
        var addr = self._parse_tramp
        var tramp = Pointer(to=addr).unsafe_bitcast[_FmtParseTramp]()[]
        return tramp(self._state.data_ptr, self._parse_fn, text, name)

    def invoke_serialize(self, table_json: String) raises -> String:
        var addr = self._ser_tramp
        if addr == 0:
            raise Error("custom format does not support serialization")
        var tramp = Pointer(to=addr).unsafe_bitcast[_FmtSerTramp]()[]
        return tramp(self._state.data_ptr, self._ser_fn, table_json)


struct PrompterSpec(Copyable, Deinitable):
    """Pluggable interactive prompter registered on [`ParseOptions`].

    Use `PrompterSpec(prompt=...)` for stateless callbacks,
    `PrompterSpec.with_state(ArcPointer(state), ...)` for stateful callbacks, or
    `PrompterSpec.from_prompter(ArcPointer(impl))` for `Prompter` trait types.
    """

    var _state: _OwnedState
    var _is_int_tramp: Int
    var _is_int_fn: Int
    var _prompt_tramp: Int
    var _prompt_fn: Int
    var _line_tramp: Int
    var _line_fn: Int
    var _secret_tramp: Int
    var _secret_fn: Int
    var _err_tramp: Int
    var _err_fn: Int

    def __init__(
        out self,
        *,
        prompt: Optional[PromptRequestFn] = None,
        prompt_line: Optional[PromptLineFn] = None,
        prompt_secret: Optional[PromptLineFn] = None,
        is_interactive: PromptIsInteractiveFn = _default_is_interactive,
        report_error: PromptReportErrorFn = _default_report_error,
    ):
        self._state = _OwnedState()
        var it: _PromptIsIntTramp = _stateless_is_int
        self._is_int_tramp = Pointer(to=it).unsafe_bitcast[Int]()[]
        var f_int = is_interactive
        self._is_int_fn = Pointer(to=f_int).unsafe_bitcast[Int]()[]

        if prompt:
            var rt: _PromptReqTramp = _stateless_prompt_req
            self._prompt_tramp = Pointer(to=rt).unsafe_bitcast[Int]()[]
            var f_req = prompt.value()
            self._prompt_fn = Pointer(to=f_req).unsafe_bitcast[Int]()[]
        else:
            self._prompt_tramp = 0
            self._prompt_fn = 0

        if prompt_line:
            var lt: _PromptLineTramp = _stateless_prompt_line
            self._line_tramp = Pointer(to=lt).unsafe_bitcast[Int]()[]
            var f_line = prompt_line.value()
            self._line_fn = Pointer(to=f_line).unsafe_bitcast[Int]()[]
        else:
            self._line_tramp = 0
            self._line_fn = 0

        if prompt_secret:
            var st: _PromptLineTramp = _stateless_prompt_line
            self._secret_tramp = Pointer(to=st).unsafe_bitcast[Int]()[]
            var f_sec = prompt_secret.value()
            self._secret_fn = Pointer(to=f_sec).unsafe_bitcast[Int]()[]
        else:
            self._secret_tramp = 0
            self._secret_fn = 0

        var et: _PromptErrTramp = _stateless_report_err
        self._err_tramp = Pointer(to=et).unsafe_bitcast[Int]()[]
        var f_err = report_error
        self._err_fn = Pointer(to=f_err).unsafe_bitcast[Int]()[]

    def __init__(
        out self,
        *,
        var _state: _OwnedState,
        _is_int_tramp: Int,
        _is_int_fn: Int,
        _prompt_tramp: Int,
        _prompt_fn: Int,
        _line_tramp: Int,
        _line_fn: Int,
        _secret_tramp: Int,
        _secret_fn: Int,
        _err_tramp: Int,
        _err_fn: Int,
    ):
        self._state = _state^
        self._is_int_tramp = _is_int_tramp
        self._is_int_fn = _is_int_fn
        self._prompt_tramp = _prompt_tramp
        self._prompt_fn = _prompt_fn
        self._line_tramp = _line_tramp
        self._line_fn = _line_fn
        self._secret_tramp = _secret_tramp
        self._secret_fn = _secret_fn
        self._err_tramp = _err_tramp
        self._err_fn = _err_fn

    @staticmethod
    def with_state[
        S: Copyable & Deinitable
    ](
        state: ArcPointer[S],
        *,
        prompt: Optional[
            def(mut S, PromptRequest) raises thin -> Optional[String]
        ] = None,
        prompt_line: Optional[
            def(mut S, String) raises thin -> Optional[String]
        ] = None,
        prompt_secret: Optional[
            def(mut S, String) raises thin -> Optional[String]
        ] = None,
        is_interactive: Optional[def(S) thin -> Bool] = None,
        report_error: Optional[def(mut S, String) thin -> None] = None,
    ) -> Self:
        var it_addr: Int
        var if_addr: Int
        if is_interactive:
            var it: _PromptIsIntTramp = _stateful_is_int[S]
            it_addr = Pointer(to=it).unsafe_bitcast[Int]()[]
            var f_int = is_interactive.value()
            if_addr = Pointer(to=f_int).unsafe_bitcast[Int]()[]
        else:
            var it: _PromptIsIntTramp = _stateless_is_int
            it_addr = Pointer(to=it).unsafe_bitcast[Int]()[]
            var f_int: PromptIsInteractiveFn = _default_is_interactive
            if_addr = Pointer(to=f_int).unsafe_bitcast[Int]()[]

        var pt_addr = 0
        var pf_addr = 0
        if prompt:
            var rt: _PromptReqTramp = _stateful_prompt_req[S]
            pt_addr = Pointer(to=rt).unsafe_bitcast[Int]()[]
            var f_req = prompt.value()
            pf_addr = Pointer(to=f_req).unsafe_bitcast[Int]()[]

        var lt_addr = 0
        var lf_addr = 0
        if prompt_line:
            var lt: _PromptLineTramp = _stateful_prompt_line[S]
            lt_addr = Pointer(to=lt).unsafe_bitcast[Int]()[]
            var f_line = prompt_line.value()
            lf_addr = Pointer(to=f_line).unsafe_bitcast[Int]()[]

        var st_addr = 0
        var sf_addr = 0
        if prompt_secret:
            var st: _PromptLineTramp = _stateful_prompt_line[S]
            st_addr = Pointer(to=st).unsafe_bitcast[Int]()[]
            var f_sec = prompt_secret.value()
            sf_addr = Pointer(to=f_sec).unsafe_bitcast[Int]()[]

        var et_addr: Int
        var ef_addr: Int
        if report_error:
            var et: _PromptErrTramp = _stateful_report_err[S]
            et_addr = Pointer(to=et).unsafe_bitcast[Int]()[]
            var f_err = report_error.value()
            ef_addr = Pointer(to=f_err).unsafe_bitcast[Int]()[]
        else:
            var et: _PromptErrTramp = _stateless_report_err
            et_addr = Pointer(to=et).unsafe_bitcast[Int]()[]
            var f_err: PromptReportErrorFn = _default_report_error
            ef_addr = Pointer(to=f_err).unsafe_bitcast[Int]()[]

        return Self(
            _state=_OwnedState.from_arc(state),
            _is_int_tramp=it_addr,
            _is_int_fn=if_addr,
            _prompt_tramp=pt_addr,
            _prompt_fn=pf_addr,
            _line_tramp=lt_addr,
            _line_fn=lf_addr,
            _secret_tramp=st_addr,
            _secret_fn=sf_addr,
            _err_tramp=et_addr,
            _err_fn=ef_addr,
        )

    @staticmethod
    def from_prompter[P: Prompter](prompter: ArcPointer[P]) -> Self:
        var it: _PromptIsIntTramp = _trait_is_int[P]
        var rt: _PromptReqTramp = _trait_prompt_req[P]
        var et: _PromptErrTramp = _trait_report_err[P]
        return Self(
            _state=_OwnedState.from_arc(prompter),
            _is_int_tramp=Pointer(to=it).unsafe_bitcast[Int]()[],
            _is_int_fn=0,
            _prompt_tramp=Pointer(to=rt).unsafe_bitcast[Int]()[],
            _prompt_fn=0,
            _line_tramp=0,
            _line_fn=0,
            _secret_tramp=0,
            _secret_fn=0,
            _err_tramp=Pointer(to=et).unsafe_bitcast[Int]()[],
            _err_fn=0,
        )

    def has_structured_prompt(self) -> Bool:
        return self._prompt_tramp != 0

    def call_is_interactive(self) -> Bool:
        var addr = self._is_int_tramp
        var tramp = Pointer(to=addr).unsafe_bitcast[_PromptIsIntTramp]()[]
        return tramp(self._state.data_ptr, self._is_int_fn)

    def call_prompt(self, req: PromptRequest) raises -> Optional[String]:
        var addr = self._prompt_tramp
        if addr == 0:
            raise Error("structured prompt callback is not configured")
        var tramp = Pointer(to=addr).unsafe_bitcast[_PromptReqTramp]()[]
        return tramp(self._state.data_ptr, self._prompt_fn, req)

    def call_prompt_line(self, prompt: String) raises -> Optional[String]:
        var addr = self._line_tramp
        if addr == 0:
            raise Error("line prompt callback is not configured")
        var tramp = Pointer(to=addr).unsafe_bitcast[_PromptLineTramp]()[]
        return tramp(self._state.data_ptr, self._line_fn, prompt)

    def call_prompt_secret(self, prompt: String) raises -> Optional[String]:
        var addr = self._secret_tramp
        if addr == 0:
            raise Error(
                "secret prompting is not supported by this prompter; "
                "pass `prompt_secret=...` without echo or supply the value via "
                "environment variable or config file"
            )
        var tramp = Pointer(to=addr).unsafe_bitcast[_PromptLineTramp]()[]
        return tramp(self._state.data_ptr, self._secret_fn, prompt)

    def call_report_error(self, message: String):
        var addr = self._err_tramp
        var tramp = Pointer(to=addr).unsafe_bitcast[_PromptErrTramp]()[]
        tramp(self._state.data_ptr, self._err_fn, message)


struct ConfigLayer(Copyable, Deinitable):
    """Programmatic configuration layer attached to [`ParseOptions`]."""

    var kind: String
    var before_discovered: Bool
    var format: String
    var text: String
    var name: String
    var path: String
    var base_dir: String

    def __init__(
        out self,
        *,
        kind: String,
        before_discovered: Bool = False,
        format: String = "",
        text: String = "",
        name: String = "",
        path: String = "",
        base_dir: String = "",
    ):
        self.kind = kind
        self.before_discovered = before_discovered
        self.format = format
        self.text = text
        self.name = name
        self.path = path
        self.base_dir = base_dir

    @staticmethod
    def file(
        path: String,
        *,
        format: String = "",
        before_discovered: Bool = False,
    ) -> Self:
        return Self(
            kind="file",
            path=path,
            format=format,
            before_discovered=before_discovered,
        )

    @staticmethod
    def optional_file(
        path: String,
        *,
        format: String = "",
        before_discovered: Bool = False,
    ) -> Self:
        return Self(
            kind="optional_file",
            path=path,
            format=format,
            before_discovered=before_discovered,
        )

    @staticmethod
    def str(
        format: String,
        text: String,
        *,
        name: String = "<memory>",
        base_dir: String = "",
        before_discovered: Bool = False,
    ) -> Self:
        return Self(
            kind="str",
            format=format,
            text=text,
            name=name,
            base_dir=base_dir,
            before_discovered=before_discovered,
        )

    def to_json(self) -> String:
        var parts = List[String]()
        parts.append('"kind":' + json_quote(self.kind))
        if self.before_discovered:
            parts.append('"before_discovered":true')
        if self.format.byte_length() > 0:
            parts.append('"format":' + json_quote(self.format))
        if self.kind == "str":
            parts.append('"text":' + json_quote(self.text))
            if self.name.byte_length() > 0:
                parts.append('"name":' + json_quote(self.name))
            if self.base_dir.byte_length() > 0:
                parts.append('"base_dir":' + json_quote(self.base_dir))
        else:
            parts.append('"path":' + json_quote(self.path))
        return "{" + _join(parts, ",") + "}"


struct ParseOptions(Copyable, Deinitable):
    """Options controlling parsing via `parse`, `parse_details`, and `parse_from`.
    """

    var cwd: String
    var system_config_dir: String
    var formats: List[FormatSpec]
    var default_format: String
    var config_layers: List[ConfigLayer]
    var stdin: Optional[String]
    var help_width: Optional[Int]
    var prompter: Optional[PrompterSpec]
    var mock_prompts: Optional[List[Optional[String]]]

    def __init__(
        out self,
        *,
        cwd: String = "",
        system_config_dir: String = "",
        var formats: List[FormatSpec] = List[FormatSpec](),
        default_format: String = "",
        var config_layers: List[ConfigLayer] = List[ConfigLayer](),
        var stdin: Optional[String] = None,
        help_width: Optional[Int] = None,
        var prompter: Optional[PrompterSpec] = None,
        var mock_prompts: Optional[List[Optional[String]]] = None,
    ):
        self.cwd = cwd
        self.system_config_dir = system_config_dir
        self.formats = formats^
        self.default_format = default_format
        self.config_layers = config_layers^
        self.stdin = stdin^
        self.help_width = help_width
        self.prompter = prompter^
        self.mock_prompts = mock_prompts^

    def with_cwd(self, cwd: String) -> Self:
        var out = self.copy()
        out.cwd = cwd
        return out^

    def with_system_config_dir(self, dir: String) -> Self:
        var out = self.copy()
        out.system_config_dir = dir
        return out^

    def with_format(self, var fmt: FormatSpec) -> Self:
        var out = self.copy()
        out.formats.append(fmt^)
        return out^

    def with_default_format(self, ext: String) -> Self:
        var out = self.copy()
        out.default_format = ext
        return out^

    def with_config_layer(self, var layer: ConfigLayer) -> Self:
        var out = self.copy()
        out.config_layers.append(layer^)
        return out^

    def with_config_str(
        self,
        format: String,
        text: String,
        *,
        name: String = "<memory>",
        base_dir: String = "",
    ) -> Self:
        return self.with_config_layer(
            ConfigLayer.str(format, text, name=name, base_dir=base_dir)
        )

    def with_base_config_str(
        self,
        format: String,
        text: String,
        *,
        name: String = "<memory>",
        base_dir: String = "",
    ) -> Self:
        return self.with_config_layer(
            ConfigLayer.str(
                format,
                text,
                name=name,
                base_dir=base_dir,
                before_discovered=True,
            )
        )

    def with_config_file(self, path: String, *, format: String = "") -> Self:
        return self.with_config_layer(ConfigLayer.file(path, format=format))

    def with_optional_config_file(
        self, path: String, *, format: String = ""
    ) -> Self:
        return self.with_config_layer(
            ConfigLayer.optional_file(path, format=format)
        )

    def with_stdin(self, text: String) -> Self:
        var out = self.copy()
        out.stdin = Optional[String](text)
        return out^

    def with_help_width(self, width: Int) raises -> Self:
        if width < 0:
            raise Error("`help_width` must be non-negative")
        var out = self.copy()
        out.help_width = Optional[Int](width)
        return out^

    def with_prompter(self, var prompter: PrompterSpec) -> Self:
        var out = self.copy()
        out.prompter = Optional[PrompterSpec](prompter^)
        out.mock_prompts = None
        return out^

    def with_mock_prompts(self, var answers: List[Optional[String]]) -> Self:
        var out = self.copy()
        out.mock_prompts = Optional[List[Optional[String]]](answers^)
        out.prompter = None
        return out^

    def with_mock_prompts(self, var answers: List[String]) -> Self:
        var wrapped = List[Optional[String]]()
        for i in range(len(answers)):
            wrapped.append(Optional[String](answers[i]))
        return self.with_mock_prompts(wrapped^)


# ---------------------------------------------------------------------------
# Built-in `clic` value types & option packs
# ---------------------------------------------------------------------------


struct Secret[T: Copyable & Deinitable & Defaultable](
    ClicType, Copyable, Defaultable, Deinitable, Writable
):
    """Sensitive value wrapper that redacts itself when printed or formatted."""

    var _value: Self.T

    def __init__(out self):
        self._value = Self.T()

    @implicit
    def __init__(out self, var value: Self.T):
        self._value = value^

    def expose(ref self) -> ref[self._value] Self.T:
        return self._value

    def write_to[W: Writer](self, mut writer: W):
        writer.write('"<redacted>"')

    @staticmethod
    def _clic_type_schema(mut validators: _ValidatorRegistry) -> String:
        return (
            '{"kind":"secret","inner":'
            + type_schema_of[Self.T](validators)
            + "}"
        )

    def _clic_decode(mut self, doc: JsonDoc, idx: Int) raises:
        decode_value(self._value, doc, idx)

    def _clic_encode(self) -> String:
        return encode_value(self._value)


struct Path(ClicType, Copyable, Defaultable, Deinitable, Equatable, Writable):
    """Filesystem path resolved relative to the config file or cwd where written.
    """

    var value: String

    def __init__(out self):
        self.value = String()

    @implicit
    def __init__(out self, var path: String):
        self.value = path^

    @implicit
    def __init__(out self, path: OsPath):
        self.value = String(path)

    def as_os_path(self) -> OsPath:
        """Converts this resolved path to `std.pathlib.Path`."""
        return OsPath(self.value)

    def __eq__(self, other: Self) -> Bool:
        return self.value == other.value

    def write_to[W: Writer](self, mut writer: W):
        writer.write(self.value)

    @staticmethod
    def _clic_type_schema(mut validators: _ValidatorRegistry) -> String:
        return '{"kind":"path"}'

    def _clic_decode(mut self, doc: JsonDoc, idx: Int) raises:
        self.value = doc.as_string(idx)

    def _clic_encode(self) -> String:
        return json_quote(self.value)


struct Written(ClicType, Copyable, Defaultable, Deinitable, Equatable):
    """Raw text paired with the origin directory where it was written."""

    var text: String
    var folder: Optional[String]

    def __init__(out self):
        self.text = String()
        self.folder = None

    def __init__(
        out self, var text: String, var folder: Optional[String] = None
    ):
        self.text = text^
        self.folder = folder^

    def __eq__(self, other: Self) -> Bool:
        if self.text != other.text:
            return False
        if Bool(self.folder) != Bool(other.folder):
            return False
        if self.folder:
            return self.folder.value() == other.folder.value()
        return True

    def resolve(self) -> String:
        if self.text.startswith("/"):
            return self.text
        if self.folder:
            var f = self.folder.value()
            if f.byte_length() > 0 and not f.endswith("/"):
                return f + "/" + self.text
            return f + self.text
        return self.text

    @staticmethod
    def _clic_type_schema(mut validators: _ValidatorRegistry) -> String:
        return '{"kind":"written"}'

    def _clic_decode(mut self, doc: JsonDoc, idx: Int) raises:
        self.text = doc.as_string(doc.get(idx, "text"))
        var f = doc.get(idx, "folder")
        if doc.is_null(f):
            self.folder = None
        else:
            self.folder = Optional[String](doc.as_string(f))

    def _clic_encode(self) -> String:
        var f_json = String("null")
        if self.folder:
            f_json = json_quote(self.folder.value())
        return '{"text":' + json_quote(self.text) + ',"folder":' + f_json + "}"


struct LogLevel(
    Comparable,
    Copyable,
    Defaultable,
    Deinitable,
    Equatable,
    ImplicitlyCopyable,
    Writable,
):
    """Ordered standard verbosity / log level (`QUIET` < `ERROR` < `WARN` < `INFO` < `DEBUG` < `TRACE`).
    """

    comptime QUIET: Self = Self(0)
    comptime ERROR: Self = Self(1)
    comptime WARN: Self = Self(2)
    comptime INFO: Self = Self(3)
    comptime DEBUG: Self = Self(4)
    comptime TRACE: Self = Self(5)

    var _rank: Int

    def __init__(out self):
        self._rank = 2

    def __init__(out self, rank: Int):
        self._rank = rank

    @staticmethod
    def from_str(name: String) raises -> Self:
        if name == "quiet":
            return Self.QUIET
        if name == "error":
            return Self.ERROR
        if name == "warn" or name == "warning":
            return Self.WARN
        if name == "info":
            return Self.INFO
        if name == "debug":
            return Self.DEBUG
        if name == "trace":
            return Self.TRACE
        raise Error("unknown log level `" + name + "`")

    def as_str(self) -> String:
        if self._rank == 0:
            return "quiet"
        if self._rank == 1:
            return "error"
        if self._rank == 2:
            return "warn"
        if self._rank == 3:
            return "info"
        if self._rank == 4:
            return "debug"
        return "trace"

    def write_to[W: Writer](self, mut writer: W):
        writer.write(self.as_str())

    def __eq__(self, other: Self) -> Bool:
        return self._rank == other._rank

    def __lt__(self, other: Self) -> Bool:
        return self._rank < other._rank

    def __le__(self, other: Self) -> Bool:
        return self._rank <= other._rank

    def __gt__(self, other: Self) -> Bool:
        return self._rank > other._rank

    def __ge__(self, other: Self) -> Bool:
        return self._rank >= other._rank


struct Verbosity(
    ClicField, ClicType, Copyable, Defaultable, Deinitable, Equatable
):
    """Standard verbosity option pack (`-v`/`--verbose`, `-q`/`--quiet`, `--verbosity`).
    """

    var level: LogLevel

    def __init__(out self):
        self.level = LogLevel.WARN

    @implicit
    def __init__(out self, level: LogLevel):
        self.level = level

    def __eq__(self, other: Self) -> Bool:
        return self.level == other.level

    @staticmethod
    def _clic_type_schema(mut validators: _ValidatorRegistry) -> String:
        return '{"kind":"verbosity"}'

    def _clic_decode(mut self, doc: JsonDoc, idx: Int) raises:
        self.level = LogLevel.from_str(doc.as_string(idx))

    def _clic_encode(self) -> String:
        return json_quote(self.level.as_str())

    @staticmethod
    def _clic_is_subcommand() -> Bool:
        return False

    @staticmethod
    def _clic_field_json(
        name: String,
        mut validators: _ValidatorRegistry,
        default_no_cli: Bool = False,
        default_no_config: Bool = False,
        default_no_env: Bool = False,
        allow_packs: Bool = True,
    ) -> String:
        var parts = List[String]()
        parts.append('"name":' + json_quote(name))
        if allow_packs:
            parts.append('"pack":"verbosity"')
        else:
            parts.append('"type":{"kind":"verbosity"}')
        if default_no_cli:
            parts.append('"default_no_cli":true')
        if default_no_config:
            parts.append('"default_no_config":true')
        if default_no_env:
            parts.append('"default_no_env":true')
        return "{" + _join(parts, ",") + "}"

    @staticmethod
    def _clic_newtype_payload_json(mut validators: _ValidatorRegistry) -> String:
        return '{"kind":"verbosity"}'

    @staticmethod
    def _clic_newtype_constraints_json() -> String:
        return ""

    @staticmethod
    def _clic_newtype_validator_id(mut validators: _ValidatorRegistry) -> String:
        return ""

    def _clic_decode_value(mut self, jdoc: JsonDoc, val_idx: Int) raises:
        self._clic_decode(jdoc, val_idx)

    def _clic_encode_value(self) -> String:
        return self._clic_encode()

    @staticmethod
    def _clic_subcommands_json(mut validators: _ValidatorRegistry) -> String:
        return "[]"

    @staticmethod
    def _clic_subcommand_required() -> Bool:
        return False

    @staticmethod
    def _clic_infer_subcommands(
        jdoc: JsonDoc, scope_idx: Int, mut out: List[String]
    ):
        pass

    @staticmethod
    def _clic_collect_scope_validators(
        mut ids: List[String], mut validators: _ValidatorRegistry
    ):
        pass

    @staticmethod
    def _clic_collect_field_names(name: String, mut out: List[String]):
        out.append(name)

    def _clic_decode_from_scope(
        mut self,
        jdoc: JsonDoc,
        scope_idx: Int,
        active_subs: List[String],
        name: String,
    ) raises:
        self.level = LogLevel.from_str(
            jdoc.as_string(jdoc.get(scope_idx, name))
        )

    def _clic_encode_into_scope(
        self,
        name: String,
        mut entries: List[String],
        mut active_subs: List[String],
    ):
        entries.append(json_quote(name) + ":" + json_quote(self.level.as_str()))


struct Color(
    ClicField,
    ClicType,
    Copyable,
    Defaultable,
    Deinitable,
    Equatable,
    ImplicitlyCopyable,
    Writable,
):
    """Standard terminal color preference pack (`auto`, `always`, `never`)."""

    comptime AUTO: Self = Self(0)
    comptime ALWAYS: Self = Self(1)
    comptime NEVER: Self = Self(2)

    var _code: Int

    def __init__(out self):
        self._code = 0

    def __init__(out self, code: Int):
        self._code = code

    @staticmethod
    def from_str(name: String) raises -> Self:
        if name == "auto":
            return Self.AUTO
        if name == "always":
            return Self.ALWAYS
        if name == "never":
            return Self.NEVER
        raise Error("unknown color mode `" + name + "`")

    def as_str(self) -> String:
        if self._code == 1:
            return "always"
        if self._code == 2:
            return "never"
        return "auto"

    def write_to[W: Writer](self, mut writer: W):
        writer.write(self.as_str())

    def __eq__(self, other: Self) -> Bool:
        return self._code == other._code

    def use_color(
        self,
        is_terminal: Bool,
        env: Optional[Dict[String, String]] = None,
    ) -> Bool:
        """Resolves terminal color enablement honoring `NO_COLOR`,
        `CLICOLOR_FORCE`, `CLICOLOR=0`, and `TERM=dumb`."""
        if self._code == 1:
            return True
        if self._code == 2:
            return False
        var no_color = _lookup_env("NO_COLOR", env)
        if no_color.byte_length() > 0:
            return False
        var force = _lookup_env("CLICOLOR_FORCE", env)
        if force.byte_length() > 0 and force != "0":
            return True
        if _lookup_env("CLICOLOR", env) == "0":
            return False
        if _lookup_env("TERM", env) == "dumb":
            return False
        return is_terminal

    @staticmethod
    def _clic_type_schema(mut validators: _ValidatorRegistry) -> String:
        return '{"kind":"color"}'

    def _clic_decode(mut self, doc: JsonDoc, idx: Int) raises:
        self = Self.from_str(doc.as_string(idx))

    def _clic_encode(self) -> String:
        return json_quote(self.as_str())

    @staticmethod
    def _clic_is_subcommand() -> Bool:
        return False

    @staticmethod
    def _clic_field_json(
        name: String,
        mut validators: _ValidatorRegistry,
        default_no_cli: Bool = False,
        default_no_config: Bool = False,
        default_no_env: Bool = False,
        allow_packs: Bool = True,
    ) -> String:
        var parts = List[String]()
        parts.append('"name":' + json_quote(name))
        if allow_packs:
            parts.append('"pack":"color"')
        else:
            parts.append('"type":{"kind":"color"}')
        if default_no_cli:
            parts.append('"default_no_cli":true')
        if default_no_config:
            parts.append('"default_no_config":true')
        if default_no_env:
            parts.append('"default_no_env":true')
        return "{" + _join(parts, ",") + "}"

    @staticmethod
    def _clic_newtype_payload_json(mut validators: _ValidatorRegistry) -> String:
        return '{"kind":"color"}'

    @staticmethod
    def _clic_newtype_constraints_json() -> String:
        return ""

    @staticmethod
    def _clic_newtype_validator_id(mut validators: _ValidatorRegistry) -> String:
        return ""

    def _clic_decode_value(mut self, jdoc: JsonDoc, val_idx: Int) raises:
        self._clic_decode(jdoc, val_idx)

    def _clic_encode_value(self) -> String:
        return self._clic_encode()

    @staticmethod
    def _clic_subcommands_json(mut validators: _ValidatorRegistry) -> String:
        return "[]"

    @staticmethod
    def _clic_subcommand_required() -> Bool:
        return False

    @staticmethod
    def _clic_infer_subcommands(
        jdoc: JsonDoc, scope_idx: Int, mut out: List[String]
    ):
        pass

    @staticmethod
    def _clic_collect_scope_validators(
        mut ids: List[String], mut validators: _ValidatorRegistry
    ):
        pass

    @staticmethod
    def _clic_collect_field_names(name: String, mut out: List[String]):
        out.append(name)

    def _clic_decode_from_scope(
        mut self,
        jdoc: JsonDoc,
        scope_idx: Int,
        active_subs: List[String],
        name: String,
    ) raises:
        self = Self.from_str(jdoc.as_string(jdoc.get(scope_idx, name)))

    def _clic_encode_into_scope(
        self,
        name: String,
        mut entries: List[String],
        mut active_subs: List[String],
    ):
        entries.append(json_quote(name) + ":" + json_quote(self.as_str()))


def _lookup_env(key: String, env: Optional[Dict[String, String]]) -> String:
    if env:
        ref d = env.value()
        var found = d.get(key)
        return found.value() if found else String()
    return getenv(key)


struct Format(
    ClicField,
    ClicType,
    Copyable,
    Defaultable,
    Deinitable,
    Equatable,
    ImplicitlyCopyable,
    Writable,
):
    """Standard output format preference pack (`text`, `json`)."""

    comptime TEXT: Self = Self(0)
    comptime JSON: Self = Self(1)

    var _code: Int

    def __init__(out self):
        self._code = 0

    def __init__(out self, code: Int):
        self._code = code

    @staticmethod
    def from_str(name: String) raises -> Self:
        if name == "text":
            return Self.TEXT
        if name == "json":
            return Self.JSON
        raise Error("unknown format `" + name + "`")

    def as_str(self) -> String:
        if self._code == 1:
            return "json"
        return "text"

    def write_to[W: Writer](self, mut writer: W):
        writer.write(self.as_str())

    def __eq__(self, other: Self) -> Bool:
        return self._code == other._code

    @staticmethod
    def _clic_type_schema(mut validators: _ValidatorRegistry) -> String:
        return '{"kind":"format"}'

    def _clic_decode(mut self, doc: JsonDoc, idx: Int) raises:
        self = Self.from_str(doc.as_string(idx))

    def _clic_encode(self) -> String:
        return json_quote(self.as_str())

    @staticmethod
    def _clic_is_subcommand() -> Bool:
        return False

    @staticmethod
    def _clic_field_json(
        name: String,
        mut validators: _ValidatorRegistry,
        default_no_cli: Bool = False,
        default_no_config: Bool = False,
        default_no_env: Bool = False,
        allow_packs: Bool = True,
    ) -> String:
        var parts = List[String]()
        parts.append('"name":' + json_quote(name))
        if allow_packs:
            parts.append('"pack":"format"')
        else:
            parts.append('"type":{"kind":"format"}')
        if default_no_cli:
            parts.append('"default_no_cli":true')
        if default_no_config:
            parts.append('"default_no_config":true')
        if default_no_env:
            parts.append('"default_no_env":true')
        return "{" + _join(parts, ",") + "}"

    @staticmethod
    def _clic_newtype_payload_json(mut validators: _ValidatorRegistry) -> String:
        return '{"kind":"format"}'

    @staticmethod
    def _clic_newtype_constraints_json() -> String:
        return ""

    @staticmethod
    def _clic_newtype_validator_id(mut validators: _ValidatorRegistry) -> String:
        return ""

    def _clic_decode_value(mut self, jdoc: JsonDoc, val_idx: Int) raises:
        self._clic_decode(jdoc, val_idx)

    def _clic_encode_value(self) -> String:
        return self._clic_encode()

    @staticmethod
    def _clic_subcommands_json(mut validators: _ValidatorRegistry) -> String:
        return "[]"

    @staticmethod
    def _clic_subcommand_required() -> Bool:
        return False

    @staticmethod
    def _clic_infer_subcommands(
        jdoc: JsonDoc, scope_idx: Int, mut out: List[String]
    ):
        pass

    @staticmethod
    def _clic_collect_scope_validators(
        mut ids: List[String], mut validators: _ValidatorRegistry
    ):
        pass

    @staticmethod
    def _clic_collect_field_names(name: String, mut out: List[String]):
        out.append(name)

    def _clic_decode_from_scope(
        mut self,
        jdoc: JsonDoc,
        scope_idx: Int,
        active_subs: List[String],
        name: String,
    ) raises:
        self = Self.from_str(jdoc.as_string(jdoc.get(scope_idx, name)))

    def _clic_encode_into_scope(
        self,
        name: String,
        mut entries: List[String],
        mut active_subs: List[String],
    ):
        entries.append(json_quote(name) + ":" + json_quote(self.as_str()))


# ---------------------------------------------------------------------------
# Generic containers: `Map`, `Seq`, `Maybe`, variadic `Tup`, `ValueEnum`
# ---------------------------------------------------------------------------


struct Map[V: Copyable & Deinitable & Defaultable](
    ClicType, Copyable, Defaultable, Deinitable, Equatable, Sized
):
    """Named string-keyed table collection."""

    var keys: List[String]
    var values: List[Self.V]

    def __init__(out self):
        self.keys = List[String]()
        self.values = List[Self.V]()

    def __len__(self) -> Int:
        return len(self.keys)

    def __contains__(self, key: String) -> Bool:
        return self.contains(key)

    def contains(self, key: String) -> Bool:
        for i in range(len(self.keys)):
            if self.keys[i] == key:
                return True
        return False

    def set(mut self, key: String, var value: Self.V):
        for i in range(len(self.keys)):
            if self.keys[i] == key:
                self.values[i] = value^
                return
        self.keys.append(key)
        self.values.append(value^)

    def __setitem__(mut self, key: String, var value: Self.V):
        self.set(key, value^)

    def get(self, key: String) raises -> Self.V:
        for i in range(len(self.keys)):
            if self.keys[i] == key:
                return self.values[i].copy()
        raise Error("key `" + key + "` not found in Map")

    def get_ref(ref self, key: String) raises -> ref[self.values[0]] Self.V:
        for i in range(len(self.keys)):
            if self.keys[i] == key:
                return self.values[i]
        raise Error("key `" + key + "` not found in Map")

    def __getitem__(ref self, key: String) raises -> ref[self.values[0]] Self.V:
        return self.get_ref(key)

    def __eq__(self, other: Self) -> Bool:
        comptime if conforms_to(Self.V, Equatable):
            if len(self.keys) != len(other.keys):
                return False
            for i in range(len(self.keys)):
                var found = False
                for j in range(len(other.keys)):
                    if self.keys[i] == other.keys[j]:
                        if self.values[i] != other.values[j]:
                            return False
                        found = True
                        break
                if not found:
                    return False
            return True
        else:
            comptime assert False, "Map.__eq__ requires V to conform to Equatable"

    @staticmethod
    def _clic_type_schema(mut validators: _ValidatorRegistry) -> String:
        return (
            '{"kind":"map","inner":' + type_schema_of[Self.V](validators) + "}"
        )

    def _clic_decode(mut self, doc: JsonDoc, idx: Int) raises:
        self.keys = List[String]()
        self.values = List[Self.V]()
        var n = doc.obj_len(idx)
        for i in range(n):
            var v = Self.V()
            decode_value(v, doc, doc.obj_val(idx, i))
            self.keys.append(doc.obj_key(idx, i))
            self.values.append(v^)

    def _clic_encode(self) -> String:
        var parts = List[String]()
        for i in range(len(self.keys)):
            parts.append(
                json_quote(self.keys[i]) + ":" + encode_value(self.values[i])
            )
        return "{" + _join(parts, ",") + "}"


struct Seq[T: Copyable & Deinitable & Defaultable](
    ClicType, Copyable, Defaultable, Deinitable, Equatable, Sized, Writable
):
    """Ordered list wrapper supporting arbitrary nested Mojo structs."""

    var items: List[Self.T]

    def __init__(out self):
        self.items = List[Self.T]()

    def __len__(self) -> Int:
        return len(self.items)

    def __getitem__(ref self, idx: Int) -> ref[self.items[idx]] Self.T:
        return self.items[idx]

    def __setitem__(mut self, idx: Int, var item: Self.T):
        self.items[idx] = item^

    def append(mut self, var item: Self.T):
        self.items.append(item^)

    def __eq__(self, other: Self) -> Bool:
        comptime if conforms_to(Self.T, Equatable):
            if len(self.items) != len(other.items):
                return False
            for i in range(len(self.items)):
                if self.items[i] != other.items[i]:
                    return False
            return True
        else:
            comptime assert False, "Seq.__eq__ requires T to conform to Equatable"

    def write_to[W: Writer](self, mut writer: W):
        comptime if conforms_to(Self.T, Writable):
            writer.write("[")
            for i in range(len(self.items)):
                if i > 0:
                    writer.write(", ")
                self.items[i].write_to(writer)
            writer.write("]")
        else:
            comptime assert False, "Seq.write_to requires T to conform to Writable"

    @staticmethod
    def _clic_type_schema(mut validators: _ValidatorRegistry) -> String:
        return (
            '{"kind":"list","inner":' + type_schema_of[Self.T](validators) + "}"
        )

    def _clic_decode(mut self, doc: JsonDoc, idx: Int) raises:
        self.items = List[Self.T]()
        var n = doc.arr_len(idx)
        for i in range(n):
            var item = Self.T()
            decode_value(item, doc, doc.arr_at(idx, i))
            self.items.append(item^)

    def _clic_encode(self) -> String:
        var parts = List[String]()
        for i in range(len(self.items)):
            parts.append(encode_value(self.items[i]))
        return "[" + _join(parts, ",") + "]"


struct Maybe[T: Copyable & Deinitable & Defaultable](
    Boolable, ClicType, Copyable, Defaultable, Deinitable, Equatable, Writable
):
    """Optional wrapper supporting arbitrary nested Mojo structs."""

    var _has_value: Bool
    var _value: Self.T

    def __init__(out self):
        self._has_value = False
        self._value = Self.T()

    @implicit
    def __init__(out self, var value: Self.T):
        self._has_value = True
        self._value = value^

    def __bool__(self) -> Bool:
        return self._has_value

    def has_value(self) -> Bool:
        return self._has_value

    def value(self) raises -> Self.T:
        if not self._has_value:
            raise Error("Maybe has no value")
        return self._value.copy()

    def value_ref(ref self) raises -> ref[self._value] Self.T:
        if not self._has_value:
            raise Error("Maybe has no value")
        return self._value

    def __eq__(self, other: Self) -> Bool:
        comptime if conforms_to(Self.T, Equatable):
            if self._has_value != other._has_value:
                return False
            if not self._has_value:
                return True
            return self._value == other._value
        else:
            comptime assert False, "Maybe.__eq__ requires T to conform to Equatable"

    def write_to[W: Writer](self, mut writer: W):
        comptime if conforms_to(Self.T, Writable):
            if self._has_value:
                self._value.write_to(writer)
            else:
                writer.write("None")
        else:
            comptime assert False, "Maybe.write_to requires T to conform to Writable"

    @staticmethod
    def _clic_type_schema(mut validators: _ValidatorRegistry) -> String:
        return (
            '{"kind":"optional","inner":'
            + type_schema_of[Self.T](validators)
            + "}"
        )

    def _clic_decode(mut self, doc: JsonDoc, idx: Int) raises:
        if doc.is_null(idx):
            self._has_value = False
            self._value = Self.T()
        else:
            self._has_value = True
            var v = Self.T()
            decode_value(v, doc, idx)
            self._value = v^

    def _clic_encode(self) -> String:
        if not self._has_value:
            return "null"
        return encode_value(self._value)


struct Tup[*Ts: Copyable & Deinitable & Defaultable](
    ClicType, Copyable, Defaultable, Deinitable, Equatable, Writable
):
    """Fixed-length variadic tuple wrapper with implicit conversion from native Mojo tuples.
    """

    var values: Tuple[*Self.Ts]

    def __init__(out self):
        self.values = Tuple[*Self.Ts]()

    @implicit
    def __init__(out self, var values: Tuple[*Self.Ts]):
        self.values = values^

    def __eq__(self, other: Self) -> Bool:
        comptime for i in range(len(Self.Ts)):
            comptime if conforms_to(Self.Ts[i], Equatable):
                if self.values[i] != other.values[i]:
                    return False
            else:
                comptime assert False, "Tup.__eq__ requires every element to conform to Equatable"
        return True

    def write_to[W: Writer](self, mut writer: W):
        writer.write("(")
        comptime for i in range(len(Self.Ts)):
            comptime if i > 0:
                writer.write(", ")
            comptime if conforms_to(Self.Ts[i], Writable):
                self.values[i].write_to(writer)
            else:
                comptime assert False, "Tup.write_to requires every element to conform to Writable"
        writer.write(")")

    @staticmethod
    def _clic_type_schema(mut validators: _ValidatorRegistry) -> String:
        var elems = List[String]()
        comptime for i in range(len(Self.Ts)):
            elems.append(type_schema_of[Self.Ts[i]](validators))
        return '{"kind":"tuple","elems":[' + _join(elems, ",") + "]}"

    def _clic_decode(mut self, doc: JsonDoc, idx: Int) raises:
        var n = doc.arr_len(idx)
        if n != len(Self.Ts):
            raise Error(
                "expected tuple of length "
                + String(len(Self.Ts))
                + ", got "
                + String(n)
            )
        comptime for i in range(len(Self.Ts)):
            decode_value(self.values[i], doc, doc.arr_at(idx, i))

    def _clic_encode(self) -> String:
        var parts = List[String]()
        comptime for i in range(len(Self.Ts)):
            parts.append(encode_value(self.values[i]))
        return "[" + _join(parts, ",") + "]"


def _variant_cli_name[V: AnyType]() -> String:
    comptime if conforms_to(V, ClicVariant):
        var info = V.clic_variant()
        if info.name.byte_length() > 0:
            return info.name
    return to_kebab_case(String(reflect[V].name()))


def _variant_about[V: AnyType]() -> String:
    comptime if conforms_to(V, ClicVariant):
        return V.clic_variant().about
    return ""


def _variant_is_newtype[V: AnyType]() -> Bool:
    comptime count = reflect[V].field_count()
    comptime if count != 1:
        return False
    comptime if conforms_to(V, ClicVariant):
        if V.clic_variant().newtype:
            return True
    comptime fname = String(reflect[V].field_names()[0])
    return fname == "value"


def _variant_schema_entry[
    V: Copyable & Deinitable & Defaultable
](mut validators: _ValidatorRegistry) -> String:
    var vname = _variant_cli_name[V]()
    var vdoc = _variant_about[V]()
    comptime count = reflect[V].field_count()
    var parts = List[String]()
    parts.append('"name":' + json_quote(vname))
    if vdoc.byte_length() > 0:
        parts.append('"doc":' + json_quote(vdoc))
    comptime if conforms_to(V, ClicVariant):
        var info = V.clic_variant()
        if info.deprecated.byte_length() > 0:
            parts.append('"deprecated":' + json_quote(info.deprecated))
        elif info.is_deprecated:
            parts.append('"deprecated":true')
    comptime if count == 0:
        parts.append('"payload":null')
        comptime if conforms_to(V, ClicValidate):
            var vid = validators.register(_run_variant_validator[V])
            parts.append('"validators":[' + json_quote(vid) + "]")
    else:
        if _variant_is_newtype[V]():
            comptime F0 = reflect[V].field_types()[0]
            var v_ids = List[String]()
            comptime if conforms_to(F0, ClicField):
                parts.append(
                    '"payload":' + F0._clic_newtype_payload_json(validators)
                )
                var cjson = F0._clic_newtype_constraints_json()
                if cjson.byte_length() > 0:
                    parts.append('"constraints":' + cjson)
                var fvid = F0._clic_newtype_validator_id(validators)
                if fvid.byte_length() > 0:
                    v_ids.append(json_quote(fvid))
            else:
                parts.append('"payload":' + type_schema_of[F0](validators))
            comptime if conforms_to(V, ClicValidate):
                var vid = validators.register(_run_variant_validator[V])
                v_ids.append(json_quote(vid))
            if len(v_ids) > 0:
                parts.append('"validators":[' + _join(v_ids, ",") + "]")
        else:
            var fields = List[String]()
            collect_scope_fields_json[V, allow_subcommand=False](
                fields, validators, allow_packs=False
            )
            var v_ids = List[String]()
            collect_scope_validators[V](v_ids, validators)
            var pparts = List[String]()
            pparts.append('"kind":"struct"')
            pparts.append('"fields":[' + _join(fields, ",") + "]")
            if len(v_ids) > 0:
                pparts.append('"validators":[' + _join(v_ids, ",") + "]")
            parts.append('"payload":{' + _join(pparts, ",") + "}")
    return "{" + _join(parts, ",") + "}"


struct ValueEnum[*Variants: Copyable & Deinitable & Defaultable](
    ClicType, Copyable, Defaultable, Deinitable
):
    """Unbounded variadic algebraic value enum supporting unit (0-field),
    newtype (1-field marked `newtype=True` or named `value`), and multi-field
    struct variants."""

    var _val: Variant[*Self.Variants]

    def __init__(out self):
        self._val = Variant[*Self.Variants](Self.Variants[0]())

    @staticmethod
    def of[T: Copyable & Deinitable & Defaultable](var value: T) -> Self:
        var e = Self()
        e.set(value^)
        return e^

    def is_a[T: Copyable & Deinitable & Defaultable](self) -> Bool:
        return self._val.isa[T]()

    def set[T: Copyable & Deinitable & Defaultable](mut self, var value: T):
        self._val = Variant[*Self.Variants](value^)

    def get[T: Copyable & Deinitable & Defaultable](self) raises -> T:
        if not self._val.isa[T]():
            raise Error(
                "active value enum variant is not " + String(reflect[T].name())
            )
        return self._val[T].copy()

    def get_ref[
        T: Copyable & Deinitable & Defaultable
    ](ref self) raises -> ref[self._val[T]] T:
        if not self._val.isa[T]():
            raise Error(
                "active value enum variant is not " + String(reflect[T].name())
            )
        return self._val[T]

    def active_name(self) -> String:
        comptime for i in range(len(Self.Variants)):
            comptime V = Self.Variants[i]
            if self._val.isa[V]():
                return _variant_cli_name[V]()
        return ""

    @staticmethod
    def _clic_type_schema(mut validators: _ValidatorRegistry) -> String:
        var items = List[String]()
        comptime for i in range(len(Self.Variants)):
            items.append(_variant_schema_entry[Self.Variants[i]](validators))
        return '{"kind":"enum","variants":[' + _join(items, ",") + "]}"

    def _clic_decode(mut self, doc: JsonDoc, idx: Int) raises:
        if doc.nodes[idx].kind == 4:
            var vname = doc.as_string(idx)
            comptime for i in range(len(Self.Variants)):
                comptime V = Self.Variants[i]
                if vname == _variant_cli_name[V]():
                    self._val = Variant[*Self.Variants](V())
                    return
            raise Error("unknown value enum variant `" + vname + "`")
        var vname = doc.as_string(doc.get(idx, "variant"))
        var val_idx = doc.get(idx, "value")
        comptime for i in range(len(Self.Variants)):
            comptime V = Self.Variants[i]
            if vname == _variant_cli_name[V]():
                var inst = V()
                comptime if reflect[V].field_count() == 1:
                    if _variant_is_newtype[V]():
                        comptime F0 = reflect[V].field_types()[0]
                        comptime if conforms_to(F0, ClicField):
                            reflect[V].field_ref[0](inst)._clic_decode_value(
                                doc, val_idx
                            )
                        else:
                            decode_value(
                                reflect[V].field_ref[0](inst), doc, val_idx
                            )
                    else:
                        decode_struct(inst, doc, val_idx, List[String]())
                elif reflect[V].field_count() > 0:
                    decode_struct(inst, doc, val_idx, List[String]())
                self._val = Variant[*Self.Variants](inst^)
                return
        raise Error("unknown value enum variant `" + vname + "`")

    def _clic_encode(self) -> String:
        comptime for i in range(len(Self.Variants)):
            comptime V = Self.Variants[i]
            if self._val.isa[V]():
                var vname = _variant_cli_name[V]()
                comptime if reflect[V].field_count() == 0:
                    return json_quote(vname)
                elif reflect[V].field_count() == 1:
                    if _variant_is_newtype[V]():
                        comptime F0 = reflect[V].field_types()[0]
                        comptime if conforms_to(F0, ClicField):
                            var payload = reflect[V].field_ref[0](
                                self._val[V]
                            )._clic_encode_value()
                            return (
                                '{"variant":'
                                + json_quote(vname)
                                + ',"value":'
                                + payload
                                + "}"
                            )
                        else:
                            var payload = encode_value(
                                reflect[V].field_ref[0](self._val[V])
                            )
                            return (
                                '{"variant":'
                                + json_quote(vname)
                                + ',"value":'
                                + payload
                                + "}"
                            )
                    var entries = List[String]()
                    var subs = List[String]()
                    encode_struct_entries(self._val[V], entries, subs)
                    return (
                        '{"variant":'
                        + json_quote(vname)
                        + ',"value":{'
                        + _join(entries, ",")
                        + "}}"
                    )
                else:
                    var entries = List[String]()
                    var subs = List[String]()
                    encode_struct_entries(self._val[V], entries, subs)
                    return (
                        '{"variant":'
                        + json_quote(vname)
                        + ',"value":{'
                        + _join(entries, ",")
                        + "}}"
                    )
        return "null"


# ---------------------------------------------------------------------------
# Field-level wrappers: `Opt`, `Flatten`, variadic `Subcommand`
# ---------------------------------------------------------------------------


def _wrap_custom_parser_schema[
    T: AnyType
](leaf_json: String) -> String:
    """Preserves outer `Secret` / `Optional` / `Maybe` wrappers when `Opt`
    attaches a custom leaf `parse` function."""
    comptime tname = String(reflect[T].name())
    comptime if conforms_to(T, ClicType):
        comptime if tname.startswith("clic.types.Secret[") or tname.startswith(
            "types.Secret["
        ):
            return '{"kind":"secret","inner":' + leaf_json + "}"
        elif tname.startswith("clic.types.Maybe[") or tname.startswith(
            "types.Maybe["
        ):
            return '{"kind":"optional","inner":' + leaf_json + "}"
    elif conforms_to(T, Iterable):
        comptime Elem = T.IteratorType[ImmutAnyOrigin].Element
        comptime if (
            conforms_to(Elem, Copyable)
            and conforms_to(Elem, Deinitable)
            and (conforms_to(Elem, Defaultable) or Elem == OsPath)
        ):
            comptime if T == Optional[Elem]:
                return '{"kind":"optional","inner":' + leaf_json + "}"
    return leaf_json


def _is_finite_f64(v: Float64) -> Bool:
    if v != v:
        return False
    var inf = Float64(1.0) / Float64(0.0)
    return v != inf and v != -inf


def _choices_type_schema[T: AnyType, choices: String]() -> String:
    """Preserves `Optional`, `Secret`, `Maybe`, `List`, `Seq`, and `Set`
    wrappers around `Opt[..., choices=...]` while validating a `String` leaf."""
    comptime if T == String:
        return (
            '{"kind":"enum","variants":'
            + _split_csv_variants_json(choices)
            + "}"
        )
    elif conforms_to(T, ClicType):
        comptime tname = String(reflect[T].name())
        comptime if tname.startswith("clic.types.Secret[") or tname.startswith(
            "types.Secret["
        ):
            comptime Inner = reflect[T].field_types()[0]
            return (
                '{"kind":"secret","inner":'
                + _choices_type_schema[Inner, choices]()
                + "}"
            )
        elif tname.startswith("clic.types.Maybe[") or tname.startswith(
            "types.Maybe["
        ):
            comptime Inner = reflect[T].field_types()[1]
            return (
                '{"kind":"optional","inner":'
                + _choices_type_schema[Inner, choices]()
                + "}"
            )
        elif tname.startswith("clic.types.Seq[") or tname.startswith(
            "types.Seq["
        ):
            comptime ListTy = reflect[T].field_types()[0]
            comptime if conforms_to(ListTy, Iterable):
                comptime Inner = ListTy.IteratorType[ImmutAnyOrigin].Element
                return (
                    '{"kind":"list","inner":'
                    + _choices_type_schema[Inner, choices]()
                    + "}"
                )
            else:
                comptime assert (
                    False
                ), "Opt `choices` requires a String leaf (or Optional/Secret/Maybe/List/Seq/Set of String)"
        else:
            comptime assert (
                False
            ), "Opt `choices` requires a String leaf (or Optional/Secret/Maybe/List/Seq/Set of String)"
    elif conforms_to(T, Iterable):
        comptime Elem = T.IteratorType[ImmutAnyOrigin].Element
        comptime if conforms_to(Elem, Copyable) and conforms_to(
            Elem, Deinitable
        ):
            comptime if T == Optional[Elem]:
                return (
                    '{"kind":"optional","inner":'
                    + _choices_type_schema[Elem, choices]()
                    + "}"
                )
            elif T == List[Elem]:
                return (
                    '{"kind":"list","inner":'
                    + _choices_type_schema[Elem, choices]()
                    + "}"
                )
            elif conforms_to(Elem, KeyElement):
                comptime if T == Set[Elem]:
                    return (
                        '{"kind":"list","inner":'
                        + _choices_type_schema[Elem, choices]()
                        + "}"
                    )
                else:
                    comptime assert (
                        False
                    ), "Opt `choices` requires a String leaf (or Optional/Secret/Maybe/List/Seq/Set of String)"
            else:
                comptime assert (
                    False
                ), "Opt `choices` requires a String leaf (or Optional/Secret/Maybe/List/Seq/Set of String)"
        else:
            comptime assert (
                False
            ), "Opt `choices` requires a String leaf (or Optional/Secret/Maybe/List/Seq/Set of String)"
    else:
        comptime assert (
            False
        ), "Opt `choices` requires a String leaf (or Optional/Secret/Maybe/List/Seq/Set of String)"


def _empty_set[
    E: KeyElement & Copyable & Deinitable, T: Copyable & Deinitable
]() -> T:
    var s = Set[E]()
    return Pointer(to=s).unsafe_bitcast[T]()[].copy()


def _default_of[T: Copyable & Deinitable]() -> T:
    comptime if T == OsPath:
        var p = OsPath("")
        return Pointer(to=p).unsafe_bitcast[T]()[].copy()
    elif conforms_to(T, Defaultable):
        return T()
    elif conforms_to(T, Iterable):
        comptime Elem = T.IteratorType[ImmutAnyOrigin].Element
        comptime if (
            conforms_to(Elem, KeyElement)
            and conforms_to(Elem, Copyable)
            and conforms_to(Elem, Deinitable)
        ):
            comptime if T == Set[Elem]:
                return _empty_set[Elem, T]()
            else:
                comptime assert (
                    False
                ), "type must conform to Defaultable (or be std.pathlib.Path or Set)"
        else:
            comptime assert (
                False
            ), "type must conform to Defaultable (or be std.pathlib.Path or Set)"
    else:
        comptime assert (
            False
        ), "type must conform to Defaultable (or be std.pathlib.Path or Set)"


def _run_newtype_typed_validator[
    T: Copyable & Deinitable,
    fn_val: def(T) raises thin -> None,
](doc: JsonDoc, idx: Int) raises:
    var v = _default_of[T]()
    decode_value(v, doc, doc.get(idx, "value"))
    fn_val(v)


def _run_newtype_parsed_validator[
    T: Copyable & Deinitable,
    fn_parse: def(String) raises thin -> T,
    fn_val: def(T) raises thin -> None,
    default_val: Optional[T],
](doc: JsonDoc, idx: Int) raises:
    var val_idx = doc.get(idx, "value")
    var v = _default_of[T]()
    if doc.is_string(val_idx):
        v = fn_parse(doc.as_string(val_idx))
    elif doc.is_object(val_idx) and doc.has_key(val_idx, "__clic_default__"):
        comptime if default_val:
            var d = materialize[default_val]()
            v = d.take()
    else:
        decode_value(v, doc, val_idx)
    fn_val(v)


struct Opt[
    T: Copyable & Deinitable,
    short: String = "",
    short_aliases: String = "",
    long: String = "",
    aliases: String = "",
    hidden_aliases: String = "",
    negate_short: String = "",
    negate_long: String = "",
    local: Bool = False,
    num_args: Int = 1,
    doc: String = "",
    help_heading: String = "",
    value_name: String = "",
    value_hint: String = "",
    positional: Bool = False,
    trailing: Bool = False,
    last: Bool = False,
    count: Bool = False,
    default_missing_value: Optional[String] = None,
    delimiter: String = "",
    cli: Bool = False,
    config: Bool = False,
    env: String = "",
    env_opt_in: Bool = False,
    no_env: Bool = False,
    cli_only: Bool = False,
    config_only: Bool = False,
    env_only: Bool = False,
    no_cli: Bool = False,
    no_config: Bool = False,
    prompt: Bool = False,
    prompt_label: String = "",
    prompt_confirm: Bool = False,
    no_prompt: Bool = False,
    allow_cli: Bool = False,
    secret_file: Bool = False,
    hidden: Bool = False,
    deprecated: String = "",
    is_deprecated: Bool = False,
    no_negate: Bool = False,
    non_empty: Bool = False,
    min_len: Optional[Int] = None,
    max_len: Optional[Int] = None,
    unique: Bool = False,
    min: Optional[Int] = None,
    max: Optional[Int] = None,
    gt: Optional[Int] = None,
    lt: Optional[Int] = None,
    min_i128: Optional[Int128] = None,
    max_i128: Optional[Int128] = None,
    gt_i128: Optional[Int128] = None,
    lt_i128: Optional[Int128] = None,
    min_u128: Optional[UInt128] = None,
    max_u128: Optional[UInt128] = None,
    gt_u128: Optional[UInt128] = None,
    lt_u128: Optional[UInt128] = None,
    min_float: Optional[Float64] = None,
    max_float: Optional[Float64] = None,
    gt_float: Optional[Float64] = None,
    lt_float: Optional[Float64] = None,
    choices: String = "",
    conflicts_with: String = "",
    requires: String = "",
    default: Optional[T] = None,
    default_empty: Bool = False,
    validate: def(T) raises thin -> None = _noop_validate[T],
    parse: def(String) raises thin -> T = _noop_parse[T],
    type_name: String = "",
](
    Boolable,
    ClicField,
    Comparable,
    Copyable,
    Defaultable,
    Deinitable,
    Equatable,
    Writable,
):
    """Field wrapper attaching compile-time `clic` metadata (short, default,
    bounds, choices, env, source rules, prompts, validators, custom parsers,
    relations, docs) to any Mojo field type `T`."""

    var value: Self.T

    def __init__(out self):
        comptime if Self.default:
            var d = materialize[Self.default]()
            self.value = d.take()
        else:
            self.value = _default_of[Self.T]()

    @implicit
    def __init__(out self, var value: Self.T):
        self.value = value^

    def __eq__(self, other: Self) -> Bool:
        comptime if conforms_to(Self.T, Equatable):
            return self.value == other.value
        else:
            comptime assert False, "Opt.__eq__ requires T to conform to Equatable"

    def __lt__(self, other: Self) -> Bool:
        comptime if conforms_to(Self.T, Comparable):
            return self.value < other.value
        else:
            comptime assert False, "Opt.__lt__ requires T to conform to Comparable"

    def write_to[W: Writer](self, mut writer: W):
        comptime if conforms_to(Self.T, Writable):
            self.value.write_to(writer)
        else:
            comptime assert False, "Opt.write_to requires T to conform to Writable"

    def __bool__(self) -> Bool:
        comptime if conforms_to(Self.T, Boolable):
            return Bool(self.value)
        else:
            comptime assert False, "Opt.__bool__ requires T to conform to Boolable"

    @staticmethod
    def _has_custom_parser() -> Bool:
        var p_cur: def(String) raises thin -> Self.T = Self.parse
        var p_noop: def(String) raises thin -> Self.T = _noop_parse[Self.T]
        return (
            Pointer(to=p_cur).unsafe_bitcast[Int]()[]
            != Pointer(to=p_noop).unsafe_bitcast[Int]()[]
        )

    @staticmethod
    def _has_custom_validator() -> Bool:
        var f_cur: def(Self.T) raises thin -> None = Self.validate
        var f_noop: def(Self.T) raises thin -> None = _noop_validate[Self.T]
        return (
            Pointer(to=f_cur).unsafe_bitcast[Int]()[]
            != Pointer(to=f_noop).unsafe_bitcast[Int]()[]
        )

    @staticmethod
    def _check_comptime_rules():
        comptime only_count = Int(Self.cli_only) + Int(Self.config_only) + Int(
            Self.env_only
        )
        comptime assert (
            only_count <= 1
        ), "Opt has conflicting source rules (at most one of cli_only, config_only, env_only)"
        comptime assert not (
            Self.cli_only and Self.no_cli
        ), "Opt cannot combine cli_only and no_cli"
        comptime assert not (
            Self.config_only and Self.no_config
        ), "Opt cannot combine config_only and no_config"
        comptime assert not (
            Self.env_only and Self.no_env
        ), "Opt cannot combine env_only and no_env"
        comptime assert not (
            Self.no_env and Self.env.byte_length() > 0
        ), "Opt cannot combine no_env and env"
        comptime assert not (
            Self.env_opt_in
            and (Self.no_env or Self.cli_only or Self.config_only)
        ), "Opt cannot combine env_opt_in with no_env, cli_only, or config_only"
        comptime assert not (
            Self.cli and (Self.no_cli or Self.config_only or Self.env_only)
        ), "Opt cannot combine cli with no_cli, config_only, or env_only"
        comptime assert not (
            Self.config and (Self.no_config or Self.cli_only or Self.env_only)
        ), "Opt cannot combine config with no_config, cli_only, or env_only"
        comptime if Self.min_float:
            comptime assert _is_finite_f64(
                Self.min_float.value()
            ), "Opt min_float bound must be finite"
        comptime if Self.max_float:
            comptime assert _is_finite_f64(
                Self.max_float.value()
            ), "Opt max_float bound must be finite"
        comptime if Self.gt_float:
            comptime assert _is_finite_f64(
                Self.gt_float.value()
            ), "Opt gt_float bound must be finite"
        comptime if Self.lt_float:
            comptime assert _is_finite_f64(
                Self.lt_float.value()
            ), "Opt lt_float bound must be finite"

    @staticmethod
    def _build_constraints_list() -> List[String]:
        var constraints = List[String]()
        comptime if Self.min:
            constraints.append(
                '{"kind":"min_int","value":' + String(Self.min.value()) + "}"
            )
        comptime if Self.max:
            constraints.append(
                '{"kind":"max_int","value":' + String(Self.max.value()) + "}"
            )
        comptime if Self.gt:
            constraints.append(
                '{"kind":"gt_int","value":' + String(Self.gt.value()) + "}"
            )
        comptime if Self.lt:
            constraints.append(
                '{"kind":"lt_int","value":' + String(Self.lt.value()) + "}"
            )
        comptime if Self.min_i128:
            constraints.append(
                '{"kind":"min_int","value":'
                + String(Self.min_i128.value())
                + "}"
            )
        comptime if Self.max_i128:
            constraints.append(
                '{"kind":"max_int","value":'
                + String(Self.max_i128.value())
                + "}"
            )
        comptime if Self.gt_i128:
            constraints.append(
                '{"kind":"gt_int","value":' + String(Self.gt_i128.value()) + "}"
            )
        comptime if Self.lt_i128:
            constraints.append(
                '{"kind":"lt_int","value":' + String(Self.lt_i128.value()) + "}"
            )
        comptime if Self.min_u128:
            constraints.append(
                '{"kind":"min_uint","value":'
                + String(Self.min_u128.value())
                + "}"
            )
        comptime if Self.max_u128:
            constraints.append(
                '{"kind":"max_uint","value":'
                + String(Self.max_u128.value())
                + "}"
            )
        comptime if Self.gt_u128:
            constraints.append(
                '{"kind":"gt_uint","value":'
                + String(Self.gt_u128.value())
                + "}"
            )
        comptime if Self.lt_u128:
            constraints.append(
                '{"kind":"lt_uint","value":'
                + String(Self.lt_u128.value())
                + "}"
            )
        comptime if Self.min_float:
            constraints.append(
                '{"kind":"min_float","value":'
                + json_encode_float64(Self.min_float.value())
                + "}"
            )
        comptime if Self.max_float:
            constraints.append(
                '{"kind":"max_float","value":'
                + json_encode_float64(Self.max_float.value())
                + "}"
            )
        comptime if Self.gt_float:
            constraints.append(
                '{"kind":"gt_float","value":'
                + json_encode_float64(Self.gt_float.value())
                + "}"
            )
        comptime if Self.lt_float:
            constraints.append(
                '{"kind":"lt_float","value":'
                + json_encode_float64(Self.lt_float.value())
                + "}"
            )
        comptime if Self.non_empty:
            constraints.append('{"kind":"non_empty"}')
        comptime if Self.min_len:
            constraints.append(
                '{"kind":"min_len","value":'
                + String(Self.min_len.value())
                + "}"
            )
        comptime if Self.max_len:
            constraints.append(
                '{"kind":"max_len","value":'
                + String(Self.max_len.value())
                + "}"
            )
        comptime if Self.unique:
            constraints.append('{"kind":"unique"}')
        return constraints^

    @staticmethod
    def _build_type_json(mut validators: _ValidatorRegistry) -> String:
        if Self._has_custom_parser():
            var pid = validators.register_parser(
                _run_typed_parser[Self.T, Self.parse]
            )
            var label = String(Self.type_name)
            if label.byte_length() == 0:
                label = to_kebab_case(String(reflect[Self.T].name()))
            if label.byte_length() == 0 or label == "value":
                label = "custom"
            var leaf = (
                '{"kind":"custom","name":'
                + json_quote(label)
                + ',"parser":'
                + json_quote(pid)
                + "}"
            )
            return _wrap_custom_parser_schema[Self.T](leaf)
        comptime if Self.choices.byte_length() > 0:
            return _choices_type_schema[Self.T, Self.choices]()
        return type_schema_of[Self.T](validators)

    @staticmethod
    def _clic_is_subcommand() -> Bool:
        return False

    @staticmethod
    def _clic_field_json(
        name: String,
        mut validators: _ValidatorRegistry,
        default_no_cli: Bool = False,
        default_no_config: Bool = False,
        default_no_env: Bool = False,
        allow_packs: Bool = True,
    ) -> String:
        Self._check_comptime_rules()
        var parts = List[String]()
        parts.append('"name":' + json_quote(name))
        var has_parser = Self._has_custom_parser()

        # Option packs (`Verbosity`, `Color`, `Format`) wrapped in `Opt` emit
        # `"pack"` metadata (supporting custom defaults and source controls)
        # when auto-flattening is active in this scope.
        comptime is_pack = (
            Self.T == Verbosity or Self.T == Color or Self.T == Format
        )
        if is_pack and allow_packs and not has_parser and Self.choices.byte_length() == 0:
            comptime if Self.T == Verbosity:
                parts.append('"pack":"verbosity"')
            elif Self.T == Color:
                parts.append('"pack":"color"')
            elif Self.T == Format:
                parts.append('"pack":"format"')
            comptime if Self.default:
                var d = materialize[Self.default]()
                var val = d.take()
                parts.append('"default_value":' + encode_value(val))
            comptime if Self.cli:
                parts.append('"opt_in_cli":true')
            else:
                if default_no_cli:
                    parts.append('"default_no_cli":true')
            comptime if Self.config:
                parts.append('"opt_in_config":true')
            else:
                if default_no_config:
                    parts.append('"default_no_config":true')
            comptime if Self.env_opt_in:
                parts.append('"opt_in_env":true')
            else:
                if default_no_env:
                    parts.append('"default_no_env":true')
            comptime if Self.cli_only:
                parts.append('"source":"cli_only"')
            elif Self.config_only:
                parts.append('"source":"config_only"')
            elif Self.env_only:
                parts.append('"source":"env_only"')
            elif Self.no_cli or Self.no_config or Self.no_env or Self.no_prompt:
                parts.append(
                    '"source":{"cli":'
                    + ("false" if Self.no_cli else "true")
                    + ',"config":'
                    + ("false" if Self.no_config else "true")
                    + ',"env":'
                    + ("false" if Self.no_env else "true")
                    + ',"prompt":'
                    + ("false" if Self.no_prompt else "true")
                    + "}"
                )
            comptime if Self.deprecated.byte_length() > 0:
                parts.append('"deprecated":' + json_quote(Self.deprecated))
            elif Self.is_deprecated:
                parts.append('"deprecated":true')
            return "{" + _join(parts, ",") + "}"

        parts.append('"type":' + Self._build_type_json(validators))
        comptime if Self.short.byte_length() > 0:
            parts.append('"short":' + json_quote(Self.short))
        comptime if Self.short_aliases.byte_length() > 0:
            comptime if Self.short_aliases.byte_length() == 1:
                parts.append(
                    '"short_aliases":[' + json_quote(Self.short_aliases) + "]"
                )
            else:
                parts.append(
                    '"short_aliases":' + _split_csv_json(Self.short_aliases)
                )
        comptime if Self.long.byte_length() > 0:
            parts.append('"long":' + json_quote(Self.long))
        comptime if Self.aliases.byte_length() > 0:
            parts.append('"aliases":' + _split_csv_json(Self.aliases))
        comptime if Self.hidden_aliases.byte_length() > 0:
            parts.append(
                '"hidden_aliases":' + _split_csv_json(Self.hidden_aliases)
            )
        comptime if Self.negate_short.byte_length() > 0:
            parts.append('"negate_short":' + json_quote(Self.negate_short))
        comptime if Self.negate_long.byte_length() > 0:
            parts.append('"negate_long":' + json_quote(Self.negate_long))
        comptime if Self.local:
            parts.append('"local":true')
        comptime if Self.num_args != 1:
            parts.append('"num_args":' + String(Self.num_args))
        comptime if Self.doc.byte_length() > 0:
            parts.append('"doc":' + json_quote(Self.doc))
        comptime if Self.help_heading.byte_length() > 0:
            parts.append('"help_heading":' + json_quote(Self.help_heading))
        comptime if Self.value_name.byte_length() > 0:
            parts.append('"value_name":' + json_quote(Self.value_name))
        comptime if Self.value_hint.byte_length() > 0:
            parts.append('"value_hint":' + json_quote(Self.value_hint))
        comptime if Self.positional:
            parts.append('"positional":true')
        comptime if Self.trailing:
            parts.append('"trailing":true')
        comptime if Self.last:
            parts.append('"last":true')
        comptime if Self.count:
            parts.append('"countable":true')
        comptime if Self.default_missing_value:
            parts.append(
                '"default_missing_value":'
                + json_quote(materialize[Self.default_missing_value]().value())
            )
        comptime if Self.delimiter.byte_length() > 0:
            parts.append('"delimiter":' + json_quote(Self.delimiter))
        comptime if Self.no_env:
            parts.append('"env":{"mode":"disabled"}')
        elif Self.env.byte_length() > 0:
            if "," in String(Self.env):
                parts.append(
                    '"env":{"mode":"custom","value":'
                    + _split_csv_json(Self.env)
                    + "}"
                )
            else:
                parts.append(
                    '"env":{"mode":"custom","value":' + json_quote(Self.env) + "}"
                )
        comptime if Self.cli:
            parts.append('"opt_in_cli":true')
        else:
            if default_no_cli:
                parts.append('"default_no_cli":true')
        comptime if Self.config:
            parts.append('"opt_in_config":true')
        else:
            if default_no_config:
                parts.append('"default_no_config":true')
        comptime if Self.env_opt_in:
            parts.append('"opt_in_env":true')
        else:
            if default_no_env:
                parts.append('"default_no_env":true')
        comptime if Self.cli_only:
            parts.append('"source":"cli_only"')
        elif Self.config_only:
            parts.append('"source":"config_only"')
        elif Self.env_only:
            parts.append('"source":"env_only"')
        elif Self.no_cli or Self.no_config or Self.no_env or Self.no_prompt:
            parts.append(
                '"source":{"cli":'
                + ("false" if Self.no_cli else "true")
                + ',"config":'
                + ("false" if Self.no_config else "true")
                + ',"env":'
                + ("false" if Self.no_env else "true")
                + ',"prompt":'
                + ("false" if Self.no_prompt else "true")
                + "}"
            )

        comptime if Self.no_prompt:
            parts.append('"prompt":{"mode":"never"}')
        elif Self.prompt_label.byte_length() > 0:
            parts.append(
                '"prompt":{"mode":"always","label":'
                + json_quote(Self.prompt_label)
                + "}"
            )
        elif Self.prompt:
            parts.append('"prompt":{"mode":"always","label":null}')
        comptime if Self.prompt_confirm:
            parts.append('"prompt_confirm":true')
        comptime if Self.allow_cli:
            parts.append('"allow_cli":true')
        comptime if Self.secret_file:
            parts.append('"secret_file":true')
        comptime if Self.hidden:
            parts.append('"hidden":true')
        comptime if Self.deprecated.byte_length() > 0:
            parts.append('"deprecated":' + json_quote(Self.deprecated))
        elif Self.is_deprecated:
            parts.append('"deprecated":true')
        comptime if Self.no_negate:
            parts.append('"no_negate":true')

        var constraints = Self._build_constraints_list()
        if len(constraints) > 0:
            parts.append('"constraints":[' + _join(constraints, ",") + "]")

        comptime if Self.conflicts_with.byte_length() > 0:
            parts.append(
                '"conflicts_with":' + _split_csv_json(Self.conflicts_with)
            )
        comptime if Self.requires.byte_length() > 0:
            parts.append('"requires":' + _split_csv_json(Self.requires))

        if Self._has_custom_validator():
            var vid: String
            if has_parser:
                vid = validators.register(
                    _run_parsed_validator[
                        Self.T, Self.parse, Self.validate, Self.default
                    ]
                )
            else:
                vid = validators.register(
                    _run_typed_validator[Self.T, Self.validate]
                )
            parts.append('"validator":' + json_quote(vid))

        comptime if Self.default:
            var d = materialize[Self.default]()
            var val = d.take()
            parts.append('"has_default":true')
            if has_parser:
                parts.append('"default_value":{"__clic_default__":true}')
            else:
                parts.append('"default_value":' + encode_value(val))
        elif Self.default_empty:
            var dummy = _default_of[Self.T]()
            parts.append('"has_default":true')
            if has_parser:
                parts.append('"default_value":{"__clic_default__":true}')
            else:
                parts.append('"default_value":' + encode_value(dummy))

        return "{" + _join(parts, ",") + "}"

    @staticmethod
    def _clic_newtype_payload_json(mut validators: _ValidatorRegistry) -> String:
        Self._check_comptime_rules()
        return Self._build_type_json(validators)

    @staticmethod
    def _clic_newtype_constraints_json() -> String:
        var constraints = Self._build_constraints_list()
        if len(constraints) == 0:
            return ""
        return "[" + _join(constraints, ",") + "]"

    @staticmethod
    def _clic_newtype_validator_id(mut validators: _ValidatorRegistry) -> String:
        if not Self._has_custom_validator():
            return ""
        if Self._has_custom_parser():
            return validators.register(
                _run_newtype_parsed_validator[
                    Self.T, Self.parse, Self.validate, Self.default
                ]
            )
        return validators.register(
            _run_newtype_typed_validator[Self.T, Self.validate]
        )

    def _clic_decode_value(mut self, jdoc: JsonDoc, val_idx: Int) raises:
        if Self._has_custom_parser():
            if jdoc.is_string(val_idx):
                self.value = Self.parse(jdoc.as_string(val_idx))
            elif jdoc.is_object(val_idx) and jdoc.has_key(
                val_idx, "__clic_default__"
            ):
                comptime if Self.default:
                    var d = materialize[Self.default]()
                    self.value = d.take()
                else:
                    self.value = _default_of[Self.T]()
            else:
                decode_value(self.value, jdoc, val_idx)
        else:
            decode_value(self.value, jdoc, val_idx)

    def _clic_encode_value(self) -> String:
        return encode_value(self.value)

    @staticmethod
    def _clic_subcommands_json(mut validators: _ValidatorRegistry) -> String:
        return "[]"

    @staticmethod
    def _clic_subcommand_required() -> Bool:
        return False

    @staticmethod
    def _clic_infer_subcommands(
        jdoc: JsonDoc, scope_idx: Int, mut out: List[String]
    ):
        pass

    @staticmethod
    def _clic_collect_scope_validators(
        mut ids: List[String], mut validators: _ValidatorRegistry
    ):
        pass

    @staticmethod
    def _clic_collect_field_names(name: String, mut out: List[String]):
        out.append(name)

    def _clic_decode_from_scope(
        mut self,
        jdoc: JsonDoc,
        scope_idx: Int,
        active_subs: List[String],
        name: String,
    ) raises:
        self._clic_decode_value(jdoc, jdoc.get(scope_idx, name))

    def _clic_encode_into_scope(
        self,
        name: String,
        mut entries: List[String],
        mut active_subs: List[String],
    ):
        entries.append(json_quote(name) + ":" + self._clic_encode_value())


struct Flatten[
    S: Copyable & Deinitable & Defaultable,
    no_cli: Bool = False,
    no_config: Bool = False,
    no_env: Bool = False,
](ClicField, Copyable, Defaultable, Deinitable):
    """Flattens another Mojo struct's fields directly into the enclosing command
    scope, propagating `no_cli` / `no_config` / `no_env` defaults to its fields."""

    var value: Self.S

    def __init__(out self):
        self.value = Self.S()

    @implicit
    def __init__(out self, var value: Self.S):
        self.value = value^

    @staticmethod
    def _clic_is_subcommand() -> Bool:
        return False

    @staticmethod
    def _clic_field_json(
        name: String,
        mut validators: _ValidatorRegistry,
        default_no_cli: Bool = False,
        default_no_config: Bool = False,
        default_no_env: Bool = False,
        allow_packs: Bool = True,
    ) -> String:
        var eff_no_cli = default_no_cli or Self.no_cli
        var eff_no_config = default_no_config or Self.no_config
        var eff_no_env = default_no_env or Self.no_env
        comptime if conforms_to(Self.S, ClicSubcommand):
            var info = Self.S.clic_subcommand()
            eff_no_cli = eff_no_cli or info.no_cli
            eff_no_config = eff_no_config or info.no_config
            eff_no_env = eff_no_env or info.no_env
        var items = List[String]()
        collect_scope_fields_json[Self.S, allow_subcommand=False](
            items,
            validators,
            default_no_cli=eff_no_cli,
            default_no_config=eff_no_config,
            default_no_env=eff_no_env,
            allow_packs=allow_packs,
        )
        return _join(items, ",")

    @staticmethod
    def _clic_newtype_payload_json(mut validators: _ValidatorRegistry) -> String:
        comptime assert False, "Flatten cannot be used as a ValueEnum newtype payload"

    @staticmethod
    def _clic_newtype_constraints_json() -> String:
        return ""

    @staticmethod
    def _clic_newtype_validator_id(mut validators: _ValidatorRegistry) -> String:
        return ""

    def _clic_decode_value(mut self, jdoc: JsonDoc, val_idx: Int) raises:
        decode_struct(self.value, jdoc, val_idx, List[String]())

    def _clic_encode_value(self) -> String:
        var entries = List[String]()
        var subs = List[String]()
        encode_struct_entries(self.value, entries, subs)
        return "{" + _join(entries, ",") + "}"

    @staticmethod
    def _clic_subcommands_json(mut validators: _ValidatorRegistry) -> String:
        return "[]"

    @staticmethod
    def _clic_subcommand_required() -> Bool:
        return False

    @staticmethod
    def _clic_infer_subcommands(
        jdoc: JsonDoc, scope_idx: Int, mut out: List[String]
    ):
        pass

    @staticmethod
    def _clic_collect_scope_validators(
        mut ids: List[String], mut validators: _ValidatorRegistry
    ):
        collect_scope_validators[Self.S](ids, validators, scoped=True)

    @staticmethod
    def _clic_collect_field_names(name: String, mut out: List[String]):
        collect_scope_field_names[Self.S](out)

    def _clic_decode_from_scope(
        mut self,
        jdoc: JsonDoc,
        scope_idx: Int,
        active_subs: List[String],
        name: String,
    ) raises:
        decode_struct(self.value, jdoc, scope_idx, List[String]())

    def _clic_encode_into_scope(
        self,
        name: String,
        mut entries: List[String],
        mut active_subs: List[String],
    ):
        encode_struct_entries(self.value, entries, active_subs)


struct Subcommand[
    *Variants: Copyable & Deinitable & Defaultable,
    required: Bool = True,
](ClicField, Copyable, Defaultable, Deinitable):
    """Unbounded variadic typed subcommand field backed by `std.utils.Variant`.
    """

    var _has_active: Bool
    var _val: Variant[*Self.Variants]

    def __init__(out self):
        self._has_active = False
        self._val = Variant[*Self.Variants](Self.Variants[0]())

    @staticmethod
    def of[T: Copyable & Deinitable & Defaultable](var val: T) -> Self:
        var s = Self()
        s.set(val^)
        return s^

    def has_active(self) -> Bool:
        return self._has_active

    def active_name(self) -> String:
        if not self._has_active:
            return ""
        comptime for i in range(len(Self.Variants)):
            comptime V = Self.Variants[i]
            if self._val.isa[V]():
                return _subcommand_cli_name[V]()
        return ""

    def is_a[T: Copyable & Deinitable & Defaultable](self) -> Bool:
        return self._has_active and self._val.isa[T]()

    def get[T: Copyable & Deinitable & Defaultable](self) raises -> T:
        if not self.is_a[T]():
            raise Error("active subcommand is not " + String(reflect[T].name()))
        return self._val[T].copy()

    def get_ref[
        T: Copyable & Deinitable & Defaultable
    ](ref self) raises -> ref[self._val[T]] T:
        if not self.is_a[T]():
            raise Error("active subcommand is not " + String(reflect[T].name()))
        return self._val[T]

    def set[T: Copyable & Deinitable & Defaultable](mut self, var val: T):
        self._has_active = True
        self._val = Variant[*Self.Variants](val^)

    @staticmethod
    def _clic_is_subcommand() -> Bool:
        return True

    @staticmethod
    def _clic_field_json(
        name: String,
        mut validators: _ValidatorRegistry,
        default_no_cli: Bool = False,
        default_no_config: Bool = False,
        default_no_env: Bool = False,
        allow_packs: Bool = True,
    ) -> String:
        return ""

    @staticmethod
    def _clic_newtype_payload_json(mut validators: _ValidatorRegistry) -> String:
        comptime assert False, "Subcommand cannot be used as a ValueEnum newtype payload"

    @staticmethod
    def _clic_newtype_constraints_json() -> String:
        return ""

    @staticmethod
    def _clic_newtype_validator_id(mut validators: _ValidatorRegistry) -> String:
        return ""

    def _clic_decode_value(mut self, jdoc: JsonDoc, val_idx: Int) raises:
        raise Error("Subcommand cannot be decoded as a scalar value")

    def _clic_encode_value(self) -> String:
        return "null"

    @staticmethod
    def _clic_subcommands_json(mut validators: _ValidatorRegistry) -> String:
        var subs = List[String]()
        comptime for i in range(len(Self.Variants)):
            subs.append(_subcommand_entry_json[Self.Variants[i]](validators))
        return "[" + _join(subs, ",") + "]"

    @staticmethod
    def _clic_subcommand_required() -> Bool:
        return Self.required

    @staticmethod
    def _clic_infer_subcommands(
        jdoc: JsonDoc, scope_idx: Int, mut out: List[String]
    ):
        comptime for i in range(len(Self.Variants)):
            comptime V = Self.Variants[i]
            var key = to_config_key(_subcommand_cli_name[V]())
            if jdoc.has_key(scope_idx, key):
                out.append(key)
                try:
                    var sub_idx = jdoc.get(scope_idx, key)
                    infer_scope_subcommands[V](jdoc, sub_idx, out)
                except:
                    pass
                return

    @staticmethod
    def _clic_collect_scope_validators(
        mut ids: List[String], mut validators: _ValidatorRegistry
    ):
        pass

    @staticmethod
    def _clic_collect_field_names(name: String, mut out: List[String]):
        pass

    def _clic_decode_from_scope(
        mut self,
        jdoc: JsonDoc,
        scope_idx: Int,
        active_subs: List[String],
        name: String,
    ) raises:
        if len(active_subs) == 0:
            self._has_active = False
            return
        var head = active_subs[0]
        var tail = List[String]()
        for i in range(1, len(active_subs)):
            tail.append(active_subs[i])

        comptime for i in range(len(Self.Variants)):
            comptime V = Self.Variants[i]
            var key = to_config_key(_subcommand_cli_name[V]())
            if head == key:
                var inst = V()
                if jdoc.has_key(scope_idx, key):
                    decode_struct(inst, jdoc, jdoc.get(scope_idx, key), tail)
                self._has_active = True
                self._val = Variant[*Self.Variants](inst^)
                return
        raise Error("unknown subcommand `" + head + "`")

    def _clic_encode_into_scope(
        self,
        name: String,
        mut entries: List[String],
        mut active_subs: List[String],
    ):
        if not self._has_active:
            return
        comptime for i in range(len(Self.Variants)):
            comptime V = Self.Variants[i]
            if self._val.isa[V]():
                var key = to_config_key(_subcommand_cli_name[V]())
                active_subs.append(key)
                var sub_entries = List[String]()
                encode_struct_entries(self._val[V], sub_entries, active_subs)
                entries.append(
                    json_quote(key) + ":{" + _join(sub_entries, ",") + "}"
                )
                return


def _subcommand_cli_name[S: AnyType]() -> String:
    comptime if conforms_to(S, ClicSubcommand):
        var info = S.clic_subcommand()
        if info.name.byte_length() > 0:
            return info.name
    return to_kebab_case(String(reflect[S].name()))


def _subcommand_about[S: AnyType]() -> String:
    comptime if conforms_to(S, ClicSubcommand):
        return S.clic_subcommand().about
    return ""


def _subcommand_entry_json[
    S: Copyable & Deinitable & Defaultable
](mut validators: _ValidatorRegistry) -> String:
    var cli_name = _subcommand_cli_name[S]()
    var about = _subcommand_about[S]()
    var config_key = to_config_key(cli_name)
    var fields = List[String]()
    collect_scope_fields_json[S](fields, validators)
    var subs_json = collect_scope_subcommands_json[S](validators)
    var sub_req = collect_scope_subcommand_required[S]()
    var parts = List[String]()
    parts.append('"name":' + json_quote(cli_name))
    parts.append('"config_key":' + json_quote(config_key))
    if about.byte_length() > 0:
        parts.append('"about":' + json_quote(about))
    comptime if conforms_to(S, ClicSubcommand):
        var info = S.clic_subcommand()
        if len(info.aliases) > 0:
            parts.append('"aliases":' + _strings_json(info.aliases))
        if len(info.hidden_aliases) > 0:
            parts.append('"hidden_aliases":' + _strings_json(info.hidden_aliases))
        if info.default:
            parts.append('"default":true')
        if info.external:
            parts.append('"external":true')
        if info.hidden:
            parts.append('"hidden":true')
        if info.before_help.byte_length() > 0:
            parts.append('"before_help":' + json_quote(info.before_help))
        if info.after_help.byte_length() > 0:
            parts.append('"after_help":' + json_quote(info.after_help))
        if info.deprecated.byte_length() > 0:
            parts.append('"deprecated":' + json_quote(info.deprecated))
        elif info.is_deprecated:
            parts.append('"deprecated":true')
        if info.no_cli:
            parts.append('"no_cli":true')
        if info.no_config:
            parts.append('"no_config":true')
        if info.no_env:
            parts.append('"no_env":true')
        if len(info.remaps) > 0:
            parts.append('"remaps":' + _remaps_to_json(info.remaps))
    var v_ids = List[String]()
    collect_scope_validators[S](v_ids, validators)
    if len(v_ids) > 0:
        parts.append('"validators":[' + _join(v_ids, ",") + "]")
    parts.append('"fields":[' + _join(fields, ",") + "]")
    parts.append('"subcommands":' + subs_json)
    parts.append('"subcommand_required":' + ("true" if sub_req else "false"))
    return "{" + _join(parts, ",") + "}"


# ---------------------------------------------------------------------------
# Compile-time reflection schema builder, hydrator, and serializer
# ---------------------------------------------------------------------------


def _assert_not_opaque_stdlib_container[T: AnyType]():
    comptime tname = String(reflect[T].name())
    comptime assert not tname.startswith(
        "std.collections.dict.Dict["
    ), "clic: Dict[String, CustomStruct] is not supported directly; use clic.Map[V] instead"
    comptime assert not tname.startswith(
        "std.builtin.tuple.Tuple["
    ), "clic: native Tuple[...] is not supported directly; use clic.Tup[*Ts] instead"
    comptime assert not tname.startswith(
        "std.collections.optional.Optional["
    ), "clic: Optional element type must be Copyable, Deinitable, and Defaultable"
    comptime assert not tname.startswith(
        "List["
    ), "clic: List element type must be Copyable, Deinitable, and Defaultable"
    comptime assert not tname.startswith(
        "std.collections.set.Set["
    ), "clic: Set element type must conform to KeyElement and Defaultable"


def _dict_schema[V: AnyType](mut validators: _ValidatorRegistry) -> String:
    return '{"kind":"map","inner":' + type_schema_of[V](validators) + "}"


def _decode_opt[
    E: Copyable & Deinitable
](mut dst: Optional[E], doc: JsonDoc, idx: Int) raises:
    if doc.is_null(idx):
        dst = None
    else:
        var v = _default_of[E]()
        decode_value(v, doc, idx)
        dst = Optional[E](v^)


def _decode_list[
    E: Copyable & Deinitable
](mut dst: List[E], doc: JsonDoc, idx: Int) raises:
    var out = List[E]()
    var n = doc.arr_len(idx)
    for i in range(n):
        var item = _default_of[E]()
        decode_value(item, doc, doc.arr_at(idx, i))
        out.append(item^)
    dst = out^


def _decode_set[
    E: KeyElement & Copyable & Deinitable
](mut dst: Set[E], doc: JsonDoc, idx: Int) raises:
    var out = Set[E]()
    var n = doc.arr_len(idx)
    for i in range(n):
        var item = _default_of[E]()
        decode_value(item, doc, doc.arr_at(idx, i))
        out.add(item^)
    dst = out^


def _dict_decode[
    V: Copyable & Deinitable
](mut dst: Dict[String, V], doc: JsonDoc, idx: Int) raises:
    var out = Dict[String, V]()
    var n = doc.obj_len(idx)
    for i in range(n):
        var v = _default_of[V]()
        decode_value(v, doc, doc.obj_val(idx, i))
        out[doc.obj_key(idx, i)] = v^
    dst = out^


def _dict_encode[V: Copyable & Deinitable](ref d: Dict[String, V]) -> String:
    var parts = List[String]()
    for e in d.items():
        parts.append(json_quote(e.key) + ":" + encode_value(e.value))
    return "{" + _join(parts, ",") + "}"


def type_schema_of[T: AnyType](mut validators: _ValidatorRegistry) -> String:
    """Builds the `clic-ffi` JSON `TypeSchema` for Mojo type `T` at compile time.
    """
    comptime if T == Bool:
        return '{"kind":"bool"}'
    elif T == Int8:
        return '{"kind":"int","bits":"i8"}'
    elif T == Int16:
        return '{"kind":"int","bits":"i16"}'
    elif T == Int32:
        return '{"kind":"int","bits":"i32"}'
    elif T == Int64:
        return '{"kind":"int","bits":"i64"}'
    elif T == Int128:
        return '{"kind":"int","bits":"i128"}'
    elif T == Int:
        return '{"kind":"int","bits":"isize"}'
    elif T == UInt8:
        return '{"kind":"int","bits":"u8"}'
    elif T == UInt16:
        return '{"kind":"int","bits":"u16"}'
    elif T == UInt32:
        return '{"kind":"int","bits":"u32"}'
    elif T == UInt64:
        return '{"kind":"int","bits":"u64"}'
    elif T == UInt128:
        return '{"kind":"int","bits":"u128"}'
    elif T == UInt:
        return '{"kind":"int","bits":"usize"}'
    elif T == Float32:
        return '{"kind":"float","bits":"f32"}'
    elif T == Float64:
        return '{"kind":"float","bits":"f64"}'
    elif T == String:
        return '{"kind":"string"}'
    elif T == OsPath:
        return '{"kind":"path","resolve":false}'
    elif conforms_to(T, ClicType):
        return T._clic_type_schema(validators)
    elif T == Dict[String, String]:
        return _dict_schema[String](validators)
    elif T == Dict[String, Bool]:
        return _dict_schema[Bool](validators)
    elif T == Dict[String, Int]:
        return _dict_schema[Int](validators)
    elif T == Dict[String, Int8]:
        return _dict_schema[Int8](validators)
    elif T == Dict[String, Int16]:
        return _dict_schema[Int16](validators)
    elif T == Dict[String, Int32]:
        return _dict_schema[Int32](validators)
    elif T == Dict[String, Int64]:
        return _dict_schema[Int64](validators)
    elif T == Dict[String, Int128]:
        return _dict_schema[Int128](validators)
    elif T == Dict[String, UInt]:
        return _dict_schema[UInt](validators)
    elif T == Dict[String, UInt8]:
        return _dict_schema[UInt8](validators)
    elif T == Dict[String, UInt16]:
        return _dict_schema[UInt16](validators)
    elif T == Dict[String, UInt32]:
        return _dict_schema[UInt32](validators)
    elif T == Dict[String, UInt64]:
        return _dict_schema[UInt64](validators)
    elif T == Dict[String, UInt128]:
        return _dict_schema[UInt128](validators)
    elif T == Dict[String, Float32]:
        return _dict_schema[Float32](validators)
    elif T == Dict[String, Float64]:
        return _dict_schema[Float64](validators)
    elif T == Dict[String, Path]:
        return _dict_schema[Path](validators)
    elif T == Dict[String, OsPath]:
        return _dict_schema[OsPath](validators)
    elif T == Dict[String, Written]:
        return _dict_schema[Written](validators)
    elif conforms_to(T, Iterable):
        comptime Elem = T.IteratorType[ImmutAnyOrigin].Element
        comptime if (
            conforms_to(Elem, Copyable)
            and conforms_to(Elem, Deinitable)
            and (conforms_to(Elem, Defaultable) or Elem == OsPath)
        ):
            comptime if T == Optional[Elem]:
                return (
                    '{"kind":"optional","inner":'
                    + type_schema_of[Elem](validators)
                    + "}"
                )
            elif T == List[Elem]:
                return (
                    '{"kind":"list","inner":'
                    + type_schema_of[Elem](validators)
                    + "}"
                )
            elif conforms_to(Elem, KeyElement):
                comptime if T == Set[Elem]:
                    return (
                        '{"kind":"list","inner":'
                        + type_schema_of[Elem](validators)
                        + "}"
                    )
                else:
                    return _struct_type_schema[T](validators)
            else:
                return _struct_type_schema[T](validators)
        else:
            return _struct_type_schema[T](validators)
    else:
        return _struct_type_schema[T](validators)


def _struct_type_schema[T: AnyType](mut validators: _ValidatorRegistry) -> String:
    _assert_not_opaque_stdlib_container[T]()
    var fields = List[String]()
    collect_scope_fields_json[T, allow_subcommand=False](
        fields, validators, allow_packs=False
    )
    var sparts = List[String]()
    sparts.append('"kind":"struct"')
    comptime if conforms_to(T, ClicSubcommand):
        var info = T.clic_subcommand()
        if info.no_cli:
            sparts.append('"no_cli":true')
        if info.no_config:
            sparts.append('"no_config":true')
        if info.no_env:
            sparts.append('"no_env":true')
        if len(info.remaps) > 0:
            sparts.append('"remaps":' + _remaps_to_json(info.remaps))
    var v_ids = List[String]()
    comptime if (
        conforms_to(T, Copyable)
        and conforms_to(T, Deinitable)
        and conforms_to(T, Defaultable)
    ):
        collect_scope_validators[T](v_ids, validators)
    if len(v_ids) > 0:
        sparts.append('"validators":[' + _join(v_ids, ",") + "]")
    sparts.append('"fields":[' + _join(fields, ",") + "]")
    return "{" + _join(sparts, ",") + "}"


def _strings_json(items: List[String]) -> String:
    var parts = List[String]()
    for i in range(len(items)):
        parts.append(json_quote(items[i]))
    return "[" + _join(parts, ",") + "]"


def _count_subcommand_fields[S: AnyType]() -> Int:
    var n = 0
    comptime count = reflect[S].field_count()
    comptime for i in range(count):
        comptime F = reflect[S].field_types()[i]
        comptime if conforms_to(F, ClicField):
            if F._clic_is_subcommand():
                n += 1
    return n


def infer_scope_subcommands[
    S: AnyType
](jdoc: JsonDoc, scope_idx: Int, mut out: List[String]):
    comptime count = reflect[S].field_count()
    comptime for i in range(count):
        comptime F = reflect[S].field_types()[i]
        comptime if conforms_to(F, ClicField):
            if F._clic_is_subcommand():
                F._clic_infer_subcommands(jdoc, scope_idx, out)


def collect_scope_field_names[S: AnyType](mut out: List[String]):
    comptime count = reflect[S].field_count()
    comptime for i in range(count):
        comptime F = reflect[S].field_types()[i]
        comptime fname = String(reflect[S].field_names()[i])
        comptime if conforms_to(F, ClicField):
            if not F._clic_is_subcommand():
                F._clic_collect_field_names(fname, out)
        else:
            out.append(fname)


def collect_scope_validators[
    S: Copyable & Deinitable & Defaultable
](
    mut ids: List[String],
    mut validators: _ValidatorRegistry,
    *,
    scoped: Bool = False,
):
    comptime count = reflect[S].field_count()
    comptime for i in range(count):
        comptime F = reflect[S].field_types()[i]
        comptime if conforms_to(F, ClicField):
            if not F._clic_is_subcommand():
                F._clic_collect_scope_validators(ids, validators)
    comptime if conforms_to(S, ClicValidate):
        var vid = validators.register(_run_scope_validator[S])
        if scoped:
            var fnames = List[String]()
            collect_scope_field_names[S](fnames)
            ids.append(
                '{"id":'
                + json_quote(vid)
                + ',"fields":'
                + _strings_json(fnames)
                + "}"
            )
        else:
            ids.append(json_quote(vid))


def collect_scope_fields_json[
    S: AnyType,
    allow_subcommand: Bool = True,
](
    mut out: List[String],
    mut validators: _ValidatorRegistry,
    *,
    default_no_cli: Bool = False,
    default_no_config: Bool = False,
    default_no_env: Bool = False,
    allow_packs: Bool = True,
):
    comptime sub_count = _count_subcommand_fields[S]()
    comptime if allow_subcommand:
        comptime assert (
            sub_count <= 1
        ), "clic: a command or subcommand struct can declare at most one Subcommand field"
    else:
        comptime assert (
            sub_count == 0
        ), "clic: Subcommand is not allowed inside a nested struct, Flatten, or ValueEnum variant"
    comptime count = reflect[S].field_count()
    comptime for i in range(count):
        comptime F = reflect[S].field_types()[i]
        comptime fname = String(reflect[S].field_names()[i])
        comptime if conforms_to(F, ClicField):
            if not F._clic_is_subcommand():
                var js = F._clic_field_json(
                    fname,
                    validators,
                    default_no_cli,
                    default_no_config,
                    default_no_env,
                    allow_packs,
                )
                if js.byte_length() > 0:
                    out.append(js)
        else:
            var fparts = List[String]()
            fparts.append('"name":' + json_quote(fname))
            fparts.append('"type":' + type_schema_of[F](validators))
            if default_no_cli:
                fparts.append('"default_no_cli":true')
            if default_no_config:
                fparts.append('"default_no_config":true')
            if default_no_env:
                fparts.append('"default_no_env":true')
            out.append("{" + _join(fparts, ",") + "}")


def collect_scope_subcommands_json[
    S: AnyType
](mut validators: _ValidatorRegistry) -> String:
    comptime count = reflect[S].field_count()
    comptime for i in range(count):
        comptime F = reflect[S].field_types()[i]
        comptime if conforms_to(F, ClicField):
            if F._clic_is_subcommand():
                return F._clic_subcommands_json(validators)
    return "[]"


def collect_scope_subcommand_required[S: AnyType]() -> Bool:
    comptime count = reflect[S].field_count()
    comptime for i in range(count):
        comptime F = reflect[S].field_types()[i]
        comptime if conforms_to(F, ClicField):
            if F._clic_is_subcommand():
                return F._clic_subcommand_required()
    return False


def decode_value[T: AnyType](mut dst: T, doc: JsonDoc, idx: Int) raises:
    var p = Pointer(to=dst)
    comptime if T == Bool:
        p.unsafe_bitcast[Bool]()[] = doc.as_bool(idx)
    elif T == Int8:
        p.unsafe_bitcast[Int8]()[] = Int8(doc.as_int(idx))
    elif T == Int16:
        p.unsafe_bitcast[Int16]()[] = Int16(doc.as_int(idx))
    elif T == Int32:
        p.unsafe_bitcast[Int32]()[] = Int32(doc.as_int(idx))
    elif T == Int64:
        p.unsafe_bitcast[Int64]()[] = doc.as_int(idx)
    elif T == Int128:
        p.unsafe_bitcast[Int128]()[] = doc.as_int128(idx)
    elif T == Int:
        p.unsafe_bitcast[Int]()[] = Int(doc.as_int(idx))
    elif T == UInt8:
        p.unsafe_bitcast[UInt8]()[] = UInt8(doc.as_uint(idx))
    elif T == UInt16:
        p.unsafe_bitcast[UInt16]()[] = UInt16(doc.as_uint(idx))
    elif T == UInt32:
        p.unsafe_bitcast[UInt32]()[] = UInt32(doc.as_uint(idx))
    elif T == UInt64:
        p.unsafe_bitcast[UInt64]()[] = doc.as_uint(idx)
    elif T == UInt128:
        p.unsafe_bitcast[UInt128]()[] = doc.as_uint128(idx)
    elif T == UInt:
        p.unsafe_bitcast[UInt]()[] = UInt(doc.as_uint(idx))
    elif T == Float32:
        p.unsafe_bitcast[Float32]()[] = Float32(doc.as_float(idx))
    elif T == Float64:
        p.unsafe_bitcast[Float64]()[] = doc.as_float(idx)
    elif T == String:
        p.unsafe_bitcast[String]()[] = doc.as_string(idx)
    elif T == OsPath:
        p.unsafe_bitcast[OsPath]()[] = OsPath(doc.as_string(idx))
    elif conforms_to(T, ClicType):
        dst._clic_decode(doc, idx)
    elif T == Dict[String, String]:
        _dict_decode(p.unsafe_bitcast[Dict[String, String]]()[], doc, idx)
    elif T == Dict[String, Bool]:
        _dict_decode(p.unsafe_bitcast[Dict[String, Bool]]()[], doc, idx)
    elif T == Dict[String, Int]:
        _dict_decode(p.unsafe_bitcast[Dict[String, Int]]()[], doc, idx)
    elif T == Dict[String, Int8]:
        _dict_decode(p.unsafe_bitcast[Dict[String, Int8]]()[], doc, idx)
    elif T == Dict[String, Int16]:
        _dict_decode(p.unsafe_bitcast[Dict[String, Int16]]()[], doc, idx)
    elif T == Dict[String, Int32]:
        _dict_decode(p.unsafe_bitcast[Dict[String, Int32]]()[], doc, idx)
    elif T == Dict[String, Int64]:
        _dict_decode(p.unsafe_bitcast[Dict[String, Int64]]()[], doc, idx)
    elif T == Dict[String, Int128]:
        _dict_decode(p.unsafe_bitcast[Dict[String, Int128]]()[], doc, idx)
    elif T == Dict[String, UInt]:
        _dict_decode(p.unsafe_bitcast[Dict[String, UInt]]()[], doc, idx)
    elif T == Dict[String, UInt8]:
        _dict_decode(p.unsafe_bitcast[Dict[String, UInt8]]()[], doc, idx)
    elif T == Dict[String, UInt16]:
        _dict_decode(p.unsafe_bitcast[Dict[String, UInt16]]()[], doc, idx)
    elif T == Dict[String, UInt32]:
        _dict_decode(p.unsafe_bitcast[Dict[String, UInt32]]()[], doc, idx)
    elif T == Dict[String, UInt64]:
        _dict_decode(p.unsafe_bitcast[Dict[String, UInt64]]()[], doc, idx)
    elif T == Dict[String, UInt128]:
        _dict_decode(p.unsafe_bitcast[Dict[String, UInt128]]()[], doc, idx)
    elif T == Dict[String, Float32]:
        _dict_decode(p.unsafe_bitcast[Dict[String, Float32]]()[], doc, idx)
    elif T == Dict[String, Float64]:
        _dict_decode(p.unsafe_bitcast[Dict[String, Float64]]()[], doc, idx)
    elif T == Dict[String, Path]:
        _dict_decode(p.unsafe_bitcast[Dict[String, Path]]()[], doc, idx)
    elif T == Dict[String, OsPath]:
        _dict_decode(p.unsafe_bitcast[Dict[String, OsPath]]()[], doc, idx)
    elif T == Dict[String, Written]:
        _dict_decode(p.unsafe_bitcast[Dict[String, Written]]()[], doc, idx)
    elif conforms_to(T, Iterable):
        comptime Elem = T.IteratorType[ImmutAnyOrigin].Element
        comptime if (
            conforms_to(Elem, Copyable)
            and conforms_to(Elem, Deinitable)
            and (conforms_to(Elem, Defaultable) or Elem == OsPath)
        ):
            comptime if T == Optional[Elem]:
                _decode_opt(p.unsafe_bitcast[Optional[Elem]]()[], doc, idx)
            elif T == List[Elem]:
                _decode_list(p.unsafe_bitcast[List[Elem]]()[], doc, idx)
            elif conforms_to(Elem, KeyElement):
                comptime if T == Set[Elem]:
                    _decode_set(p.unsafe_bitcast[Set[Elem]]()[], doc, idx)
                else:
                    _assert_not_opaque_stdlib_container[T]()
                    decode_struct(dst, doc, idx, List[String]())
            else:
                _assert_not_opaque_stdlib_container[T]()
                decode_struct(dst, doc, idx, List[String]())
        else:
            _assert_not_opaque_stdlib_container[T]()
            decode_struct(dst, doc, idx, List[String]())
    else:
        _assert_not_opaque_stdlib_container[T]()
        decode_struct(dst, doc, idx, List[String]())


def decode_struct[
    S: AnyType
](mut obj: S, doc: JsonDoc, scope_idx: Int, active_subs: List[String]) raises:
    comptime count = reflect[S].field_count()
    comptime for i in range(count):
        comptime F = reflect[S].field_types()[i]
        comptime fname = String(reflect[S].field_names()[i])
        comptime if conforms_to(F, ClicField):
            reflect[S].field_ref[i](obj)._clic_decode_from_scope(
                doc, scope_idx, active_subs, fname
            )
        else:
            if doc.has_key(scope_idx, fname):
                decode_value(
                    reflect[S].field_ref[i](obj), doc, doc.get(scope_idx, fname)
                )


def encode_value[T: AnyType](ref val: T) -> String:
    var p = Pointer(to=val)
    comptime if T == Bool:
        return "true" if p.unsafe_bitcast[Bool]()[] else "false"
    elif T == Int8:
        return String(p.unsafe_bitcast[Int8]()[])
    elif T == Int16:
        return String(p.unsafe_bitcast[Int16]()[])
    elif T == Int32:
        return String(p.unsafe_bitcast[Int32]()[])
    elif T == Int64:
        return String(p.unsafe_bitcast[Int64]()[])
    elif T == Int128:
        return String(p.unsafe_bitcast[Int128]()[])
    elif T == Int:
        return String(p.unsafe_bitcast[Int]()[])
    elif T == UInt8:
        return String(p.unsafe_bitcast[UInt8]()[])
    elif T == UInt16:
        return String(p.unsafe_bitcast[UInt16]()[])
    elif T == UInt32:
        return String(p.unsafe_bitcast[UInt32]()[])
    elif T == UInt64:
        return String(p.unsafe_bitcast[UInt64]()[])
    elif T == UInt128:
        return String(p.unsafe_bitcast[UInt128]()[])
    elif T == UInt:
        return String(p.unsafe_bitcast[UInt]()[])
    elif T == Float32:
        return json_encode_float64(Float64(p.unsafe_bitcast[Float32]()[]))
    elif T == Float64:
        return json_encode_float64(p.unsafe_bitcast[Float64]()[])
    elif T == String:
        return json_quote(p.unsafe_bitcast[String]()[])
    elif T == OsPath:
        return json_quote(String(p.unsafe_bitcast[OsPath]()[]))
    elif conforms_to(T, ClicType):
        return val._clic_encode()
    elif T == Dict[String, String]:
        return _dict_encode(p.unsafe_bitcast[Dict[String, String]]()[])
    elif T == Dict[String, Bool]:
        return _dict_encode(p.unsafe_bitcast[Dict[String, Bool]]()[])
    elif T == Dict[String, Int]:
        return _dict_encode(p.unsafe_bitcast[Dict[String, Int]]()[])
    elif T == Dict[String, Int8]:
        return _dict_encode(p.unsafe_bitcast[Dict[String, Int8]]()[])
    elif T == Dict[String, Int16]:
        return _dict_encode(p.unsafe_bitcast[Dict[String, Int16]]()[])
    elif T == Dict[String, Int32]:
        return _dict_encode(p.unsafe_bitcast[Dict[String, Int32]]()[])
    elif T == Dict[String, Int64]:
        return _dict_encode(p.unsafe_bitcast[Dict[String, Int64]]()[])
    elif T == Dict[String, Int128]:
        return _dict_encode(p.unsafe_bitcast[Dict[String, Int128]]()[])
    elif T == Dict[String, UInt]:
        return _dict_encode(p.unsafe_bitcast[Dict[String, UInt]]()[])
    elif T == Dict[String, UInt8]:
        return _dict_encode(p.unsafe_bitcast[Dict[String, UInt8]]()[])
    elif T == Dict[String, UInt16]:
        return _dict_encode(p.unsafe_bitcast[Dict[String, UInt16]]()[])
    elif T == Dict[String, UInt32]:
        return _dict_encode(p.unsafe_bitcast[Dict[String, UInt32]]()[])
    elif T == Dict[String, UInt64]:
        return _dict_encode(p.unsafe_bitcast[Dict[String, UInt64]]()[])
    elif T == Dict[String, UInt128]:
        return _dict_encode(p.unsafe_bitcast[Dict[String, UInt128]]()[])
    elif T == Dict[String, Float32]:
        return _dict_encode(p.unsafe_bitcast[Dict[String, Float32]]()[])
    elif T == Dict[String, Float64]:
        return _dict_encode(p.unsafe_bitcast[Dict[String, Float64]]()[])
    elif T == Dict[String, Path]:
        return _dict_encode(p.unsafe_bitcast[Dict[String, Path]]()[])
    elif T == Dict[String, OsPath]:
        return _dict_encode(p.unsafe_bitcast[Dict[String, OsPath]]()[])
    elif T == Dict[String, Written]:
        return _dict_encode(p.unsafe_bitcast[Dict[String, Written]]()[])
    elif conforms_to(T, Iterable):
        comptime Elem = T.IteratorType[ImmutAnyOrigin].Element
        comptime if (
            conforms_to(Elem, Copyable)
            and conforms_to(Elem, Deinitable)
            and (conforms_to(Elem, Defaultable) or Elem == OsPath)
        ):
            comptime if T == Optional[Elem]:
                ref opt = p.unsafe_bitcast[Optional[Elem]]()[]
                return encode_value(opt.value()) if opt else "null"
            elif T == List[Elem]:
                ref items = p.unsafe_bitcast[List[Elem]]()[]
                var parts = List[String]()
                for i in range(len(items)):
                    parts.append(encode_value(items[i]))
                return "[" + _join(parts, ",") + "]"
            elif conforms_to(Elem, KeyElement):
                comptime if T == Set[Elem]:
                    ref items = p.unsafe_bitcast[Set[Elem]]()[]
                    var parts = List[String]()
                    for item in items:
                        parts.append(encode_value(item))
                    return "[" + _join(parts, ",") + "]"
                else:
                    return _encode_struct_json(val)
            else:
                return _encode_struct_json(val)
        else:
            return _encode_struct_json(val)
    else:
        return _encode_struct_json(val)


def _encode_struct_json[T: AnyType](ref val: T) -> String:
    _assert_not_opaque_stdlib_container[T]()
    var entries = List[String]()
    var subs = List[String]()
    encode_struct_entries(val, entries, subs)
    return "{" + _join(entries, ",") + "}"


def encode_struct_entries[
    S: AnyType
](ref obj: S, mut entries: List[String], mut active_subs: List[String]):
    comptime count = reflect[S].field_count()
    comptime for i in range(count):
        comptime F = reflect[S].field_types()[i]
        comptime fname = String(reflect[S].field_names()[i])
        comptime if conforms_to(F, ClicField):
            reflect[S].field_ref[i](obj)._clic_encode_into_scope(
                fname, entries, active_subs
            )
        else:
            entries.append(
                json_quote(fname)
                + ":"
                + encode_value(reflect[S].field_ref[i](obj))
            )


def _ordered_error(msg: String) -> ClicError:
    var issues = List[Issue]()
    issues.append(Issue("validation", msg))
    return ClicError("validation", EXIT_ERROR, msg, issues^)


def ordered[
    V: Copyable & Deinitable & Defaultable
](named: Map[V], order: Optional[List[String]]) raises ClicError -> List[V]:
    """Orders entries from `named` according to `order`, omitting unlisted keys,
    and raising typed `ClicError` on ambiguity, duplicates, or unknown names."""
    if not order:
        if len(named) > 1:
            var names = _join(named.keys, "`, `")
            raise _ordered_error(
                "`" + names + "` are several, and nothing says their order"
            )
        var out = List[V]()
        for i in range(len(named.values)):
            out.append(named.values[i].copy())
        return out^

    ref ord_list = order.value()
    var out = List[V]()
    var seen = List[String]()
    for i in range(len(ord_list)):
        var name = ord_list[i]
        var already = False
        for j in range(len(seen)):
            if seen[j] == name:
                already = True
                break
        if already:
            raise _ordered_error("`" + name + "` is in the order twice")
        if not named.contains(name):
            raise _ordered_error(
                "`" + name + "` is in the order, and nothing has that name"
            )
        seen.append(name)
        try:
            out.append(named.get(name))
        except e:
            raise _ordered_error(String(e))
    return out^


def ordered[
    V: Copyable & Deinitable
](named: Dict[String, V], order: Optional[List[String]]) raises ClicError -> List[V]:
    """Orders entries from a native `Dict[String, V]` according to `order`,
    raising typed `ClicError` on ambiguity, duplicates, or unknown names."""
    if not order:
        if len(named) > 1:
            var key_list = List[String]()
            for k in named.keys():
                key_list.append(k)
            raise _ordered_error(
                "`"
                + _join(key_list, "`, `")
                + "` are several, and nothing says their order"
            )
        var out = List[V]()
        for e in named.items():
            out.append(e.value.copy())
        return out^

    ref ord_list = order.value()
    var out = List[V]()
    var seen = List[String]()
    for i in range(len(ord_list)):
        var name = ord_list[i]
        var already = False
        for j in range(len(seen)):
            if seen[j] == name:
                already = True
                break
        if already:
            raise _ordered_error("`" + name + "` is in the order twice")
        var found = named.get(name)
        if not found:
            raise _ordered_error(
                "`" + name + "` is in the order, and nothing has that name"
            )
        seen.append(name)
        out.append(found.value().copy())
    return out^
