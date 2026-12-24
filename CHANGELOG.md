# Changelog

Notable changes to `clic` across its Rust core, C-ABI bridge, Python bindings, and Mojo bindings.

This project follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and [Semantic Versioning 2.0.0](https://semver.org/).

## [Unreleased]

### Added
- Dual `MIT OR Apache-2.0` licensing, community health files, issue forms, and dependency license policy (`deny.toml`).

## [0.1.0] - 2026-12-24

Initial public pre-release.

### Added
- **Rust core & derive macro:** unified CLI argument, environment variable, multi-format config file (TOML, JSON, optional YAML, pluggable formats), and TTY-safe interactive prompt parsing from a single `#[derive(Clic)]` structure.
- **Provenance & introspection:** origin tracking across every layer, `--print-config`, `--print-config-diff`, `--print-default-config`, `--print-schema` (JSON Schema Draft 2020-12), `--completions` (`bash`, `zsh`, `fish`), and offline programmatic renderers.
- **Validation & ergonomics:** `Secret<T>` with redaction and secret-file loading, option packs (`Verbosity`, `Color`, `Format`), source controls (`no_cli`, `no_config`, `no_env`), compile-time flag collision checks, CLI argument remapping (`remap`), declarative bounds/relations, custom parsers/validators, deprecations, and standardized `clic::exit` codes.
- **C-ABI & language bindings:** versioned `clic_ffi` C-ABI (`include/clic_ffi.h`) with native Python (`@dataclass`) and Mojo (`std.reflection`) bindings featuring CWD-independent library loading and full feature parity.
