# clic

[![CI](https://github.com/x-tangent-lab/clic/actions/workflows/ci.yml/badge.svg)](https://github.com/x-tangent-lab/clic/actions/workflows/ci.yml)
[![Crates.io](https://img.shields.io/crates/v/x-tangent-lab-clic)](https://crates.io/crates/x-tangent-lab-clic)
[![docs.rs](https://img.shields.io/docsrs/x-tangent-lab-clic)](https://docs.rs/x-tangent-lab-clic)
[![PyPI](https://img.shields.io/pypi/v/x-tangent-lab-clic)](https://pypi.org/project/x-tangent-lab-clic/)
[![License](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-0f766e)](https://github.com/x-tangent-lab/clic/blob/main/LICENSE-MIT)

Define **one typed schema** and gather configuration from **config files** (TOML, JSON, YAML, or custom formats), **environment variables**, **CLI flags**, and **TTY-safe interactive prompts** — in Rust, Python, and Mojo.

![clic data flow](https://raw.githubusercontent.com/x-tangent-lab/clic/main/docs/architecture.svg)

## Install

```toml
[dependencies]
clic = { package = "x-tangent-lab-clic", version = "0.1.2" }
```

```bash
pip install x-tangent-lab-clic       # Python
pip install x-tangent-lab-clic-mojo  # Mojo (alongside mojo or mojo-compiler)
```

Supports Unix platforms (Linux and macOS).

## Quick Start

```rust,no_run
use std::collections::BTreeMap;
use clic::{Clic, Secret, Verbosity};

fn even(n: &u16) -> Result<(), String> {
    if n.is_multiple_of(2) { Ok(()) } else { Err(format!("{n} must be even")) }
}

#[derive(Debug, Default, Clic)]
struct Route {
    #[clic(default = "127.0.0.1:80")]
    to: String,
}

#[derive(Debug, Clic)]
enum Command {
    /// Run the server
    #[clic(
        remap("routes.web.to" => "to", short = 't', exclusive), // compile-checked CLI alias
        remap("routes.{1}.{2}" => "route.{2}.{1}"), // dynamic BTreeMap remap
    )]
    Serve {
        #[clic(short = 'p', default = 8080, min = 1, max = 65535)] // bounds + default
        port: u16,
        #[clic(default = 4, min = 2, max = 16, validate = even)] // custom validator
        workers: u16,
        #[clic(conflicts_with = "unix_socket")] // cross-field relation
        host: Option<String>,
        unix_socket: Option<String>,
        #[clic(default)]
        routes: BTreeMap<String, Route>, // merged recursively across config/env/CLI
    },
    /// Check service status
    Status,
}

/// Example service CLI.
#[derive(Debug, Clic)]
#[clic(name = "svc", version, discover(user, local), interactive, meta(prefix))]
struct Cli {
    #[clic(flatten)]
    verbosity: Verbosity, // built-in `-v`/`-q`/`--verbosity` option pack
    #[clic(env = "API_TOKEN")]
    token: Secret<String>, // redacted secret; no-echo TTY prompt
    #[clic(no_cli, default = "prod")] // env/config-only field
    region: String,
    #[clic(subcommand)]
    cmd: Command,
}

fn main() {
    let cli = Cli::parse();
    println!("{cli:?}");
}
```

With `prod.toml` setting `region = "eu-west"` and `[serve] port = 7000`:

```text
$ API_TOKEN=secret svc -c prod.toml -vv --clic-print-config serve \
    -t 10.0.0.1:80 --route.to.api 10.0.0.2:8080
# Config files loaded (lowest -> highest precedence):
#   - prod.toml
# Active subcommand: serve
quiet = false  # default
verbosity = "debug"  # from cli -v
token = "<redacted>"  # from env API_TOKEN
region = "eu-west"  # from prod.toml:1

[serve]
port = 7000  # from prod.toml:3
workers = 4  # default

[serve.routes.api]
to = "10.0.0.2:8080"  # from cli --route.to.api 10.0.0.2:8080

[serve.routes.web]
to = "10.0.0.1:80"  # from cli -t 10.0.0.1:80
```

```text
$ svc serve --prot 9000
error: `--prot`: unknown option `--prot`; did you mean `--port`?
# exit code: 2

$ CI=true svc serve --workers 3 --host 127.0.0.1 --unix-socket /tmp/svc.sock
error: `token`: missing field `token`
`--host 127.0.0.1`: `serve.host`: `host` cannot be used together with `unix_socket`
`--workers 3`: `serve.workers`: 3 must be even
# exit code: 1
```

For full runnable programs, see [`crates/clic/examples/demo.rs`](https://github.com/x-tangent-lab/clic/blob/main/crates/clic/examples/demo.rs), [`crates/clic/examples/custom_format.rs`](https://github.com/x-tangent-lab/clic/blob/main/crates/clic/examples/custom_format.rs), [`bindings/python/README.md`](https://github.com/x-tangent-lab/clic/blob/main/bindings/python/README.md), and [`bindings/mojo/README.md`](https://github.com/x-tangent-lab/clic/blob/main/bindings/mojo/README.md).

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
| **Rust** | `x-tangent-lab-clic` | `use clic::Clic;` | [`crates/clic/src/lib.rs`](https://github.com/x-tangent-lab/clic/blob/main/crates/clic/src/lib.rs) |
| **C ABI** | `x-tangent-lab-clic-ffi` | `libclic_ffi` (`clic_ffi.h`) | [`crates/clic-ffi/README.md`](https://github.com/x-tangent-lab/clic/blob/main/crates/clic-ffi/README.md) |
| **Python** | `x-tangent-lab-clic` | `import clic` (`@clic.command`) | [`bindings/python/README.md`](https://github.com/x-tangent-lab/clic/blob/main/bindings/python/README.md) |
| **Mojo** | `x-tangent-lab-clic-mojo` | `import clic` (reflected structs) | [`bindings/mojo/README.md`](https://github.com/x-tangent-lab/clic/blob/main/bindings/mojo/README.md) |

## Documentation

- **Documentation index & guide:** [`docs/README.md`](https://github.com/x-tangent-lab/clic/blob/main/docs/README.md), [`docs/guide.md`](https://github.com/x-tangent-lab/clic/blob/main/docs/guide.md)
- **Specification & architecture decisions:** [`docs/spec.md`](https://github.com/x-tangent-lab/clic/blob/main/docs/spec.md), [`docs/adr/`](https://github.com/x-tangent-lab/clic/blob/main/docs/adr)
- **Reference manuals:** [`docs/reference/attributes.md`](https://github.com/x-tangent-lab/clic/blob/main/docs/reference/attributes.md), [`docs/reference/cli-and-env.md`](https://github.com/x-tangent-lab/clic/blob/main/docs/reference/cli-and-env.md), [`docs/reference/introspection.md`](https://github.com/x-tangent-lab/clic/blob/main/docs/reference/introspection.md)
- **Rust API docs:** `cargo doc --all-features --no-deps --open`
- **Agent-readable documentation:** [`llms.txt`](https://github.com/x-tangent-lab/clic/blob/main/llms.txt) and [`llms-full.txt`](https://github.com/x-tangent-lab/clic/blob/main/llms-full.txt)
- **Changelog & security:** [`CHANGELOG.md`](https://github.com/x-tangent-lab/clic/blob/main/CHANGELOG.md), [`SECURITY.md`](https://github.com/x-tangent-lab/clic/blob/main/SECURITY.md)

## Contributing & License

`clic` welcomes bug reports and feature requests via GitHub Issues and does not accept external pull requests (see [`CONTRIBUTING.md`](https://github.com/x-tangent-lab/clic/blob/main/CONTRIBUTING.md)). Dual-licensed under [`MIT`](https://github.com/x-tangent-lab/clic/blob/main/LICENSE-MIT) or [`Apache-2.0`](https://github.com/x-tangent-lab/clic/blob/main/LICENSE-APACHE).
