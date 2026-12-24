//! Interactive dispatcher for the 20 famous CLI examples.
//!
//! Run any modeled CLI and inspect its parsed `Debug` struct:
//!
//! ```text
//! $ cargo run --example famous -- git commit -am "hello" --no-verify
//! $ cargo run --example famous -- dd if=/dev/zero of=/tmp/out bs=4M conv=sync,noerror
//! $ cargo run --example famous -- ssh --help
//! ```

#[path = "../tests/famous_clis/mod.rs"]
mod famous_clis;

use std::env;
use std::ffi::OsString;
use std::io::{self, IsTerminal, Write};
use std::process::ExitCode;

use clic::Color;
use famous_clis::RunResult;

fn main() -> ExitCode {
    let mut args = env::args_os().skip(1);
    let Some(tool_os) = args.next() else {
        eprintln!(
            "usage: famous <tool> [args...]\ntools: {}",
            famous_clis::TOOLS.join(", ")
        );
        return ExitCode::from(clic::exit::USAGE);
    };
    let tool = tool_os.to_string_lossy();
    let rest: Vec<OsString> = args.collect();
    let env_vars: Vec<(OsString, OsString)> = env::vars_os().collect();
    let color_err = Color::Auto.use_color(io::stderr().is_terminal());

    match famous_clis::dispatch(&tool, rest, env_vars) {
        Ok(RunResult::Run { debug, warnings }) => {
            let mut stderr = io::stderr().lock();
            for warning in &warnings {
                if color_err {
                    let _ = writeln!(stderr, "{}", warning.display_colored());
                } else {
                    let _ = writeln!(stderr, "{warning}");
                }
            }
            println!("{debug}");
            ExitCode::SUCCESS
        }
        Ok(RunResult::Exit { stdout, code }) => {
            print!("{stdout}");
            let _ = io::stdout().flush();
            ExitCode::from(code)
        }
        Err(error) => {
            let mut stderr = io::stderr().lock();
            if color_err {
                let _ = writeln!(stderr, "{}", error.display_colored());
            } else {
                let _ = writeln!(stderr, "error: {error}");
            }
            if let Some(help) = error.help() {
                let _ = writeln!(stderr, "\n{help}");
            }
            ExitCode::from(error.exit_code())
        }
    }
}
