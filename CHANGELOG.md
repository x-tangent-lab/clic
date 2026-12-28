# Changelog

Notable changes to `clic` across its Rust core, C-ABI bridge, Python bindings, and Mojo bindings.

This project follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and [Semantic Versioning 2.0.0](https://semver.org/).

## [Unreleased]

## [0.1.2] - 2026-12-27

### Changed
- **Release workflow:** enable `skip-existing: true` on PyPI publishing steps so partial release re-runs stay idempotent across Python and Mojo packages.
- **README badges:** switch Shields.io badges to canonical extensionless URLs and remove the extra `docs.rs` redirect hop.

## [0.1.1] - 2026-12-27

### Added
- **Mojo PyPI packaging (`x-tangent-lab-clic-mojo`):** platform wheels (`manylinux_2_28_x86_64`, `macosx_11_0_arm64`) and standalone source distributions that install Mojo sources and `libclic_ffi` directly into `mojo`'s default import path (`modular/lib/mojo/clic`) for zero-flag `import clic`.

### Fixed
- **macOS wheel compatibility tags:** tag release macOS wheels as `macosx_11_0_arm64` matching `MACOSX_DEPLOYMENT_TARGET=11.0` instead of the build host SDK version.

## [0.1.0] - 2026-12-25

Initial public pre-release.

### Added
- **Rust core & derive macro:** unified CLI argument, environment variable, multi-format config file (TOML, JSON, optional YAML, pluggable formats), and TTY-safe interactive prompt parsing from a single `#[derive(Clic)]` structure.
- **CLI grammar & scaling:** flag aliases (`alias`, `hidden_alias`, `short_alias`), explicit boolean negations (`negate_short`, `negate_long`), scope-local parent options (`local`), multi-argument flags (`num_args`), exact literal dotted long flags, printable ASCII punctuation short flags, generic conditional tail parsers (`parse_args` + `trigger` with short-cluster rollback), and linear-time `const` schema validation for large schemas.
- **Provenance & introspection:** origin tracking across every layer, `--print-config`, `--print-config-diff`, `--print-default-config`, `--print-schema` (JSON Schema Draft 2020-12), `--completions` (`bash`, `zsh`, `fish`), and offline programmatic renderers.
- **Validation & ergonomics:** `Secret<T>` with redaction and secret-file loading, option packs (`Verbosity`, `Color`, `Format`), source controls (`no_cli`, `no_config`, `no_env`), compile-time flag collision checks, CLI argument remapping (`remap`), declarative bounds/relations, custom parsers/validators, deprecations, and standardized `clic::exit` codes.
- **C-ABI & language bindings:** versioned `clic_ffi` C-ABI (`include/clic_ffi.h`) with native Python (`@dataclass`) and Mojo (`std.reflection`) bindings featuring CWD-independent library loading.
- **Documentation & release hygiene:** dual `MIT OR Apache-2.0` licensing, full specification and guides (`docs/`), agent-readable bundles (`llms.txt`, `llms-full.txt`), 20 full-surface real-world CLI models in the test suite, adversarial fuzzing and multi-threaded stress suites, and `deny.toml` dependency license policy.
