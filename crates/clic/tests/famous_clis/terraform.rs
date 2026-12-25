//! Famous CLI example 19: `terraform` (1.9.8).
//! Exercises all 25 Terraform subcommands, root `local` `--chdir`,
//! `discover(walk_up, local, stop_at = [".git", ".terraform"])`,
//! `BTreeMap` `--var` entries, JSON/YAML `null` unsetting, `Box<T>` / `Arc<T>`
//! / `Cow<'static, str>`, fixed array `[u16; 3]`, `strict_env` + `env_prefix`,
//! and `conflicts_with` / `requires` on defaulted fields.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::Arc;

use clic::Clic;

/// Remote or local state backend configuration.
#[derive(Debug, Default, PartialEq, Clic)]
pub struct BackendConfig {
    #[clic(default = "local")]
    pub kind: Cow<'static, str>,
    pub bucket: Option<String>,
}

/// Global state lock configuration.
#[derive(Debug, Default, PartialEq, Clic)]
pub struct LockConfig {
    #[clic(default = true)]
    pub enabled: bool,
    #[clic(default = 30, min = 1)]
    pub timeout_sec: u32,
}

/// Shared state locking options for mutating Terraform commands.
#[derive(Debug, Default, PartialEq, Clic)]
pub struct LockOpts {
    #[clic(long = "lock-state", default = true)]
    pub lock_state: bool,
    pub lock_timeout: Option<String>,
}

/// Shared state file override options.
#[derive(Debug, Default, PartialEq, Clic)]
pub struct StatePathOpts {
    #[clic(value_hint = "path")]
    pub backup: Option<clic::Path>,
    #[clic(value_hint = "path")]
    pub state: Option<clic::Path>,
    #[clic(value_hint = "path")]
    pub state_out: Option<clic::Path>,
}

/// Shared planning options for `plan`, `apply`, and `destroy`.
#[derive(Debug, PartialEq, Clic)]
pub struct PlanningOpts {
    pub compact_warnings: bool,
    pub destroy: bool,
    #[clic(default = true)]
    pub input: bool,
    pub json: bool,
    #[clic(no_negate)]
    pub no_color: bool,
    #[clic(default = 10, min = 1)]
    pub parallelism: u16,
    #[clic(default = true)]
    pub refresh: bool,
    pub refresh_only: bool,
    #[clic(default)]
    pub replace: Vec<String>,
    #[clic(default)]
    pub target: Vec<String>,
    #[clic(default, value_hint = "path")]
    pub var_file: Vec<clic::Path>,
}

/// Options for `terraform init`.
#[derive(Debug, PartialEq, Clic)]
pub struct InitArgs {
    #[clic(long = "init-backend", default = true)]
    pub init_backend: bool,
    #[clic(default)]
    pub backend_config: Vec<String>,
    pub force_copy: bool,
    pub from_module: Option<String>,
    #[clic(default = true)]
    pub get: bool,
    pub ignore_remote_version: bool,
    #[clic(default = true)]
    pub input: bool,
    pub lockfile: Option<String>,
    pub migrate_state: bool,
    #[clic(no_negate)]
    pub no_color: bool,
    #[clic(default, value_hint = "dir")]
    pub plugin_dir: Vec<clic::Path>,
    pub reconfigure: bool,
    #[clic(value_hint = "dir")]
    pub test_directory: Option<clic::Path>,
    pub upgrade: bool,
}

/// Options for `terraform plan`.
#[derive(Debug, PartialEq, Clic)]
pub struct PlanArgs {
    #[clic(flatten)]
    pub planning: PlanningOpts,
    #[clic(flatten)]
    pub lock_opts: LockOpts,
    pub detailed_exitcode: bool,
    #[clic(value_hint = "path")]
    pub generate_config_out: Option<clic::Path>,
    #[clic(short = 'o', value_hint = "path")]
    pub out: Option<clic::Path>,
}

