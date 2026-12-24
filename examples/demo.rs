//! Runnable multi-command CLI example demonstrating config discovery,
//! TOML/JSON layering, environment variables, dotted CLI overrides, `--unset`,
//! standard option packs, `Secret<T>`, interactive prompting, and built-in
//! meta-actions (`--help`, `--print-config`, `--print-default-config`,
//! `--completions`).
//!
//! Try running from a terminal:
//!
//! ```text
//! $ cargo run --example demo -- --help
//! $ cargo run --example demo -- --print-default-config
//! $ cargo run --example demo -- serve --help
//!
//! $ DEMO_TOKEN=secret cargo run --quiet --example demo -- \
//!     -vv serve --routes.web.target=127.0.0.1:80 --routes.web.tls=true
//! verbosity: Debug
//! color: Auto (format: Text)
//! token: "<redacted>" (6 chars)
//! loaded files: []
//! serve: port=8080 strict=false mode=Fast data_dir=data allow=[] routes=[Route { target: "127.0.0.1:80", tls: true }]
//!
//! $ DEMO_TOKEN=secret DEMO_SERVE__PORT=9000 cargo run --quiet --example demo -- \
//!     --print-config -vv serve --routes.web.target=127.0.0.1:80 --routes.web.tls=true
//! # Config files loaded: (none)
//! # Active subcommand: serve
//! verbosity = "debug"  # from cli -v
//! ...
//! token = "<redacted>"  # from env DEMO_TOKEN
//! [serve]
//! port = 9000  # from env DEMO_SERVE__PORT
//! ...
//! [serve.routes.web]
//! target = "127.0.0.1:80"  # from cli --routes.web.target=127.0.0.1:80
//! tls = true  # from cli --routes.web.tls=true
//!
//! $ cargo run --example demo -- --interactive --print-config
//! $ cargo test --example demo
//! ```

use std::collections::BTreeMap;

use clic::{Clic, Color, Format, Secret, Verbosity};

/// Named upstream route merged recursively across layers.
#[derive(Debug, PartialEq, Clic)]
struct Route {
    /// Upstream host:port target
    target: String,
    /// Enable TLS when connecting upstream
    tls: bool,
}

/// Execution mode for `serve`.
#[derive(Debug, PartialEq, Clic)]
enum Mode {
    Fast,
    Safe,
}

/// Subcommands supported by `demo`.
#[derive(Debug, PartialEq, Clic)]
enum Command {
    /// Start the service
    Serve {
        /// Port to listen on
        #[clic(short = 'p', default = 8080, min = 1, max = 65535)]
        port: u16,
        /// Reject unknown clients
        strict: bool,
        /// Allowed client origins (repeatable on CLI)
        #[clic(default)]
        allow: Vec<String>,
        /// Named routes (override via `--routes.web.target=...`)
        #[clic(default)]
        routes: BTreeMap<String, Route>,
        /// Explicit route evaluation order for `clic::ordered`
        route_order: Option<Vec<String>>,
        /// Execution mode
        #[clic(default = Mode::Fast)]
        mode: Mode,
        /// Data directory (relative paths resolve against the source file or cwd)
        #[clic(default = "data")]
        data_dir: clic::Path,
    },
    /// Validate one or more target paths
    Check {
        /// Primary file or directory to inspect
        #[clic(positional)]
        target: clic::Path,
        /// Additional paths
        #[clic(positional, default)]
        extras: Vec<String>,
    },
    /// Print current daemon status
    Status,
}

/// Example CLI uniting config files, environment variables, CLI flags, and
/// interactive prompts.
#[derive(Debug, PartialEq, Clic)]
#[clic(
    name = "demo",
    version = "1.0.0",
    discover(local),
    config_name = "demo",
    interactive
)]
struct DemoCli {
    #[clic(flatten)]
    verbosity: Verbosity,
    #[clic(flatten)]
    color: Color,
    #[clic(flatten)]
    format: Format,
    /// API access token (set via `DEMO_TOKEN`, config file, or TTY prompt)
    #[clic(env = "DEMO_TOKEN")]
    token: Secret<String>,
    #[clic(subcommand)]
    cmd: Command,
}

