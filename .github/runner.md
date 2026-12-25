# CI Runner Configuration

Linux CI runs on GitHub-hosted `ubuntu-latest` executing [`scripts/ci.sh`](../scripts/ci.sh) (`--full` on pushes to `main` and release tags). macOS CI runs on GitHub-hosted `macos-latest` on pushes to `main` and release tags so macOS-specific PTY/`termios` paths and macOS Python wheels are verified on real macOS without slowing down pull-request turnaround.

## Security boundary

- Workflows pin all third-party GitHub Actions to full commit SHAs and declare minimal `permissions` (`contents: read` by default).
- Publishing uses keyless OIDC Trusted Publishing scoped to protected GitHub Environments (`crates-io` and `pypi`) plus SLSA build provenance attestations on GitHub Release assets.
- This repository operates in **issues-only** mode (no external pull requests; see [`CONTRIBUTING.md`](../CONTRIBUTING.md)).

## Local verification

Any Linux (`x86_64`) developer machine with `rustup`, `uv`, `python3`, `bash`, and `cargo-deny` can run the exact same verification script as CI:

```bash
./scripts/ci.sh          # standard pull-request suite
./scripts/ci.sh --full   # release, stress/fuzz, and Python 3.11-3.13 matrices
```
