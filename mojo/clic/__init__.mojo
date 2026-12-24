"""Mojo bindings for `clic`: unified CLI arguments, environment variables,
multi-format configuration files, and TTY-safe interactive prompts driven by
compile-time struct reflection (`std.reflection`) and `libclic_ffi`."""

from std.benchmark import keep
from std.collections import Dict, List, Optional
from std.ffi import c_char
from std.memory import Pointer
from std.reflection import reflect
from std.sys import argv, exit, stderr

from .ffi import (
    ClicHooks,
    WriteResultFn,
    ffi_run_compiled,
    ffi_validate_compiled,
    fn_ptr_addr,
    write_callback_json,
)
from .json import JsonDoc, json_quote, parse_json
from .types import (
    EXIT_ERROR,
    EXIT_FAILED,
    EXIT_OK,
    EXIT_USAGE,
    ClicCommand,
    ClicError,
    ClicSubcommand,
    ClicValidate,
    ClicVariant,
    Color,
    Command,
    ConfigFormat,
    ConfigLayer,
    Discover,
    Flatten,
    Format,
    FormatParseFn,
    FormatSerializeFn,
    FormatSpec,
    Issue,
    LogLevel,
    Map,
    Maybe,
    Meta,
    MetaFlag,
    Opt,
    Outcome,
    Parsed,
    ParseOptions,
    Path,
    Prompter,
    PrompterSpec,
    PromptIsInteractiveFn,
    PromptLineFn,
    PromptReportErrorFn,
    PromptRequest,
    PromptRequestFn,
    Remap,
    Secret,
    Seq,
    Subcommand,
    SubcommandInfo,
    Tup,
    ValueEnum,
    VariantInfo,
    Verbosity,
    Warning,
    Written,
    _join,
    _remaps_to_json,
    _strings_json,
    _ValidatorRegistry,
    collect_scope_fields_json,
    collect_scope_subcommand_required,
    collect_scope_subcommands_json,
    collect_scope_validators,
    decode_struct,
    encode_struct_entries,
    exit_exited,
    exit_signaled,
    ordered,
    to_kebab_case,
)


struct _HookContext:
    var validators_addr: Int
    var formats_addr: Int
    var prompter_addr: Int

    def __init__(
        out self,
        validators_addr: Int = 0,
        formats_addr: Int = 0,
        prompter_addr: Int = 0,
    ):
        self.validators_addr = validators_addr
        self.formats_addr = formats_addr
        self.prompter_addr = prompter_addr


def _validate_trampoline(
    user_data: Int,
    req_ptr: Pointer[c_char, ImmutAnyOrigin],
    write_res: WriteResultFn,
    rust_ctx: Int,
):
    var resp = String('{"ok":true}')
    try:
        var hctx = Pointer[Int, ImmutAnyOrigin](
            unsafe_from_address=user_data
        ).unsafe_bitcast[_HookContext]()
        var reg = Pointer[Int, ImmutAnyOrigin](
            unsafe_from_address=hctx[].validators_addr
        ).unsafe_bitcast[_ValidatorRegistry]()
        var doc = parse_json(String(unsafe_from_utf8_ptr=req_ptr))
        var r = doc.root
        var vid = doc.as_string(doc.get(r, "id"))
        var val_idx = doc.get(r, "value")
        reg[].invoke(vid, doc, val_idx)
    except e:
        resp = '{"err":' + json_quote(String(e)) + "}"
    write_callback_json(write_res, rust_ctx, resp)


def _parse_trampoline(
    user_data: Int,
    req_ptr: Pointer[c_char, ImmutAnyOrigin],
    write_res: WriteResultFn,
    rust_ctx: Int,
):
    var resp = String()
    try:
        var hctx = Pointer[Int, ImmutAnyOrigin](
            unsafe_from_address=user_data
        ).unsafe_bitcast[_HookContext]()
        var reg = Pointer[Int, ImmutAnyOrigin](
            unsafe_from_address=hctx[].validators_addr
        ).unsafe_bitcast[_ValidatorRegistry]()
        var doc = parse_json(String(unsafe_from_utf8_ptr=req_ptr))
        var r = doc.root
        var pid = doc.as_string(doc.get(r, "id"))
        var raw = doc.as_string(doc.get(r, "value"))
        reg[].invoke_parser(pid, raw)
        resp = '{"ok":' + json_quote(raw) + "}"
    except e:
        resp = '{"err":' + json_quote(String(e)) + "}"
    write_callback_json(write_res, rust_ctx, resp)


