# The runner of the CI

Linux CI runs on a self-hosted machine of the organisation (`runs-on: self-hosted`) via a pinned `cimple` release driving [ci.cimple](../ci.cimple). macOS CI runs on GitHub-hosted `macos-latest` on pushes to `main` so macOS-specific PTY/`termios` paths are tested on real macOS without blocking PR turnaround.

## What this repository needs on the Linux runner

- Linux (`x86_64`), with `git`, `rustup`, `uv`, `python3`, `bash`, and `/bin/sh` (`zsh` and `fish` are also used for completion syntax checks when installed).
- An SSH key able to read `x-tangent-lab/cimple.git` so the workflow can build and cache the pinned `cimple` release.

## What it keeps across runs

Each runner copy keeps Cargo build artifacts, `x86_64-unknown-linux-musl` builds, and cached Python/Mojo virtual environments in `../clic-target`, and the pinned `cimple` binary in `../clic-cimple-bin`. Deleting either directory makes the next run rebuild it cleanly.
