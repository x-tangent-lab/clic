# CI Runner Configuration

Linux CI runs on a sandboxed self-hosted machine (`runs-on: self-hosted`) executing [`scripts/ci.sh`](../scripts/ci.sh) directly with no SSH keys or private repository credentials. macOS CI runs on GitHub-hosted `macos-latest` on pushes to `main` so macOS-specific PTY/`termios` paths are tested on real macOS without blocking PR turnaround.

## Security boundary

This repository operates in **issues-only / Collaborators-only pull request** mode with fork pull-request workflows disabled so untrusted external forks never execute on the self-hosted runner.

## What this repository needs on the Linux runner

- Linux (`x86_64`), with `git`, `rustup`, `uv`, `python3`, `bash`, and `/bin/sh` (`zsh` and `fish` are also used for completion syntax checks when installed).
- Outbound HTTPS access to standard public registries (`crates.io`, PyPI, `rustup`, GitHub Releases for `cargo-deny`). No SSH keys or private credentials are required.

## What it keeps across runs

Each runner copy keeps Cargo build artifacts, `x86_64-unknown-linux-musl` builds, and cached Python/Mojo virtual environments in `../clic-target`. Deleting that directory makes the next run rebuild it cleanly.
