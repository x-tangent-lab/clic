"""Core Mojo `clic` types, option packs, reflection codec, `Opt`, `Secret`,
`Path`, `Written`, `Map`, `Seq`, `Maybe`, `Flatten`, `Subcommand`, and
`ordered`."""

from std.collections import Dict, List, Optional
from std.memory import Pointer
from std.reflection import reflect

from .json import JsonDoc, json_quote

comptime EXIT_OK: Int = 0
comptime EXIT_ERROR: Int = 1
comptime EXIT_USAGE: Int = 2
comptime EXIT_FAILED: Int = 125


def to_kebab_case(raw: String) -> String:
    """Converts `PascalCase` or `snake_case` (stripping module prefixes) to `kebab-case`.
    """
    var bytes = raw.as_bytes()
    var start = 0
    for i in range(len(bytes)):
        if Int(bytes[i]) == ord("."):
            start = i + 1
    var out = String()
    for i in range(start, len(bytes)):
        var b = Int(bytes[i])
        if b == ord("_"):
            out += "-"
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
                    out += "-"
            out += chr(b + 32)
        else:
            out += chr(b)
    return out


def to_config_key(cli_name: String) -> String:
    var out = String()
    var bytes = cli_name.as_bytes()
    for i in range(len(bytes)):
        if Int(bytes[i]) == ord("-"):
            out += "_"
        else:
            out += chr(Int(bytes[i]))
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
# Internal reflection codec traits
# ---------------------------------------------------------------------------