/// Options for `terraform apply`.
#[derive(Debug, PartialEq, Clic)]
pub struct ApplyArgs {
    #[clic(default = false, conflicts_with = "plan_file")]
    pub auto_approve: bool,
    #[clic(value_hint = "path")]
    pub plan_file: Option<clic::Path>,
    #[clic(default = false, requires = "plan_file")]
    pub strict_plan: bool,
    #[clic(flatten)]
    pub planning: PlanningOpts,
    #[clic(flatten)]
    pub lock_opts: LockOpts,
    #[clic(flatten)]
    pub state_opts: StatePathOpts,
    #[clic(positional, value_hint = "path")]
    pub plan_arg: Option<clic::Path>,
}

/// Options for `terraform destroy`.
#[derive(Debug, PartialEq, Clic)]
pub struct DestroyArgs {
    pub auto_approve: bool,
    #[clic(flatten)]
    pub planning: PlanningOpts,
    #[clic(flatten)]
    pub lock_opts: LockOpts,
    #[clic(flatten)]
    pub state_opts: StatePathOpts,
}

/// `terraform metadata` subcommands.
#[derive(Debug, PartialEq, Clic)]
pub enum MetadataCmd {
    /// Print signatures of built-in functions in JSON
    Functions,
}

/// `terraform providers` subcommands.
#[derive(Debug, PartialEq, Clic)]
pub enum ProvidersCmd {
    /// Write out dependency locks for the configured providers
    Lock {
        #[clic(value_hint = "dir")]
        fs_mirror: Option<clic::Path>,
        net_mirror: Option<String>,
        #[clic(default)]
        platform: Vec<String>,
        enable_plugin_cache: bool,
    },
    /// Save local copies of all required provider plugins
    Mirror {
        #[clic(default)]
        platform: Vec<String>,
        #[clic(positional, value_hint = "dir")]
        target_dir: clic::Path,
    },
    /// Show schemas for the providers used in the configuration
    Schema { json: bool },
}

/// `terraform state` subcommands.
#[derive(Debug, PartialEq, Clic)]
pub enum StateCmd {
    /// List resources in the state
    List {
        id: Option<String>,
        #[clic(value_hint = "path")]
        state: Option<clic::Path>,
        #[clic(positional, default)]
        addresses: Vec<String>,
    },
    /// Move an item in the state
    Mv {
        dry_run: bool,
        ignore_remote_version: bool,
        #[clic(flatten)]
        lock_opts: LockOpts,
        #[clic(flatten)]
        state_opts: StatePathOpts,
        #[clic(positional, non_empty)]
        source: String,
        #[clic(positional, non_empty)]
        destination: String,
    },
    /// Pull current state and output to stdout
    Pull,
    /// Update remote state from a local state file
    Push {
        force: bool,
        #[clic(flatten)]
        lock_opts: LockOpts,
        #[clic(positional, value_hint = "path")]
        path: clic::Path,
    },
    /// Replace provider in the state
    ReplaceProvider {
        auto_approve: bool,
        #[clic(flatten)]
        lock_opts: LockOpts,
        #[clic(flatten)]
        state_opts: StatePathOpts,
        #[clic(positional, non_empty)]
        from_provider_fqn: String,
        #[clic(positional, non_empty)]
        to_provider_fqn: String,
    },
    /// Remove instances from the state
    Rm {
        dry_run: bool,
        ignore_remote_version: bool,
        #[clic(flatten)]
        lock_opts: LockOpts,
        #[clic(flatten)]
        state_opts: StatePathOpts,
        #[clic(positional, non_empty)]
        addresses: Vec<String>,
    },
    /// Show a resource in the state
    Show {
        #[clic(no_negate)]
        no_color: bool,
        #[clic(value_hint = "path")]
        state: Option<clic::Path>,
        #[clic(positional, non_empty)]
        address: String,
    },
}

