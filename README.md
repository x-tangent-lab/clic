# clic

[![CI](https://github.com/x-tangent-lab/clic/actions/workflows/ci.yml/badge.svg)](https://github.com/x-tangent-lab/clic/actions/workflows/ci.yml)
[![Crates.io](https://img.shields.io/crates/v/x-tangent-lab-clic.svg)](https://crates.io/crates/x-tangent-lab-clic)
[![docs.rs](https://docs.rs/x-tangent-lab-clic/badge.svg)](https://docs.rs/x-tangent-lab-clic)
[![PyPI](https://img.shields.io/pypi/v/x-tangent-lab-clic.svg)](https://pypi.org/project/x-tangent-lab-clic/)
[![License](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](LICENSE-MIT)

`clic` is a Rust library for defining a command-line interface and gathering all of its input parameters—from **multi-format config files (TOML, JSON, optional YAML, or pluggable formats), environment variables, CLI arguments, and optional TTY-safe interactive prompts**—in a single `#[derive(Clic)]` Rust structure, with Python and Mojo bindings powered by the same C-ABI core.

![clic architecture and data flow](https://raw.githubusercontent.com/x-tangent-lab/clic/main/docs/architecture.svg)

## Install

Rust (`Cargo.toml` — aliased so `use clic::Clic;` stays clean):

```toml
[dependencies]
clic = { package = "x-tangent-lab-clic", version = "0.1.0" }
```

Python (ships bundled `libclic_ffi` wheels and standalone `sdist`, imported as `import clic`):

```bash
pip install x-tangent-lab-clic
```

## Scope

- **One schema (`#[derive(Clic)]`):** root options, nested structs, `BTreeMap` named collections, value enums, positionals, arbitrarily nested subcommands, defaults, declarative constraints, and doc comments live in one typed Rust structure (with zero `serde` dependency by default).
- **Format-agnostic merge with provenance:** every source writes into one origin-tracked tree (`file:line`, `env VAR`, `cli ...`, `prompt`, `default`). Type checks, defaults, and cross-field constraints run once on the merged result and collect all errors together.
- **Built-in standard CLI features:** `-h` / `--help` (plus `help [subcommand]`), `--version`, `--config` / `-c`, `--no-config`, `--unset`, `--interactive` / `--no-interactive`, `--print-config [toml|json]` and `--print-config-diff [toml|json]` (with provenance, omitting config-restricted fields, and redacting secrets with a configurable `redacted` marker rejected if loaded back), `--print-default-config [toml|json]`, `--print-schema` (JSON Schema Draft 2020-12), `--completions <bash|zsh|fish>`, `clic::Secret<T>`, option packs (`Verbosity`, `Color`, `Format`), compile-time flag collision checking, global/scope/field source controls (`no_cli`, `no_config`, `no_env` with per-field opt-ins), compile-time-checked CLI argument remapping (`#[clic(remap(...))]`), configurable `#[clic(meta(...))]` prefixing/renaming/opt-out, optional `#[clic(overrides = "bare" | "both")]` key=value syntax, programmatic offline renderers (`render_help`, `render_completions`, `render_default_config`, `render_schema`), and standardized `clic::exit` codes.

For the layer precedence order and auto-discovered file locations, see [`src/run.rs`](src/run.rs); for the full naming and `#[clic(...)]` attribute reference, see the `#[derive(Clic)]` rustdoc in [`src/lib.rs`](src/lib.rs).

## Quick start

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
    // Reads config files, `ECHO_*` env vars, and CLI flags; handles `--help`,
    // `--version`, `--print-config`, `--print-default-config`, and `--completions`.
    let args = Args::parse();
    println!("listening on :{} ({})", args.port, args.message);
}
```

## Examples

### Unified config files, environment variables, CLI overrides, subcommands, and option packs

```rust
use std::collections::BTreeMap;
use clic::{Clic, Color, LogLevel, Outcome, ParseOptions, Secret, Verbosity};

// Nested table type used inside a named `BTreeMap`.
#[derive(Debug, PartialEq, Clic)]
struct Route {
    target: String,
    tls: bool,
}

// Subcommand enum: variant names become kebab-case CLI subcommands and snake_case config sections.
#[derive(Debug, PartialEq, Clic)]
enum Command {
    /// Run the server
    Serve {
        /// Port to bind (`min`/`max` declarative bounds + short flag + default)
        #[clic(short = 'p', default = 8080, min = 1, max = 65535)]
        port: u16,
        /// Named routes merged recursively across config, env, and dotted CLI flags
        #[clic(default)]
        routes: BTreeMap<String, Route>,
        /// Explicit route order for `clic::ordered`
        order: Option<Vec<String>>,
    },
    /// Check status (unit subcommand)
    Status,
}

/// Example service CLI.
#[derive(Debug, PartialEq, Clic)]
#[clic(name = "svc", version = "1.0.0")]
struct Cli {
    // Standard opt-in option packs via `#[clic(flatten)]`.
    #[clic(flatten)]
    verbosity: Verbosity,
    #[clic(flatten)]
    color: Color,
    // Secrets are refused via CLI by default and redacted in `Debug` and `--print-config`.
    #[clic(env = "API_TOKEN")]
    token: Secret<String>,
    #[clic(subcommand)]
    cmd: Command,
}

let dir = std::env::temp_dir().join(format!("clic-doc-1-{}", std::process::id()));
std::fs::create_dir_all(&dir).unwrap();
let base = dir.join("base.toml");
std::fs::write(
    &base,
    "[serve]\nport = 7000\norder = [\"api\", \"web\"]\n\
     [serve.routes.web]\ntarget = \"127.0.0.1:80\"\n\
     [serve.routes.old]\ntarget = \"127.0.0.1:1\"\n",
)
.unwrap();

// Pure, testable parsing combining TOML config, env vars, dotted CLI overrides, and `--unset`.
let Outcome::Run(parsed) = Cli::parse_with(
    [
        "-c", base.to_str().unwrap(),
        "-vv",
        "--color", "always",
        "serve",
        "--routes.web.tls=true",
        "--unset", "routes.old",
    ],
    [
        ("API_TOKEN", "top-secret"),
        ("SVC_SERVE__ROUTES__API__TARGET", "127.0.0.1:9000"),
        // Unknown prefixed env vars emit warnings with nearest-match suggestions by default.
        ("SVC_SERVE__PROT", "9999"),
    ],
    ParseOptions::new().with_cwd(&dir),
)
.unwrap() else {
    panic!("expected Run");
};

assert_eq!(parsed.warnings.len(), 1);
assert_eq!(parsed.value.verbosity.level(), LogLevel::Debug);
assert_eq!(parsed.value.color, Color::Always);
assert_eq!(parsed.value.token.expose(), "top-secret");
assert_eq!(format!("{:?}", parsed.value.token), "\"<redacted>\"");

let Command::Serve { port, routes, order } = parsed.value.cmd else {
    panic!("expected Serve");
};
assert_eq!(port, 7000);
// Explicit ordering over a merged `BTreeMap`.
let ordered = clic::ordered(routes, order).unwrap();
assert_eq!(ordered[0].target, "127.0.0.1:9000");
assert!(ordered[1].tls);

let _ = std::fs::remove_dir_all(&dir);
```

In a real binary, `fn main()` just calls `let cli = Cli::parse();` (or `Cli::parse_details()`). Calling the compiled `svc` binary from a shell produces:

```text
$ svc --help
svc 1.0.0
Example service CLI.

Usage: svc [OPTIONS] <COMMAND>

Commands:
  serve       Run the server
  status      Check status (unit subcommand)
  help        Print this message or the help of the given subcommand(s)

Options:
  -v, --verbose           Increase output verbosity (repeatable: -v info, -vv debug, -vvv trace) [default: 0; conflicts with: --quiet]
  -q, --quiet             Suppress normal output [default: false; env: SVC_QUIET; --no-quiet; conflicts with: --verbose]
      --verbosity <enum>  Explicit log level (quiet, error, warn, info, debug, trace) [default: warn; env: SVC_VERBOSITY; possible values: quiet, error, warn, info, debug, trace]
      --color <enum>      When to colorize output (auto, always, never) [default: auto; env: SVC_COLOR; possible values: auto, always, never]
      token <secret>      [required; env: API_TOKEN; config/env/prompt only]

Built-in options:
  -h, --help                              Print help
  -V, --version                           Print version
  -c, --config <file>                     Load an explicit configuration file (repeatable)
      --unset <path>                      Remove an inherited configuration key
      --interactive                       Prompt interactively for missing values on a terminal
      --no-interactive                    Disable interactive prompting
      --print-config [toml|json]          Print effective configuration with provenance
      --print-config-diff [toml|json]     Print non-default effective configuration with provenance
      --print-default-config [toml|json]  Print generated default configuration template
      --print-schema                      Print JSON Schema for configuration files
      --completions <bash|zsh|fish>       Emit shell completion script
```

```text
$ svc --print-default-config
# Default configuration template for svc
# Suppress normal output
quiet = false  # env: SVC_QUIET
# Explicit log level (quiet, error, warn, info, debug, trace)
verbosity = "warn"  # env: SVC_VERBOSITY
# When to colorize output (auto, always, never)
color = "auto"  # env: SVC_COLOR
# token = <secret>  # required, env: API_TOKEN

# Run the server
[serve]
# Port to bind (`min`/`max` declarative bounds + short flag + default)
port = 8080  # env: SVC_SERVE__PORT
# Named routes merged recursively across config, env, and dotted CLI flags
routes = {}  # env: SVC_SERVE__ROUTES
# Explicit route order for `clic::ordered`
# order = <list>  # optional, env: SVC_SERVE__ORDER

# Check status (unit subcommand)
[status]
```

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

```text
$ svc serve --prot 80
error: `--prot`: unknown option `--prot`; did you mean `--port`?
# exit code: 2 (`clic::exit::USAGE`)
```

### Interactive prompting, custom validation, and multi-error collection

```rust
use std::collections::VecDeque;
use std::io;
use clic::{Clic, Outcome, ParseOptions, Prompter, Secret};

fn must_be_even(n: &u16) -> Result<(), String> {
    if n.is_multiple_of(2) { Ok(()) } else { Err(format!("{n} must be even")) }
}

/// Interactive wizard with validation and secret prompting.
#[derive(Debug, PartialEq, Clic)]
#[clic(name = "wiz", interactive)]
struct Wizard {
    /// Worker count (`min`/`max` + custom validator)
    #[clic(min = 2, max = 16, validate = must_be_even)]
    workers: u16,
    /// Access secret (prompted with echo disabled on a terminal)
    secret: Secret<String>,
    /// Mutually exclusive options (`conflicts_with`)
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

// Out-of-range input (`99`) is rejected and re-prompted before materialization.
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

// Under `CI=true` (or non-TTY), prompting is skipped and all errors are collected together.
let err = Wizard::parse_from(["--workers", "17", "--alpha", "a", "--beta", "b"], [("CI", "true")])
    .unwrap_err();
assert!(err.issues().len() >= 3);
```

On an interactive terminal, prompts go to `stderr` (with echo disabled for secrets), invalid entries re-prompt immediately, and under `CI=true` all errors are collected together:

```text
$ wiz
Worker count (`min`/`max` + custom validator): 99
  ! value 99 must be at most 16
Worker count (`min`/`max` + custom validator): 4
Access secret (prompted with echo disabled on a terminal):

$ CI=true wiz --workers 17 --alpha a --beta b
error: `--alpha a`: `alpha`: `alpha` cannot be used together with `beta`
`--workers 17`: `workers`: value 17 must be at most 16
`--workers 17`: `workers`: 17 must be even
`secret`: missing field `secret`
# exit code: 1 (`clic::exit::ERROR`)
```

### Collision-free `meta(...)` customization, `overrides = "bare"`, and `--print-config`

```rust
use clic::{Clic, Outcome, Secret, exit};

// `meta(prefix, unset = "clear")` moves clic's flags under `--clic-*` and renames `--unset`,
// freeing `--interactive` and `--unset` for user fields.
#[derive(Debug, PartialEq, Clic)]
#[clic(name = "tool", version = "1.0.0", meta(prefix, unset = "clear"))]
struct Tool {
    /// User-defined `--interactive` flag
    interactive: bool,
    /// User-defined `--unset` field
    unset: Option<String>,
    /// Redacted automatically in `--clic-print-config`
    #[clic(env = "TOOL_KEY")]
    key: Secret<String>,
}

let Outcome::Exit { stdout, code, .. } = Tool::parse_from(
    ["--interactive", "--unset", "draft", "--clic-print-config"],
    [("TOOL_KEY", "raw-secret")],
)
.unwrap() else {
    panic!("expected Exit");
};
assert_eq!(code, exit::OK);
assert!(stdout.contains("interactive = true  # from cli --interactive"));
assert!(stdout.contains("unset = \"draft\"  # from cli --unset draft"));
assert!(stdout.contains("key = \"<redacted>\"  # from env TOOL_KEY"));
assert!(!stdout.contains("raw-secret"));

// Or use `overrides = "bare"` so `--...` belongs exclusively to built-in meta-flags
// while user fields use bare `key=value` / `section.key=value` assignments.
#[derive(Debug, PartialEq, Clic)]
#[clic(name = "kv", overrides = "bare")]
struct BareTool {
    #[clic(default = 8080)]
    port: u16,
    unset: Option<String>,
}

let Outcome::Run(parsed) =
    BareTool::parse_from(["port=9000", "unset=foo"], Vec::<(&str, &str)>::new()).unwrap()
else {
    panic!("expected Run");
};
assert_eq!(parsed.value.port, 9000);
assert_eq!(parsed.value.unset.as_deref(), Some("foo"));
```

From the shell, `--interactive` and `--unset` bind to user fields while `clic`'s own flags live under `--clic-*` (or, with `overrides = "bare"`, `--unset` remains a meta-flag while `unset=foo` assigns the user field):

```text
$ TOOL_KEY=raw-secret tool --interactive --unset draft --clic-print-config
# Config files loaded: (none)
interactive = true  # from cli --interactive
unset = "draft"  # from cli --unset draft
key = "<redacted>"  # from env TOOL_KEY

$ kv port=9000 --unset port unset=foo
```

### Source disabling (`no_cli` / `no_config` / `no_env`) and CLI argument remapping (`remap(...)`)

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

#[derive(Debug, Default, PartialEq, Clic)]
struct Other {
    #[clic(default = "localhost")]
    host: String,
}

// `no_config` disables config files by default (freeing `-c`/`--config` when no field opts in).
// `remap(...)` creates compile-time collision-checked CLI aliases, including exclusive aliases
// and dynamic `BTreeMap` capture reordering merged into an existing static namespace.
#[derive(Debug, PartialEq, Clic)]
#[clic(
    name = "proxy",
    no_config,
    remap("forwards.web.to" => "to", short = 't', exclusive),
    remap("forwards.{1}.{2}" => "other.{2}.{1}"),
)]
struct Proxy {
    /// User `-c`/`--config` field freed automatically by `no_config`
    #[clic(short = 'c', default = "default")]
    config: String,
    /// Dynamic map of named forwards
    #[clic(default)]
    forwards: BTreeMap<String, Forward>,
    /// Existing static namespace sharing disjoint children with `other.{2}.{1}`
    /// (all-defaulted nested structs are optional automatically)
    other: Other,
    /// Combinable per-field source disables (env-only without CLI or config)
    #[clic(no_cli, no_config, default = "prod")]
    region: String,
}

let Outcome::Run(parsed) = Proxy::parse_from(
    ["-c", "edge", "-t", "10.0.0.1:80", "--other.listen.api", "0.0.0.0:9000", "--other.host", "gw"],
    [("PROXY_REGION", "eu-west")],
)
.unwrap() else {
    panic!("expected Run");
};
assert_eq!(parsed.value.config, "edge");
assert_eq!(parsed.value.forwards["web"].to, "10.0.0.1:80");
assert_eq!(parsed.value.forwards["api"].listen, "0.0.0.0:9000");
assert_eq!(parsed.value.other.host, "gw");
assert_eq!(parsed.value.region, "eu-west");
// Exclusive canonical CLI paths are rejected with a hint pointing to `--to`.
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

## Documentation & Runnable Examples

- Architecture invariants and contracts: [`SPEC.md`](SPEC.md)
- Machine-readable documentation indexes for coding agents: [`llms.txt`](llms.txt) and [`llms-full.txt`](llms-full.txt)
- Changelog and security policy: [`CHANGELOG.md`](CHANGELOG.md), [`SECURITY.md`](SECURITY.md)
- Build and open the full API and attribute reference (see the `#[derive(Clic)]` derive macro page for the complete container/field/variant attribute reference):
  `cargo doc --all-features --no-deps --open`
- Run the interactive CLI demos from a terminal:
  `cargo run --example demo -- --help`
  `cargo run --example custom_format -- --help`
- Run all integration tests, doc examples, and example tests:
  `cargo test --workspace --all-features && cargo test --examples --all-features`

## Language Bindings

The workspace includes a zero-dependency C-ABI bridge (`ffi/` → `x-tangent-lab-clic-ffi` / `libclic_ffi`) and native single-struct bindings. Building a Python wheel (`uv build --wheel python` / `pip install ./python`) compiles and bundles `libclic_ffi` beside the package automatically; both bindings only load `libclic_ffi` from `CLIC_FFI_LIB` or beside their own package directory (never from the working directory or parent `target/` directories):

- **C ABI** (`libclic_ffi`): see [`ffi/README.md`](ffi/README.md)
- **Python** (`x-tangent-lab-clic`, `@clic.command` dataclasses): see [`python/README.md`](python/README.md)
- **Mojo** (`x-tangent-lab-clic-mojo`, compile-time reflected structs): see [`mojo/README.md`](mojo/README.md)

## Contributing & License

`clic` is open source and welcomes bug reports and feature requests via GitHub Issues, while refusing external pull requests (see [`CONTRIBUTING.md`](CONTRIBUTING.md)).

Dual-licensed under either [`MIT`](LICENSE-MIT) or [`Apache-2.0`](LICENSE-APACHE), at your option.
