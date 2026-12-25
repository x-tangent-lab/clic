# clic User Guide

Task-oriented recipes for configuring real applications with `clic`. Examples use Rust; for exact Python and Mojo attribute spellings, see [`reference/attributes.md`](reference/attributes.md).

---

## 1. Layered Config Files and Auto-Discovery

Enable opt-in auto-discovery on the root command with `discover(...)` and customize local filenames with `config_name`:

```rust
use clic::{Clic, ConfigLayer, ParseOptions};

#[derive(Debug, Clic)]
#[clic(
    name = "svc",
    discover(system, user, walk_up, local, stop_at = [".git"]),
    config_name = [".svcrc", "svc"],
)]
struct Config {
    #[clic(default = 8080)]
    port: u16,
    #[clic(default = "127.0.0.1")]
    host: String,
}
```

- `walk_up` scans ancestors top-down to `cwd` and stops after including a directory containing `.git` (or on filesystem `st_dev` / owner `st_uid` boundaries).
- Users can pass explicit files via `SVC_CONFIG=/etc/a.toml:/etc/b.json`, `-c prod.toml`, `-c -` (stdin), or `<fmt>:<path>` for extensionless files (`-c toml:-`, `-c json:/dev/fd/63`).
- Users can skip auto-discovery with `--no-config`.

Attach embedded presets (below discovered files) or programmatic overlays (above discovered files, below `SVC_CONFIG` and `-c`) with `ParseOptions`:

```rust
let opts = ParseOptions::new()
    .with_config_layer(
        ConfigLayer::str("toml", "port = 9000\n")
            .with_name("preset")
            .before_discovered(),
    )
    .with_optional_config_file("/run/secrets/overrides.toml")
    .with_default_format("toml");

let cfg = Config::parse_with_options(opts);
```

---

## 2. Subcommands, Aliases, Default, and External Commands

Model nested command trees with `#[derive(Clic)]` enums and `#[clic(subcommand)]`:

```rust
use std::ffi::OsString;
use clic::Clic;

#[derive(Debug, Clic)]
enum Command {
    /// Start the HTTP server
    #[clic(default, alias = "run", hidden_alias = "s")]
    Serve {
        #[clic(short = 'p', default = 8080)]
        port: u16,
    },
    /// Database maintenance
    Db {
        #[clic(subcommand)]
        action: DbCommand,
    },
    /// Forward unknown subcommands verbatim
    #[clic(external)]
    External(Vec<OsString>),
}

#[derive(Debug, Clic)]
enum DbCommand {
    Migrate {
        #[clic(default = false)]
        dry_run: bool,
    },
}

#[derive(Debug, Clic)]
#[clic(name = "svc")]
struct Cli {
    #[clic(subcommand)]
    cmd: Command,
}
```

- Marking `Serve` with `#[clic(default)]` activates `Serve` automatically when no subcommand is passed on the CLI.
- Marking `External(Vec<OsString>)` with `#[clic(external)]` captures unrecognized subcommand verbs and all following tokens verbatim (including flags like `--help` intended for the wrapped tool).
- Wrap the subcommand field in `Option<Command>` when a command can run with no active subcommand.

---

## 3. Named Collections (`BTreeMap`) and Explicit Ordering

Because `clic` forbids positional lists of tables so layers can merge individual items by name, model collections of structured entries as `BTreeMap<K, V>` and pair them with an optional `order: Option<Vec<String>>` when execution order matters:

```rust
use std::collections::BTreeMap;
use clic::{Clic, ordered};

#[derive(Debug, Default, Clic)]
struct Target {
    #[clic(default = "127.0.0.1:80")]
    addr: String,
    tls: bool,
}

#[derive(Debug, Clic)]
#[clic(name = "proxy")]
struct Proxy {
    #[clic(default)]
    routes: BTreeMap<String, Target>,
    order: Option<Vec<String>>,
}
```

Users can configure routes from TOML (`[routes.api] addr = "..."`), environment (`PROXY_ROUTES__API__ADDR=...`), or CLI (`--routes.api.addr=...`, `--routes api='{ addr = "..." }'`, or `--routes k=v` for scalar maps). Resolve active items in explicit order with `clic::ordered`:

```rust
let active: Vec<Target> = ordered(proxy.routes, proxy.order)?;
```

- Keys omitted from `order` are dropped.
- Unknown or duplicate keys in `order` return `ErrorKind::Order`.
- When `order` is `None`, zero or one entry succeeds and two or more entries return `ErrorKind::Order`.

---

## 4. Secrets, File-Backed Secrets, and Interactive Prompting