def _format_trampoline(
    user_data: Int,
    req_ptr: Pointer[c_char, ImmutAnyOrigin],
    write_res: WriteResultFn,
    rust_ctx: Int,
):
    var resp = String()
    try:
        var hctx = Pointer[Int, ImmutAnyOrigin](
            unsafe_from_address=user_data
        ).unsafe_bitcast[_HookContext]()
        var fmts = Pointer[Int, ImmutAnyOrigin](
            unsafe_from_address=hctx[].formats_addr
        ).unsafe_bitcast[List[FormatSpec]]()
        var doc = parse_json(String(unsafe_from_utf8_ptr=req_ptr))
        var r = doc.root
        var id_str = doc.as_string(doc.get(r, "id"))
        var idx = Int(atol(String(id_str[byte=3:])))
        var op = doc.as_string(doc.get(r, "op")) if doc.has_key(r, "op") else "parse"
        if op == "serialize":
            var table_json = doc.to_json(doc.get(r, "table"))
            var rendered = fmts[][idx].invoke_serialize(table_json)
            resp = '{"ok":' + json_quote(rendered) + "}"
        else:
            var text = doc.as_string(doc.get(r, "text"))
            var name = doc.as_string(doc.get(r, "name"))
            var parsed_json = fmts[][idx].invoke(text, name)
            resp = '{"ok":' + parsed_json + "}"
    except e:
        resp = '{"err":' + json_quote(String(e)) + "}"
    write_callback_json(write_res, rust_ctx, resp)


def _decode_prompt_request(doc: JsonDoc, req_idx: Int) raises -> PromptRequest:
    var prompt = doc.as_string(doc.get(req_idx, "prompt"))
    var label = doc.as_string(doc.get(req_idx, "label"))
    var kind = doc.as_string(doc.get(req_idx, "kind"))
    var path = List[String]()
    var pidx = doc.get(req_idx, "path")
    for i in range(doc.arr_len(pidx)):
        path.append(doc.as_string(doc.arr_at(pidx, i)))
    var choices = List[String]()
    var cidx = doc.get(req_idx, "choices")
    for i in range(doc.arr_len(cidx)):
        choices.append(doc.as_string(doc.arr_at(cidx, i)))
    var default_val: Optional[String] = None
    var didx = doc.get(req_idx, "default")
    if not doc.is_null(didx):
        default_val = Optional[String](doc.as_string(didx))
    var required = doc.as_bool(doc.get(req_idx, "required"))
    var secret = doc.as_bool(doc.get(req_idx, "secret"))
    return PromptRequest(
        prompt^, path^, label^, kind^, choices^, default_val^, required, secret
    )


def _prompt_trampoline(
    user_data: Int,
    req_ptr: Pointer[c_char, ImmutAnyOrigin],
    write_res: WriteResultFn,
    rust_ctx: Int,
):
    var resp = String("{}")
    try:
        var hctx = Pointer[Int, ImmutAnyOrigin](
            unsafe_from_address=user_data
        ).unsafe_bitcast[_HookContext]()
        var pspec = Pointer[Int, ImmutAnyOrigin](
            unsafe_from_address=hctx[].prompter_addr
        ).unsafe_bitcast[PrompterSpec]()
        var doc = parse_json(String(unsafe_from_utf8_ptr=req_ptr))
        var r = doc.root
        var op = doc.as_string(doc.get(r, "op"))
        if op == "is_interactive":
            var ok = pspec[].call_is_interactive()
            resp = '{"ok":' + ("true" if ok else "false") + "}"
        elif op == "prompt_line" or op == "prompt_secret":
            var ans: Optional[String]
            if pspec[].has_structured_prompt() and doc.has_key(r, "request"):
                var preq = _decode_prompt_request(doc, doc.get(r, "request"))
                ans = pspec[].call_prompt(preq)
            elif op == "prompt_line":
                ans = pspec[].call_prompt_line(
                    doc.as_string(doc.get(r, "prompt"))
                )
            else:
                ans = pspec[].call_prompt_secret(
                    doc.as_string(doc.get(r, "prompt"))
                )
            if ans:
                resp = '{"ok":' + json_quote(ans.value()) + "}"
            else:
                resp = '{"ok":null}'
        elif op == "report_error":
            pspec[].call_report_error(doc.as_string(doc.get(r, "message")))
            resp = "{}"
    except e:
        resp = '{"err":' + json_quote(String(e)) + "}"
    write_callback_json(write_res, rust_ctx, resp)


