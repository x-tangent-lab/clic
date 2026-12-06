# clic

`clic` is a Rust framework for defining a command-line interface and gathering all of its input parameters—from **multi-format config files (TOML, JSON, optional YAML, or pluggable formats), environment variables, CLI arguments, and optional TTY-safe interactive prompts**—in a single `#[derive(Clic)]` Rust structure.

## Scope

- **One schema (`#[derive(Clic)]`):** root options, nested structs, `BTreeMap` named collections, value enums, positionals, arbitrarily nested subcommands, defaults, declarative constraints, and doc comments live in one typed Rust structure (with zero `serde` dependency by default).
- **Format-agnostic merge with provenance:** every source writes into one origin-tracked tree (`file:line`, `env VAR`, `cli ...`, `prompt`, `default`). Type checks, defaults, and cross-field constraints run once on the merged result and collect all errors together.
- **Built-in standard CLI features:** `--help`, `--version`, `--config` / `-c`, `--no-config`, `--unset`, `--interactive` / `--no-interactive`, `--print-config [toml|json]` (with provenance and secret redaction), `--print-default-config [toml|json]`, `--completions <bash|zsh|fish>`, `clic::Secret<T>`, option packs (`Verbosity`, `Color`, `Format`), compile-time flag collision checking, optional `#[clic(meta_prefix)]` namespacing, and standardized `clic::exit` codes.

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

### Collision-free `meta_prefix` namespacing and built-in `--print-config`

```rust
use clic::{Clic, Outcome, Secret, exit};

// `meta_prefix` moves clic's own flags to `--clic-*`, freeing `--interactive` for user fields.
#[derive(Debug, PartialEq, Clic)]
#[clic(name = "tool", version = "1.0.0", meta_prefix)]
struct Tool {
    /// User-defined `--interactive` flag
    interactive: bool,
    /// Redacted automatically in `--clic-print-config`
    #[clic(env = "TOOL_KEY")]
    key: Secret<String>,
}

let Outcome::Exit { stdout, code } =
    Tool::parse_from(["--interactive", "--clic-print-config"], [("TOOL_KEY", "raw-secret")])
        .unwrap()
else {
    panic!("expected Exit");
};
assert_eq!(code, exit::OK);
assert!(stdout.contains("interactive = true  # from cli --interactive"));
assert!(stdout.contains("key = \"<redacted>\"  # from env TOOL_KEY"));
assert!(!stdout.contains("raw-secret"));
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

- Build and open the full API and attribute reference with `rustdoc`:
  `cargo doc --all-features --no-deps --open`
- Run the interactive CLI demos from a terminal:
  `cargo run --example demo -- --help`
  `cargo run --example custom_format -- --help`
- Run all integration tests, doc examples, and example tests:
  `cargo test --workspace --all-features && cargo test --examples`
