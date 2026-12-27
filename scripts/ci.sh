#!/usr/bin/env bash
# Single-source CI and local verification script for `clic` (Rust, FFI, Python, Mojo).
# Usage:
#   ./scripts/ci.sh           Run standard pull-request checks.
#   ./scripts/ci.sh --full    Run standard checks plus release, stress, and Python 3.11-3.13 matrices.

set -euo pipefail

FULL=0
ALLOW_DIRTY=0
for arg in "$@"; do
  case "$arg" in
    --full) FULL=1 ;;
    --allow-dirty) ALLOW_DIRTY=1 ;;
    *)
      echo "usage: $0 [--full] [--allow-dirty]" >&2
      exit 2
      ;;
  esac
done

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"

step() {
  printf '\n==> %s\n' "$1"
}

step "version-sync"
python3 -c '
import tomllib
ws = tomllib.load(open("Cargo.toml", "rb"))["workspace"]["package"]["version"]
py = tomllib.load(open("bindings/python/pyproject.toml", "rb"))["project"]["version"]
py_lock = next(
    p["version"]
    for p in tomllib.load(open("bindings/python/uv.lock", "rb"))["package"]
    if p["name"] == "x-tangent-lab-clic"
)
mojo = tomllib.load(open("bindings/mojo/pyproject.toml", "rb"))["project"]["version"]
mojo_lock = next(
    p["version"]
    for p in tomllib.load(open("bindings/mojo/uv.lock", "rb"))["package"]
    if p["name"] == "x-tangent-lab-clic-mojo"
)
assert ws == py == py_lock == mojo == mojo_lock, (
    f"version mismatch: Cargo.toml={ws}, python={py}/{py_lock}, mojo={mojo}/{mojo_lock}"
)
print(f"version-sync ok: {ws}")
'

step "llms-full-check"
python3 scripts/build_llms_full.py --check

step "fmt-rust"
cargo fmt --check

FEATURE_MATRIX=(
  ""
  "--all-features"
  "--no-default-features"
  "--no-default-features --features json"
  "--no-default-features --features derive"
  "--no-default-features --features yaml"
  "--no-default-features --features serde"
)

step "clippy (feature matrix)"
for flags in "${FEATURE_MATRIX[@]}"; do
  # shellcheck disable=SC2086
  cargo clippy --workspace --locked $flags --all-targets -- --deny warnings
done

step "rustdoc (-D warnings)"
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --all-features --no-deps --locked

step "test-rust (feature matrix)"
for flags in "${FEATURE_MATRIX[@]}"; do
  # shellcheck disable=SC2086
  cargo test --workspace --locked $flags
done

step "test-examples"
cargo test --examples --locked --all-features

step "test-feature-subsets"
for subset in derive,toml derive,json derive,yaml interactive completions toml,serde; do
  cargo test -p x-tangent-lab-clic --locked --no-default-features --features "$subset"
done

step "test-ffi-no-default"
cargo test -p x-tangent-lab-clic-ffi --locked --no-default-features

step "test-musl"
rustup target add x86_64-unknown-linux-musl
cargo test -p x-tangent-lab-clic --target x86_64-unknown-linux-musl --locked --all-features

step "package-rust"
# Verify tarballs in a clean target dir and drop cached local-registry unpacks
# from earlier runs at the same pre-release version.
rm -rf "${TARGET_DIR}/package-verify" "${CARGO_HOME:-$HOME/.cargo}"/registry/src/-*/x-tangent-lab-clic-*
if [ "$ALLOW_DIRTY" -eq 1 ]; then
  cargo package --workspace --target-dir "${TARGET_DIR}/package-verify" --allow-dirty
else
  cargo package --workspace --target-dir "${TARGET_DIR}/package-verify"
fi

if [ "${CI:-}" = "true" ] || command -v cargo-deny >/dev/null 2>&1; then
  step "cargo-deny"
  cargo deny check
fi

step "build-ffi"
cargo build -p x-tangent-lab-clic-ffi --locked --all-features

step "test-python"
UV_PROJECT_ENVIRONMENT="${TARGET_DIR}/py-venv-default" \
  uv sync --project bindings/python --frozen --no-install-project
UV_PROJECT_ENVIRONMENT="${TARGET_DIR}/py-venv-default" \
  CLIC_FFI_LIB="${TARGET_DIR}/debug/libclic_ffi.so" \
  PYTHONPATH="$ROOT/bindings/python/src" \
  uv run --project bindings/python --no-sync pytest -v bindings/python/tests

