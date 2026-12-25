//! Famous CLI example 10: `cargo`.
//! Exercises `discover(walk_up, local, stop_at = [".git"])`, multi-stem
//! `config_name`, `last` positional (`cargo run -- --app-flag`), `external`
//! subcommand, wildcard `remap("profiles.*" => "profile.*")`, `strict_env`,
//! `min_len`/`max_len`/`unique`, and `Verbosity` + `Color` packs.

use std::collections::BTreeMap;
use std::ffi::OsString;

use clic::{Clic, Color, Verbosity};

#[derive(Debug, Default, PartialEq, Clic)]
pub struct BuildProfile {
    #[clic(default = 0, max = 3)]
    pub opt_level: u8,
    pub lto: bool,
}

#[derive(Debug, PartialEq, Clic)]
pub enum CargoCommand {
    /// Compile the current package
    Build {
        release: bool,
        #[clic(short = 'p')]
        package: Option<String>,
        #[clic(delimiter = ',', min_len = 1_usize, max_len = 8_usize, unique)]
        features: Option<Vec<String>>,
    },
    /// Run a binary target of the local package
    Run {
        bin: Option<String>,
        #[clic(positional, last, default)]
        args: Vec<String>,
    },
    /// Forward unknown subcommands to `cargo-*` extensions
    #[clic(external)]
    External(Vec<OsString>),
}

/// Rust package manager CLI modeled after `cargo`.
#[derive(Debug, PartialEq, Clic)]
#[clic(
    name = "cargo",
    version = "1.85.0",
    discover(walk_up, local, stop_at = [".git"]),
    config_name = [".cargo-config", "cargo"],
    strict_env,
    remap("profiles.*" => "profile.*")
)]
pub struct CargoCli {
    #[clic(flatten)]
    pub verbosity: Verbosity,
    #[clic(flatten)]
    pub color: Color,
    #[clic(default)]
    pub profiles: BTreeMap<String, BuildProfile>,
    #[clic(subcommand)]
    pub cmd: CargoCommand,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::famous_clis::support::TempDir;
    use clic::{ErrorKind, LogLevel, Outcome, ParseOptions};

    #[test]
    fn cargo_wildcard_remap_last_args_walk_up_and_external() {
        let tmp = TempDir::new("cargo-ws");
        tmp.write("ws/.git/HEAD", "ref: refs/heads/main\n");
        tmp.write(
            "ws/.cargo-config.toml",
            "[profiles.release]\nopt_level = 3\nlto = true\n",
        );
        let crate_dir = tmp.path().join("ws/crates/app");
        std::fs::create_dir_all(&crate_dir).unwrap();

        let Outcome::Run(parsed) = CargoCli::parse_with(
            [
                "-v",
                "--profile.dev.opt-level=1",
                "build",
                "--release",
                "--features",
                "json,yaml",
            ],
            Vec::<(&str, &str)>::new(),
            ParseOptions::new().with_cwd(&crate_dir),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(parsed.value.verbosity.level(), LogLevel::Info);
        assert_eq!(parsed.value.profiles["release"].opt_level, 3);
        assert!(parsed.value.profiles["release"].lto);
        assert_eq!(parsed.value.profiles["dev"].opt_level, 1);
        let CargoCommand::Build {
            release, features, ..
        } = parsed.value.cmd
        else {
            panic!("expected Build");
        };
        assert!(release);
        assert_eq!(features.unwrap(), ["json", "yaml"]);

        let Outcome::Run(run) = CargoCli::parse_from(
            ["--no-config", "run", "--bin", "srv", "--", "--port", "8080"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(
            run.value.cmd,
            CargoCommand::Run {
                bin: Some("srv".into()),
                args: vec!["--port".into(), "8080".into()],
            }
        );

        let Outcome::Run(ext) = CargoCli::parse_from(
            ["--no-config", "watch", "-x", "test"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(
            ext.value.cmd,
            CargoCommand::External(vec![
                OsString::from("watch"),
                OsString::from("-x"),
                OsString::from("test"),
            ])
        );
    }

    #[test]
    fn cargo_strict_env_and_feature_uniqueness_and_len_bounds() {
        let env_err =
            CargoCli::parse_from(["--no-config", "build"], [("CARGO_TYPO_VAR", "1")]).unwrap_err();
        assert_eq!(env_err.kind(), ErrorKind::Deserialize);

        let dup = CargoCli::parse_from(
            ["--no-config", "build", "--features", "a,b,a"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap_err();
        assert_eq!(dup.kind(), ErrorKind::Validation);

        let too_many = CargoCli::parse_from(
            [
                "--no-config",
                "build",
                "--features",
                "f1,f2,f3,f4,f5,f6,f7,f8,f9",
            ],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap_err();
        assert_eq!(too_many.kind(), ErrorKind::Validation);
    }
}