trait ClicType:
    """Any Mojo type that describes its own `clic` schema and JSON codec."""

    @staticmethod
    def _clic_type_schema() -> String:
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
    def _clic_field_json(name: String) -> String:
        ...

    @staticmethod
    def _clic_subcommands_json() -> String:
        ...

    @staticmethod
    def _clic_subcommand_required() -> Bool:
        ...

    def _clic_decode_from_scope(
        mut self,
        doc: JsonDoc,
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


trait ClicCommand:
    """Optional trait implemented by a Mojo CLI struct to declare command-level
    `clic` metadata in one place (mirroring `#[clic(...)]` / `@clic.command`).
    """

    @staticmethod
    def clic_command() -> Command:
        ...


trait ClicSubcommand:
    """Optional trait implemented by a Mojo subcommand struct to override its
    CLI name or description (mirroring `#[clic(name = ...)]` / `@clic.subcommand`).
    """

    @staticmethod
    def clic_subcommand() -> SubcommandInfo:
        ...


struct SubcommandInfo(Copyable, Deinitable):
    """Custom CLI name and help summary for a subcommand struct."""

    var name: String
    var about: String

    def __init__(out self, *, name: String = "", about: String = ""):
        self.name = name
        self.about = about


struct Command(Copyable, Deinitable):
    """Command-level `clic` configuration (name, version, discovery, meta, overrides).
    """

    var name: String
    var version: String
    var about: String
    var env_prefix: String
    var no_env: Bool
    var strict_env: Bool
    var discover: Discover
    var config_name: String
    var interactive: Bool
    var overrides: String
    var meta: Meta

    def __init__(
        out self,
        *,
        name: String = "",
        version: String = "",
        about: String = "",
        env_prefix: String = "",
        no_env: Bool = False,
        strict_env: Bool = False,
        discover: Discover = Discover(),
        config_name: String = "",
        interactive: Bool = False,
        overrides: String = "flag",
        meta: Meta = Meta(),
    ):
        self.name = name
        self.version = version
        self.about = about
        self.env_prefix = env_prefix
        self.no_env = no_env
        self.strict_env = strict_env
        self.discover = discover.copy()
        self.config_name = config_name
        self.interactive = interactive
        self.overrides = overrides
        self.meta = meta.copy()


# ---------------------------------------------------------------------------
# Command configuration & outcome types
# ---------------------------------------------------------------------------


struct Discover(Copyable, Deinitable):
    """Opt-in configuration file auto-discovery layers."""

    var system: Bool
    var user: Bool
    var walk_up: Bool
    var local: Bool

    def __init__(
        out self,
        *,
        system: Bool = False,
        user: Bool = False,
        walk_up: Bool = False,
        local: Bool = False,
    ):
        self.system = system
        self.user = user
        self.walk_up = walk_up
        self.local = local

    def to_json(self) -> String:
        return (
            '{"system":'
            + ("true" if self.system else "false")
            + ',"user":'
            + ("true" if self.user else "false")
            + ',"walk_up":'
            + ("true" if self.walk_up else "false")
            + ',"local":'
            + ("true" if self.local else "false")
            + "}"
        )


struct Meta(Copyable, Deinitable):
    """Built-in CLI meta-flag customization (prefix, individual renames, disables).
    """

    var prefix: String  # "" = none, "clic" / custom string = prefix
    var help: String
    var short_help: Bool
    var version: String
    var short_version: Bool
    var config: String  # "" = default, "false" = disabled, else renamed
    var short_config: Bool
    var no_config: String
    var unset: String
    var interactive: String
    var no_interactive: String
    var print_config: String
    var print_default_config: String
    var completions: String

    def __init__(
        out self,
        *,
        prefix: String = "",
        help: String = "",
        short_help: Bool = True,
        version: String = "",
        short_version: Bool = True,
        config: String = "",
        short_config: Bool = True,
        no_config: String = "",
        unset: String = "",
        interactive: String = "",
        no_interactive: String = "",
        print_config: String = "",
        print_default_config: String = "",
        completions: String = "",
    ):
        self.prefix = prefix
        self.help = help
        self.short_help = short_help
        self.version = version
        self.short_version = short_version
        self.config = config
        self.short_config = short_config
        self.no_config = no_config
        self.unset = unset
        self.interactive = interactive
        self.no_interactive = no_interactive
        self.print_config = print_config
        self.print_default_config = print_default_config
        self.completions = completions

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
        _push_meta_opt(parts, "config", self.config)
        _push_meta_opt(parts, "no_config", self.no_config)
        _push_meta_opt(parts, "unset", self.unset)
        _push_meta_opt(parts, "interactive", self.interactive)
        _push_meta_opt(parts, "no_interactive", self.no_interactive)
        _push_meta_opt(parts, "print_config", self.print_config)
        _push_meta_opt(parts, "print_default_config", self.print_default_config)
        _push_meta_opt(parts, "completions", self.completions)
        return "{" + _join(parts, ",") + "}"


def _push_meta_opt(mut parts: List[String], key: String, val: String):
    if val.byte_length() == 0:
        return
    if val == "false":
        parts.append(json_quote(key) + ":false")
    else:
        parts.append(json_quote(key) + ":" + json_quote(val))


def _join(items: List[String], sep: String) -> String:
    var out = String()
    for i in range(len(items)):
        if i > 0:
            out += sep
        out += items[i]
    return out


struct Outcome[T: Copyable & Deinitable & Defaultable](Copyable, Deinitable):
    """Pure outcome returned by `parse_from`: either `Run(value)` or `Exit(stdout, code)`.
    """

    var _is_exit: Bool
    var value: Self.T
    var stdout: String
    var code: Int
    var files: List[String]
    var warnings: List[String]

    def __init__(
        out self,
        var value: Self.T,
        var files: List[String],
        var warnings: List[String],
    ):
        self._is_exit = False
        self.value = value^
        self.stdout = String()
        self.code = EXIT_OK
        self.files = files^
        self.warnings = warnings^

    @staticmethod
    def exit(var stdout: String, code: Int) -> Self:
        var out = Self(Self.T(), List[String](), List[String]())
        out._is_exit = True
        out.stdout = stdout^
        out.code = code
        return out^

    def is_run(self) -> Bool:
        return not self._is_exit

    def is_exit(self) -> Bool:
        return self._is_exit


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
    def _clic_type_schema() -> String:
        return '{"kind":"secret","inner":' + type_schema_of[Self.T]() + "}"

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

    def __eq__(self, other: Self) -> Bool:
        return self.value == other.value

    def write_to[W: Writer](self, mut writer: W):
        writer.write(self.value)

    @staticmethod
    def _clic_type_schema() -> String:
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
        if self.folder:
            var f = self.folder.value()
            if f.byte_length() > 0 and not f.endswith("/"):
                return f + "/" + self.text
            return f + self.text
        return self.text

    @staticmethod
    def _clic_type_schema() -> String:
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


struct Verbosity(
    ClicField, ClicType, Copyable, Defaultable, Deinitable, Equatable
):
    """Standard verbosity option pack (`-v`/`--verbose`, `-q`/`--quiet`, `--verbosity`).
    """

    var level: String

    def __init__(out self):
        self.level = "warn"

    @implicit
    def __init__(out self, level: String):
        self.level = level

    def __eq__(self, other: Self) -> Bool:
        return self.level == other.level

    @staticmethod
    def _clic_type_schema() -> String:
        return '{"kind":"verbosity"}'

    def _clic_decode(mut self, doc: JsonDoc, idx: Int) raises:
        self.level = doc.as_string(idx)

    def _clic_encode(self) -> String:
        return json_quote(self.level)

    @staticmethod
    def _clic_is_subcommand() -> Bool:
        return False

    @staticmethod
    def _clic_field_json(name: String) -> String:
        return '{"name":' + json_quote(name) + ',"pack":"verbosity"}'

    @staticmethod
    def _clic_subcommands_json() -> String:
        return "[]"

    @staticmethod
    def _clic_subcommand_required() -> Bool:
        return False

    def _clic_decode_from_scope(
        mut self,
        doc: JsonDoc,
        scope_idx: Int,
        active_subs: List[String],
        name: String,
    ) raises:
        self.level = doc.as_string(doc.get(scope_idx, name))

    def _clic_encode_into_scope(
        self,
        name: String,
        mut entries: List[String],
        mut active_subs: List[String],
    ):
        entries.append(json_quote(name) + ":" + json_quote(self.level))


struct Color(ClicField, ClicType, Copyable, Defaultable, Deinitable, Equatable):
    """Standard terminal color preference pack (`auto`, `always`, `never`)."""

    var value: String

    def __init__(out self):
        self.value = "auto"

    @implicit
    def __init__(out self, value: String):
        self.value = value

    def __eq__(self, other: Self) -> Bool:
        return self.value == other.value

    @staticmethod
    def _clic_type_schema() -> String:
        return '{"kind":"color"}'

    def _clic_decode(mut self, doc: JsonDoc, idx: Int) raises:
        self.value = doc.as_string(idx)

    def _clic_encode(self) -> String:
        return json_quote(self.value)

    @staticmethod
    def _clic_is_subcommand() -> Bool:
        return False

    @staticmethod
    def _clic_field_json(name: String) -> String:
        return '{"name":' + json_quote(name) + ',"pack":"color"}'

    @staticmethod
    def _clic_subcommands_json() -> String:
        return "[]"

    @staticmethod
    def _clic_subcommand_required() -> Bool:
        return False

    def _clic_decode_from_scope(
        mut self,
        doc: JsonDoc,
        scope_idx: Int,
        active_subs: List[String],
        name: String,
    ) raises:
        self.value = doc.as_string(doc.get(scope_idx, name))

    def _clic_encode_into_scope(
        self,
        name: String,
        mut entries: List[String],
        mut active_subs: List[String],
    ):
        entries.append(json_quote(name) + ":" + json_quote(self.value))


struct Format(
    ClicField, ClicType, Copyable, Defaultable, Deinitable, Equatable
):
    """Standard output format preference pack (`text`, `json`)."""

    var value: String

    def __init__(out self):
        self.value = "text"

    @implicit
    def __init__(out self, value: String):
        self.value = value

    def __eq__(self, other: Self) -> Bool:
        return self.value == other.value

    @staticmethod
    def _clic_type_schema() -> String:
        return '{"kind":"format"}'

    def _clic_decode(mut self, doc: JsonDoc, idx: Int) raises:
        self.value = doc.as_string(idx)

    def _clic_encode(self) -> String:
        return json_quote(self.value)

    @staticmethod
    def _clic_is_subcommand() -> Bool:
        return False

    @staticmethod
    def _clic_field_json(name: String) -> String:
        return '{"name":' + json_quote(name) + ',"pack":"format"}'

    @staticmethod
    def _clic_subcommands_json() -> String:
        return "[]"

    @staticmethod
    def _clic_subcommand_required() -> Bool:
        return False

    def _clic_decode_from_scope(
        mut self,
        doc: JsonDoc,
        scope_idx: Int,
        active_subs: List[String],
        name: String,
    ) raises:
        self.value = doc.as_string(doc.get(scope_idx, name))

    def _clic_encode_into_scope(
        self,
        name: String,
        mut entries: List[String],
        mut active_subs: List[String],
    ):
        entries.append(json_quote(name) + ":" + json_quote(self.value))


# ---------------------------------------------------------------------------
# Generic container wrappers supporting arbitrary nested Mojo structs
# ---------------------------------------------------------------------------


struct Map[V: Copyable & Deinitable & Defaultable](
    ClicType, Copyable, Defaultable, Deinitable, Sized
):
    """Named string-keyed table collection (mirrors `BTreeMap<String, V>`)."""

    var keys: List[String]
    var values: List[Self.V]

    def __init__(out self):
        self.keys = List[String]()
        self.values = List[Self.V]()

    def __len__(self) -> Int:
        return len(self.keys)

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

    def get(self, key: String) raises -> Self.V:
        for i in range(len(self.keys)):
            if self.keys[i] == key:
                return self.values[i].copy()
        raise Error("key `" + key + "` not found in Map")

    @staticmethod
    def _clic_type_schema() -> String:
        return '{"kind":"map","inner":' + type_schema_of[Self.V]() + "}"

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
    ClicType, Copyable, Defaultable, Deinitable, Sized
):
    """Ordered list wrapper supporting nested Mojo structs (primitives can also use bare `List[T]`).
    """

    var items: List[Self.T]

    def __init__(out self):
        self.items = List[Self.T]()

    def __len__(self) -> Int:
        return len(self.items)

    def append(mut self, var item: Self.T):
        self.items.append(item^)

    @staticmethod
    def _clic_type_schema() -> String:
        return '{"kind":"list","inner":' + type_schema_of[Self.T]() + "}"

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
    ClicType, Copyable, Defaultable, Deinitable
):
    """Optional wrapper supporting nested Mojo structs (primitives can also use bare `Optional[T]`).
    """

    var _has_value: Bool
    var _value: Self.T

    def __init__(out self):
        self._has_value = False
        self._value = Self.T()

    @implicit
    def __init__(out self, var value: Self.T):
        self._has_value = True
        self._value = value^

    def has_value(self) -> Bool:
        return self._has_value

    def value(self) raises -> Self.T:
        if not self._has_value:
            raise Error("Maybe has no value")
        return self._value.copy()

    @staticmethod
    def _clic_type_schema() -> String:
        return '{"kind":"optional","inner":' + type_schema_of[Self.T]() + "}"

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


