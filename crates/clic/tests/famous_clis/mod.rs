//! 20 famous CLI models exercising orthogonal `clic` capabilities.

pub mod aws;
pub mod cargo;
pub mod curl;
pub mod dd;
pub mod docker;
pub mod ffmpeg;
pub mod find;
pub mod gh;
pub mod git;
pub mod jq;
pub mod kubectl;
pub mod nginx;
pub mod prometheus;
pub mod psql;
pub mod rg;
pub mod rsync;
pub mod ssh;
pub mod systemctl;
pub mod tar;
pub mod terraform;

#[cfg(test)]
pub mod support;

use std::ffi::OsString;
use std::fmt::Debug;

use clic::{Clic, Error, ErrorKind, Outcome, ParseOptions, Warning};

/// Canonical names of all 20 modeled CLIs.
pub const TOOLS: &[&str] = &[
    "git",
    "curl",
    "rg",
    "ssh",
    "docker",
    "kubectl",
    "tar",
    "dd",
    "ffmpeg",
    "cargo",
    "psql",
    "aws",
    "systemctl",
    "nginx",
    "jq",
    "find",
    "rsync",
    "gh",
    "terraform",
    "prometheus",
];

/// Rendered result of dispatching one famous CLI example.
#[derive(Debug)]
pub enum RunResult {
    Run {
        debug: String,
        warnings: Vec<Warning>,
    },
    Exit {
        stdout: String,
        code: u8,
    },
}

/// Parses `args` and `env` with command `T` and returns either its `{:#?}`
/// representation or meta-action output.
pub fn run_cli<T: Clic + Debug>(
    args: Vec<OsString>,
    env: Vec<(OsString, OsString)>,
    options: ParseOptions,
) -> Result<RunResult, Error> {
    match T::parse_with(args, env, options)? {
        Outcome::Run(parsed) => Ok(RunResult::Run {
            debug: format!("{:#?}", parsed.value),
            warnings: parsed.warnings,
        }),
        Outcome::Exit { stdout, code, .. } => Ok(RunResult::Exit { stdout, code }),
        _ => unreachable!("unexpected Outcome variant"),
    }
}

/// Parses `args` and `env` with the selected CLI model and returns its
/// formatted `Debug` output or meta-action output.
pub fn dispatch(
    tool: &str,
    args: Vec<OsString>,
    env: Vec<(OsString, OsString)>,
) -> Result<RunResult, Error> {
    match tool {
        "git" => run_cli::<git::GitCli>(args, env, ParseOptions::new()),
        "curl" => run_cli::<curl::CurlCli>(args, env, ParseOptions::new()),
        "rg" => run_cli::<rg::RgCli>(args, env, ParseOptions::new()),
        "ssh" => run_cli::<ssh::SshCli>(
            args,
            env,
            ParseOptions::new().with_format(ssh::SshCfgFormat),
        ),
        "docker" => run_cli::<docker::DockerCli>(args, env, ParseOptions::new()),
        "kubectl" => run_cli::<kubectl::KubectlCli>(args, env, ParseOptions::new()),
        "tar" => run_cli::<tar::TarCli>(args, env, ParseOptions::new()),
        "dd" => run_cli::<dd::DdCli>(args, env, ParseOptions::new()),
        "ffmpeg" => run_cli::<ffmpeg::FfmpegCli>(args, env, ParseOptions::new()),
        "cargo" => run_cli::<cargo::CargoCli>(args, env, ParseOptions::new()),
        "psql" => run_cli::<psql::PsqlCli>(args, env, ParseOptions::new()),
        "aws" => run_cli::<aws::AwsCli>(args, env, ParseOptions::new()),
        "systemctl" => run_cli::<systemctl::SystemctlCli>(args, env, ParseOptions::new()),
        "nginx" => run_cli::<nginx::NginxCli>(args, env, ParseOptions::new()),
        "jq" => run_cli::<jq::JqCli>(args, env, ParseOptions::new()),
        "find" => run_cli::<find::FindCli>(args, env, ParseOptions::new()),
        "rsync" => run_cli::<rsync::RsyncCli>(args, env, ParseOptions::new()),
        "gh" => run_cli::<gh::GhCli>(args, env, ParseOptions::new()),
        "terraform" => run_cli::<terraform::TerraformCli>(args, env, ParseOptions::new()),
        "prometheus" => run_cli::<prometheus::PrometheusCli>(args, env, ParseOptions::new()),
        other => Err(Error::new(
            ErrorKind::Usage,
            format!(
                "unknown tool `{other}` (expected one of: {})",
                TOOLS.join(", ")
            ),
        )),
    }
}
