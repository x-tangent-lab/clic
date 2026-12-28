# CI Runner Configuration

Linux CI runs on GitHub-hosted `ubuntu-latest` executing [`ci.cimple`](../ci.cimple) via a pinned public release of [`cimple`](https://github.com/x-tangent-lab/cimple) (`--base` on pull requests, `--everything` on pushes to `main` and release tags). macOS CI runs on GitHub-hosted `macos-latest` on pushes to `main` and release tags so macOS-specific PTY/`termios` paths and macOS wheels are verified on real macOS without slowing down pull-request turnaround.

## Security boundary

- Workflows pin all third-party GitHub Actions to full commit SHAs, verify the pinned `cimple` release archive against its SHA-256 digest, and declare minimal `permissions` (`contents: read` by default).
- Publishing uses keyless OIDC Trusted Publishing scoped to protected GitHub Environments (`crates-io` and `pypi`) plus SLSA build provenance attestations on GitHub Release assets.
- This repository operates in **issues-only** mode (no external pull requests; see [`CONTRIBUTING.md`](../CONTRIBUTING.md)).

## Local verification

Any Linux (`x86_64`) developer machine with `rustup`, `uv`, `python3`, `cargo-deny`, and `cimple` can run the exact same plan as CI:

```bash
cimple run -c ci.cimple --base main    # only steps needed by local changes
cimple run -c ci.cimple --everything   # full suite (matrices, wheels, stress)
```