def _resolve_command[S: AnyType](override: Optional[Command]) -> Command:
    if override:
        return override.value().copy()
    comptime if conforms_to(S, ClicCommand):
        return S.clic_command()
    return Command()


def _build_command_schema[
    S: Copyable & Deinitable & Defaultable
](cmd: Command, mut validators: _ValidatorRegistry) -> String:
    var cmd_name = cmd.name if cmd.name.byte_length() > 0 else to_kebab_case(
        String(reflect[S].name())
    )
    var fields = List[String]()
    collect_scope_fields_json[S](fields, validators)
    var subs_json = collect_scope_subcommands_json[S](validators)
    var sub_req = collect_scope_subcommand_required[S]()
    var v_ids = List[String]()
    collect_scope_validators[S](v_ids, validators)

    var parts = List[String]()
    parts.append('"name":' + json_quote(cmd_name))
    if cmd.version.byte_length() > 0:
        parts.append('"version":' + json_quote(cmd.version))
    if cmd.about.byte_length() > 0:
        parts.append('"about":' + json_quote(cmd.about))
    if cmd.before_help.byte_length() > 0:
        parts.append('"before_help":' + json_quote(cmd.before_help))
    if cmd.after_help.byte_length() > 0:
        parts.append('"after_help":' + json_quote(cmd.after_help))
    if cmd.env_prefix.byte_length() > 0:
        parts.append(
            '"env_prefix":{"mode":"custom","value":'
            + json_quote(cmd.env_prefix)
            + "}"
        )
    elif cmd.no_env:
        parts.append('"env_prefix":{"mode":"disabled"}')
    else:
        parts.append('"env_prefix":{"mode":"auto"}')
    if cmd.no_cli:
        parts.append('"no_cli":true')
    if cmd.no_config:
        parts.append('"no_config":true')
    if cmd.no_env:
        parts.append('"no_env":true')
    if len(cmd.remaps) > 0:
        parts.append('"remaps":' + _remaps_to_json(cmd.remaps))
    parts.append('"strict_env":' + ("true" if cmd.strict_env else "false"))
    parts.append('"discover":' + cmd.discover.to_json())
    if len(cmd.config_names) > 0:
        var cn_parts = List[String]()
        for i in range(len(cmd.config_names)):
            cn_parts.append(json_quote(cmd.config_names[i]))
        parts.append('"config_names":[' + _join(cn_parts, ",") + "]")
    elif cmd.config_name.byte_length() > 0:
        parts.append('"config_name":' + json_quote(cmd.config_name))
    parts.append('"interactive":' + ("true" if cmd.interactive else "false"))
    parts.append('"overrides":' + json_quote(cmd.overrides))
    parts.append('"meta":' + cmd.meta.to_json())
    if cmd.redacted:
        parts.append('"redacted":' + json_quote(cmd.redacted.value()))
    if len(v_ids) > 0:
        parts.append('"validators":[' + _join(v_ids, ",") + "]")
    parts.append('"fields":[' + _join(fields, ",") + "]")
    parts.append('"subcommands":' + subs_json)
    parts.append('"subcommand_required":' + ("true" if sub_req else "false"))
    return "{" + _join(parts, ",") + "}"


def _decode_clic_error(doc: JsonDoc) -> ClicError:
    try:
        var r = doc.root
        var kind = doc.as_string(doc.get(r, "kind"))
        var exit_code = Int(doc.as_int(doc.get(r, "exit_code")))
        var message = doc.as_string(doc.get(r, "message"))
        var issues = List[Issue]()
        if doc.has_key(r, "issues"):
            var arr_idx = doc.get(r, "issues")
            var n = doc.arr_len(arr_idx)
            for i in range(n):
                var item = doc.arr_at(arr_idx, i)
                var ikind = doc.as_string(doc.get(item, "kind"))
                var imsg = doc.as_string(doc.get(item, "message"))
                var iorig: Optional[String] = None
                if doc.has_key(item, "origin") and not doc.is_null(
                    doc.get(item, "origin")
                ):
                    iorig = Optional[String](
                        doc.as_string(doc.get(item, "origin"))
                    )
                var iline: Optional[String] = None
                if doc.has_key(item, "line") and not doc.is_null(
                    doc.get(item, "line")
                ):
                    iline = Optional[String](
                        doc.as_string(doc.get(item, "line"))
                    )
                var ipath = List[String]()
                if doc.has_key(item, "path"):
                    var pidx = doc.get(item, "path")
                    for j in range(doc.arr_len(pidx)):
                        ipath.append(doc.as_string(doc.arr_at(pidx, j)))
                issues.append(Issue(ikind^, imsg^, iorig^, ipath^, iline^))
        var help: Optional[String] = None
        if doc.has_key(r, "help") and not doc.is_null(doc.get(r, "help")):
            help = Optional[String](doc.as_string(doc.get(r, "help")))
        return ClicError(kind^, exit_code, message^, issues^, help^)
    except e:
        return ClicError("error", EXIT_ERROR, String(e))