Wrap sensitive fields in `Secret<T>`:

```rust
use clic::{Clic, Secret};

#[derive(Debug, Clic)]
#[clic(name = "deploy", interactive, redacted = "***")]
struct Deploy {
    #[clic(env = ["DEPLOY_TOKEN", "LEGACY_TOKEN"], secret_file, prompt(confirm))]
    token: Secret<String>,
}
```

- **Environment & files:** `DEPLOY_TOKEN` takes precedence over `LEGACY_TOKEN`. With `secret_file`, callers can also pass `DEPLOY_TOKEN_FILE=/run/secrets/token`, `LEGACY_TOKEN_FILE=...`, or `--token-file /run/secrets/token` without placing secret bytes in argv. Setting both `DEPLOY_TOKEN` and `DEPLOY_TOKEN_FILE` fails with `ErrorKind::Usage`.
- **Safe CLI refusal:** `--token mysecret` fails unless the field explicitly opts into `allow_cli`.
- **Interactive prompts:** When running on a TTY (with `CI` unset and `--no-interactive` absent), missing `token` prompts on `stderr` with terminal echo disabled and requires a second matching confirmation line (`prompt(confirm)`).
- **Redaction sentinel:** Any secret equal to `redacted` (`"***"`, default `"<redacted>"`) is rejected so unmodified `--print-default-config` templates cannot be deployed accidentally.
- **Reading the value:** Call `deploy.token.expose()` where the plaintext is needed; `Debug` always prints `"<redacted>"`.

To attach a custom UI or test double, implement `clic::Prompter` and pass it via `ParseOptions::new().with_prompter(...)`. Override `Prompter::prompt(&mut self, request: &PromptRequest<'_>)` to inspect structured metadata (`path`, `label`, `kind`, `choices`, `default`, `is_required`, `is_secret`).

---

## 5. Avoiding CLI Flag Collisions

`clic` rejects collisions between user fields and built-in flags at compile time (Rust) or schema compile time (FFI). Choose the strategy that fits the command:

1. **Namespace `clic`-specific meta-flags:** `#[clic(meta(prefix))]` renames `clic`-specific flags to `--clic-print-config`, `--clic-unset`, `--clic-completions`, etc., while keeping `--help`, `--version`, and `--config` unprefixed.
2. **Rename or disable individual meta-flags:** `#[clic(meta(config = "cfg", short_config = false, unset = false))]` frees `-c`, `--config`, and `--unset` for user fields.
3. **Reserve `--...` for built-ins with bare overrides:** `#[clic(overrides = "bare")]` exposes user fields as `port=9000` / `routes.web.to=10.0.0.1:80`, eliminating all clashes between user keys and `--` flags. Use `overrides = "both"` to allow both styles.
4. **Remap deep paths to ergonomics flags:** `#[clic(remap("routes.web.to" => "to", short = 't', exclusive))]` exposes `-t` / `--to` and rejects `--routes.web.to` with a hint pointing at `--to`.
5. **Restrict sources:** `#[clic(no_cli)]` or `#[clic(config_only)]` removes a field from the CLI flag namespace altogether. Setting `no_config` on the root without any `config` opt-in disables `-c` / `--config` automatically.

---

## 6. Custom Types, Validators, and Config Formats

### Leaf Parsers (`from_str`, `parse`, macros, and `Serde<T>`)

- **One-off field using `FromStr`:** `#[clic(from_str)]` works on any `FromStr` leaf and composes through `Option`, `Secret`, `Box`, `Arc`, `Vec`, sets, arrays, and maps.
- **Custom parser function:** `#[clic(parse = parse_duration)]` accepts `fn(&str) -> Result<T, E>` where `E: Display`, composing through the same containers.
- **Reusable domain type:** Implement `Value` or `MapKey` once across all structs with `clic::impl_value_from_str!(Port, "port");` or `clic::impl_map_key_from_str!(Region, "region");`.
- **Existing `serde::Deserialize` types:** Enable the `serde` feature and wrap the field in `clic::Serde<T>`.

### Validators

Validators compose at three levels and run during both parsing and direct `.validate()`:

- **Field level:** `#[clic(validate = check_port)]` (`fn(&T) -> Result<(), E>` where `E: ToString`). Runs live during interactive prompting so invalid answers re-prompt immediately.
- **Variant level:** `#[clic(validate = check_serve)]` on an enum variant (`fn(&Enum) -> Result<(), E>`).
- **Container level:** `#[clic(validate = check_cli)]` on a named struct, newtype struct, or enum (`fn(&Self) -> Result<(), E>`).

