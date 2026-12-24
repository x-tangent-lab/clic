//! Famous CLI example 13: `systemctl`.
//! Exercises `Option<Subcommand>` (optional verb), `BTreeSet` / `HashSet`,
//! `deprecated` unit-enum variant, nested `no_cli` scope with selective
//! `#[clic(cli)]` opt-in, `meta(help_subcommand = false, unset = false)`,
//! and `clic::exit` helpers.

use std::collections::{BTreeSet, HashSet};

use clic::Clic;

#[derive(Debug, Default, PartialEq, Clic)]
pub enum UnitState {
    #[default]
    Active,
    Failed,
    Inactive,
    #[clic(deprecated = "use `inactive` instead")]
    Legacy,
}

#[derive(Debug, Default, PartialEq, Clic)]
#[clic(no_cli)]
pub struct DaemonPolicy {
    #[clic(cli, default = 30, min = 1)]
    pub timeout_sec: u32,
    #[clic(default = "/run/systemd/private")]
    pub bus_socket: String,
}

#[derive(Debug, PartialEq, Clic)]
pub enum SystemctlCommand {
    /// Start one or more units
    Start {
        #[clic(positional, non_empty)]
        units: Vec<String>,
    },
    /// Stop one or more units
    Stop {
        #[clic(positional, non_empty)]
        units: Vec<String>,
    },
    /// Show unit status
    Status {
        #[clic(positional)]
        unit: Option<String>,
    },
}

/// Service manager CLI modeled after `systemctl`.
#[derive(Debug, PartialEq, Clic)]
#[clic(
    name = "systemctl",
    version = "256",
    meta(help_subcommand = false, unset = false)
)]
pub struct SystemctlCli {
    pub user: bool,
    #[clic(default = UnitState::Active)]
    pub state: UnitState,
    #[clic(delimiter = ',', default)]
    pub types: BTreeSet<String>,
    #[clic(delimiter = ',', default)]
    pub properties: HashSet<String>,
    pub daemon: DaemonPolicy,
    #[clic(subcommand)]
    pub cmd: Option<SystemctlCommand>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use clic::{ErrorKind, Outcome, WarningKind, exit};

    #[test]
    fn systemctl_optional_subcommand_sets_and_deprecated_variant() {
        let Outcome::Run(parsed) = SystemctlCli::parse_from(
            [
                "--user",
                "--state",
                "legacy",
                "--types",
                "service,socket,service",
                "--properties",
                "MainPID,ActiveState",
                "--daemon.timeout-sec=60",
            ],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert!(parsed.value.user);
        assert!(parsed.value.cmd.is_none());
        assert_eq!(parsed.value.state, UnitState::Legacy);
        assert_eq!(parsed.value.types.len(), 2);
        assert!(parsed.value.properties.contains("MainPID"));
        assert_eq!(parsed.value.daemon.timeout_sec, 60);
        assert_eq!(parsed.warnings.len(), 1);
        assert_eq!(parsed.warnings[0].kind(), WarningKind::Deprecated);
    }

    #[test]
    fn systemctl_scope_no_cli_disabled_meta_and_exit_codes() {
        let hidden_cli = SystemctlCli::parse_from(
            ["--daemon.bus-socket=/tmp/sock"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap_err();
        assert_eq!(hidden_cli.kind(), ErrorKind::Usage);
        assert_eq!(hidden_cli.exit_code(), exit::USAGE);

        let no_unset =
            SystemctlCli::parse_from(["--unset", "user"], Vec::<(&str, &str)>::new()).unwrap_err();
        assert_eq!(no_unset.kind(), ErrorKind::Usage);

        let no_help_verb =
            SystemctlCli::parse_from(["help"], Vec::<(&str, &str)>::new()).unwrap_err();
        assert_eq!(no_help_verb.kind(), ErrorKind::Usage);

        assert_eq!(exit::OK, 0);
        assert_eq!(exit::ERROR, 1);
        assert_eq!(exit::FAILED, 125);
    }
}