# ---------------------------------------------------------------------------
# Field-level wrappers: `Opt`, `Flatten`, `Subcommand`
# ---------------------------------------------------------------------------


struct Opt[
    T: Copyable & Deinitable & Defaultable,
    short: String = "",
    long: String = "",
    doc: String = "",
    positional: Bool = False,
    count: Bool = False,
    env: String = "",
    no_env: Bool = False,
    source: String = "any",
    prompt: String = "",
    no_prompt: Bool = False,
    allow_cli: Bool = False,
    hidden: Bool = False,
    non_empty: Bool = False,
    min: Optional[Int] = None,
    max: Optional[Int] = None,
    min_float: Optional[Float64] = None,
    max_float: Optional[Float64] = None,
    choices: String = "",
    conflicts_with: String = "",
    requires: String = "",
    default: Optional[T] = None,
    default_empty: Bool = False,
](ClicField, Copyable, Defaultable, Deinitable):
    """Field wrapper attaching compile-time `clic` metadata (short, default,
    bounds, choices, env, source rules, relations, docs) to any Mojo field type `T`.
    """

    var value: Self.T

    def __init__(out self):
        comptime if Self.default:
            var d = materialize[Self.default]()
            self.value = d.take()
        else:
            self.value = Self.T()

    @implicit
    def __init__(out self, var value: Self.T):
        self.value = value^

    @staticmethod
    def _clic_is_subcommand() -> Bool:
        return False

    @staticmethod
    def _clic_field_json(name: String) -> String:
        var parts = List[String]()
        parts.append('"name":' + json_quote(name))
        comptime if Self.choices.byte_length() > 0:
            parts.append(
                '"type":{"kind":"enum","variants":'
                + _split_csv_variants_json(Self.choices)
                + "}"
            )
        else:
            parts.append('"type":' + type_schema_of[Self.T]())
        comptime if Self.short.byte_length() > 0:
            parts.append('"short":' + json_quote(Self.short))
        comptime if Self.long.byte_length() > 0:
            parts.append('"long":' + json_quote(Self.long))
        comptime if Self.doc.byte_length() > 0:
            parts.append('"doc":' + json_quote(Self.doc))
        comptime if Self.positional:
            parts.append('"positional":true')
        comptime if Self.count:
            parts.append('"countable":true')
        comptime if Self.no_env:
            parts.append('"env":{"mode":"disabled"}')
        elif Self.env.byte_length() > 0:
            parts.append(
                '"env":{"mode":"custom","value":' + json_quote(Self.env) + "}"
            )
        comptime if Self.source != "any":
            parts.append('"source":' + json_quote(Self.source))
        comptime if Self.no_prompt:
            parts.append('"prompt":{"mode":"never"}')
        elif Self.prompt.byte_length() > 0:
            parts.append(
                '"prompt":{"mode":"always","label":'
                + json_quote(Self.prompt)
                + "}"
            )
        comptime if Self.allow_cli:
            parts.append('"allow_cli":true')
        comptime if Self.hidden:
            parts.append('"hidden":true')

        var constraints = List[String]()
        comptime if Self.min:
            constraints.append(
                '{"kind":"min_int","value":' + String(Self.min.value()) + "}"
            )
        comptime if Self.max:
            constraints.append(
                '{"kind":"max_int","value":' + String(Self.max.value()) + "}"
            )
        comptime if Self.min_float:
            constraints.append(
                '{"kind":"min_float","value":'
                + String(Self.min_float.value())
                + "}"
            )
        comptime if Self.max_float:
            constraints.append(
                '{"kind":"max_float","value":'
                + String(Self.max_float.value())
                + "}"
            )
        comptime if Self.non_empty:
            constraints.append('{"kind":"non_empty"}')
        if len(constraints) > 0:
            parts.append('"constraints":[' + _join(constraints, ",") + "]")

        comptime if Self.conflicts_with.byte_length() > 0:
            parts.append(
                '"conflicts_with":' + _split_csv_json(Self.conflicts_with)
            )
        comptime if Self.requires.byte_length() > 0:
            parts.append('"requires":' + _split_csv_json(Self.requires))

        comptime if Self.default:
            var d = materialize[Self.default]()
            var val = d.take()
            parts.append('"has_default":true')
            parts.append('"default_value":' + encode_value(val))
        elif Self.default_empty:
            var dummy = Self.T()
            parts.append('"has_default":true')
            parts.append('"default_value":' + encode_value(dummy))

        return "{" + _join(parts, ",") + "}"

    @staticmethod
    def _clic_subcommands_json() -> String:
        return "[]"

    @staticmethod
    def _clic_subcommand_required() -> Bool:
        return False

    def _clic_decode_from_scope(
        mut self,
        jdoc: JsonDoc,
        scope_idx: Int,
        active_subs: List[String],
        name: String,
    ) raises:
        decode_value(self.value, jdoc, jdoc.get(scope_idx, name))

    def _clic_encode_into_scope(
        self,
        name: String,
        mut entries: List[String],
        mut active_subs: List[String],
    ):
        entries.append(json_quote(name) + ":" + encode_value(self.value))


