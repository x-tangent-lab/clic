"""Thin `ctypes` loader, ABI check, and callback hook transport for `libclic_ffi`."""

from __future__ import annotations

import ctypes
import json
import os
import pathlib
import sys
import threading
from typing import Any, Callable
import weakref

EXPECTED_ABI_VERSION = 3

_LIB: ctypes.CDLL | None = None
_LIB_LOCK = threading.Lock()

_WRITE_RESULT_CB = ctypes.CFUNCTYPE(
    None, ctypes.c_void_p, ctypes.c_char_p, ctypes.c_size_t
)
_CLIC_CB = ctypes.CFUNCTYPE(
    None, ctypes.c_void_p, ctypes.c_char_p, _WRITE_RESULT_CB, ctypes.c_void_p
)


class _ClicHooks(ctypes.Structure):
    _fields_ = [
        ("struct_size", ctypes.c_size_t),
        ("user_data", ctypes.c_void_p),
        ("prompt_cb", _CLIC_CB),
        ("format_cb", _CLIC_CB),
        ("validate_cb", _CLIC_CB),
        ("parse_cb", _CLIC_CB),
    ]


def _lib_filenames() -> tuple[str, ...]:
    if sys.platform == "darwin":
        return ("libclic_ffi.dylib",)
    return ("libclic_ffi.so",)


def _find_library() -> pathlib.Path:
    env_path = os.environ.get("CLIC_FFI_LIB")
    if env_path:
        p = pathlib.Path(env_path)
        if p.is_file():
            return p
        raise FileNotFoundError(f"CLIC_FFI_LIB points to missing library: {p}")

    here = pathlib.Path(__file__).resolve().parent
    for name in _lib_filenames():
        candidate = here / name
        if candidate.is_file():
            return candidate

    raise FileNotFoundError(
        "could not find `libclic_ffi` beside the `clic` package; install a built wheel "
        "or build it with `cargo build -p x-tangent-lab-clic-ffi` and set `CLIC_FFI_LIB`"
    )


def _load_lib() -> ctypes.CDLL:
    global _LIB
    if _LIB is not None:
        return _LIB
    with _LIB_LOCK:
        if _LIB is not None:
            return _LIB
        path = _find_library()
        lib = ctypes.CDLL(str(path))
        lib.clic_abi_version.argtypes = []
        lib.clic_abi_version.restype = ctypes.c_uint32
        ver = int(lib.clic_abi_version())
        if ver != EXPECTED_ABI_VERSION:
            raise RuntimeError(
                f"incompatible libclic_ffi ABI version {ver} (expected {EXPECTED_ABI_VERSION})"
            )
        lib.clic_compile_schema.argtypes = [
            ctypes.c_char_p,
            ctypes.POINTER(ctypes.c_void_p),
        ]
        lib.clic_compile_schema.restype = ctypes.c_void_p
        lib.clic_free_schema.argtypes = [ctypes.c_void_p]
        lib.clic_free_schema.restype = None
        lib.clic_run_with_hooks.argtypes = [
            ctypes.c_char_p,
            ctypes.POINTER(_ClicHooks),
        ]
        lib.clic_run_with_hooks.restype = ctypes.c_void_p
        lib.clic_run_compiled.argtypes = [
            ctypes.c_void_p,
            ctypes.c_char_p,
            ctypes.POINTER(_ClicHooks),
        ]
        lib.clic_run_compiled.restype = ctypes.c_void_p
        lib.clic_validate_with_hooks.argtypes = [
            ctypes.c_char_p,
            ctypes.POINTER(_ClicHooks),
        ]
        lib.clic_validate_with_hooks.restype = ctypes.c_void_p
        lib.clic_validate_compiled.argtypes = [
            ctypes.c_void_p,
            ctypes.c_char_p,
            ctypes.POINTER(_ClicHooks),
        ]
        lib.clic_validate_compiled.restype = ctypes.c_void_p
        lib.clic_free.argtypes = [ctypes.c_void_p]
        lib.clic_free.restype = None
        _LIB = lib
        return lib


def _free_schema_handle(lib: ctypes.CDLL, handle: int) -> None:
    if handle:
        lib.clic_free_schema(ctypes.c_void_p(handle))


class CompiledSchema:
    """Opaque compiled `clic-ffi` schema handle released on GC."""

    __slots__ = ("_handle", "_finalizer", "__weakref__")

    def __init__(self, lib: ctypes.CDLL, handle: int) -> None:
        self._handle = handle
        self._finalizer = weakref.finalize(self, _free_schema_handle, lib, handle)

    @property
    def handle(self) -> ctypes.c_void_p:
        return ctypes.c_void_p(self._handle)


def _wrap_callback(
    handler: Callable[[dict[str, Any]], dict[str, Any]] | None,
    pending_exc: list[BaseException],
) -> Any:
    if handler is None:
        return _CLIC_CB()

    def _trampoline(
        _user_data: int,
        req_ptr: bytes,
        write_res: Any,
        rust_ctx: int,
    ) -> None:
        try:
            req = json.loads(req_ptr.decode("utf-8"))
            resp = handler(req)
            raw = json.dumps(resp, allow_nan=False).encode("utf-8")
        except Exception as exc:  # noqa: BLE001
            err_msg = str(exc) or type(exc).__name__
            raw = json.dumps({"err": err_msg}, allow_nan=False).encode("utf-8")
        except BaseException as exc:  # noqa: BLE001
            pending_exc.append(exc)
            raw = json.dumps(
                {"err": f"{type(exc).__name__}: {exc}"}, allow_nan=False
            ).encode("utf-8")
        write_res(rust_ctx, raw, len(raw))

    return _CLIC_CB(_trampoline)


