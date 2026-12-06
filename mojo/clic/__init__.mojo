"""Mojo bindings for `clic`: unified CLI arguments, environment variables,
multi-format configuration files, and TTY-safe interactive prompts driven by
compile-time struct reflection (`std.reflection`) and `libclic_ffi`."""

from std.collections import Dict, List, Optional
from std.reflection import reflect
from std.sys import argv, exit, stderr

from .ffi import ffi_run, ffi_validate
from .json import JsonDoc, json_quote
from .types import (
    EXIT_ERROR,
    EXIT_FAILED,
    EXIT_OK,
    EXIT_USAGE,
    ClicCommand,
    ClicSubcommand,
    Color,
    Command,
    Discover,
    Flatten,
    Format,
    Map,
    Maybe,
    Meta,
    Opt,
    Outcome,
    Path,
    Secret,
    Seq,
    Subcommand,
    SubcommandInfo,
    Verbosity,
    Written,
    _join,
    collect_scope_fields_json,
    collect_scope_subcommand_required,
    collect_scope_subcommands_json,
    decode_struct,
    encode_struct_entries,
    ordered,
    to_kebab_case,
)


def _resolve_command[S: AnyType](override: Optional[Command]) -> Command:
    if override:
        return override.value().copy()
    comptime if conforms_to(S, ClicCommand):
        return S.clic_command()
    return Command()


def _build_command_schema[S: AnyType](cmd: Command) -> String:
    var cmd_name = cmd.name if cmd.name.byte_length() > 0 else to_kebab_case(
        String(reflect[S].name())
    )
    var fields = List[String]()
    collect_scope_fields_json[S](fields)
    var subs_json = collect_scope_subcommands_json[S]()
    var sub_req = collect_scope_subcommand_required[S]()

    var parts = List[String]()
    parts.append('"name":' + json_quote(cmd_name))
    if cmd.version.byte_length() > 0:
        parts.append('"version":' + json_quote(cmd.version))
    if cmd.about.byte_length() > 0:
        parts.append('"about":' + json_quote(cmd.about))
    if cmd.no_env:
        parts.append('"env_prefix":{"mode":"disabled"}')
    elif cmd.env_prefix.byte_length() > 0:
        parts.append(
            '"env_prefix":{"mode":"custom","value":'
            + json_quote(cmd.env_prefix)
            + "}"
        )
    else:
        parts.append('"env_prefix":{"mode":"auto"}')
    parts.append('"strict_env":' + ("true" if cmd.strict_env else "false"))
    parts.append('"discover":' + cmd.discover.to_json())
    if cmd.config_name.byte_length() > 0:
        parts.append('"config_name":' + json_quote(cmd.config_name))
    parts.append('"interactive":' + ("true" if cmd.interactive else "false"))
    parts.append('"overrides":' + json_quote(cmd.overrides))
    parts.append('"meta":' + cmd.meta.to_json())
    parts.append('"fields":[' + _join(fields, ",") + "]")
    parts.append('"subcommands":' + subs_json)
    parts.append('"subcommand_required":' + ("true" if sub_req else "false"))
    return "{" + _join(parts, ",") + "}"


def parse_from[
    S: Copyable & Deinitable & Defaultable
](
    args: List[String],
    env: Dict[String, String] = Dict[String, String](),
    *,
    command: Optional[Command] = None,
    cwd: String = "",
    system_config_dir: String = "",
    mock_prompts: Optional[List[String]] = None,
) raises -> Outcome[S]:
    """Pure, non-exiting parse of `args` and `env` into a reflected Mojo struct `S`.
    """
    var schema = _build_command_schema[S](_resolve_command[S](command))

    var arg_parts = List[String]()
    for i in range(len(args)):
        arg_parts.append(json_quote(args[i]))

    var env_parts = List[String]()
    for e in env.items():
        env_parts.append(
            "[" + json_quote(e.key) + "," + json_quote(e.value) + "]"
        )

    var req_parts = List[String]()
    req_parts.append('"schema":' + schema)
    req_parts.append('"args":[' + _join(arg_parts, ",") + "]")
    req_parts.append('"env":[' + _join(env_parts, ",") + "]")
    req_parts.append('"interactive_tty":false')
    if cwd.byte_length() > 0:
        req_parts.append('"cwd":' + json_quote(cwd))
    if system_config_dir.byte_length() > 0:
        req_parts.append('"system_config_dir":' + json_quote(system_config_dir))
    if mock_prompts:
        var mp_parts = List[String]()
        ref mp = mock_prompts.value()
        for i in range(len(mp)):
            mp_parts.append(json_quote(mp[i]))
        req_parts.append('"mock_prompts":[' + _join(mp_parts, ",") + "]")

    var doc = ffi_run("{" + _join(req_parts, ",") + "}")
    return _decode_outcome[S](doc)


