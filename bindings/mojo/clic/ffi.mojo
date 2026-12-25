"""Cached `std.ffi.OwnedDLHandle` loader, executable/static symbol resolution,
ABI check, and callback hook transport for `libclic_ffi`."""

from std.benchmark import keep
from std.collections import List, Optional
from std.ffi import OwnedDLHandle, _Global, c_char, c_int, external_call
from std.memory import Pointer
from std.os import getenv
from std.os.path import dirname, exists
from std.reflection import source_location
from std.sys.info import CompilationTarget, size_of

from .json import JsonDoc, parse_json

comptime EXPECTED_ABI_VERSION: UInt32 = 3

comptime WriteResultFn = def(Int, Int, UInt) thin -> None
comptime CallbackFn = def(
    Int, Pointer[c_char, ImmutAnyOrigin], WriteResultFn, Int
) thin -> None


struct ClicHooks(Copyable, Deinitable, ImplicitlyCopyable):
    """C-ABI compatible host callback table matching `clic_ffi::ClicHooks`."""

    var struct_size: UInt
    var user_data: Int
    var prompt_cb: Int
    var format_cb: Int
    var validate_cb: Int
    var parse_cb: Int

    def __init__(
        out self,
        user_data: Int = 0,
        prompt_cb: Int = 0,
        format_cb: Int = 0,
        validate_cb: Int = 0,
        parse_cb: Int = 0,
    ):
        self.struct_size = UInt(size_of[Self]())
        self.user_data = user_data
        self.prompt_cb = prompt_cb
        self.format_cb = format_cb
        self.validate_cb = validate_cb
        self.parse_cb = parse_cb


def fn_ptr_addr(cb: CallbackFn) -> Int:
    """Returns the raw function-pointer address for a `ClicCallback`."""
    var copy = cb
    return Pointer(to=copy).unsafe_bitcast[Int]()[]


def write_callback_json(write_res: WriteResultFn, rust_ctx: Int, resp: String):
    """Writes a UTF-8 JSON response synchronously into Rust's callback buffer.
    """
    write_res(rust_ctx, Int(resp.unsafe_ptr()), UInt(resp.byte_length()))
    keep(resp)


def _current_executable_path() -> String:
    """Returns the running executable's path without touching CWD."""
    comptime if CompilationTarget.is_linux():
        var buf = List[UInt8](length=4096, fill=0)
        var proc_exe = String("/proc/self/exe")
        var n = external_call["readlink", Int](
            proc_exe.as_c_string_span().ptr(),
            buf.unsafe_ptr(),
            4095,
        )
        keep(proc_exe)
        if n > 0:
            buf.resize(n, 0)
            return String(unsafe_from_utf8=Span(buf))
        return String()
    elif CompilationTarget.is_macos():
        var buf = List[UInt8](length=4096, fill=0)
        var sz = UInt32(4096)
        var rc = external_call["_NSGetExecutablePath", c_int](
            buf.unsafe_ptr(),
            Pointer(to=sz),
        )
        if rc == 0:
            var length = 0
            while length < len(buf) and buf[length] != 0:
                length += 1
            buf.resize(length, 0)
            return String(unsafe_from_utf8=Span(buf))
        return String()
    else:
        return String()


def _check_dir_for_lib(dir_path: String) -> String:
    if dir_path.byte_length() == 0 or Int(dir_path.as_bytes()[0]) != ord("/"):
        return String()
    var candidates: List[String] = [
        dir_path + "/libclic_ffi.so",
        dir_path + "/libclic_ffi.dylib",
    ]
    for i in range(len(candidates)):
        if exists(candidates[i]):
            return candidates[i]
    return String()


def _find_lib_path(env_path: String) raises -> String:
    """Resolves `libclic_ffi` from `CLIC_FFI_LIB`, executable-relative dirs, or
    the `clic` package directory (never CWD or ancestor `target/`)."""
    if env_path.byte_length() > 0:
        if exists(env_path):
            return env_path
        raise Error("CLIC_FFI_LIB points to missing library: " + env_path)

    var exe_path = _current_executable_path()
    if exe_path.byte_length() > 0:
        var exe_dir = dirname(exe_path)
        var beside_exe = _check_dir_for_lib(exe_dir)
        if beside_exe.byte_length() > 0:
            return beside_exe
        var parent_dir = dirname(exe_dir)
        if parent_dir.byte_length() > 0:
            var beside_lib = _check_dir_for_lib(parent_dir + "/lib")
            if beside_lib.byte_length() > 0:
                return beside_lib

    var pkg_dir = dirname(String(source_location().file_name()))
    var beside_pkg = _check_dir_for_lib(pkg_dir)
    if beside_pkg.byte_length() > 0:
        return beside_pkg

    raise Error(
        "could not find `libclic_ffi`; build it with `cargo build -p x-tangent-lab-clic-ffi` "
        "and set `CLIC_FFI_LIB`, link `libclic_ffi.a` statically, or place "
        "`libclic_ffi.{so,dylib}` beside the binary or `clic` Mojo package"
    )


def _verify_abi(lib: OwnedDLHandle) raises:
    var ver = lib.call["clic_abi_version", UInt32]()
    if ver != EXPECTED_ABI_VERSION:
        raise Error(
            "incompatible libclic_ffi ABI version "
            + String(ver)
            + " (expected "
            + String(EXPECTED_ABI_VERSION)
            + ")"
        )


