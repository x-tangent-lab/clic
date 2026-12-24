# Governance

Scope: ownership, decision authority, contribution mode, licensing, and versioning policy for `clic`.

## Maintainers and Decision Authority

`clic` is maintained by `x-tangent-lab`. Maintainers own architecture, scope boundaries, API stability, security response, and releases.

## Contribution Mode

`clic` operates in **`issues-only`** mode: source code is open and public issue reporting is welcome, while code changes are authored and merged exclusively by repository collaborators. See [CONTRIBUTING.md](CONTRIBUTING.md).

## Licensing

All crates, headers, bindings, and documentation in this repository are dual-licensed under **`MIT OR Apache-2.0`** ([LICENSE-MIT](LICENSE-MIT) and [LICENSE-APACHE](LICENSE-APACHE)).

## Versioning and Deprecations

- `clic` follows [Semantic Versioning 2.0.0](https://semver.org/).
- While in `0.x`, breaking API changes may occur across minor releases (`0.x` → `0.(x+1)`) and are called out explicitly in [CHANGELOG.md](CHANGELOG.md).
- Once `1.0.0` is released, breaking removals require at least one release carrying explicit deprecation warnings (`#[deprecated]` / `DeprecationWarning`) and a migration note in [CHANGELOG.md](CHANGELOG.md).
- Supported compiler and runtime floors declared in manifests (`rust-version`, `requires-python`) are continuously verified in CI.
