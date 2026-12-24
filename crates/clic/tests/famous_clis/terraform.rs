//! Famous CLI example 19: `terraform`.
//! Exercises `discover(walk_up, local, stop_at = [".git", ".terraform"])`,
//! `BTreeMap` `-var` entries, JSON/YAML `null` unsetting, `Box<T>` / `Arc<T>`
//! / `Cow<'static, str>`, fixed array `[u16; 3]`, `strict_env` + `env_prefix`,
//! and `conflicts_with` / `requires` on defaulted fields.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::Arc;

use clic::Clic;

#[derive(Debug, Default, PartialEq, Clic)]
pub struct BackendConfig {
    #[clic(default = "local")]
    pub kind: Cow<'static, str>,
    pub bucket: Option<String>,
}

#[derive(Debug, Default, PartialEq, Clic)]
pub struct LockConfig {
    #[clic(default = true)]
    pub enabled: bool,
    #[clic(default = 30, min = 1)]
    pub timeout_sec: u32,
}

#[derive(Debug, PartialEq, Clic)]
pub enum TfCommand {
    /// Generate an execution plan
    Plan {
        #[clic(short = 'o', value_hint = "path")]
        out: Option<clic::Path>,
    },
    /// Apply infrastructure changes
    Apply {
        #[clic(default = false, conflicts_with = "plan_file")]
        auto_approve: bool,
        #[clic(value_hint = "path")]
        plan_file: Option<clic::Path>,
        #[clic(default = false, requires = "plan_file")]
        strict_plan: bool,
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
        assert_eq!(parsed.value.workspace, "staging");
        assert_eq!(parsed.value.backend.kind, "s3");
        assert_eq!(parsed.value.backend.bucket, None);
        assert!(parsed.value.lock.enabled);
        assert_eq!(parsed.value.retry_backoff_sec, [2, 4, 8]);
        assert_eq!(parsed.value.var["env"], "staging");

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