def _decode_outcome[
    S: Copyable & Deinitable & Defaultable
](doc: JsonDoc) -> Outcome[S]:
    try:
        var r = doc.root
        var status = doc.as_string(doc.get(r, "status"))
        if status == "exit":
            return Outcome[S].exit(
                doc.as_string(doc.get(r, "stdout")),
                Int(doc.as_int(doc.get(r, "code"))),
            )
        if status == "error":
            return Outcome[S].error(_decode_clic_error(doc))

        var active_subs = List[String]()
        if doc.has_key(r, "subcommands"):
            var s_idx = doc.get(r, "subcommands")
            for i in range(doc.arr_len(s_idx)):
                active_subs.append(doc.as_string(doc.arr_at(s_idx, i)))

        var files = List[String]()
        if doc.has_key(r, "files"):
            var f_idx = doc.get(r, "files")
            for i in range(doc.arr_len(f_idx)):
                files.append(doc.as_string(doc.arr_at(f_idx, i)))

        var warnings = List[Warning]()
        if doc.has_key(r, "warnings"):
            var w_idx = doc.get(r, "warnings")
            for i in range(doc.arr_len(w_idx)):
                var item = doc.arr_at(w_idx, i)
                var wkind = doc.as_string(doc.get(item, "kind"))
                var wmsg = doc.as_string(doc.get(item, "message"))
                var worig: Optional[String] = None
                if doc.has_key(item, "origin") and not doc.is_null(
                    doc.get(item, "origin")
                ):
                    worig = Optional[String](
                        doc.as_string(doc.get(item, "origin"))
                    )
                var wline: Optional[String] = None
                if doc.has_key(item, "line") and not doc.is_null(
                    doc.get(item, "line")
                ):
                    wline = Optional[String](
                        doc.as_string(doc.get(item, "line"))
                    )
                var wpath = List[String]()
                if doc.has_key(item, "path"):
                    var pidx = doc.get(item, "path")
                    for j in range(doc.arr_len(pidx)):
                        wpath.append(doc.as_string(doc.arr_at(pidx, j)))
                var wfmt = String()
                if doc.has_key(item, "formatted") and not doc.is_null(
                    doc.get(item, "formatted")
                ):
                    wfmt = doc.as_string(doc.get(item, "formatted"))
                warnings.append(
                    Warning(wkind^, wmsg^, worig^, wpath^, wline^, wfmt^)
                )

        var obj = S()
        decode_struct(obj, doc, doc.get(r, "values"), active_subs)
        return Outcome[S](obj^, files^, warnings^)
    except ce:
        return Outcome[S].error(ClicError("error", EXIT_ERROR, String(ce)))


