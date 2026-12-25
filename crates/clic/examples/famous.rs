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
use std::io::{self, IsTerminal};
use std::process::ExitCode;

use clic::{Color, write_outcome_colored};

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
    let color_out = Color::Auto.use_color(io::stdout().is_terminal());
    let color_err = Color::Auto.use_color(io::stderr().is_terminal());
    let mut stdout = io::stdout().lock();
    let mut stderr = io::stderr().lock();

    match write_outcome_colored(
        famous_clis::dispatch(&tool, rest, env_vars),
        &mut stdout,
        &mut stderr,
        color_out,
        color_err,
    ) {
        Ok(parsed) => {
            println!("{}", parsed.value);
            ExitCode::SUCCESS
        }
        Err(code) => ExitCode::from(code),
    }
}
