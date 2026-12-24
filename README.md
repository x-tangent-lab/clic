# clic

[![CI](https://github.com/x-tangent-lab/clic/actions/workflows/ci.yml/badge.svg)](https://github.com/x-tangent-lab/clic/actions/workflows/ci.yml)
[![Crates.io](https://img.shields.io/crates/v/x-tangent-lab-clic.svg)](https://crates.io/crates/x-tangent-lab-clic)
[![docs.rs](https://docs.rs/x-tangent-lab-clic/badge.svg)](https://docs.rs/x-tangent-lab-clic)
[![PyPI](https://img.shields.io/pypi/v/x-tangent-lab-clic.svg)](https://pypi.org/project/x-tangent-lab-clic/)
[![License](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-0f766e.svg)](LICENSE-MIT)

Define **one typed schema** and gather configuration from **config files** (TOML, JSON, YAML, or custom formats), **environment variables**, **CLI flags**, and **TTY-safe interactive prompts** — in Rust, Python, and Mojo.

![clic data flow](docs/architecture.svg)

## Install

**Rust** (`Cargo.toml` — aliased so `use clic::Clic;` stays clean):

```toml
[dependencies]
clic = { package = "x-tangent-lab-clic", version = "0.1.0" }
```

**Python** (bundles `libclic_ffi` in platform wheels; imported as `import clic`):

```bash
pip install x-tangent-lab-clic
```

## Quick Start

```rust,no_run
use clic::Clic;

/// Minimal HTTP echo service.
#[derive(Debug, Clic)]
#[clic(name = "echo", version)]
struct Args {
    /// Listening port
    #[clic(short = 'p', default = 8080, min = 1, max = 65535)]
    port: u16,
    /// Greeting message
    #[clic(default = "hello")]
    message: String,
}

fn main() {
    // Merges config files, `ECHO_*` env vars, and CLI flags; handles `--help`,
    // `--version`, `--print-config`, `--print-default-config`, `--print-schema`,
    // and `--completions` automatically.
    let args = Args::parse();
    println!("listening on :{} ({})", args.port, args.message);
}
```

## Scope

- **One schema, zero drift:** options, nested structs, `BTreeMap` collections, value enums, positionals, nested subcommands, defaults, bounds, and doc comments live in one `#[derive(Clic)]` struct (compile-time collision-checked, zero `serde` dependency by default).
- **Origin-tracked merge:** every source writes into one format-agnostic tree recording provenance (`file:line`, `env VAR`, `cli`, `prompt`, `default`). Type checks, defaults, relations, and custom validators run once and collect all independent errors together.
- **Safe secrets & TTY prompting:** `clic::Secret<T>` redacts `Debug`, `--print-config`, and config snippets, refuses CLI args unless opted in, and prompts with terminal echo disabled.
- **Batteries included, never in your way:** built-in `--help`, `--version`, `-c`/`--config`, `--unset`, `--print-config`, `--print-config-diff`, `--print-default-config`, `--print-schema` (JSON Schema), `--completions`, option packs (`Verbosity`, `Color`, `Format`), source controls (`no_cli`, `no_config`, `no_env`), compile-checked `remap(...)` aliases, `meta(...)` prefixing/renaming, and `clic::exit` codes.

See [`SPEC.md`](SPEC.md) for invariants, [`src/run.rs`](src/run.rs) for layer precedence and auto-discovery, and `#[derive(Clic)]` in [`src/lib.rs`](src/lib.rs) for the full attribute reference.

## Examples

### Layered config, environment variables, CLI overrides, subcommands & option packs

```rust
use std::collections::BTreeMap;
use clic::{Clic, Color, LogLevel, Outcome, ParseOptions, Secret, Verbosity};

// Nested table type merged recursively inside a `BTreeMap`.
#[derive(Debug, PartialEq, Clic)]
struct Route {
    target: String,
    tls: bool,
}

// Subcommand enum: kebab-case on CLI, snake_case sections in config files.
#[derive(Debug, PartialEq, Clic)]
enum Command {
    /// Run the server
    Serve {
        /// Port to bind (`min`/`max` bounds + short flag + default)
        #[clic(short = 'p', default = 8080, min = 1, max = 65535)]
        port: u16,
        /// Named routes merged across config, env, and dotted CLI flags
        #[clic(default)]
        routes: BTreeMap<String, Route>,
        /// Explicit ordering passed to `clic::ordered`
        order: Option<Vec<String>>,
    },
    /// Check status (unit subcommand)
    Status,
}

/// Example service CLI.
#[derive(Debug, PartialEq, Clic)]
#[clic(name = "svc", version = "1.0.0")]
struct Cli {
    // Opt-in standard option packs via `#[clic(flatten)]`.
    #[clic(flatten)]
    verbosity: Verbosity,
    #[clic(flatten)]
    color: Color,
    // Secrets are refused on CLI by default and redacted in `Debug` and `--print-config`.
    #[clic(env = "API_TOKEN")]
    token: Secret<String>,
    #[clic(subcommand)]
    cmd: Command,
}

let toml_cfg = r#"
[serve]
port = 7000
order = ["api", "web"]
[serve.routes.web]
target = "127.0.0.1:80"
[serve.routes.old]
target = "127.0.0.1:1"
"#;

// Pure, testable parsing combining in-memory TOML, env vars, dotted CLI flags, and `--unset`.
let Outcome::Run(parsed) = Cli::parse_with(
    ["-vv", "--color", "always", "serve", "--routes.web.tls=true", "--unset", "routes.old"],
    [
        ("API_TOKEN", "top-secret"),
        ("SVC_SERVE__ROUTES__API__TARGET", "127.0.0.1:9000"),
        // Unknown prefixed env vars produce typo-suggestion warnings by default.
        ("SVC_SERVE__PROT", "9999"),
    ],
    ParseOptions::new().with_config_str("toml", toml_cfg),
)
.unwrap() else {
    panic!("expected Run");
};

assert_eq!(parsed.warnings.len(), 1);
assert_eq!(parsed.value.verbosity.level(), LogLevel::Debug);
assert_eq!(parsed.value.color, Color::Always);
assert_eq!(format!("{:?}", parsed.value.token), "\"<redacted>\"");

let Command::Serve { port, routes, order } = parsed.value.cmd else { panic!() };
assert_eq!(port, 7000);
// Explicit ordering over a merged `BTreeMap`.
let ordered = clic::ordered(routes, order).unwrap();
assert_eq!(ordered[0].target, "127.0.0.1:9000");
assert!(ordered[1].tls);
```

Passing `--print-config` renders the effective tree with source provenance and redacted secrets:

```text
$ API_TOKEN=top-secret SVC_SERVE__ROUTES__API__TARGET=127.0.0.1:9000 \
  svc -c base.toml -vv --color always --print-config serve \
      --routes.web.tls=true --unset routes.old
# Config files loaded (lowest -> highest precedence):
#   - base.toml
# Active subcommand: serve
quiet = false  # default
verbosity = "debug"  # from cli -v
color = "always"  # from cli --color always
token = "<redacted>"  # from env API_TOKEN

[serve]
port = 7000  # from base.toml:2
order = ["api", "web"]  # from base.toml:3

[serve.routes.api]
target = "127.0.0.1:9000"  # from env SVC_SERVE__ROUTES__API__TARGET
tls = false  # default

[serve.routes.web]
target = "127.0.0.1:80"  # from base.toml:5
tls = true  # from cli --routes.web.tls=true
```

### Interactive prompting, custom validation & multi-error collection

```rust
use std::{collections::VecDeque, io};
use clic::{Clic, Outcome, ParseOptions, Prompter, Secret};

fn must_be_even(n: &u16) -> Result<(), String> {
    if n.is_multiple_of(2) { Ok(()) } else { Err(format!("{n} must be even")) }
}

/// Interactive wizard with bounds, custom validation, and secret prompting.
#[derive(Debug, PartialEq, Clic)]
#[clic(name = "wiz", interactive)]
struct Wizard {
    #[clic(min = 2, max = 16, validate = must_be_even)]
    workers: u16,
    secret: Secret<String>,
    #[clic(conflicts_with = "beta")]
    alpha: Option<String>,
    beta: Option<String>,
}

// Injectable `Prompter` enables deterministic tests and custom TUIs.
struct MockPrompter(VecDeque<String>);
impl Prompter for MockPrompter {
    fn is_interactive(&self) -> bool { true }
    fn prompt_line(&mut self, _: &str) -> io::Result<Option<String>> { Ok(self.0.pop_front()) }
    fn prompt_secret(&mut self, _: &str) -> io::Result<Option<String>> { Ok(self.0.pop_front()) }
}

// Invalid input (`99`) re-prompts immediately before materialization.
let Outcome::Run(parsed) = Wizard::parse_with(
    Vec::<&str>::new(),
    Vec::<(&str, &str)>::new(),
    ParseOptions::new().with_prompter(MockPrompter(
        ["99", "4", "s3cr3t"].into_iter().map(str::to_owned).collect(),
    )),
)
.unwrap() else {
    panic!("expected Run");
};
assert_eq!(parsed.value.workers, 4);
assert_eq!(parsed.value.secret.expose(), "s3cr3t");

// Under `CI=true` (or non-TTY), prompting is skipped and all errors are reported together.
let err = Wizard::parse_from(["--workers", "17", "--alpha", "a", "--beta", "b"], [("CI", "true")])
    .unwrap_err();
assert!(err.issues().len() >= 3);
```

### Source controls (`no_config` / `no_cli`), CLI `remap(...)` & `meta(...)`

```rust
use std::collections::BTreeMap;
use clic::{Clic, Outcome};

#[derive(Debug, Default, PartialEq, Clic)]
struct Forward {
    #[clic(default = "0.0.0.0:0")]
    listen: String,
    #[clic(default = "127.0.0.1:80")]
    to: String,
}

// `no_config` frees `-c`/`--config`; `meta(prefix)` moves built-ins to `--clic-*`;
// `remap(...)` adds compile-time collision-checked concrete and dynamic CLI aliases.
#[derive(Debug, PartialEq, Clic)]
#[clic(
    name = "proxy",
    no_config,
    meta(prefix),
    remap("forwards.web.to" => "to", short = 't', exclusive),
    remap("forwards.{1}.{2}" => "route.{2}.{1}"),
)]
struct Proxy {
    /// Freed automatically by `no_config`
    #[clic(short = 'c', default = "default")]
    config: String,
    /// Freed automatically by `meta(prefix)`
    interactive: bool,
    /// Dynamic `BTreeMap` remapped under `--route.<field>.<name>`
    #[clic(default)]
    forwards: BTreeMap<String, Forward>,
    /// Env-only field (`no_cli` + `no_config`)
    #[clic(no_cli, no_config, default = "prod")]
    region: String,
}

let Outcome::Run(parsed) = Proxy::parse_from(
    ["-c", "edge", "--interactive", "-t", "10.0.0.1:80", "--route.listen.api", "0.0.0.0:9000"],
    [("PROXY_REGION", "eu-west")],
)
.unwrap() else {
    panic!("expected Run");
};
assert_eq!(parsed.value.config, "edge");
assert!(parsed.value.interactive);
assert_eq!(parsed.value.forwards["web"].to, "10.0.0.1:80");
assert_eq!(parsed.value.forwards["api"].listen, "0.0.0.0:9000");
assert_eq!(parsed.value.region, "eu-west");
// Exclusive canonical paths are rejected with a hint pointing to `--to`.
assert!(Proxy::parse_from(["--forwards.web.to", "bad"], Vec::<(&str, &str)>::new()).is_err());
```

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

## Packages & Language Bindings

| Language | Package | Import / Library | Guide |
|---|---|---|---|
| **Rust** | `x-tangent-lab-clic` | `use clic::Clic;` | [`src/lib.rs`](src/lib.rs) |
| **C ABI** | `x-tangent-lab-clic-ffi` | `libclic_ffi` (`clic_ffi.h`) | [`ffi/README.md`](ffi/README.md) |
| **Python** | `x-tangent-lab-clic` | `import clic` (`@clic.command`) | [`python/README.md`](python/README.md) |
| **Mojo** | `x-tangent-lab-clic-mojo` | `import clic` (reflected structs) | [`mojo/README.md`](mojo/README.md) |

## Documentation & Demos

- **Specification & invariants:** [`SPEC.md`](SPEC.md)
- **Full Rust API & attribute docs:** `cargo doc --all-features --no-deps --open`
- **Interactive terminal demos:** `cargo run --example demo -- --help` and `cargo run --example custom_format -- --help`
- **Machine-readable docs for agents:** [`llms.txt`](llms.txt) and [`llms-full.txt`](llms-full.txt)
- **Changelog & security:** [`CHANGELOG.md`](CHANGELOG.md), [`SECURITY.md`](SECURITY.md)

## Contributing & License

`clic` welcomes bug reports and feature requests via GitHub Issues and does not accept external pull requests (see [`CONTRIBUTING.md`](CONTRIBUTING.md)).

Dual-licensed under [`MIT`](LICENSE-MIT) or [`Apache-2.0`](LICENSE-APACHE), at your option.
