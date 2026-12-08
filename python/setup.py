"""Setuptools build script that bundles `libclic_ffi` into platform wheels."""

from __future__ import annotations

import os
import pathlib
import shutil
import subprocess
import sys

from setuptools import setup
from setuptools.command.build_py import build_py as _build_py

try:
    from setuptools.command.bdist_wheel import bdist_wheel as _bdist_wheel
except ImportError:  # pragma: no cover - setuptools < 70.1 fallback
    from wheel.bdist_wheel import bdist_wheel as _bdist_wheel  # type: ignore[no-redef]


def _lib_filename() -> str:
    return "libclic_ffi.dylib" if sys.platform == "darwin" else "libclic_ffi.so"


def _resolve_or_build_ffi() -> pathlib.Path:
    prebuilt = os.environ.get("CLIC_FFI_LIB")
    if prebuilt:
        path = pathlib.Path(prebuilt)
        if not path.is_file():
            raise FileNotFoundError(f"CLIC_FFI_LIB points to missing library: {path}")
        return path

    workspace_root = pathlib.Path(__file__).resolve().parent.parent
    manifest = workspace_root / "Cargo.toml"
    if not manifest.is_file():
        raise FileNotFoundError(
            "cannot build `libclic_ffi`: workspace Cargo.toml not found and CLIC_FFI_LIB is unset"
        )

    cargo = shutil.which("cargo")
    if cargo is None:
        home_cargo = pathlib.Path.home() / ".cargo" / "bin" / "cargo"
        cargo = str(home_cargo) if home_cargo.is_file() else "cargo"

    subprocess.run(
        [
            cargo,
            "build",
            "-p",
            "clic-ffi",
            "--release",
            "--locked",
            "--all-features",
            "--manifest-path",
            str(manifest),
        ],
        check=True,
    )
    target_dir = pathlib.Path(
        os.environ.get("CARGO_TARGET_DIR", str(workspace_root / "target"))
    )
    built = target_dir / "release" / _lib_filename()
    if not built.is_file():
        raise FileNotFoundError(f"expected built shared library at {built}")
    return built


class _BuildPy(_build_py):
    def run(self) -> None:
        super().run()
        if getattr(self, "editable_mode", False):
            return
        lib_src = _resolve_or_build_ffi()
        dest_dir = pathlib.Path(self.build_lib) / "clic"
        dest_dir.mkdir(parents=True, exist_ok=True)
        shutil.copy2(lib_src, dest_dir / _lib_filename())


class _BdistWheel(_bdist_wheel):
    def finalize_options(self) -> None:
        super().finalize_options()
        self.root_is_pure = False

    def get_tag(self) -> tuple[str, str, str]:
        _, _, plat = super().get_tag()
        return ("py3", "none", plat)


setup(cmdclass={"build_py": _BuildPy, "bdist_wheel": _BdistWheel})
