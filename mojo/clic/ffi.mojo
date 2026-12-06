"""Thin `std.ffi.OwnedDLHandle` loader for `libclic_ffi`."""

from std.collections import List
from std.ffi import OwnedDLHandle, c_char
from std.memory import Pointer
from std.os import getenv
from std.os.path import exists

from .json import JsonDoc, parse_json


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
    ]
    for i in range(len(candidates)):
        if exists(candidates[i]):
            return candidates[i]

    raise Error(
        "could not find `libclic_ffi`; build it with `cargo build -p clic-ffi` "
        "or set `CLIC_FFI_LIB` to the shared library path"
    )


def _call_ffi[fn_name: StringLiteral](request_json: String) raises -> JsonDoc:
    var path = _find_lib_path()
    var lib = OwnedDLHandle(path)
    var req = request_json
    var out_ptr = lib.call[fn_name, Pointer[c_char, MutAnyOrigin]](
        req.as_c_string_span().ptr()
    )
    if Int(out_ptr) == 0:
        raise Error("libclic_ffi returned null pointer")
    var out_str = String(unsafe_from_utf8_ptr=out_ptr)
    lib.call["clic_free", NoneType](out_ptr)
    return parse_json(out_str)


def ffi_run(request_json: String) raises -> JsonDoc:
    """Invokes `clic_run` and parses the JSON response."""
    return _call_ffi["clic_run"](request_json)


def ffi_validate(request_json: String) raises -> JsonDoc:
    """Invokes `clic_validate` and parses the JSON response."""
    return _call_ffi["clic_validate"](request_json)
