//! Runnable CLI example demonstrating `#[clic(meta_prefix)]` collision-free
//! flag namespacing, a custom pluggable [`clic::ConfigFormat`] (`.kv` files
//! with line spans), and standardized [`clic::exit`] codes.
//!
//! Try running from a terminal:
//! - `cargo run --example custom_format -- --help`
//! - `cargo run --example custom_format -- --interactive --clic-print-config`
//! - `cargo test --example custom_format`

use std::env;
use std::io::{self, Write};
use std::process;
use std::rc::Rc;

use clic::tree::{Entry, Node, Origin, Scalar, Table};
use clic::{Clic, ConfigFormat, Error, ErrorKind, Issue, Outcome, ParseOptions};

/// Minimal `key = value` config file format with exact line numbers on errors.
struct KvFormat;

impl ConfigFormat for KvFormat {
    fn extensions(&self) -> &[&str] {
        &["kv"]
    }

    fn parse(&self, origin: &Rc<Origin>, text: &str) -> Result<Table, Error> {
        let mut table = Table::new();
        let mut offset = 0usize;
        for line in text.split_inclusive('\n') {
            let trimmed = line.trim();
            if !trimmed.is_empty() && !trimmed.starts_with('#') {
                let Some((key, val)) = trimmed.split_once('=') else {
                    let mut issue = Issue::new(ErrorKind::Syntax, "expected `key = value` syntax")
                        .with_origin(origin.name.clone());
                    if let Some(loc) = origin.line(offset) {
                        issue = issue.with_line(loc);
                    }
                    return Err(Error::from_issue(issue));
                };
                table.insert(
                    key.trim().to_owned(),
                    Entry::new(
                        Node::Scalar(Scalar::String(val.trim().to_owned())),
                        Rc::clone(origin),
                        Some(offset),
                    ),
                );
            }
            offset += line.len();
        }
        Ok(table)
    }
}

/// Tool owning its own `--interactive` flag via `#[clic(meta_prefix)]`
/// (moving `clic`'s built-ins to `--clic-interactive`, `--clic-print-config`,
/// `--clic-unset`, etc.).
#[derive(Debug, PartialEq, Clic)]
#[clic(name = "kvtool", version = "1.0.0", meta_prefix)]
struct KvTool {
    /// Enable the tool's own interactive shell mode
    interactive: bool,
    /// Workspace label
    #[clic(default = "default")]
    label: String,
    /// Optional greeting message
    greeting: Option<String>,
}

fn main() {
    let args = env::args_os().skip(1);
    let vars = env::vars_os();
    let options = ParseOptions::new().with_format(KvFormat);

    match KvTool::parse_with(args, vars, options) {
        Ok(Outcome::Run(parsed)) => {
            println!("kvtool: {:?}", parsed.value);
            println!("files: {:?}", parsed.files);
        }
        Ok(Outcome::Exit { stdout, code }) => {
            let _ = io::stdout().write_all(stdout.as_bytes());
            process::exit(i32::from(code));
        }
        Err(err) => {
            eprintln!("error: {err}");
            process::exit(i32::from(err.exit_code()));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    use clic::exit;

    use super::*;

    #[test]
    fn custom_kv_format_and_meta_prefix_work_together() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("clic-ex-kv-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("app.kv"),
            "# comment\nlabel = staging\ngreeting = hello\n",
        )
        .unwrap();

        let Outcome::Run(parsed) = KvTool::parse_with(
            ["-c", "app.kv", "--interactive", "--clic-unset", "greeting"],
            Vec::<(&str, &str)>::new(),
            ParseOptions::new().with_cwd(&dir).with_format(KvFormat),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert!(parsed.value.interactive);
        assert_eq!(parsed.value.label, "staging");
        assert_eq!(parsed.value.greeting, None);

        // Built-in `--clic-print-config` coexists with user's `--interactive`.
        let Outcome::Exit { stdout, code } = KvTool::parse_with(
            ["-c", "app.kv", "--interactive", "--clic-print-config"],
            Vec::<(&str, &str)>::new(),
            ParseOptions::new().with_cwd(&dir).with_format(KvFormat),
        )
        .unwrap() else {
            panic!("expected Exit");
        };
        assert_eq!(code, exit::OK);
        assert!(stdout.contains("label = \"staging\"  # from"), "{stdout}");
        assert!(
            stdout.contains("interactive = true  # from cli --interactive"),
            "{stdout}"
        );

        // Malformed `.kv` file reports line number and `ErrorKind::Syntax`.
        fs::write(dir.join("bad.kv"), "label = ok\nnot-a-pair\n").unwrap();
        let err = KvTool::parse_with(
            ["-c", "bad.kv"],
            Vec::<(&str, &str)>::new(),
            ParseOptions::new().with_cwd(&dir).with_format(KvFormat),
        )
        .unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Syntax);
        assert!(err.to_string().contains("2 | not-a-pair"), "{err}");

        let _ = fs::remove_dir_all(&dir);
    }
}