def parse[
    S: Copyable & Deinitable & Defaultable
](*, command: Optional[Command] = None,) raises -> S:
    """Process entrypoint reading `sys.argv[1:]`, process env, and config files;
    handles built-in meta-actions (`--help`, `--version`, `--print-config`, etc.)
    and exits with standardized `clic` exit codes."""
    var schema = _build_command_schema[S](_resolve_command[S](command))

    var raw_args = argv()
    var arg_parts = List[String]()
    for i in range(1, len(raw_args)):
        arg_parts.append(json_quote(String(raw_args[i])))

    var req = (
        '{"schema":'
        + schema
        + ',"args":['
        + _join(arg_parts, ",")
        + '],"use_process_env":true,"interactive_tty":true}'
    )
    var doc = ffi_run(req)
    var r = doc.root
    var status = doc.as_string(doc.get(r, "status"))
    if status == "exit":
        print(doc.as_string(doc.get(r, "stdout")), end="")
        exit(Int32(doc.as_int(doc.get(r, "code"))))
    if status == "error":
        print("error:", doc.as_string(doc.get(r, "message")), file=stderr)
        exit(Int32(doc.as_int(doc.get(r, "exit_code"))))

    var outcome = _decode_outcome[S](doc)
    for i in range(len(outcome.warnings)):
        print(outcome.warnings[i], file=stderr)
    return outcome.value.copy()


def validate[
    S: Copyable & Deinitable & Defaultable
](ref value: S, *, command: Optional[Command] = None,) raises:
    """Validates a directly instantiated Mojo struct `S` against all declarative
    constraints (`min`, `max`, `non_empty`, `choices`) and cross-field relations
    (`conflicts_with`, `requires`)."""
    var schema = _build_command_schema[S](_resolve_command[S](command))
    var entries = List[String]()
    var active_subs = List[String]()
    encode_struct_entries(value, entries, active_subs)
    var sub_parts = List[String]()
    for i in range(len(active_subs)):
        sub_parts.append(json_quote(active_subs[i]))

    var req = (
        '{"schema":'
        + schema
        + ',"values":{'
        + _join(entries, ",")
        + '},"subcommands":['
        + _join(sub_parts, ",")
        + "]}"
    )
    var doc = ffi_validate(req)
    var r = doc.root
    if doc.as_string(doc.get(r, "status")) == "error":
        raise Error(doc.as_string(doc.get(r, "message")))


def _decode_outcome[
    S: Copyable & Deinitable & Defaultable
](doc: JsonDoc,) raises -> Outcome[S]:
    var r = doc.root
    var status = doc.as_string(doc.get(r, "status"))
    if status == "exit":
        return Outcome[S].exit(
            doc.as_string(doc.get(r, "stdout")),
            Int(doc.as_int(doc.get(r, "code"))),
        )
    if status == "error":
        raise Error(doc.as_string(doc.get(r, "message")))

    var active_subs = List[String]()
    if doc.has_key(r, "subcommands"):
        var s_idx = doc.get(r, "subcommands")
        var n = doc.arr_len(s_idx)
        for i in range(n):
            active_subs.append(doc.as_string(doc.arr_at(s_idx, i)))

    var files = List[String]()
    if doc.has_key(r, "files"):
        var f_idx = doc.get(r, "files")
        var n = doc.arr_len(f_idx)
        for i in range(n):
            files.append(doc.as_string(doc.arr_at(f_idx, i)))

    var warnings = List[String]()
    if doc.has_key(r, "warnings"):
        var w_idx = doc.get(r, "warnings")
        var n = doc.arr_len(w_idx)
        for i in range(n):
            warnings.append(doc.as_string(doc.arr_at(w_idx, i)))

    var obj = S()
    decode_struct(obj, doc, doc.get(r, "values"), active_subs)
    return Outcome[S](obj^, files^, warnings^)
