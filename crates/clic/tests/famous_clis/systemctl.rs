//! Famous CLI example 13: `systemctl` (256).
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

#[derive(Debug, Clone, Copy, PartialEq, Clic)]
pub enum JobMode {
    Fail,
    Replace,
    ReplaceIrreversibly,
    Isolate,
    IgnoreDependencies,
    IgnoreRequirements,
    Flush,
    Triggering,
}

#[derive(Debug, Clone, Copy, PartialEq, Clic)]
pub enum CheckInhibitors {
    Auto,
    Yes,
    No,
}

#[derive(Debug, Clone, Copy, PartialEq, Clic)]
pub enum KillWhom {
    All,
    Control,
    Main,
}

#[derive(Debug, Clone, Copy, PartialEq, Clic)]
pub enum PresetMode {
    Full,
    EnableOnly,
    DisableOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Clic)]
pub enum JournalOutput {
    Short,
    ShortPrecise,
    ShortIso,
    ShortIsoPrecise,
    ShortFull,
    ShortMonotonic,
    ShortUnix,
    ShortDelta,
    Verbose,
    Export,
    Json,
    JsonPretty,
    JsonSse,
    Cat,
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
pub struct MountImageArgs {
    #[clic(positional, non_empty)]
    pub unit: String,
    #[clic(positional, non_empty)]
    pub image: String,
    #[clic(positional)]
    pub destination: Option<String>,
    #[clic(positional)]
    pub mount_options: Option<String>,
}

#[derive(Debug, PartialEq, Clic)]
pub enum SystemctlCommand {
    /// List units currently in memory
    ListUnits {
        #[clic(positional, default)]
        patterns: Vec<String>,
    },
    /// List automount units currently in memory, ordered by path
    ListAutomounts {
        #[clic(positional, default)]
        patterns: Vec<String>,
    },
    /// List path units currently in memory, ordered by path
    ListPaths {
        #[clic(positional, default)]
        patterns: Vec<String>,
    },
    /// List socket units currently in memory, ordered by address
    ListSockets {
        #[clic(positional, default)]
        patterns: Vec<String>,
    },
    /// List timer units currently in memory, ordered by next elapse
    ListTimers {
        #[clic(positional, default)]
        patterns: Vec<String>,
    },
    /// Check whether units are active
    IsActive {
        #[clic(positional, non_empty)]
        patterns: Vec<String>,
    },
    /// Check whether units are failed or system is in degraded state
    IsFailed {
        #[clic(positional, default)]
        patterns: Vec<String>,
    },
    /// Show runtime status of one or more units
    Status {
        #[clic(positional, default)]
        targets: Vec<String>,
    },
    /// Show properties of one or more units/jobs or the manager
    Show {
        #[clic(positional, default)]
        targets: Vec<String>,
    },
    /// Show files and drop-ins of specified units
    Cat {
        #[clic(positional, non_empty)]
        patterns: Vec<String>,
    },
    /// Recursively show unit dependencies
    ListDependencies {
        #[clic(positional, default)]
        units: Vec<String>,
    },
    /// Start (activate) one or more units
    Start {
        #[clic(positional, non_empty)]
        units: Vec<String>,
    },
    /// Stop (deactivate) one or more units
    Stop {
        #[clic(positional, non_empty)]
        units: Vec<String>,
    },
    /// Reload one or more units
    Reload {
        #[clic(positional, non_empty)]
        units: Vec<String>,
    },
    /// Start or restart one or more units
    Restart {
        #[clic(positional, non_empty)]
        units: Vec<String>,
    },
    /// Restart one or more units if active
    TryRestart {
        #[clic(positional, non_empty)]
        units: Vec<String>,
    },
    /// Reload one or more units if possible, otherwise start or restart
    ReloadOrRestart {
        #[clic(positional, non_empty)]
        units: Vec<String>,
    },
    /// If active, reload one or more units, otherwise restart
    TryReloadOrRestart {
        #[clic(positional, non_empty)]
        units: Vec<String>,
    },
    /// Start one unit and stop all others
    Isolate {
        #[clic(positional, non_empty)]
        unit: String,
    },
    /// Send signal to processes of a unit
    Kill {
        #[clic(positional, non_empty)]
        units: Vec<String>,
    },
    /// Clean runtime, cache, state, logs or configuration of unit
    Clean {
        #[clic(positional, non_empty)]
        units: Vec<String>,
    },
    /// Freeze execution of unit processes
    Freeze {
        #[clic(positional, non_empty)]
        patterns: Vec<String>,
    },
    /// Resume execution of a frozen unit
    Thaw {
        #[clic(positional, non_empty)]
        patterns: Vec<String>,
    },
    /// Set one or more properties of a unit
    SetProperty {
        #[clic(positional, non_empty)]
        unit: String,
        #[clic(positional, non_empty)]
        assignments: Vec<String>,
    },
    /// Bind-mount a path from the host into a unit's namespace
    Bind {
        #[clic(positional, non_empty)]
        unit: String,
        #[clic(positional, non_empty)]
        source: String,
        #[clic(positional)]
        target: Option<String>,
    },
    /// Mount an image from the host into a unit's namespace
    MountImage(Box<MountImageArgs>),
    /// Get/set logging threshold for service
    ServiceLogLevel {
        #[clic(positional, non_empty)]
        service: String,
        #[clic(positional)]
        level: Option<String>,
    },
    /// Get/set logging target for service
    ServiceLogTarget {
        #[clic(positional, non_empty)]
        service: String,
        #[clic(positional)]
        target: Option<String>,
    },
    /// Reset failed state for all, one, or more units
    ResetFailed {
        #[clic(positional, default)]
        patterns: Vec<String>,
    },
    /// Return unit caller or specified PIDs are part of
    Whoami {
        #[clic(positional, default)]
        pids: Vec<String>,
    },
    /// List installed unit files
    ListUnitFiles {
        #[clic(positional, default)]
        patterns: Vec<String>,
    },
    /// Enable one or more unit files
    Enable {
        #[clic(positional, default)]
        units: Vec<String>,
    },
    /// Disable one or more unit files
    Disable {
        #[clic(positional, non_empty)]
        units: Vec<String>,
    },
    /// Reenable one or more unit files
    Reenable {
        #[clic(positional, non_empty)]
        units: Vec<String>,
    },
    /// Enable/disable one or more unit files based on preset configuration
    Preset {
        #[clic(positional, non_empty)]
        units: Vec<String>,
    },
    /// Enable/disable all unit files based on preset configuration
    PresetAll,
    /// Check whether unit files are enabled
    IsEnabled {
        #[clic(positional, non_empty)]
        units: Vec<String>,
    },
    /// Mask one or more units
    Mask {
        #[clic(positional, non_empty)]
        units: Vec<String>,
    },
    /// Unmask one or more units
    Unmask {
        #[clic(positional, non_empty)]
        units: Vec<String>,
    },
    /// Link one or more unit files into the search path
    Link {
        #[clic(positional, non_empty)]
        paths: Vec<String>,
    },
    /// Revert one or more unit files to vendor version
    Revert {
        #[clic(positional, non_empty)]
        units: Vec<String>,
    },
    /// Add 'Wants' dependency for the target on specified units
    AddWants {
        #[clic(positional, non_empty)]
        target: String,
        #[clic(positional, non_empty)]
        units: Vec<String>,
    },
    /// Add 'Requires' dependency for the target on specified units
    AddRequires {
        #[clic(positional, non_empty)]
        target: String,
        #[clic(positional, non_empty)]
        units: Vec<String>,
    },
    /// Edit one or more unit files
    Edit {
        #[clic(positional, non_empty)]
        units: Vec<String>,
    },
    /// Get the name of the default target
    GetDefault,
    /// Set the default target
    SetDefault {
        #[clic(positional, non_empty)]
        target: String,
    },
    /// List local containers and host
    ListMachines {
        #[clic(positional, default)]
        patterns: Vec<String>,
    },
    /// List jobs
    ListJobs {
        #[clic(positional, default)]
        patterns: Vec<String>,
    },
    /// Cancel all, one, or more jobs
    Cancel {
        #[clic(positional, default)]
        jobs: Vec<String>,
    },
    /// Dump environment
    ShowEnvironment,
    /// Set one or more environment variables
    SetEnvironment {
        #[clic(positional, non_empty)]
        variables: Vec<String>,
    },
    /// Unset one or more environment variables
    UnsetEnvironment {
        #[clic(positional, non_empty)]
        variables: Vec<String>,
    },
    /// Import all or some environment variables
    ImportEnvironment {
        #[clic(positional, default)]
        variables: Vec<String>,
    },
    /// Reload systemd manager configuration
    DaemonReload,
    /// Reexecute systemd manager
    DaemonReexec,
    /// Get/set logging threshold for manager
    LogLevel {
        #[clic(positional)]
        level: Option<String>,
    },
    /// Get/set logging target for manager
    LogTarget {
        #[clic(positional)]
        target: Option<String>,
    },
    /// Get/set service watchdog state
    ServiceWatchdogs {
        #[clic(positional)]
        enabled: Option<bool>,
    },
    /// Check whether system is fully running
    IsSystemRunning,
    /// Enter system default mode
    Default,
    /// Enter system rescue mode
    Rescue,
    /// Enter system emergency mode
    Emergency,
    /// Shut down and halt the system
    Halt,
    /// Shut down and power-off the system
    Poweroff,
    /// Shut down and reboot the system
    Reboot,
    /// Shut down and reboot the system with kexec
    Kexec,
    /// Shut down and reboot userspace
    SoftReboot,
    /// Request user instance or container exit
    Exit {
        #[clic(positional)]
        exit_code: Option<u8>,
    },
    /// Change to a different root file system
    SwitchRoot {
        #[clic(positional)]
        root: Option<String>,
        #[clic(positional)]
        init: Option<String>,
    },
    /// Put the system to sleep
    Sleep,
    /// Suspend the system
    Suspend,
    /// Hibernate the system
    Hibernate,
    /// Hibernate and suspend the system
    HybridSleep,
    /// Suspend the system, wake after a period of time, and hibernate
    SuspendThenHibernate,
}

/// Service manager CLI modeled after `systemctl` 256.
#[derive(Debug, PartialEq, Clic)]
#[clic(
    name = "systemctl",
    version = "256",
    meta(help_subcommand = false, unset = false)
)]
pub struct SystemctlCli {
    /// Connect to system manager
    pub system: bool,
    /// Connect to user service manager
    pub user: bool,
    /// Connect to service manager of specified capsule
    #[clic(short = 'C')]
    pub capsule: Option<String>,
    /// Operate on remote host
    #[clic(short = 'H', value_hint = "hostname")]
    pub host: Option<String>,
    /// Operate on a local container
    #[clic(short = 'M')]
    pub machine: Option<String>,
    /// List units of a particular type
    #[clic(short = 't', long = "type", alias = "types", delimiter = ',', default)]
    pub types: BTreeSet<String>,
    /// List units with particular LOAD, SUB, or ACTIVE state
    #[clic(default = UnitState::Active)]
    pub state: UnitState,
    /// Shortcut for --state=failed
    pub failed: bool,
    /// Show only properties by this name
    #[clic(
        short = 'p',
        long = "property",
        alias = "properties",
        delimiter = ',',
        default
    )]
    pub properties: HashSet<String>,
    /// Equivalent to --value --property=NAME
    #[clic(short = 'P', default)]
    pub value_property: Vec<String>,
    /// Show all properties or all units currently in memory
    #[clic(short = 'a')]
    pub all: bool,
    /// Don't ellipsize unit names on output
    #[clic(short = 'l')]
    pub full: bool,
    /// Show unit list of host and local containers
    #[clic(short = 'r')]
    pub recursive: bool,
    /// Show reverse dependencies with list-dependencies
    pub reverse: bool,
    /// Show units ordered before with list-dependencies
    pub before: bool,
    /// Show units ordered after with list-dependencies
    pub after: bool,
    /// Show unit dependencies with status, cat, list-units, and list-unit-files
    pub with_dependencies: bool,
    /// Specify how to deal with already queued jobs
    pub job_mode: Option<JobMode>,
    /// When enqueuing a unit job, show full transaction
    #[clic(short = 'T')]
    pub show_transaction: bool,
    /// When showing sockets, explicitly show their type
    pub show_types: bool,
    /// When showing properties, only print the value
    pub value: bool,
    /// Whether to check inhibitors before shutting down or sleeping
    pub check_inhibitors: Option<CheckInhibitors>,
    /// Shortcut for --check-inhibitors=no
    #[clic(short = 'i')]
    pub ignore_inhibitors: bool,
    /// Whom to send signal to
    pub kill_whom: Option<KillWhom>,
    /// Signal value to enqueue
    pub kill_value: Option<i32>,
    /// Which signal to send
    #[clic(short = 's')]
    pub signal: Option<String>,
    /// Which types of resources to remove
    pub what: Option<String>,
    /// Start or stop unit after enabling or disabling it
    pub now: bool,
    /// Only print what would be done
    pub dry_run: bool,
    /// Suppress output
    #[clic(short = 'q')]
    pub quiet: bool,
    /// Suppress several warnings shown by default
    #[clic(no_negate)]
    pub no_warn: bool,
    /// Wait until operation or service finishes
    pub wait: bool,
    /// Do not wait until operation finished
    #[clic(no_negate)]
    pub no_block: bool,
    /// Don't send wall message before halt/power-off/reboot
    #[clic(no_negate)]
    pub no_wall: bool,
    /// Specify human readable reason for system shutdown
    pub message: Option<String>,
    /// Don't reload daemon after enabling or disabling unit files
    #[clic(no_negate)]
    pub no_reload: bool,
    /// Enable/disable the legend (column headers and hints)
    pub legend: Option<bool>,
    /// Do not pipe output into a pager
    #[clic(no_negate)]
    pub no_pager: bool,
    /// Do not ask for system passwords
    #[clic(no_negate)]
    pub no_ask_password: bool,
    /// Edit/enable/disable/mask default user unit files globally
    pub global: bool,
    /// Edit/enable/disable/mask unit files temporarily until next reboot
    pub runtime: bool,
    /// Override existing symlinks or execute shutdown action immediately
    #[clic(short = 'f')]
    pub force: bool,
    /// Apply only enable, only disable, or all presets
    pub preset_mode: Option<PresetMode>,
    /// Edit/enable/disable/mask unit files in the specified root directory
    #[clic(value_hint = "dir")]
    pub root: Option<clic::Path>,
    /// Edit/enable/disable/mask unit files in the specified disk image
    #[clic(value_hint = "path")]
    pub image: Option<clic::Path>,
    /// Specify disk image dissection policy
    pub image_policy: Option<String>,
    /// Number of journal entries to show
    #[clic(short = 'n')]
    pub lines: Option<u32>,
    /// Change journal output mode
    #[clic(short = 'o')]
    pub output: Option<JournalOutput>,
    /// Tell the firmware to show the setup menu on next boot
    pub firmware_setup: bool,
    /// Boot into boot loader menu on next boot
    pub boot_loader_menu: Option<String>,
    /// Boot into a specific boot loader entry on next boot
    pub boot_loader_entry: Option<String>,
    /// Specify argument string to pass to reboot()
    pub reboot_argument: Option<String>,
    /// Print unit dependencies as a list instead of a tree
    pub plain: bool,
    /// Change format of printed timestamps
    pub timestamp: Option<String>,
    /// Create read-only bind mount
    pub read_only: bool,
    /// Create directory before mounting, if missing
    pub mkdir: bool,
    /// Restart/reload previously marked units
    pub marked: bool,
    /// Edit unit files using the specified drop-in file name
    pub drop_in: Option<String>,
    /// Schedule halt/power-off/reboot/kexec action after a certain timestamp
    pub when: Option<String>,
    /// Read new contents of edited file from stdin
    pub stdin: bool,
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
    fn systemctl_full_options_and_commands() {
        let Outcome::Run(parsed) = SystemctlCli::parse_from(
            [
                "--system",
                "-H",
                "root@prod-01",
                "-t",
                "service",
                "-p",
                "ExecStart",
                "-P",
                "MainPID",
                "--job-mode=replace-irreversibly",
                "--no-pager",
                "--now",
                "-o",
                "json-pretty",
                "-n",
                "50",
                "enable",
                "nginx.service",
                "postgresql.service",
            ],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert!(parsed.value.system);
        assert_eq!(parsed.value.host.as_deref(), Some("root@prod-01"));
        assert!(parsed.value.types.contains("service"));
        assert!(parsed.value.properties.contains("ExecStart"));
        assert_eq!(parsed.value.value_property, ["MainPID"]);
        assert_eq!(parsed.value.job_mode, Some(JobMode::ReplaceIrreversibly));
        assert!(parsed.value.no_pager);
        assert!(parsed.value.now);
        assert_eq!(parsed.value.output, Some(JournalOutput::JsonPretty));
        assert_eq!(parsed.value.lines, Some(50));
        assert_eq!(
            parsed.value.cmd,
            Some(SystemctlCommand::Enable {
                units: vec!["nginx.service".into(), "postgresql.service".into()],
            })
        );

        let Outcome::Run(prop) = SystemctlCli::parse_from(
            [
                "--runtime",
                "set-property",
                "app.service",
                "MemoryMax=2G",
                "CPUQuota=150%",
            ],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert!(prop.value.runtime);
        assert_eq!(
            prop.value.cmd,
            Some(SystemctlCommand::SetProperty {
                unit: "app.service".into(),
                assignments: vec!["MemoryMax=2G".into(), "CPUQuota=150%".into()],
            })
        );

        let Outcome::Run(reboot) = SystemctlCli::parse_from(
            [
                "-i",
                "-f",
                "--no-wall",
                "--when=+5min",
                "--message=kernel upgrade",
                "reboot",
            ],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert!(reboot.value.ignore_inhibitors);
        assert!(reboot.value.force);
        assert!(reboot.value.no_wall);
        assert_eq!(reboot.value.when.as_deref(), Some("+5min"));
        assert_eq!(reboot.value.message.as_deref(), Some("kernel upgrade"));
        assert_eq!(reboot.value.cmd, Some(SystemctlCommand::Reboot));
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
