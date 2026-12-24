# Contributing to `clic`

Scope: contribution policy and issue reporting guidelines for `clic`.

## Contribution Mode: Issues Only

`clic` is **open source, not open contribution**.

- **Welcome:** bug reports, edge-case reproductions, security reports (via [SECURITY.md](SECURITY.md)), and scoped feature proposals filed through [GitHub Issues](https://github.com/x-tangent-lab/clic/issues).
- **Not accepted:** external pull requests. Pull request creation is restricted to repository collaborators in GitHub settings so changes stay small, consistent, and tightly reviewed.

You are always free to fork and modify `clic` under the terms of `MIT OR Apache-2.0`.

## Filing a High-Signal Issue

Use the structured issue templates under `.github/ISSUE_TEMPLATE/`:

1. **Bug reports:** include the exact version, OS/toolchain, minimal Rust struct / Python `@dataclass` / Mojo struct, exact CLI/env/config inputs, actual output, and expected output.
2. **Feature requests:** describe the concrete problem that cannot be solved cleanly with the current API and why it belongs inside `clic`'s scope.
3. **Security bugs:** never file a public issue; follow [SECURITY.md](SECURITY.md).