struct Flatten[S: Copyable & Deinitable & Defaultable](
    ClicField, Copyable, Defaultable, Deinitable
):
    """Flattens another Mojo struct's fields directly into the enclosing command scope.
    """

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
    def _clic_field_json(name: String) -> String:
        var items = List[String]()
        collect_scope_fields_json[Self.S](items)
        return _join(items, ",")

    @staticmethod
    def _clic_subcommands_json() -> String:
        return "[]"

    @staticmethod
    def _clic_subcommand_required() -> Bool:
        return False

    def _clic_decode_from_scope(
        mut self,
        doc: JsonDoc,
        scope_idx: Int,
        active_subs: List[String],
        name: String,
    ) raises:
        decode_struct(self.value, doc, scope_idx, List[String]())

    def _clic_encode_into_scope(
        self,
        name: String,
        mut entries: List[String],
        mut active_subs: List[String],
    ):
        encode_struct_entries(self.value, entries, active_subs)


struct _UnusedSub(Copyable, Defaultable, Deinitable):
    def __init__(out self):
        pass


struct Subcommand[
    A: Copyable & Deinitable & Defaultable,
    B: Copyable & Deinitable & Defaultable = _UnusedSub,
    C: Copyable & Deinitable & Defaultable = _UnusedSub,
    D: Copyable & Deinitable & Defaultable = _UnusedSub,
    required: Bool = True,
](ClicField, Copyable, Defaultable, Deinitable):
    """Typed subcommand field supporting up to 4 Mojo subcommand structs."""

    var _active: Int  # 0=none, 1=A, 2=B, 3=C, 4=D
    var _a: Self.A
    var _b: Self.B
    var _c: Self.C
    var _d: Self.D

    def __init__(out self):
        self._active = 0
        self._a = Self.A()
        self._b = Self.B()
        self._c = Self.C()
        self._d = Self.D()

    @staticmethod
    def of[T: Copyable & Deinitable & Defaultable](var val: T) raises -> Self:
        var s = Self()
        s.set(val^)
        return s^

    def active_name(self) -> String:
        if self._active == 1:
            return _subcommand_cli_name[Self.A]()
        if self._active == 2:
            return _subcommand_cli_name[Self.B]()
        if self._active == 3:
            return _subcommand_cli_name[Self.C]()
        if self._active == 4:
            return _subcommand_cli_name[Self.D]()
        return ""

    def is_a[T: AnyType](self) -> Bool:
        comptime if T == Self.A:
            return self._active == 1
        elif T == Self.B:
            return self._active == 2
        elif T == Self.C:
            return self._active == 3
        elif T == Self.D:
            return self._active == 4
        else:
            return False

    def get[T: Copyable & Deinitable & Defaultable](self) raises -> T:
        comptime if T == Self.A:
            if self._active != 1:
                raise Error(
                    "active subcommand is not " + String(reflect[T].name())
                )
            return Pointer(to=self._a).unsafe_bitcast[T]()[].copy()
        elif T == Self.B:
            if self._active != 2:
                raise Error(
                    "active subcommand is not " + String(reflect[T].name())
                )
            return Pointer(to=self._b).unsafe_bitcast[T]()[].copy()
        elif T == Self.C:
            if self._active != 3:
                raise Error(
                    "active subcommand is not " + String(reflect[T].name())
                )
            return Pointer(to=self._c).unsafe_bitcast[T]()[].copy()
        elif T == Self.D:
            if self._active != 4:
                raise Error(
                    "active subcommand is not " + String(reflect[T].name())
                )
            return Pointer(to=self._d).unsafe_bitcast[T]()[].copy()
        else:
            raise Error("type is not a variant of this Subcommand")

    def set[
        T: Copyable & Deinitable & Defaultable
    ](mut self, var val: T) raises:
        comptime if T == Self.A:
            self._active = 1
            self._a = Pointer(to=val).unsafe_bitcast[Self.A]()[].copy()
        elif T == Self.B:
            self._active = 2
            self._b = Pointer(to=val).unsafe_bitcast[Self.B]()[].copy()
        elif T == Self.C:
            self._active = 3
            self._c = Pointer(to=val).unsafe_bitcast[Self.C]()[].copy()
        elif T == Self.D:
            self._active = 4
            self._d = Pointer(to=val).unsafe_bitcast[Self.D]()[].copy()
        else:
            raise Error("type is not a variant of this Subcommand")

    @staticmethod
    def _clic_is_subcommand() -> Bool:
        return True

    @staticmethod
    def _clic_field_json(name: String) -> String:
        return ""

    @staticmethod
    def _clic_subcommands_json() -> String:
        var subs = List[String]()
        subs.append(_subcommand_entry_json[Self.A]())
        comptime if Self.B != _UnusedSub:
            subs.append(_subcommand_entry_json[Self.B]())
        comptime if Self.C != _UnusedSub:
            subs.append(_subcommand_entry_json[Self.C]())
        comptime if Self.D != _UnusedSub:
            subs.append(_subcommand_entry_json[Self.D]())
        return "[" + _join(subs, ",") + "]"

    @staticmethod
    def _clic_subcommand_required() -> Bool:
        return Self.required

    def _clic_decode_from_scope(
        mut self,
        doc: JsonDoc,
        scope_idx: Int,
        active_subs: List[String],
        name: String,
    ) raises:
        if len(active_subs) == 0:
            self._active = 0
            return
        var head = active_subs[0]
        var tail = List[String]()
        for i in range(1, len(active_subs)):
            tail.append(active_subs[i])

        var key_a = to_config_key(_subcommand_cli_name[Self.A]())
        if head == key_a:
            self._active = 1
            self._a = Self.A()
            if doc.has_key(scope_idx, key_a):
                decode_struct(self._a, doc, doc.get(scope_idx, key_a), tail)
            return
        comptime if Self.B != _UnusedSub:
            var key_b = to_config_key(_subcommand_cli_name[Self.B]())
            if head == key_b:
                self._active = 2
                self._b = Self.B()
                if doc.has_key(scope_idx, key_b):
                    decode_struct(self._b, doc, doc.get(scope_idx, key_b), tail)
                return
        comptime if Self.C != _UnusedSub:
            var key_c = to_config_key(_subcommand_cli_name[Self.C]())
            if head == key_c:
                self._active = 3
                self._c = Self.C()
                if doc.has_key(scope_idx, key_c):
                    decode_struct(self._c, doc, doc.get(scope_idx, key_c), tail)
                return
        comptime if Self.D != _UnusedSub:
            var key_d = to_config_key(_subcommand_cli_name[Self.D]())
            if head == key_d:
                self._active = 4
                self._d = Self.D()
                if doc.has_key(scope_idx, key_d):
                    decode_struct(self._d, doc, doc.get(scope_idx, key_d), tail)
                return
        raise Error("unknown subcommand `" + head + "`")

    def _clic_encode_into_scope(
        self,
        name: String,
        mut entries: List[String],
        mut active_subs: List[String],
    ):
        if self._active == 1:
            var key_a = to_config_key(_subcommand_cli_name[Self.A]())
            active_subs.append(key_a)
            var sub_entries = List[String]()
            encode_struct_entries(self._a, sub_entries, active_subs)
            entries.append(
                json_quote(key_a) + ":{" + _join(sub_entries, ",") + "}"
            )
        elif self._active == 2:
            comptime if Self.B != _UnusedSub:
                var key_b = to_config_key(_subcommand_cli_name[Self.B]())
                active_subs.append(key_b)
                var sub_entries = List[String]()
                encode_struct_entries(self._b, sub_entries, active_subs)
                entries.append(
                    json_quote(key_b) + ":{" + _join(sub_entries, ",") + "}"
                )
        elif self._active == 3:
            comptime if Self.C != _UnusedSub:
                var key_c = to_config_key(_subcommand_cli_name[Self.C]())
                active_subs.append(key_c)
                var sub_entries = List[String]()
                encode_struct_entries(self._c, sub_entries, active_subs)
                entries.append(
                    json_quote(key_c) + ":{" + _join(sub_entries, ",") + "}"
                )
        elif self._active == 4:
            comptime if Self.D != _UnusedSub:
                var key_d = to_config_key(_subcommand_cli_name[Self.D]())
                active_subs.append(key_d)
                var sub_entries = List[String]()
                encode_struct_entries(self._d, sub_entries, active_subs)
                entries.append(
                    json_quote(key_d) + ":{" + _join(sub_entries, ",") + "}"
                )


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