fn main() {
    let parsed = DemoCli::parse_details();
    let cli = parsed.value;
    println!("verbosity: {:?}", cli.verbosity.level());
    println!("color: {:?} (format: {:?})", cli.color, cli.format);
    println!(
        "token: {:?} ({} chars)",
        cli.token,
        cli.token.expose().len()
    );
    println!("loaded files: {:?}", parsed.files);
    match cli.cmd {
        Command::Serve {
            port,
            strict,
            allow,
            routes,
            route_order,
            mode,
            data_dir,
        } => {
            let ordered = clic::ordered(routes, route_order).unwrap_or_else(|err| {
                eprintln!("error: {err}");
                std::process::exit(i32::from(err.exit_code()));
            });
            println!(
                "serve: port={port} strict={strict} mode={mode:?} data_dir={} allow={allow:?} routes={ordered:?}",
                data_dir.display()
            );
        }
        Command::Check { target, extras } => {
            println!("check: target={} extras={extras:?}", target.display());
        }
        Command::Status => {
            println!("status: ok");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::fs;
    use std::io;
    use std::time::{SystemTime, UNIX_EPOCH};

    use clic::{LogLevel, Outcome, ParseOptions, Prompter, exit};

    use super::*;

    struct MockPrompter(VecDeque<String>);

    impl Prompter for MockPrompter {
        fn is_interactive(&self) -> bool {
            true
        }

        fn prompt_line(&mut self, _prompt: &str) -> io::Result<Option<String>> {
            Ok(self.0.pop_front())
        }

        fn prompt_secret(&mut self, prompt: &str) -> io::Result<Option<String>> {
            self.prompt_line(prompt)
        }
    }

    #[test]
    fn demo_merges_local_config_env_and_cli_overrides() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("clic-ex-demo-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("demo.toml"),
            "[serve]\nport = 7000\nroute_order = [\"api\", \"web\"]\n\
             [serve.routes.web]\ntarget = \"127.0.0.1:80\"\n\
             [serve.routes.old]\ntarget = \"127.0.0.1:1\"\n",
        )
        .unwrap();

        let Outcome::Run(parsed) = DemoCli::parse_with(
            [
                "-vv",
                "serve",
                "--routes.web.tls=true",
                "--unset",
                "routes.old",
            ],
            [
                ("DEMO_TOKEN", "top-secret"),
                ("DEMO_SERVE__ROUTES__API__TARGET", "127.0.0.1:9000"),
            ],
            ParseOptions::new().with_cwd(&dir),
        )
        .unwrap() else {
            panic!("expected Run");
        };

        assert_eq!(parsed.files.len(), 1);
        assert_eq!(parsed.value.verbosity.level(), LogLevel::Debug);
        assert_eq!(parsed.value.token.expose(), "top-secret");
        let Command::Serve {
            port,
            routes,
            route_order,
            ..
        } = parsed.value.cmd
        else {
            panic!("expected Serve");
        };
        assert_eq!(port, 7000);
        let ordered = clic::ordered(routes, route_order).unwrap();
        assert_eq!(ordered[0].target, "127.0.0.1:9000");
        assert!(ordered[1].tls);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn demo_supports_interactive_prompt_and_print_config() {
        let Outcome::Exit { stdout, code, .. } = DemoCli::parse_with(
            ["--no-config", "--print-config"],
            Vec::<(&str, &str)>::new(),
            ParseOptions::new().with_prompter(MockPrompter(
                ["prompted-tok".into(), "status".into()].into(),
            )),
        )
        .unwrap() else {
            panic!("expected Exit");
        };
        assert_eq!(code, exit::OK);
        assert!(
            stdout.contains("token = \"<redacted>\"  # from prompt"),
            "{stdout}"
        );
        assert!(!stdout.contains("prompted-tok"), "{stdout}");
    }
}