step "test-python-wheel (wheel, standalone sdist, editable)"
(
  tmp="$(mktemp -d)"
  trap 'rm -rf "$tmp" "$ROOT/bindings/python/src/clic/libclic_ffi.so" "$ROOT/bindings/python/src/clic/libclic_ffi.dylib"' EXIT
  env -u CLIC_FFI_LIB uv build --wheel --sdist --out-dir "$tmp/dist" bindings/python

  # 1. Pre-built wheel install in an isolated directory.
  uv venv "$tmp/venv-wheel"
  uv pip install --python "$tmp/venv-wheel/bin/python" "$tmp/dist"/x_tangent_lab_clic-*.whl
  (
    cd "$tmp"
    env -u CLIC_FFI_LIB "$tmp/venv-wheel/bin/python" -c \
      "from dataclasses import dataclass; import clic; C = clic.command(name='w')(dataclass(type('C', (), {'__annotations__': {'n': int}, 'n': 7}))); assert C.parse_from(['--n', '9']).value.n == 9"
  )

  # 2. Standalone sdist unpacked and built outside the Git repo.
  mkdir -p "$tmp/sdist-extract"
  tar -xzf "$tmp/dist"/x_tangent_lab_clic-*.tar.gz -C "$tmp/sdist-extract"
  sdist_dir="$(find "$tmp/sdist-extract" -mindepth 1 -maxdepth 1 -type d | head -n 1)"
  uv venv "$tmp/venv-sdist"
  env -u CLIC_FFI_LIB uv pip install --python "$tmp/venv-sdist/bin/python" --no-binary x-tangent-lab-clic "$sdist_dir"
  (
    cd "$tmp"
    env -u CLIC_FFI_LIB "$tmp/venv-sdist/bin/python" -c \
      "from dataclasses import dataclass; import clic; C = clic.command(name='s')(dataclass(type('C', (), {'__annotations__': {'n': int}, 'n': 7}))); assert C.parse_from(['--n', '11']).value.n == 11"
  )

  # 3. Editable install against a throwaway venv using prebuilt libclic_ffi.
  uv venv "$tmp/venv-edit"
  CLIC_FFI_LIB="${TARGET_DIR}/debug/libclic_ffi.so" \
    uv pip install --python "$tmp/venv-edit/bin/python" -e bindings/python
  (
    cd "$tmp"
    env -u CLIC_FFI_LIB "$tmp/venv-edit/bin/python" -c \
      "from dataclasses import dataclass; import clic; C = clic.command(name='e')(dataclass(type('C', (), {'__annotations__': {'n': int}, 'n': 7}))); assert C.parse_from(['--n', '13']).value.n == 13"
  )
)

step "test-mojo"
UV_PROJECT_ENVIRONMENT="${TARGET_DIR}/mojo-venv" \
  uv sync --project bindings/mojo --frozen --no-install-project
UV_PROJECT_ENVIRONMENT="${TARGET_DIR}/mojo-venv" \
  CLIC_FFI_LIB="${TARGET_DIR}/debug/libclic_ffi.so" \
  uv run --project bindings/mojo --no-sync mojo -I bindings/mojo bindings/mojo/tests/test_clic.mojo

step "test-mojo-wheel (wheel, standalone sdist)"
(
  tmp="$(mktemp -d)"
  trap 'rm -rf "$tmp"' EXIT
  env -u CLIC_FFI_LIB uv build --wheel --sdist --out-dir "$tmp/dist" bindings/mojo

  cat > "$tmp/smoke.mojo" << 'EOF'
import clic
from clic import ClicCommand, Command, Opt

@fieldwise_init
struct Smoke(Copyable, Deinitable, Defaultable, ClicCommand):
    var n: Opt[Int, default=7]

    @staticmethod
    def clic_command() -> Command:
        return Command(name="smoke")

def main() raises:
    var args: List[String] = ["--n", "9"]
    var out = clic.parse_from[Smoke](args)
    if not out.is_run() or out.value().n.value != 9:
        raise Error("unexpected Mojo wheel parse result")
EOF

  # 1. Pre-built wheel install in an isolated venv (no -I, no CLIC_FFI_LIB).
  uv venv "$tmp/venv-wheel"
  uv pip install --python "$tmp/venv-wheel/bin/python" mojo-compiler==1.2.0 "$tmp/dist"/x_tangent_lab_clic_mojo-*.whl
  (
    cd "$tmp"
    env -u CLIC_FFI_LIB "$tmp/venv-wheel/bin/mojo" run "$tmp/smoke.mojo"
  )

  # 2. Standalone sdist unpacked and built outside the Git repo.
  mkdir -p "$tmp/sdist-extract"
  tar -xzf "$tmp/dist"/x_tangent_lab_clic_mojo-*.tar.gz -C "$tmp/sdist-extract"
  sdist_dir="$(find "$tmp/sdist-extract" -mindepth 1 -maxdepth 1 -type d | head -n 1)"
  uv venv "$tmp/venv-sdist"
  env -u CLIC_FFI_LIB uv pip install --python "$tmp/venv-sdist/bin/python" mojo-compiler==1.2.0 --no-binary x-tangent-lab-clic-mojo "$sdist_dir"
  (
    cd "$tmp"
    env -u CLIC_FFI_LIB "$tmp/venv-sdist/bin/mojo" run "$tmp/smoke.mojo"
  )
)

if [ "$FULL" -eq 1 ]; then
  step "test-stress-core"
  cargo test --locked --all-features --test scenarios -- --ignored --nocapture

  step "test-stress-ffi"
  cargo test -p x-tangent-lab-clic-ffi --locked --all-features --test stress -- --ignored --nocapture

  step "test-release"
  cargo test --workspace --locked --release --all-features

  step "test-python-versions (3.11, 3.12, 3.13)"
  for py in 3.11 3.12 3.13; do
    UV_PROJECT_ENVIRONMENT="${TARGET_DIR}/py-venv-${py}" \
      uv sync --project bindings/python --python "$py" --frozen --no-install-project
    UV_PROJECT_ENVIRONMENT="${TARGET_DIR}/py-venv-${py}" \
      CLIC_FFI_LIB="${TARGET_DIR}/debug/libclic_ffi.so" \
      PYTHONPATH="$ROOT/bindings/python/src" \
      uv run --project bindings/python --python "$py" --no-sync pytest -v bindings/python/tests
  done
fi