/// `terraform workspace` subcommands.
#[derive(Debug, PartialEq, Clic)]
pub enum WorkspaceCmd {
    /// List workspaces
    List,
    /// Select a workspace
    Select {
        or_create: bool,
        #[clic(positional, non_empty)]
        name: String,
    },
    /// Create a new workspace
    New {
        #[clic(flatten)]
        lock_opts: LockOpts,
        #[clic(value_hint = "path")]
        state: Option<clic::Path>,
        #[clic(positional, non_empty)]
        name: String,
    },
    /// Delete a workspace
    Delete {
        force: bool,
        #[clic(flatten)]
        lock_opts: LockOpts,
        #[clic(positional, non_empty)]
        name: String,
    },
    /// Show the name of the current workspace
    Show,
}

/// All 25 Terraform 1.9 subcommands.
#[derive(Debug, PartialEq, Clic)]
pub enum TfCommand {
    /// Prepare your working directory for other commands
    Init(Box<InitArgs>),
    /// Check whether the configuration is valid
    Validate {
        json: bool,
        #[clic(no_negate)]
        no_color: bool,
        #[clic(no_negate)]
        no_tests: bool,
        #[clic(value_hint = "dir")]
        test_directory: Option<clic::Path>,
    },
    /// Show changes required by the current configuration
    Plan(Box<PlanArgs>),
    /// Create or update infrastructure
    Apply(Box<ApplyArgs>),
    /// Destroy previously-created infrastructure
    Destroy(Box<DestroyArgs>),

    /// Try Terraform expressions at an interactive command prompt
    Console {
        #[clic(flatten)]
        lock_opts: LockOpts,
        #[clic(value_hint = "path")]
        state: Option<clic::Path>,
        #[clic(default, value_hint = "path")]
        var_file: Vec<clic::Path>,
    },
    /// Reformat your configuration in the standard style
    Fmt {
        check: bool,
        diff: bool,
        #[clic(default = true)]
        list: bool,
        #[clic(no_negate)]
        no_color: bool,
        recursive: bool,
        #[clic(default = true)]
        write: bool,
        #[clic(positional, default, value_hint = "path")]
        paths: Vec<clic::Path>,
    },
    /// Release a stuck lock on the current workspace
    ForceUnlock {
        force: bool,
        #[clic(positional, non_empty)]
        lock_id: String,
    },
    /// Install or upgrade remote Terraform modules
    Get {
        #[clic(no_negate)]
        no_color: bool,
        #[clic(value_hint = "dir")]
        test_directory: Option<clic::Path>,
        update: bool,
    },
    /// Generate a Graphviz graph of the steps in an operation
    Graph {
        draw_cycles: bool,
        module_depth: Option<u32>,
        #[clic(value_hint = "path")]
        plan: Option<clic::Path>,
        #[clic(long = "type")]
        graph_type: Option<String>,
    },
    /// Associate existing infrastructure with a Terraform resource
    Import {
        allow_missing_config: bool,
        #[clic(value_hint = "dir")]
        config_dir: Option<clic::Path>,
        ignore_remote_version: bool,
        #[clic(default = true)]
        input: bool,
        #[clic(flatten)]
        lock_opts: LockOpts,
        #[clic(no_negate)]
        no_color: bool,
        #[clic(flatten)]
        state_opts: StatePathOpts,
        #[clic(default, value_hint = "path")]
        var_file: Vec<clic::Path>,
        #[clic(positional, non_empty)]
        addr: String,
        #[clic(positional, non_empty)]
        id: String,
    },
    /// Obtain and save credentials for a remote host
    Login {
        #[clic(positional)]
        hostname: Option<String>,
    },
    /// Remove locally-stored credentials for a remote host
    Logout {
        #[clic(positional)]
        hostname: Option<String>,
    },
    /// Metadata related commands
    Metadata {
        #[clic(subcommand)]
        action: MetadataCmd,
    },
    /// Show all declared modules in a working directory
    Modules { json: bool },
    /// Show output values from your root module
    Output {
        json: bool,
        #[clic(no_negate)]
        no_color: bool,
        raw: bool,
        #[clic(value_hint = "path")]
        state: Option<clic::Path>,
        #[clic(positional)]
        name: Option<String>,
    },
    /// Show the providers required for this configuration
    Providers {
        #[clic(subcommand)]
        action: Option<ProvidersCmd>,
    },
    /// Update the state to match remote systems
    Refresh {
        compact_warnings: bool,
        #[clic(default = true)]
        input: bool,
        #[clic(flatten)]
        lock_opts: LockOpts,
        #[clic(no_negate)]
        no_color: bool,
        #[clic(flatten)]
        state_opts: StatePathOpts,
        #[clic(default)]
        target: Vec<String>,
        #[clic(default, value_hint = "path")]
        var_file: Vec<clic::Path>,
    },
    /// Show the current state or a saved plan
    Show {
        json: bool,
        #[clic(no_negate)]
        no_color: bool,
        #[clic(positional, value_hint = "path")]
        path: Option<clic::Path>,
    },
    /// Advanced state management
    State {
        #[clic(subcommand)]
        action: StateCmd,
    },
    /// Mark a resource instance as not fully functional
    Taint {
        allow_missing: bool,
        ignore_remote_version: bool,
        #[clic(flatten)]
        lock_opts: LockOpts,
        #[clic(flatten)]
        state_opts: StatePathOpts,
        #[clic(positional, non_empty)]
        address: String,
    },
    /// Execute integration tests for Terraform modules
    Test {
        cloud_run: Option<String>,
        #[clic(default)]
        filter: Vec<String>,
        json: bool,
        #[clic(no_negate)]
        no_color: bool,
        #[clic(value_hint = "dir")]
        test_directory: Option<clic::Path>,
        #[clic(default, value_hint = "path")]
        var_file: Vec<clic::Path>,
        verbose: bool,
    },
    /// Remove the 'tainted' state from a resource instance
    Untaint {
        allow_missing: bool,
        ignore_remote_version: bool,
        #[clic(flatten)]
        lock_opts: LockOpts,
        #[clic(flatten)]
        state_opts: StatePathOpts,
        #[clic(positional, non_empty)]
        address: String,
    },
    /// Show the current Terraform version
    Version { json: bool },
    /// Workspace management
    #[clic(name = "workspaces", alias = "workspace")]
    Workspace {
        #[clic(subcommand)]
        action: WorkspaceCmd,
    },
}

