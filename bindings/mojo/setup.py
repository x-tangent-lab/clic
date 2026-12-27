"""Setuptools build script that bundles Mojo sources and `libclic_ffi` into
platform wheels and standalone source distributions (`sdist`)."""

from __future__ import annotations

import os
import pathlib
import shutil
import subprocess
import sys

from setuptools import Distribution, setup
from setuptools.command.build_py import build_py as _build_py
from setuptools.command.sdist import sdist as _sdist

try:
    from setuptools.command.bdist_wheel import bdist_wheel as _bdist_wheel
except ImportError:  # pragma: no cover - setuptools < 70.1 fallback
    from wheel.bdist_wheel import bdist_wheel as _bdist_wheel  # type: ignore[no-redef]


_RUST_SDIST_FILES = ("Cargo.toml", "Cargo.lock", "README.md", "LICENSE-MIT", "LICENSE-APACHE")
_RUST_SDIST_DIRS = ("crates",)
_RUST_IGNORE = shutil.ignore_patterns(
    "target", ".git", "__pycache__", "*.pyc", "*.so", "*.dylib", "*.a"
)


def _lib_filename() -> str:
    return "libclic_ffi.dylib" if sys.platform == "darwin" else "libclic_ffi.so"


def _find_rust_manifest() -> pathlib.Path | None:
    pkg_root = pathlib.Path(__file__).resolve().parent
    for candidate in (
        pkg_root / "_rust_src" / "Cargo.toml",
        pkg_root.parent.parent / "Cargo.toml",
    ):
        if candidate.is_file():
            return candidate
    return None


def _resolve_or_build_ffi() -> pathlib.Path:
    prebuilt = os.environ.get("CLIC_FFI_LIB")
    if prebuilt:
        path = pathlib.Path(prebuilt)
        if not path.is_file():
            raise FileNotFoundError(f"CLIC_FFI_LIB points to missing library: {path}")
        return path

    manifest = _find_rust_manifest()
    if manifest is None:
        raise FileNotFoundError(
            "cannot build `libclic_ffi`: Rust workspace Cargo.toml not found and CLIC_FFI_LIB is unset"
        )

    cargo = shutil.which("cargo")
    if cargo is None:
        home_cargo = pathlib.Path.home() / ".cargo" / "bin" / "cargo"
        cargo = str(home_cargo) if home_cargo.is_file() else "cargo"

    target_dir = pathlib.Path(
        os.environ.get("CARGO_TARGET_DIR", str(manifest.parent / "target"))
    )
    subprocess.run(
        [
            cargo,
            "build",
            "-p",
            "x-tangent-lab-clic-ffi",
            "--release",
            "--locked",
            "--all-features",
            "--manifest-path",
            str(manifest),
            "--target-dir",
            str(target_dir),
        ],
        check=True,
    )
    built = target_dir / "release" / _lib_filename()
    if not built.is_file():
        raise FileNotFoundError(f"expected built shared library at {built}")
    return built


class _BuildPy(_build_py):
    def _dest_dir(self) -> pathlib.Path:
        return pathlib.Path(self.build_lib) / "modular" / "lib" / "mojo" / "clic"

    def _mojo_sources(self) -> list[pathlib.Path]:
        mojo_src = pathlib.Path(__file__).resolve().parent / "clic"
        sources = sorted(mojo_src.glob("*.mojo"))
        if not sources:
            raise FileNotFoundError(f"no `.mojo` source files found in {mojo_src}")
        return sources

    def run(self) -> None:
        super().run()
        dest_dir = self._dest_dir()
        dest_dir.mkdir(parents=True, exist_ok=True)
        for src_file in self._mojo_sources():
            shutil.copy2(src_file, dest_dir / src_file.name)
        lib_src = _resolve_or_build_ffi()
        dest_lib = dest_dir / _lib_filename()
        if lib_src.resolve() != dest_lib.resolve():
            shutil.copy2(lib_src, dest_lib)

    def get_outputs(self, include_bytecode: int = 1) -> list[str]:
        outputs = list(super().get_outputs(include_bytecode=include_bytecode))
        dest_dir = self._dest_dir()
        for src_file in self._mojo_sources():
            outputs.append(str(dest_dir / src_file.name))
        outputs.append(str(dest_dir / _lib_filename()))
        return outputs


class _Sdist(_sdist):
    def make_release_tree(self, base_dir: str, files: list[str]) -> None:
        super().make_release_tree(base_dir, files)
        pkg_root = pathlib.Path(__file__).resolve().parent
        mojo_dest = pathlib.Path(base_dir) / "clic"
        mojo_dest.mkdir(parents=True, exist_ok=True)
        for src_file in sorted((pkg_root / "clic").glob("*.mojo")):
            shutil.copy2(src_file, mojo_dest / src_file.name)

        manifest = _find_rust_manifest()
        if manifest is None:
            return
        rust_root = manifest.parent
        dest_root = pathlib.Path(base_dir) / "_rust_src"
        dest_root.mkdir(parents=True, exist_ok=True)
        for fname in _RUST_SDIST_FILES:
            src_file = rust_root / fname
            if src_file.is_file():
                shutil.copy2(src_file, dest_root / fname)
        for dname in _RUST_SDIST_DIRS:
            src_dir = rust_root / dname
            if src_dir.is_dir():
                shutil.copytree(
                    src_dir,
                    dest_root / dname,
                    ignore=_RUST_IGNORE,
                    dirs_exist_ok=True,
                )


class _BinaryDistribution(Distribution):
    """Force platlib wheel layout and ensure `build_py` runs with no Python packages."""

    def has_ext_modules(self) -> bool:
        return True

    def has_pure_modules(self) -> bool:
        return True


class _BdistWheel(_bdist_wheel):
    def finalize_options(self) -> None:
        super().finalize_options()
        self.root_is_pure = False

    def get_tag(self) -> tuple[str, str, str]:
        _, _, plat = super().get_tag()
        return ("py3", "none", plat)


setup(
    packages=[],
    distclass=_BinaryDistribution,
    cmdclass={"build_py": _BuildPy, "bdist_wheel": _BdistWheel, "sdist": _Sdist},
)
