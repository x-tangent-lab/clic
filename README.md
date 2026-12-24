# clic

[![CI](https://github.com/x-tangent-lab/clic/actions/workflows/ci.yml/badge.svg)](https://github.com/x-tangent-lab/clic/actions/workflows/ci.yml)
[![Crates.io](https://img.shields.io/crates/v/x-tangent-lab-clic.svg)](https://crates.io/crates/x-tangent-lab-clic)
[![docs.rs](https://docs.rs/x-tangent-lab-clic/badge.svg)](https://docs.rs/x-tangent-lab-clic)
[![PyPI](https://img.shields.io/pypi/v/x-tangent-lab-clic.svg)](https://pypi.org/project/x-tangent-lab-clic/)
[![License](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-0f766e.svg)](LICENSE-MIT)

Define **one typed schema** and gather configuration from **config files** (TOML, JSON, YAML, or custom formats), **environment variables**, **CLI flags**, and **TTY-safe interactive prompts** — in Rust, Python, and Mojo.

![clic data flow](docs/architecture.svg)

## Install

```toml
# Cargo.toml — aliased so `use clic::Clic;` stays clean
[dependencies]
clic = { package = "x-tangent-lab-clic", version = "0.1.0" }
```

```bash
pip install x-tangent-lab-clic  # bundles libclic_ffi; imported as `import clic`
```

## Quick Start

```rust,no_run
use clic::{Clic, Secret, Verbosity};

/// Example service CLI.
#[derive(Debug, Clic)]
#[clic(name = "svc", version, discover(user, local))] // auto-discovered config files
struct Cli {
    #[clic(flatten)]
    verbosity: Verbosity, // built-in `-v`/`-q`/`--verbosity` option pack
    #[clic(env = "API_TOKEN")]
    token: Secret<String>, // redacted in Debug/--print-config; refused on CLI by default
    #[clic(subcommand)]
    cmd: Command,
}

#[derive(Debug, Clic)]
enum Command {
    /// Run the HTTP server
    Serve {
        #[clic(short = 'p', default = 8080, min = 1, max = 65535)] // bounds + default
        port: u16,
    },
    /// Check service status
    Status,
}

fn main() {
    // Merges config files, `SVC_*` env vars, and CLI flags; handles `--help`,
    // `--version`, `--print-config`, `--print-schema`, and `--completions`.
    let cli = Cli::parse();
    println!("{cli:?}");
}
```

```bash
API_TOKEN=secret svc -c prod.toml -vv serve -p 9000
svc --print-config serve          # effective config with file:line / env / cli provenance
svc --print-default-config > svc.toml
```

### Validation, Source Controls & Remaps

```rust,no_run
use std::collections::BTreeMap;
use clic::Clic;

fn must_be_even(n: &u16) -> Result<(), String> {
    if n.is_multiple_of(2) { Ok(()) } else { Err(format!("{n} must be even")) }
}

#[derive(Debug, Default, Clic)]
struct Forward {
    #[clic(default = "127.0.0.1:80")]
    to: String,
}

#[derive(Debug, Clic)]
#[clic(
    name = "proxy",
    interactive, // TTY-only prompting for missing values (no-echo for secrets)
    no_config, // frees `-c`/`--config` for user fields
    meta(prefix), // moves built-ins to `--clic-*` so `--interactive` stays free
    remap("forwards.web.to" => "to", short = 't', exclusive), // compile-checked CLI alias
    remap("forwards.{1}.{2}" => "route.{2}.{1}"), // dynamic BTreeMap remap
)]
struct Proxy {
    #[clic(min = 2, max = 16, validate = must_be_even)] // bounds + custom validator
    workers: u16,
    #[clic(conflicts_with = "unix_socket")] // cross-field relation
    listen: Option<String>,
    unix_socket: Option<String>,
    #[clic(no_cli, default = "prod")] // env-only field
    region: String,
    #[clic(default)]
    forwards: BTreeMap<String, Forward>,
}
```

For full runnable programs, see [`examples/demo.rs`](examples/demo.rs), [`examples/custom_format.rs`](examples/custom_format.rs), [`python/README.md`](python/README.md), and [`mojo/README.md`](mojo/README.md).

## Scope

- **One schema, zero drift:** options, nested structs, `BTreeMap` collections, value enums, positionals, nested subcommands, defaults, bounds, and docs live in one struct (compile-time collision-checked, zero `serde` required).
- **Origin-tracked merge:** every source writes into one format-agnostic tree (`file:line`, `env VAR`, `cli`, `prompt`, `default`); type checks and validators run once and collect all independent errors together.
- **Safe secrets & prompting:** `Secret<T>` redacts `Debug`, `--print-config`, and config snippets, refuses CLI args unless opted in, and disables terminal echo when prompting.
- **Built-in CLI ergonomics:** `--help`, `--version`, `-c`/`--config`, `--unset`, `--print-config`, `--print-config-diff`, `--print-default-config`, `--print-schema`, `--completions`, option packs, source controls, `remap(...)`, `meta(...)`, and `clic::exit` codes.

## Features

| Feature | Default | Purpose |
|---|---|---|
| `derive` | On | `#[derive(Clic)]` zero-dependency procedural macro |
| `toml` | On | `.toml` config files and inline TOML values |
| `json` | On | `.json` config files via built-in zero-dependency parser with line spans |
| `interactive` | On | `TerminalPrompter` (TTY-only, `stderr` prompts, no-echo secrets) |
| `completions` | On | `--completions <bash\|zsh\|fish>` shell completion scripts |
| `yaml` | Off | `.yaml` / `.yml` config files via `saphyr` |
| `serde` | Off | `clic::Serde<T>` adapter for `serde::Deserialize` types |

## Packages & Bindings

| Language | Package | Import / Library | Guide |
|---|---|---|---|
| **Rust** | `x-tangent-lab-clic` | `use clic::Clic;` | [`src/lib.rs`](src/lib.rs) |
| **C ABI** | `x-tangent-lab-clic-ffi` | `libclic_ffi` (`clic_ffi.h`) | [`ffi/README.md`](ffi/README.md) |
| **Python** | `x-tangent-lab-clic` | `import clic` (`@clic.command`) | [`python/README.md`](python/README.md) |
| **Mojo** | `x-tangent-lab-clic-mojo` | `import clic` (reflected structs) | [`mojo/README.md`](mojo/README.md) |

## Documentation

- **Specification & layer order:** [`SPEC.md`](SPEC.md), [`src/run.rs`](src/run.rs)
- **Full Rust API & attribute reference:** `cargo doc --all-features --no-deps --open`
- **Agent-readable documentation:** [`llms.txt`](llms.txt) and [`llms-full.txt`](llms-full.txt)
- **Changelog & security:** [`CHANGELOG.md`](CHANGELOG.md), [`SECURITY.md`](SECURITY.md)

## Contributing & License

`clic` welcomes bug reports and feature requests via GitHub Issues and does not accept external pull requests (see [`CONTRIBUTING.md`](CONTRIBUTING.md)). Dual-licensed under [`MIT`](LICENSE-MIT) or [`Apache-2.0`](LICENSE-APACHE).