def _run_internal[
    S: Copyable & Deinitable & Defaultable
](
    args: List[String],
    env: Dict[String, String],
    *,
    use_process_env: Bool,
    interactive_tty: Bool,
    command: Optional[Command],
    opts: ParseOptions,
) -> Outcome[S]:
    var validators = _ValidatorRegistry()
    var schema = _build_command_schema[S](
        _resolve_command[S](command), validators
    )

    var arg_parts = List[String]()
    for i in range(len(args)):
        arg_parts.append(json_quote(args[i]))

    var req_parts = List[String]()
    req_parts.append('"args":[' + _join(arg_parts, ",") + "]")
    if use_process_env:
        req_parts.append('"use_process_env":true')
    else:
        var env_parts = List[String]()
        for e in env.items():
            env_parts.append(
                "[" + json_quote(e.key) + "," + json_quote(e.value) + "]"
            )
        req_parts.append('"env":[' + _join(env_parts, ",") + "]")
    req_parts.append(
        '"interactive_tty":' + ("true" if interactive_tty else "false")
    )
    if opts.cwd.byte_length() > 0:
        req_parts.append('"cwd":' + json_quote(opts.cwd))
    if opts.system_config_dir.byte_length() > 0:
        req_parts.append(
            '"system_config_dir":' + json_quote(opts.system_config_dir)
        )
    if opts.default_format.byte_length() > 0:
        req_parts.append('"default_format":' + json_quote(opts.default_format))
    if opts.stdin:
        req_parts.append('"stdin":' + json_quote(opts.stdin.value()))
    if opts.help_width:
        req_parts.append('"help_width":' + String(opts.help_width.value()))
    if len(opts.config_layers) > 0:
        var layer_parts = List[String]()
        for i in range(len(opts.config_layers)):
            layer_parts.append(opts.config_layers[i].to_json())
        req_parts.append('"config_layers":[' + _join(layer_parts, ",") + "]")

    var formats = opts.formats.copy()
    if len(formats) > 0:
        var fmt_descs = List[String]()
        for i in range(len(formats)):
            var exts = List[String]()
            for j in range(len(formats[i].extensions)):
                exts.append(json_quote(formats[i].extensions[j]))
            var desc_parts = List[String]()
            desc_parts.append('"id":"fmt' + String(i) + '"')
            desc_parts.append('"extensions":[' + _join(exts, ",") + "]")
            if formats[i].can_serialize():
                desc_parts.append('"can_serialize":true')
            fmt_descs.append("{" + _join(desc_parts, ",") + "}")
        req_parts.append('"custom_formats":[' + _join(fmt_descs, ",") + "]")

    var has_prompter = Bool(opts.prompter)
    var prompter_storage = PrompterSpec()
    if has_prompter:
        prompter_storage = opts.prompter.value().copy()
        req_parts.append('"custom_prompter":true')
    elif opts.mock_prompts:
        var mp_parts = List[String]()
        ref mp = opts.mock_prompts.value()
        for i in range(len(mp)):
            if mp[i]:
                mp_parts.append(json_quote(mp[i].value()))
            else:
                mp_parts.append("null")
        req_parts.append('"mock_prompts":[' + _join(mp_parts, ",") + "]")

    var hctx = _HookContext(
        validators_addr=Int(Pointer(to=validators)),
        formats_addr=Int(Pointer(to=formats)),
        prompter_addr=Int(Pointer(to=prompter_storage)),
    )
    var hooks = ClicHooks(
        user_data=Int(Pointer(to=hctx)),
        prompt_cb=fn_ptr_addr(_prompt_trampoline) if has_prompter else 0,
        format_cb=fn_ptr_addr(_format_trampoline) if len(formats) > 0 else 0,
        validate_cb=fn_ptr_addr(_validate_trampoline) if len(validators.fns)
        > 0 else 0,
        parse_cb=fn_ptr_addr(_parse_trampoline) if len(validators.parse_fns)
        > 0 else 0,
    )

    var doc: JsonDoc
    try:
        doc = ffi_run_compiled(schema, "{" + _join(req_parts, ",") + "}", hooks)
    except e:
        keep(hctx)
        keep(validators)
        keep(formats)
        keep(prompter_storage)
        return Outcome[S].error(ClicError("error", EXIT_ERROR, String(e)))

    keep(hctx)
    keep(validators)
    keep(formats)
    keep(prompter_storage)
    return _decode_outcome[S](doc)


def parse_from[
    S: Copyable & Deinitable & Defaultable
](
    args: List[String],
    env: Dict[String, String] = Dict[String, String](),
    *,
    command: Optional[Command] = None,
    options: ParseOptions = ParseOptions(),
    cwd: String = "",
    system_config_dir: String = "",
    mock_prompts: Optional[List[Optional[String]]] = None,
) -> Outcome[S]:
    """Pure, non-exiting parse of `args` and `env` into a reflected Mojo struct
    `S`, returning `Outcome[S]` (`is_run()`, `is_exit()`, or `is_err()`)."""
    var opts = options.copy()
    if cwd.byte_length() > 0:
        opts.cwd = cwd
    if system_config_dir.byte_length() > 0:
        opts.system_config_dir = system_config_dir
    if mock_prompts:
        opts.mock_prompts = mock_prompts.copy()
        opts.prompter = None
    return _run_internal[S](
        args,
        env,
        use_process_env=False,
        interactive_tty=False,
        command=command,
        opts=opts,
    )