def _subcommand_entry_json[S: Copyable & Deinitable & Defaultable]() -> String:
    var cli_name = _subcommand_cli_name[S]()
    var about = _subcommand_about[S]()
    var config_key = to_config_key(cli_name)
    var fields = List[String]()
    collect_scope_fields_json[S](fields)
    var subs_json = collect_scope_subcommands_json[S]()
    var sub_req = collect_scope_subcommand_required[S]()
    var parts = List[String]()
    parts.append('"name":' + json_quote(cli_name))
    parts.append('"config_key":' + json_quote(config_key))
    if about.byte_length() > 0:
        parts.append('"about":' + json_quote(about))
    parts.append('"fields":[' + _join(fields, ",") + "]")
    parts.append('"subcommands":' + subs_json)
    parts.append('"subcommand_required":' + ("true" if sub_req else "false"))
    return "{" + _join(parts, ",") + "}"


# ---------------------------------------------------------------------------
# Compile-time reflection schema builder, hydrator, and serializer
# ---------------------------------------------------------------------------


def type_schema_of[T: AnyType]() -> String:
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
    elif T == Float32:
        return '{"kind":"float","bits":"f32"}'
    elif T == Float64:
        return '{"kind":"float","bits":"f64"}'
    elif T == String:
        return '{"kind":"string"}'
    elif T == Optional[String]:
        return '{"kind":"optional","inner":{"kind":"string"}}'
    elif T == Optional[Int]:
        return '{"kind":"optional","inner":{"kind":"int","bits":"isize"}}'
    elif T == Optional[Int64]:
        return '{"kind":"optional","inner":{"kind":"int","bits":"i64"}}'
    elif T == Optional[UInt16]:
        return '{"kind":"optional","inner":{"kind":"int","bits":"u16"}}'
    elif T == Optional[Float64]:
        return '{"kind":"optional","inner":{"kind":"float","bits":"f64"}}'
    elif T == Optional[Bool]:
        return '{"kind":"optional","inner":{"kind":"bool"}}'
    elif T == Optional[List[String]]:
        return '{"kind":"optional","inner":{"kind":"list","inner":{"kind":"string"}}}'
    elif T == Optional[Path]:
        return '{"kind":"optional","inner":{"kind":"path"}}'
    elif T == Optional[Written]:
        return '{"kind":"optional","inner":{"kind":"written"}}'
    elif T == List[String]:
        return '{"kind":"list","inner":{"kind":"string"}}'
    elif T == List[Path]:
        return '{"kind":"list","inner":{"kind":"path"}}'
    elif T == List[Int]:
        return '{"kind":"list","inner":{"kind":"int","bits":"isize"}}'
    elif T == List[UInt16]:
        return '{"kind":"list","inner":{"kind":"int","bits":"u16"}}'
    elif T == List[Float64]:
        return '{"kind":"list","inner":{"kind":"float","bits":"f64"}}'
    elif T == List[Bool]:
        return '{"kind":"list","inner":{"kind":"bool"}}'
    elif T == Dict[String, String]:
        return '{"kind":"map","inner":{"kind":"string"}}'
    elif T == Dict[String, Int]:
        return '{"kind":"map","inner":{"kind":"int","bits":"isize"}}'
    elif T == Dict[String, Float64]:
        return '{"kind":"map","inner":{"kind":"float","bits":"f64"}}'
    elif T == Dict[String, Bool]:
        return '{"kind":"map","inner":{"kind":"bool"}}'
    elif conforms_to(T, ClicType):
        return T._clic_type_schema()
    else:
        var fields = List[String]()
        collect_scope_fields_json[T](fields)
        return '{"kind":"struct","fields":[' + _join(fields, ",") + "]}"