def _open_lib(env_path: String) raises -> OwnedDLHandle:
    if env_path.byte_length() > 0:
        var path = _find_lib_path(env_path)
        var lib = OwnedDLHandle(path)
        _verify_abi(lib)
        return lib^

    # Support statically linked `libclic_ffi.a` or preloaded/rpath symbols in
    # the running executable before searching the filesystem.
    try:
        var self_lib = OwnedDLHandle()
        if Bool(self_lib.get_symbol[Int]("clic_abi_version")):
            _verify_abi(self_lib)
            return self_lib^
    except:
        pass

    var path = _find_lib_path(env_path)
    var lib = OwnedDLHandle(path)
    _verify_abi(lib)
    return lib^


struct _LibCache(Movable):
    var loaded: Bool
    var env_key: String
    var handle: Optional[OwnedDLHandle]

    def __init__(out self):
        self.loaded = False
        self.env_key = String()
        self.handle = None


def _init_lib_cache() -> _LibCache:
    return _LibCache()


comptime _CACHED_LIB = _Global["clic_ffi_lib_cache", _init_lib_cache]


def _ensure_cached_lib() raises -> Pointer[_LibCache, MutAnyOrigin]:
    var cache = _CACHED_LIB.get_or_create_ptr()
    var cur_env = getenv("CLIC_FFI_LIB")
    if not cache[].loaded or cache[].env_key != cur_env:
        var lib = _open_lib(cur_env)
        cache[].handle = Optional[OwnedDLHandle](lib^)
        cache[].env_key = cur_env^
        cache[].loaded = True
    return cache.unsafe_origin_cast[MutAnyOrigin]()


def _call_ffi[
    fn_name: StringLiteral
](request_json: String, hooks: ClicHooks) raises -> JsonDoc:
    var cache = _ensure_cached_lib()
    ref lib = cache[].handle.value()
    var req = request_json
    var local_hooks = hooks
    var out_ptr = lib.call[fn_name, Pointer[c_char, MutAnyOrigin]](
        req.as_c_string_span().ptr(),
        Pointer(to=local_hooks),
    )
    keep(req)
    keep(local_hooks)
    if Int(out_ptr) == 0:
        raise Error("libclic_ffi returned null pointer")
    var out_str = String(unsafe_from_utf8_ptr=out_ptr)
    lib.call["clic_free", NoneType](out_ptr)
    return parse_json(out_str)


def _call_ffi_compiled[
    fn_name: StringLiteral
](schema_json: String, request_json: String, hooks: ClicHooks) raises -> JsonDoc:
    var cache = _ensure_cached_lib()
    ref lib = cache[].handle.value()
    var sch = schema_json
    var handle: Int = 0
    var comp_ptr = lib.call[
        "clic_compile_schema", Pointer[c_char, MutAnyOrigin]
    ](
        sch.as_c_string_span().ptr(),
        Pointer(to=handle),
    )
    keep(sch)
    if Int(comp_ptr) == 0:
        if handle != 0:
            lib.call["clic_free_schema", NoneType](handle)
        raise Error("clic_compile_schema returned null pointer")
    var comp_str = String(unsafe_from_utf8_ptr=comp_ptr)
    lib.call["clic_free", NoneType](comp_ptr)
    if handle == 0:
        return parse_json(comp_str)

    var req = request_json
    var local_hooks = hooks
    var out_ptr = lib.call[fn_name, Pointer[c_char, MutAnyOrigin]](
        handle,
        req.as_c_string_span().ptr(),
        Pointer(to=local_hooks),
    )
    keep(req)
    keep(local_hooks)
    lib.call["clic_free_schema", NoneType](handle)
    if Int(out_ptr) == 0:
        raise Error("libclic_ffi returned null pointer")
    var out_str = String(unsafe_from_utf8_ptr=out_ptr)
    lib.call["clic_free", NoneType](out_ptr)
    return parse_json(out_str)


def ffi_run_compiled(
    schema_json: String,
    request_json: String,
    hooks: ClicHooks = ClicHooks(),
) raises -> JsonDoc:
    """Compiles `schema_json` via `clic_compile_schema`, executes
    `clic_run_compiled`, and frees the handle."""
    return _call_ffi_compiled["clic_run_compiled"](
        schema_json, request_json, hooks
    )


def ffi_validate_compiled(
    schema_json: String,
    request_json: String,
    hooks: ClicHooks = ClicHooks(),
) raises -> JsonDoc:
    """Compiles `schema_json` via `clic_compile_schema`, executes
    `clic_validate_compiled`, and frees the handle."""
    return _call_ffi_compiled["clic_validate_compiled"](
        schema_json, request_json, hooks
    )


def ffi_run(
    request_json: String, hooks: ClicHooks = ClicHooks()
) raises -> JsonDoc:
    """Invokes `clic_run_with_hooks` and parses the JSON response."""
    return _call_ffi["clic_run_with_hooks"](request_json, hooks)


def ffi_validate(
    request_json: String, hooks: ClicHooks = ClicHooks()
) raises -> JsonDoc:
    """Invokes `clic_validate_with_hooks` and parses the JSON response."""
    return _call_ffi["clic_validate_with_hooks"](request_json, hooks)