def parse_from[
    S: Copyable & Deinitable & Defaultable
](
    args: List[String],
    env: Dict[String, String] = Dict[String, String](),
    *,
    command: Optional[Command] = None,
    options: ParseOptions = ParseOptions(),
    cwd: String = "",
    system_config_dir: String = "",
    var mock_prompts: List[String],
) -> Outcome[S]:
    """Convenience overload accepting a plain `List[String]` for `mock_prompts`."""
    var wrapped = List[Optional[String]]()
    for i in range(len(mock_prompts)):
        wrapped.append(Optional[String](mock_prompts[i]))
    return parse_from[S](
        args,
        env,
        command=command,
        options=options,
        cwd=cwd,
        system_config_dir=system_config_dir,
        mock_prompts=Optional[List[Optional[String]]](wrapped^),
    )


def parse_details[
    S: Copyable & Deinitable & Defaultable
](
    *,
    command: Optional[Command] = None,
    options: ParseOptions = ParseOptions(),
) -> Parsed[S]:
    """Process entrypoint returning `Parsed[S]` (`value`, `files`, `warnings`);
    handles built-in meta-actions (`--help`, `--version`, `--print-config`, etc.)
    and exits with standardized `clic` exit codes."""
    var raw_args = argv()
    var args = List[String]()
    for i in range(1, len(raw_args)):
        args.append(String(raw_args[i]))

    var out = _run_internal[S](
        args,
        Dict[String, String](),
        use_process_env=True,
        interactive_tty=True,
        command=command,
        opts=options,
    )
    if out.is_exit():
        print(out.stdout, end="")
        exit(Int32(out.code))
    if out.is_err():
        print("error:", out.err.message, file=stderr)
        if out.err.help:
            var help_text = out.err.help.value()
            if help_text.endswith("\n"):
                print("\n" + help_text, end="", file=stderr)
            else:
                print("\n" + help_text, file=stderr)
        exit(Int32(out.err.exit_code))
    for i in range(len(out.warnings)):
        print(out.warnings[i], file=stderr)
    return Parsed[S](out.value().copy(), out.files.copy(), out.warnings.copy())


def parse[
    S: Copyable & Deinitable & Defaultable
](
    *,
    command: Optional[Command] = None,
    options: ParseOptions = ParseOptions(),
) -> S:
    """Process entrypoint reading `sys.argv[1:]`, process env, and config files;
    handles built-in meta-actions and exits with standardized `clic` exit codes.
    """
    return parse_details[S](command=command, options=options).value.copy()


def check[
    S: Copyable & Deinitable & Defaultable
](ref value: S, *, command: Optional[Command] = None,) -> Optional[ClicError]:
    """Non-throwing validation of a directly instantiated Mojo struct `S`,
    returning `Optional[ClicError]` with structured `kind`, `exit_code`, and `issues`.
    """
    var validators = _ValidatorRegistry()
    var schema = _build_command_schema[S](
        _resolve_command[S](command), validators
    )
    var entries = List[String]()
    var active_subs = List[String]()
    encode_struct_entries(value, entries, active_subs)
    var sub_parts = List[String]()
    for i in range(len(active_subs)):
        sub_parts.append(json_quote(active_subs[i]))

    var req = (
        '{"values":{'
        + _join(entries, ",")
        + '},"subcommands":['
        + _join(sub_parts, ",")
        + "]}"
    )

    var hctx = _HookContext(validators_addr=Int(Pointer(to=validators)))
    var hooks = ClicHooks(
        user_data=Int(Pointer(to=hctx)),
        validate_cb=fn_ptr_addr(_validate_trampoline) if len(validators.fns)
        > 0 else 0,
    )
    var doc: JsonDoc
    try:
        doc = ffi_validate_compiled(schema, req, hooks)
    except e:
        keep(hctx)
        keep(validators)
        return Optional[ClicError](ClicError("error", EXIT_ERROR, String(e)))

    keep(hctx)
    keep(validators)
    try:
        if doc.as_string(doc.get(doc.root, "status")) == "error":
            return Optional[ClicError](_decode_clic_error(doc))
    except e:
        return Optional[ClicError](ClicError("error", EXIT_ERROR, String(e)))
    return None


def validate[
    S: Copyable & Deinitable & Defaultable
](ref value: S, *, command: Optional[Command] = None,) raises ClicError:
    """Validates a directly instantiated Mojo struct `S` against all declarative
    constraints, enum variants, cross-field relations, and custom field validators,
    raising typed `ClicError` if any issues are found."""
    var err = check(value, command=command)
    if err:
        raise err.value().copy()