### Custom Tail Parsers (`parse_args` and `trigger`)

When a command mixes standard root options/positionals with a domain-specific trailing grammar (recursive filter expressions, chained requests, or scoped multi-stage pipelines), attach `parse_args` and an optional `trigger` predicate to a `positional, trailing` field:

```rust
use std::ffi::{OsStr, OsString};
use clic::Clic;

#[derive(Debug, Default)]
struct Expr(Vec<OsString>);

fn is_expr_start(tok: &OsStr) -> bool {
    let s = tok.as_encoded_bytes();
    s == b"(" || s == b"!" || (s.starts_with(b"-") && s.len() > 1)
}

fn parse_expr(args: &[OsString]) -> Result<Expr, String> {
    Ok(Expr(args.to_vec()))
}

#[derive(Debug, Clic)]
#[clic(name = "search", no_config)]
struct Search {
    #[clic(short = 'L')]
    follow: bool,
    #[clic(positional, default)]
    paths: Vec<String>,
    #[clic(
        positional,
        trailing,
        trigger = is_expr_start,
        parse_args = parse_expr,
        default
    )]
    expr: Expr,
}
```

- Built-in meta-flags (`--help`, `--version`) and declared root flags (`-L`) always match first.
- Once an unmatched token satisfies `trigger` (before `--`), `clic` hands that token and every remaining raw `OsString` token to `expr` (rolling back any partially matched short-flag cluster first).
- Passing `--` disables `trigger` so literal tokens like `(` or `-name` flow into `paths`.
- `parse_args` also works without `trigger` on any trailing positional and accepts string arrays from config files.

### Custom Config Formats

Implement `clic::ConfigFormat` (`extensions()` and `parse()`, plus optional `serialize()` for `--print-config <ext>`) and register it via `ParseOptions::new().with_format(MyFormat)`. See [`crates/clic/examples/custom_format.rs`](../crates/clic/examples/custom_format.rs) for a complete runnable implementation.

---

## 7. Option Packs and Clean Process Lifecycle

Embed standard option packs via `#[clic(flatten)]` (auto-flattened in Python and Mojo):

```rust
use std::process::ExitCode;
use clic::{Clic, Color, Format, Verbosity, write_outcome_colored};
use std::io::{self, IsTerminal};

#[derive(Debug, Clic)]
#[clic(name = "tool", version)]
struct Tool {
    #[clic(flatten)]
    verbosity: Verbosity, // -v/-vv/-vvv, -q/--quiet, --verbosity
    #[clic(flatten)]
    color: Color,         // --color auto|always|never
    #[clic(flatten)]
    format: Format,       // --format text|json
}

fn main() -> ExitCode {
    let result = Tool::try_parse();
    let use_stdout = Color::Auto.use_color(io::stdout().is_terminal());
    let use_stderr = Color::Auto.use_color(io::stderr().is_terminal());
    let parsed = match write_outcome_colored(
        result,
        &mut io::stdout().lock(),
        &mut io::stderr().lock(),
        use_stdout,
        use_stderr,
    ) {
        Ok(p) => p,
        Err(code) => return ExitCode::from(code),
    };
    let _ = (parsed.value.verbosity.level(), parsed.value.color, parsed.value.format);
    ExitCode::SUCCESS
}
```

Using `try_parse` + `write_outcome` / `write_outcome_colored` returns `ExitCode` instead of calling `std::process::exit`, ensuring Rust destructors run on `--help`, `--version`, and errors.

---

## 8. Deterministic Testing

`parse_from` and `parse_with` never read process `argv`, process `env`, or process `stdin`, never touch real terminals (defaulting to `NoPrompt`), and never call `process::exit`:

```rust
use clic::{Clic, Outcome, ParseOptions};

let opts = ParseOptions::new()
    .with_cwd("/tmp/test-project")
    .with_system_config_dir("/tmp/test-etc")
    .with_base_config_str("toml", "port = 7000\n")
    .with_stdin("host = \"0.0.0.0\"\n")
    .with_help_width(80);

let Outcome::Run(parsed) = Config::parse_with(
    ["-c", "-", "--port", "9000"],
    [("SVC_HOST", "localhost")],
    opts,
)? else {
    panic!("expected Outcome::Run");
};
assert_eq!(parsed.value.port, 9000);
assert!(parsed.value.validate().is_ok());
```

Combine `.with_prompter(MockPrompter)` to test interactive flows, re-prompt loops, confirmation prompts, and cancellation (`Ok(None)` -> `ErrorKind::Cancelled`) without allocating a PTY.
