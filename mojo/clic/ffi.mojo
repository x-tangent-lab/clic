"""Thin `std.ffi.OwnedDLHandle` loader, ABI check, and callback hook transport for `libclic_ffi`."""

from std.benchmark import keep
from std.collections import List
from std.ffi import OwnedDLHandle, c_char
from std.memory import Pointer
from std.os import getenv
from std.os.path import exists

from .json import JsonDoc, parse_json

comptime EXPECTED_ABI_VERSION: UInt32 = 1

comptime WriteResultFn = def(Int, Int, UInt) thin -> None
comptime CallbackFn = def(
    Int, Pointer[c_char, ImmutAnyOrigin], WriteResultFn, Int
) thin -> None


struct ClicHooks(Copyable, Deinitable, ImplicitlyCopyable):
    """C-ABI compatible host callback table matching `clic_ffi::ClicHooks`."""

    var user_data: Int
    var prompt_cb: Int
    var format_cb: Int
    var validate_cb: Int

    def __init__(
        out self,
        user_data: Int = 0,
        prompt_cb: Int = 0,
        format_cb: Int = 0,
        validate_cb: Int = 0,
    ):
        self.user_data = user_data
        self.prompt_cb = prompt_cb
        self.format_cb = format_cb
        self.validate_cb = validate_cb


def fn_ptr_addr(cb: CallbackFn) -> Int:
    """Returns the raw function-pointer address for a `ClicCallback`."""
    var copy = cb
    return Pointer(to=copy).unsafe_bitcast[Int]()[]


def write_callback_json(write_res: WriteResultFn, rust_ctx: Int, resp: String):
    """Writes a UTF-8 JSON response synchronously into Rust's callback buffer.
    """
    write_res(rust_ctx, Int(resp.unsafe_ptr()), UInt(resp.byte_length()))
    keep(resp)


def _find_lib_path() raises -> String:
    var env_path = getenv("CLIC_FFI_LIB")
    if env_path.byte_length() > 0:
        if exists(env_path):
            return env_path
        raise Error("CLIC_FFI_LIB points to missing library: " + env_path)

    var candidates: List[String] = [
        "target/release/libclic_ffi.so",
        "target/debug/libclic_ffi.so",
        "../target/release/libclic_ffi.so",
        "../target/debug/libclic_ffi.so",
        "../../target/release/libclic_ffi.so",
        "../../target/debug/libclic_ffi.so",
        "target/release/libclic_ffi.dylib",
        "target/debug/libclic_ffi.dylib",
        "../target/release/libclic_ffi.dylib",
        "../target/debug/libclic_ffi.dylib",
        "../../target/release/libclic_ffi.dylib",
        "../../target/debug/libclic_ffi.dylib",
    ]
    for i in range(len(candidates)):
        if exists(candidates[i]):
            return candidates[i]

    raise Error(
        "could not find `libclic_ffi`; build it with `cargo build -p clic-ffi` "
        "or set `CLIC_FFI_LIB` to the shared library path"
    )


def _call_ffi[
    fn_name: StringLiteral
](request_json: String, hooks: ClicHooks) raises -> JsonDoc:
    var path = _find_lib_path()
    var lib = OwnedDLHandle(path)
    var ver = lib.call["clic_abi_version", UInt32]()
    if ver != EXPECTED_ABI_VERSION:
        raise Error(
            "incompatible libclic_ffi ABI version "
            + String(ver)
            + " (expected "
            + String(EXPECTED_ABI_VERSION)
            + ")"
        )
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
