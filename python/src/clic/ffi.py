"""Thin `ctypes` loader and JSON transport for `libclic_ffi`."""

from __future__ import annotations

import ctypes
import json
import os
import pathlib
import sys
from typing import Any

_LIB: ctypes.CDLL | None = None


def _lib_filenames() -> tuple[str, ...]:
    if sys.platform == "darwin":
        return ("libclic_ffi.dylib",)
    if sys.platform == "win32":
        return ("clic_ffi.dll", "libclic_ffi.dll")
    return ("libclic_ffi.so",)


def _find_library() -> pathlib.Path:
    env_path = os.environ.get("CLIC_FFI_LIB")
    if env_path:
        p = pathlib.Path(env_path)
        if p.is_file():
            return p
        raise FileNotFoundError(f"CLIC_FFI_LIB points to missing library: {p}")

    names = _lib_filenames()
    here = pathlib.Path(__file__).resolve().parent
    candidates: list[pathlib.Path] = []
    for name in names:
        candidates.append(here / name)

    # Walk upward to locate workspace `target/release` or `target/debug`.
    for parent in (here, *here.parents):
        for profile in ("release", "debug"):
            for name in names:
                candidates.append(parent / "target" / profile / name)

    for candidate in candidates:
        if candidate.is_file():
            return candidate

    raise FileNotFoundError(
        "could not find `libclic_ffi`; build it with `cargo build -p clic-ffi` "
        "or set `CLIC_FFI_LIB` to the shared library path"
    )


def _load_lib() -> ctypes.CDLL:
    global _LIB
    if _LIB is not None:
        return _LIB
    path = _find_library()
    lib = ctypes.CDLL(str(path))
    lib.clic_run.argtypes = [ctypes.c_char_p]
    lib.clic_run.restype = ctypes.c_void_p
    lib.clic_validate.argtypes = [ctypes.c_char_p]
    lib.clic_validate.restype = ctypes.c_void_p
    lib.clic_free.argtypes = [ctypes.c_void_p]
    lib.clic_free.restype = None
    _LIB = lib
    return lib


def _call_json(fn_name: str, payload: dict[str, Any]) -> dict[str, Any]:
    lib = _load_lib()
    fn = getattr(lib, fn_name)
    raw_in = json.dumps(payload).encode("utf-8")
    ptr = fn(raw_in)
    if not ptr:
        raise RuntimeError(f"{fn_name} returned a null pointer")
    try:
        raw_out = ctypes.string_at(ptr).decode("utf-8")
    finally:
        lib.clic_free(ptr)
    result = json.loads(raw_out)
    assert isinstance(result, dict)
    return result


def ffi_run(payload: dict[str, Any]) -> dict[str, Any]:
    return _call_json("clic_run", payload)


def ffi_validate(payload: dict[str, Any]) -> dict[str, Any]:
    return _call_json("clic_validate", payload)
