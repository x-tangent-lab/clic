//! Famous CLI example 18: `gh` (GitHub CLI).
//! Exercises `default` subcommand, nested subcommands, `hidden` subcommand,
//! `interactive` with `prompt = "..."` and `no_prompt`, `Secret<T>` with
//! `allow_cli`, `Format` + `Color` packs, `hidden` and `deprecated` remaps,
//! and `--completions bash|zsh|fish`.

use clic::{Clic, Color, Format, Secret};

#[derive(Debug, PartialEq, Clic)]
pub enum PrCmd {
    /// Open a new pull request
    Create {
        #[clic(short = 't', prompt = "Pull request title", non_empty)]
        title: String,
        #[clic(short = 'b', default = "", no_prompt)]
        body: String,
        draft: bool,
    },
    /// Merge a pull request
    Merge {
        #[clic(positional, min = 1)]
        number: u32,
        squash: bool,
    },
    /// List pull requests
    List {
        #[clic(default = 30, min = 1, max = 100)]
        limit: u16,
    },
}

#[derive(Debug, PartialEq, Clic)]
pub enum GhCommand {
    /// Print status of relevant issues and pull requests
    #[clic(default)]
    Status,
    /// Manage pull requests
    #[clic(
        remap("create.draft" => "pr-draft", hidden),
        remap("list.limit" => "max-prs", deprecated = "use `gh pr list --limit`")
    )]
    Pr {
        #[clic(subcommand)]
        action: PrCmd,
    },
    /// Internal API debugger omitted from help and completions
    #[clic(hidden)]
    DebugApi {
        #[clic(positional, non_empty)]
        endpoint: String,
    },
}

/// Forge workflow CLI modeled after `gh`.
#[derive(Debug, PartialEq, Clic)]
#[clic(name = "gh", version = "2.62.0", interactive)]
pub struct GhCli {
    #[clic(flatten)]
    pub format: Format,
    #[clic(flatten)]
    pub color: Color,
    #[clic(env = "GH_TOKEN", allow_cli)]
    pub token: Option<Secret<String>>,
    #[clic(short = 'R')]
    pub repo: Option<String>,
    #[clic(subcommand)]
    pub cmd: GhCommand,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::famous_clis::support::MockPrompter;
    use clic::{Outcome, ParseOptions, WarningKind};

    #[test]
    fn gh_default_subcommand_allow_cli_secret_and_prompting() {
        let Outcome::Run(def) =
            GhCli::parse_from(["--token", "ghp_ci_token"], Vec::<(&str, &str)>::new()).unwrap()
        else {
            panic!("expected Run");
        };
        assert_eq!(def.value.cmd, GhCommand::Status);
        assert_eq!(
            def.value
                .token
                .as_ref()
                .map(Secret::expose)
                .map(String::as_str),
            Some("ghp_ci_token")
        );

        let Outcome::Run(prompted) = GhCli::parse_with(
            ["pr", "create", "--draft"],
            Vec::<(&str, &str)>::new(),
            ParseOptions::new().with_prompter(MockPrompter::new([Some("Fix docs")])),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(
            prompted.value.cmd,
            GhCommand::Pr {
                action: PrCmd::Create {
                    title: "Fix docs".into(),
                    body: String::new(),
                    draft: true,
                }
            }
        );
    }

    #[test]
    fn gh_hidden_subcommand_hidden_and_deprecated_remaps_and_completions() {
        let Outcome::Run(dbg) =
            GhCli::parse_from(["debug-api", "/user"], Vec::<(&str, &str)>::new()).unwrap()
        else {
            panic!("expected Run");
        };
        assert_eq!(
            dbg.value.cmd,
            GhCommand::DebugApi {
                endpoint: "/user".into()
            }
        );

        let Outcome::Run(hidden_remap) = GhCli::parse_from(
            ["pr", "--pr-draft", "create", "-t", "Draft PR"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(
            hidden_remap.value.cmd,
            GhCommand::Pr {
                action: PrCmd::Create {
                    title: "Draft PR".into(),
                    body: String::new(),
                    draft: true,
                }
            }
        );

        let Outcome::Run(negated_remap) = GhCli::parse_from(
            [
                "pr",
                "--pr-draft",
                "--no-pr-draft",
                "create",
                "-t",
                "Ready PR",
            ],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(
            negated_remap.value.cmd,
            GhCommand::Pr {
                action: PrCmd::Create {
                    title: "Ready PR".into(),
                    body: String::new(),
                    draft: false,
                }
            }
        );

        let Outcome::Run(dep_remap) = GhCli::parse_from(
            ["pr", "--max-prs", "10", "list"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(dep_remap.warnings.len(), 1);
        assert_eq!(dep_remap.warnings[0].kind(), WarningKind::Deprecated);

        let root_help = clic::render_help::<GhCli>();
        assert!(!root_help.contains("debug-api"), "{root_help}");
        let pr_help = clic::render_help_for::<GhCli>(&["pr"]);
        assert!(!pr_help.contains("--pr-draft"), "{pr_help}");

        #[cfg(feature = "completions")]
        for shell in ["bash", "zsh", "fish"] {
            let script = clic::render_completions::<GhCli>(shell).unwrap();
            assert!(!script.is_empty());
            assert!(!script.contains("debug-api"), "{shell}: {script}");
            assert!(!script.contains("pr-draft"), "{shell}: {script}");
        }
    }
}