/// Infrastructure-as-code CLI modeled after `terraform`.
#[derive(Debug, PartialEq, Clic)]
#[clic(
    name = "terraform",
    version = "1.9.8",
    env_prefix = "TF",
    strict_env,
    discover(walk_up, local, stop_at = [".git", ".terraform"])
)]
pub struct TerraformCli {
    #[clic(local, value_hint = "dir")]
    pub chdir: Option<clic::Path>,
    #[clic(default = "default")]
    pub workspace: Cow<'static, str>,
    pub backend: Box<BackendConfig>,
    pub lock: Arc<LockConfig>,
    #[clic(default = [1, 2, 5])]
    pub retry_backoff_sec: [u16; 3],
    #[clic(default)]
    pub var: BTreeMap<String, String>,
    #[clic(subcommand)]
    pub cmd: TfCommand,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::famous_clis::support::TempDir;
    use clic::{ErrorKind, Outcome, ParseOptions};

    #[test]
    fn terraform_box_arc_cow_array_json_null_unset_and_defaulted_relations() {
        let tmp = TempDir::new("tf-null");
        tmp.write("terraform.toml", "workspace = \"outer\"\n");
        tmp.write("env/.terraform/marker", "");
        tmp.write(
            "env/terraform.toml",
            "workspace = \"staging\"\n[backend]\nkind = \"s3\"\nbucket = \"tf-state\"\n",
        );
        let override_json = tmp.write(
            "override.json",
            r#"{"backend": {"bucket": null}, "retry_backoff_sec": [2, 4, 8]}"#,
        );
        let mod_dir = tmp.path().join("env/modules/net");
        std::fs::create_dir_all(&mod_dir).unwrap();

        let Outcome::Run(parsed) = TerraformCli::parse_with(
            [
                "--chdir",
                "infra/prod",
                "-c",
                override_json.to_str().unwrap(),
                "--var",
                "env=staging",
                "--var",
                "az=a",
                "apply",
                "--plan-file",
                "tfplan",
                "--strict-plan",
            ],
            Vec::<(&str, &str)>::new(),
            ParseOptions::new().with_cwd(&mod_dir),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(
            parsed.value.chdir.as_ref().map(|p| p.0.as_path()),
            Some(mod_dir.join("infra/prod").as_path())
        );
        assert_eq!(parsed.value.workspace, "staging");
        assert_eq!(parsed.value.backend.kind, "s3");
        assert_eq!(parsed.value.backend.bucket, None);
        assert!(parsed.value.lock.enabled);
        assert_eq!(parsed.value.retry_backoff_sec, [2, 4, 8]);
        assert_eq!(parsed.value.var["env"], "staging");

        let chdir_after = TerraformCli::parse_from(
            ["--no-config", "plan", "--chdir", "infra"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap_err();
        assert_eq!(chdir_after.kind(), ErrorKind::Usage);

        let conflict = TerraformCli::parse_from(
            [
                "--no-config",
                "apply",
                "--auto-approve",
                "--plan-file",
                "tfplan",
            ],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap_err();
        assert_eq!(conflict.kind(), ErrorKind::Validation);

        let missing_req = TerraformCli::parse_from(
            ["--no-config", "apply", "--strict-plan"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap_err();
        assert_eq!(missing_req.kind(), ErrorKind::Validation);
    }

    #[test]
    fn terraform_nested_state_workspace_providers_and_metadata() {
        let Outcome::Run(state_mv) = TerraformCli::parse_from(
            [
                "--no-config",
                "state",
                "mv",
                "--dry-run",
                "module.old.aws_s3_bucket.b",
                "module.new.aws_s3_bucket.b",
            ],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        let TfCommand::State {
            action:
                StateCmd::Mv {
                    dry_run,
                    source,
                    destination,
                    ..
                },
        } = state_mv.value.cmd
        else {
            panic!("expected State::Mv");
        };
        assert!(dry_run);
        assert_eq!(source, "module.old.aws_s3_bucket.b");
        assert_eq!(destination, "module.new.aws_s3_bucket.b");

        let Outcome::Run(ws) = TerraformCli::parse_from(
            ["--no-config", "workspace", "select", "--or-create", "prod"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(
            ws.value.cmd,
            TfCommand::Workspace {
                action: WorkspaceCmd::Select {
                    or_create: true,
                    name: "prod".into(),
                }
            }
        );

        let Outcome::Run(prov) = TerraformCli::parse_from(
            [
                "--no-config",
                "providers",
                "lock",
                "--platform",
                "linux_amd64",
                "--platform",
                "darwin_arm64",
            ],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(
            prov.value.cmd,
            TfCommand::Providers {
                action: Some(ProvidersCmd::Lock {
                    fs_mirror: None,
                    net_mirror: None,
                    platform: vec!["linux_amd64".into(), "darwin_arm64".into()],
                    enable_plugin_cache: false,
                })
            }
        );

        let Outcome::Run(meta) = TerraformCli::parse_from(
            ["--no-config", "metadata", "functions"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(
            meta.value.cmd,
            TfCommand::Metadata {
                action: MetadataCmd::Functions,
            }
        );
    }

    #[cfg(feature = "yaml")]
    #[test]
    fn terraform_yaml_null_unset_over_toml() {
        let tmp = TempDir::new("tf-yaml");
        let base = tmp.write(
            "base.toml",
            "[backend]\nkind = \"gcs\"\nbucket = \"state\"\n",
        );
        let over = tmp.write("over.yaml", "backend:\n  bucket: null\n");

        let Outcome::Run(parsed) = TerraformCli::parse_with(
            [
                "--no-config",
                "-c",
                base.to_str().unwrap(),
                "-c",
                over.to_str().unwrap(),
                "plan",
            ],
            Vec::<(&str, &str)>::new(),
            ParseOptions::new().with_cwd(tmp.path()),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(parsed.value.backend.kind, "gcs");
        assert_eq!(parsed.value.backend.bucket, None);
    }
}
