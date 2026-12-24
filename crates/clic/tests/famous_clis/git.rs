//! Famous CLI example 1: `git`.
//! Exercises multi-level subcommands, `external` catch-all (`Vec<OsString>`),
//! `last` positional (`-- <paths>`), `default_missing_value`, `alias` and
//! `hidden_alias`, `no_negate`, `discover(system, user, local)`, and
//! `meta(short_config = false)`.

use std::collections::BTreeMap;
use std::ffi::OsString;

use clic::Clic;

#[derive(Debug, PartialEq, Clic)]
pub enum RemoteAction {
    /// Add a named remote
    Add {
        #[clic(positional, non_empty)]
        name: String,
        #[clic(positional, non_empty)]
        url: String,
    },
    /// Remove a named remote
    Remove {
        #[clic(positional, non_empty)]
        name: String,
    },
}

#[derive(Debug, PartialEq, Clic)]
pub enum GitCommand {
    /// Record changes to the repository
    #[clic(alias = "ci", hidden_alias = "cm")]
    Commit {
        #[clic(short = 'm')]
        message: Option<String>,
        #[clic(short = 'a')]
        all: bool,
        #[clic(no_negate)]
        no_verify: bool,
        #[clic(short = 'S', default_missing_value = "default")]
        gpg_sign: Option<String>,
        amend: bool,
    },
    /// Switch branches or restore working tree files
    #[clic(alias = "co")]
    Checkout {
        #[clic(short = 'b')]
        branch: Option<String>,
        #[clic(positional)]
        rev: Option<String>,
        #[clic(positional, last, default)]
        paths: Vec<String>,
    },
    /// Manage tracked repositories
    Remote {
        #[clic(subcommand)]
        action: RemoteAction,
    },
    /// Show commit logs
    Log {
        #[clic(short = 'n', min = 1)]
        max_count: Option<u32>,
        #[clic(default_missing_value = "short")]
        decorate: Option<String>,
        oneline: bool,
    },
    /// Forward unknown subcommands to external `git-*` plugins
    #[clic(external)]
    External(Vec<OsString>),
}

/// Distributed version control CLI modeled after `git`.
#[derive(Debug, PartialEq, Clic)]
#[clic(
    name = "git",
    version = "2.47.0",
    discover(system, user, local),
    config_name = "gitconfig",
    meta(short_config = false)
)]
pub struct GitCli {
    #[clic(short = 'C', value_hint = "dir")]
    pub directory: Option<clic::Path>,
    #[clic(short = 'c', default)]
    pub config_override: BTreeMap<String, String>,
    #[clic(default_missing_value = "auto")]
    pub paginate: Option<String>,
    #[clic(subcommand)]
    pub cmd: GitCommand,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::famous_clis::support::TempDir;
    use clic::{ErrorKind, Outcome, ParseOptions};

    #[test]
    fn git_nested_subcommand_aliases_last_positional_and_missing_values() {
        let Outcome::Run(parsed) = GitCli::parse_from(
            [
                "-c",
                "user.name=Alice",
                "--paginate",
                "ci",
                "-am",
                "initial commit",
                "--no-verify",
                "-S",
            ],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(parsed.value.config_override["user.name"], "Alice");
        assert_eq!(parsed.value.paginate.as_deref(), Some("auto"));
        assert_eq!(
            parsed.value.cmd,
            GitCommand::Commit {
                message: Some("initial commit".into()),
                all: true,
                no_verify: true,
                gpg_sign: Some("default".into()),
                amend: false,
            }
        );

        let Outcome::Run(hidden) =
            GitCli::parse_from(["cm", "-SKEY99"], Vec::<(&str, &str)>::new()).unwrap()
        else {
            panic!("expected Run");
        };
        assert_eq!(
            hidden.value.cmd,
            GitCommand::Commit {
                message: None,
                all: false,
                no_verify: false,
                gpg_sign: Some("KEY99".into()),
                amend: false,
            }
        );

        let Outcome::Run(co) = GitCli::parse_from(
            ["co", "main", "--", "src/lib.rs", "--weird-file"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(
            co.value.cmd,
            GitCommand::Checkout {
                branch: None,
                rev: Some("main".into()),
                paths: vec!["src/lib.rs".into(), "--weird-file".into()],
            }
        );

        let Outcome::Run(rem) = GitCli::parse_from(
            ["remote", "add", "origin", "https://example.com/repo.git"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(
            rem.value.cmd,
            GitCommand::Remote {
                action: RemoteAction::Add {
                    name: "origin".into(),
                    url: "https://example.com/repo.git".into(),
                }
            }
        );
    }

    #[test]
    fn git_external_subcommand_no_negate_and_discovery() {
        let Outcome::Run(ext) = GitCli::parse_from(
            ["lfs", "pull", "--include=*.bin", "-X", "foo"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(
            ext.value.cmd,
            GitCommand::External(vec![
                OsString::from("lfs"),
                OsString::from("pull"),
                OsString::from("--include=*.bin"),
                OsString::from("-X"),
                OsString::from("foo"),
            ])
        );

        let err = GitCli::parse_from(["commit", "--no-no-verify"], Vec::<(&str, &str)>::new())
            .unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Usage);

        let help = clic::render_help::<GitCli>();
        assert!(help.contains("ci"), "{help}");
        assert!(!help.contains("cm"), "{help}");

        let tmp = TempDir::new("git-discover");
        let sys = tmp.path().join("etc");
        let xdg = tmp.path().join("xdg");
        let work = tmp.path().join("work");
        tmp.write("etc/git/config.toml", "[log]\nmax_count = 10\n");
        tmp.write("xdg/git/config.toml", "[log]\noneline = true\n");
        tmp.write("work/gitconfig.toml", "[log]\nmax_count = 5\n");

        let Outcome::Run(disc) = GitCli::parse_with(
            ["log", "--decorate"],
            [("XDG_CONFIG_HOME", xdg.to_str().unwrap())],
            ParseOptions::new()
                .with_cwd(&work)
                .with_system_config_dir(&sys),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(disc.files.len(), 3);
        assert_eq!(
            disc.value.cmd,
            GitCommand::Log {
                max_count: Some(5),
                decorate: Some("short".into()),
                oneline: true,
            }
        );
    }
}