def ffi_compile_schema(
    schema: dict[str, Any],
) -> tuple[CompiledSchema | None, dict[str, Any]]:
    lib = _load_lib()
    raw_in = json.dumps(schema, allow_nan=False).encode("utf-8")
    out_handle = ctypes.c_void_p()
    ptr = lib.clic_compile_schema(raw_in, ctypes.byref(out_handle))
    if not ptr:
        raise RuntimeError("clic_compile_schema returned a null pointer")
    try:
        raw_out = ctypes.string_at(ptr).decode("utf-8")
    finally:
        lib.clic_free(ptr)
    result = json.loads(raw_out)
    assert isinstance(result, dict)
    if result.get("status") == "ok" and out_handle.value:
        return CompiledSchema(lib, int(out_handle.value)), result
    return None, result


def _call_with_hooks(
    fn_name: str,
    payload: dict[str, Any],
    *,
    compiled: CompiledSchema | None = None,
    prompt_handler: Callable[[dict[str, Any]], dict[str, Any]] | None = None,
    format_handler: Callable[[dict[str, Any]], dict[str, Any]] | None = None,
    validate_handler: Callable[[dict[str, Any]], dict[str, Any]] | None = None,
    parse_handler: Callable[[dict[str, Any]], dict[str, Any]] | None = None,
) -> dict[str, Any]:
    lib = _load_lib()
    fn = getattr(lib, fn_name)
    raw_in = json.dumps(payload, allow_nan=False).encode("utf-8")
    pending_exc: list[BaseException] = []
    if (
        prompt_handler is None
        and format_handler is None
        and validate_handler is None
        and parse_handler is None
    ):
        hooks_arg = None
    else:
        p_cb = _wrap_callback(prompt_handler, pending_exc)
        f_cb = _wrap_callback(format_handler, pending_exc)
        v_cb = _wrap_callback(validate_handler, pending_exc)
        pa_cb = _wrap_callback(parse_handler, pending_exc)
        hooks = _ClicHooks(
            struct_size=ctypes.sizeof(_ClicHooks),
            user_data=None,
            prompt_cb=p_cb,
            format_cb=f_cb,
            validate_cb=v_cb,
            parse_cb=pa_cb,
        )
        hooks_arg = ctypes.byref(hooks)
    if compiled is not None:
        ptr = fn(compiled.handle, raw_in, hooks_arg)
    else:
        ptr = fn(raw_in, hooks_arg)
    if not ptr:
        if pending_exc:
            raise pending_exc[0]
        raise RuntimeError(f"{fn_name} returned a null pointer")
    try:
        raw_out = ctypes.string_at(ptr).decode("utf-8")
    finally:
        lib.clic_free(ptr)
    if pending_exc:
        raise pending_exc[0]
    result = json.loads(raw_out)
    assert isinstance(result, dict)
    return result


def ffi_run(
    payload: dict[str, Any],
    *,
    prompt_handler: Callable[[dict[str, Any]], dict[str, Any]] | None = None,
    format_handler: Callable[[dict[str, Any]], dict[str, Any]] | None = None,
    validate_handler: Callable[[dict[str, Any]], dict[str, Any]] | None = None,
    parse_handler: Callable[[dict[str, Any]], dict[str, Any]] | None = None,
) -> dict[str, Any]:
    return _call_with_hooks(
        "clic_run_with_hooks",
        payload,
        prompt_handler=prompt_handler,
        format_handler=format_handler,
        validate_handler=validate_handler,
        parse_handler=parse_handler,
    )


def ffi_run_compiled(
    compiled: CompiledSchema,
    payload: dict[str, Any],
    *,
    prompt_handler: Callable[[dict[str, Any]], dict[str, Any]] | None = None,
    format_handler: Callable[[dict[str, Any]], dict[str, Any]] | None = None,
    validate_handler: Callable[[dict[str, Any]], dict[str, Any]] | None = None,
    parse_handler: Callable[[dict[str, Any]], dict[str, Any]] | None = None,
) -> dict[str, Any]:
    return _call_with_hooks(
        "clic_run_compiled",
        payload,
        compiled=compiled,
        prompt_handler=prompt_handler,
        format_handler=format_handler,
        validate_handler=validate_handler,
        parse_handler=parse_handler,
    )


def ffi_validate(
    payload: dict[str, Any],
    *,
    validate_handler: Callable[[dict[str, Any]], dict[str, Any]] | None = None,
) -> dict[str, Any]:
    return _call_with_hooks(
        "clic_validate_with_hooks",
        payload,
        validate_handler=validate_handler,
    )


def ffi_validate_compiled(
    compiled: CompiledSchema,
    payload: dict[str, Any],
    *,
    validate_handler: Callable[[dict[str, Any]], dict[str, Any]] | None = None,
) -> dict[str, Any]:
    return _call_with_hooks(
        "clic_validate_compiled",
        payload,
        compiled=compiled,
        validate_handler=validate_handler,
    )