def collect_scope_fields_json[S: AnyType](mut out: List[String]):
    comptime count = reflect[S].field_count()
    comptime for i in range(count):
        comptime F = reflect[S].field_types()[i]
        comptime fname = String(reflect[S].field_names()[i])
        comptime if conforms_to(F, ClicField):
            if not F._clic_is_subcommand():
                var js = F._clic_field_json(fname)
                if js.byte_length() > 0:
                    out.append(js)
        else:
            out.append(
                '{"name":'
                + json_quote(fname)
                + ',"type":'
                + type_schema_of[F]()
                + "}"
            )


def collect_scope_subcommands_json[S: AnyType]() -> String:
    comptime count = reflect[S].field_count()
    comptime for i in range(count):
        comptime F = reflect[S].field_types()[i]
        comptime if conforms_to(F, ClicField):
            if F._clic_is_subcommand():
                return F._clic_subcommands_json()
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
    elif T == Int:
        p.unsafe_bitcast[Int]()[] = Int(doc.as_int(idx))
    elif T == UInt8:
        p.unsafe_bitcast[UInt8]()[] = UInt8(doc.as_int(idx))
    elif T == UInt16:
        p.unsafe_bitcast[UInt16]()[] = UInt16(doc.as_int(idx))
    elif T == UInt32:
        p.unsafe_bitcast[UInt32]()[] = UInt32(doc.as_int(idx))
    elif T == UInt64:
        p.unsafe_bitcast[UInt64]()[] = UInt64(doc.as_int(idx))
    elif T == Float32:
        p.unsafe_bitcast[Float32]()[] = Float32(doc.as_float(idx))
    elif T == Float64:
        p.unsafe_bitcast[Float64]()[] = doc.as_float(idx)
    elif T == String:
        p.unsafe_bitcast[String]()[] = doc.as_string(idx)
    elif T == Optional[String]:
        if doc.is_null(idx):
            p.unsafe_bitcast[Optional[String]]()[] = None
        else:
            p.unsafe_bitcast[Optional[String]]()[] = Optional[String](
                doc.as_string(idx)
            )
    elif T == Optional[Int]:
        if doc.is_null(idx):
            p.unsafe_bitcast[Optional[Int]]()[] = None
        else:
            p.unsafe_bitcast[Optional[Int]]()[] = Optional[Int](
                Int(doc.as_int(idx))
            )
    elif T == Optional[Int64]:
        if doc.is_null(idx):
            p.unsafe_bitcast[Optional[Int64]]()[] = None
        else:
            p.unsafe_bitcast[Optional[Int64]]()[] = Optional[Int64](
                doc.as_int(idx)
            )
    elif T == Optional[UInt16]:
        if doc.is_null(idx):
            p.unsafe_bitcast[Optional[UInt16]]()[] = None
        else:
            p.unsafe_bitcast[Optional[UInt16]]()[] = Optional[UInt16](
                UInt16(doc.as_int(idx))
            )
    elif T == Optional[Float64]:
        if doc.is_null(idx):
            p.unsafe_bitcast[Optional[Float64]]()[] = None
        else:
            p.unsafe_bitcast[Optional[Float64]]()[] = Optional[Float64](
                doc.as_float(idx)
            )
    elif T == Optional[Bool]:
        if doc.is_null(idx):
            p.unsafe_bitcast[Optional[Bool]]()[] = None
        else:
            p.unsafe_bitcast[Optional[Bool]]()[] = Optional[Bool](
                doc.as_bool(idx)
            )
    elif T == Optional[List[String]]:
        if doc.is_null(idx):
            p.unsafe_bitcast[Optional[List[String]]]()[] = None
        else:
            var out = List[String]()
            var n = doc.arr_len(idx)
            for i in range(n):
                out.append(doc.as_string(doc.arr_at(idx, i)))
            p.unsafe_bitcast[Optional[List[String]]]()[] = Optional[
                List[String]
            ](out^)
    elif T == Optional[Path]:
        if doc.is_null(idx):
            p.unsafe_bitcast[Optional[Path]]()[] = None
        else:
            p.unsafe_bitcast[Optional[Path]]()[] = Optional[Path](
                Path(doc.as_string(idx))
            )
    elif T == Optional[Written]:
        if doc.is_null(idx):
            p.unsafe_bitcast[Optional[Written]]()[] = None
        else:
            var w = Written()
            w._clic_decode(doc, idx)
            p.unsafe_bitcast[Optional[Written]]()[] = Optional[Written](w^)
    elif T == List[String]:
        var out = List[String]()
        var n = doc.arr_len(idx)
        for i in range(n):
            out.append(doc.as_string(doc.arr_at(idx, i)))
        p.unsafe_bitcast[List[String]]()[] = out^
    elif T == List[Path]:
        var out = List[Path]()
        var n = doc.arr_len(idx)
        for i in range(n):
            out.append(Path(doc.as_string(doc.arr_at(idx, i))))
        p.unsafe_bitcast[List[Path]]()[] = out^
    elif T == List[Int]:
        var out = List[Int]()
        var n = doc.arr_len(idx)
        for i in range(n):
            out.append(Int(doc.as_int(doc.arr_at(idx, i))))
        p.unsafe_bitcast[List[Int]]()[] = out^
    elif T == List[UInt16]:
        var out = List[UInt16]()
        var n = doc.arr_len(idx)
        for i in range(n):
            out.append(UInt16(doc.as_int(doc.arr_at(idx, i))))
        p.unsafe_bitcast[List[UInt16]]()[] = out^
    elif T == List[Float64]:
        var out = List[Float64]()
        var n = doc.arr_len(idx)
        for i in range(n):
            out.append(doc.as_float(doc.arr_at(idx, i)))
        p.unsafe_bitcast[List[Float64]]()[] = out^
    elif T == List[Bool]:
        var out = List[Bool]()
        var n = doc.arr_len(idx)
        for i in range(n):
            out.append(doc.as_bool(doc.arr_at(idx, i)))
        p.unsafe_bitcast[List[Bool]]()[] = out^
    elif T == Dict[String, String]:
        var out = Dict[String, String]()
        var n = doc.obj_len(idx)
        for i in range(n):
            out[doc.obj_key(idx, i)] = doc.as_string(doc.obj_val(idx, i))
        p.unsafe_bitcast[Dict[String, String]]()[] = out^
    elif T == Dict[String, Int]:
        var out = Dict[String, Int]()
        var n = doc.obj_len(idx)
        for i in range(n):
            out[doc.obj_key(idx, i)] = Int(doc.as_int(doc.obj_val(idx, i)))
        p.unsafe_bitcast[Dict[String, Int]]()[] = out^
    elif T == Dict[String, Float64]:
        var out = Dict[String, Float64]()
        var n = doc.obj_len(idx)
        for i in range(n):
            out[doc.obj_key(idx, i)] = doc.as_float(doc.obj_val(idx, i))
        p.unsafe_bitcast[Dict[String, Float64]]()[] = out^
    elif T == Dict[String, Bool]:
        var out = Dict[String, Bool]()
        var n = doc.obj_len(idx)
        for i in range(n):
            out[doc.obj_key(idx, i)] = doc.as_bool(doc.obj_val(idx, i))
        p.unsafe_bitcast[Dict[String, Bool]]()[] = out^
    elif conforms_to(T, ClicType):
        dst._clic_decode(doc, idx)
    else:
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
    elif T == Float32:
        return String(p.unsafe_bitcast[Float32]()[])
    elif T == Float64:
        return String(p.unsafe_bitcast[Float64]()[])
    elif T == String:
        return json_quote(p.unsafe_bitcast[String]()[])
    elif T == Optional[String]:
        ref opt = p.unsafe_bitcast[Optional[String]]()[]
        return json_quote(opt.value()) if opt else "null"
    elif T == Optional[Int]:
        ref opt = p.unsafe_bitcast[Optional[Int]]()[]
        return String(opt.value()) if opt else "null"
    elif T == Optional[Int64]:
        ref opt = p.unsafe_bitcast[Optional[Int64]]()[]
        return String(opt.value()) if opt else "null"
    elif T == Optional[UInt16]:
        ref opt = p.unsafe_bitcast[Optional[UInt16]]()[]
        return String(opt.value()) if opt else "null"
    elif T == Optional[Float64]:
        ref opt = p.unsafe_bitcast[Optional[Float64]]()[]
        return String(opt.value()) if opt else "null"
    elif T == Optional[Bool]:
        ref opt = p.unsafe_bitcast[Optional[Bool]]()[]
        if not opt:
            return "null"
        return "true" if opt.value() else "false"
    elif T == Optional[List[String]]:
        ref opt = p.unsafe_bitcast[Optional[List[String]]]()[]
        if not opt:
            return "null"
        var parts = List[String]()
        for i in range(len(opt.value())):
            parts.append(json_quote(opt.value()[i]))
        return "[" + _join(parts, ",") + "]"
    elif T == Optional[Path]:
        ref opt = p.unsafe_bitcast[Optional[Path]]()[]
        return json_quote(opt.value().value) if opt else "null"
    elif T == Optional[Written]:
        ref opt = p.unsafe_bitcast[Optional[Written]]()[]
        return opt.value()._clic_encode() if opt else "null"
    elif T == List[String]:
        ref items = p.unsafe_bitcast[List[String]]()[]
        var parts = List[String]()
        for i in range(len(items)):
            parts.append(json_quote(items[i]))
        return "[" + _join(parts, ",") + "]"
    elif T == List[Path]:
        ref items = p.unsafe_bitcast[List[Path]]()[]
        var parts = List[String]()
        for i in range(len(items)):
            parts.append(json_quote(items[i].value))
        return "[" + _join(parts, ",") + "]"
    elif T == List[Int]:
        ref items = p.unsafe_bitcast[List[Int]]()[]
        var parts = List[String]()
        for i in range(len(items)):
            parts.append(String(items[i]))
        return "[" + _join(parts, ",") + "]"
    elif T == List[UInt16]:
        ref items = p.unsafe_bitcast[List[UInt16]]()[]
        var parts = List[String]()
        for i in range(len(items)):
            parts.append(String(items[i]))
        return "[" + _join(parts, ",") + "]"
    elif T == List[Float64]:
        ref items = p.unsafe_bitcast[List[Float64]]()[]
        var parts = List[String]()
        for i in range(len(items)):
            parts.append(String(items[i]))
        return "[" + _join(parts, ",") + "]"
    elif T == List[Bool]:
        ref items = p.unsafe_bitcast[List[Bool]]()[]
        var parts = List[String]()
        for i in range(len(items)):
            parts.append("true" if items[i] else "false")
        return "[" + _join(parts, ",") + "]"
    elif T == Dict[String, String]:
        ref d = p.unsafe_bitcast[Dict[String, String]]()[]
        var parts = List[String]()
        for e in d.items():
            parts.append(json_quote(e.key) + ":" + json_quote(e.value))
        return "{" + _join(parts, ",") + "}"
    elif T == Dict[String, Int]:
        ref d = p.unsafe_bitcast[Dict[String, Int]]()[]
        var parts = List[String]()
        for e in d.items():
            parts.append(json_quote(e.key) + ":" + String(e.value))
        return "{" + _join(parts, ",") + "}"
    elif T == Dict[String, Float64]:
        ref d = p.unsafe_bitcast[Dict[String, Float64]]()[]
        var parts = List[String]()
        for e in d.items():
            parts.append(json_quote(e.key) + ":" + String(e.value))
        return "{" + _join(parts, ",") + "}"
    elif T == Dict[String, Bool]:
        ref d = p.unsafe_bitcast[Dict[String, Bool]]()[]
        var parts = List[String]()
        for e in d.items():
            parts.append(
                json_quote(e.key) + ":" + ("true" if e.value else "false")
            )
        return "{" + _join(parts, ",") + "}"
    elif conforms_to(T, ClicType):
        return val._clic_encode()
    else:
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


def ordered[
    V: Copyable & Deinitable & Defaultable
](named: Map[V], order: Optional[List[String]]) raises -> List[V]:
    """Orders entries from `named` according to `order`, omitting unlisted keys.
    """
    if not order:
        if len(named) > 1:
            var names = _join(named.keys, "`, `")
            raise Error(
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
            raise Error("`" + name + "` is in the order twice")
        if not named.contains(name):
            raise Error(
                "`" + name + "` is in the order, and nothing has that name"
            )
        seen.append(name)
        out.append(named.get(name))
    return out^
