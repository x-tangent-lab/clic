//! Famous CLI example 6: `kubectl`.
//! Exercises `external` plugin subcommand, fallback env list
//! (`env = ["KUBECONFIG", "KUBE_CONFIG"]`), `BTreeMap` + `clic::ordered`,
//! `Verbosity` + `Format` packs, `meta(prefix)`, `--clic-print-config-diff`,
//! and `--clic-print-schema`.

use std::collections::BTreeMap;
use std::ffi::OsString;

use clic::{Clic, Format, Verbosity};

#[derive(Debug, PartialEq, Clic)]
pub struct KubeContext {
    #[clic(non_empty)]
    pub cluster: String,
    #[clic(non_empty)]
    pub user: String,
}

#[derive(Debug, PartialEq, Clic)]
pub enum RolloutCmd {
    /// Show the status of a rollout
    Status {
        #[clic(positional, non_empty)]
        target: String,
    },
    /// Restart a workload
    Restart {
        #[clic(positional, non_empty)]
        target: String,
    },
}

#[derive(Debug, PartialEq, Clic)]
pub enum KubectlCommand {
    /// Display one or many resources
    Get {
        #[clic(positional, non_empty)]
        resource: String,
        #[clic(positional)]
        name: Option<String>,
        #[clic(short = 'A')]
        all_namespaces: bool,
    },
    /// Apply a configuration manifest
    Apply {
        #[clic(short = 'f', value_hint = "path")]
        filename: clic::Path,
        dry_run: bool,
    },
    /// Manage workload rollouts
    Rollout {
        #[clic(subcommand)]
        action: RolloutCmd,
    },
    /// Forward unknown subcommands to `kubectl-*` plugins
    #[clic(external)]
    Plugin(Vec<OsString>),
}

/// Kubernetes cluster CLI modeled after `kubectl`.
#[derive(Debug, PartialEq, Clic)]
#[clic(name = "kubectl", version = "1.31.0", discover(user), meta(prefix))]
pub struct KubectlCli {
    #[clic(flatten)]
    pub verbosity: Verbosity,
    #[clic(flatten)]
    pub format: Format,
    #[clic(env = ["KUBECONFIG", "KUBE_CONFIG"], value_hint = "path")]
    pub kubeconfig: Option<clic::Path>,
    #[clic(short = 'n', default = "default")]
    pub namespace: String,
    #[clic(default)]
    pub contexts: BTreeMap<String, KubeContext>,
    pub context_order: Option<Vec<String>>,
    #[clic(subcommand)]
    pub cmd: KubectlCommand,
}

#[cfg(test)]
mod tests {
    use super::*;
    use clic::{ErrorKind, LogLevel, Outcome};

    #[test]
    fn kubectl_env_fallback_ordered_contexts_packs_and_plugins() {
        let Outcome::Run(parsed) = KubectlCli::parse_from(
            [
                "-vv",
                "--format",
                "json",
                "-n",
                "prod",
                "--contexts.eu.cluster=eu-1",
                "--contexts.eu.user=ops",
                "--contexts.us.cluster=us-1",
                "--contexts.us.user=ops",
                "--context-order",
                "us",
                "--context-order",
                "eu",
                "rollout",
                "restart",
                "deploy/api",
            ],
            [
                ("KUBECONFIG", "/etc/kube/primary"),
                ("KUBE_CONFIG", "/etc/kube/legacy"),
            ],
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(parsed.value.verbosity.level(), LogLevel::Debug);
        assert_eq!(parsed.value.format, Format::Json);
        assert_eq!(
            parsed.value.kubeconfig.unwrap().0,
            std::path::Path::new("/etc/kube/primary")
        );
        let ordered = clic::ordered(parsed.value.contexts, parsed.value.context_order).unwrap();
        assert_eq!(ordered[0].cluster, "us-1");
        assert_eq!(ordered[1].cluster, "eu-1");

        let Outcome::Run(fallback) =
            KubectlCli::parse_from(["get", "pods", "-A"], [("KUBE_CONFIG", "/etc/kube/legacy")])
                .unwrap()
        else {
            panic!("expected Run");
        };
        assert_eq!(
            fallback.value.kubeconfig.unwrap().0,
            std::path::Path::new("/etc/kube/legacy")
        );

        let Outcome::Run(plugin) =
            KubectlCli::parse_from(["ctx", "staging", "--current"], Vec::<(&str, &str)>::new())
                .unwrap()
        else {
            panic!("expected Run");
        };
        assert_eq!(
            plugin.value.cmd,
            KubectlCommand::Plugin(vec![
                OsString::from("ctx"),
                OsString::from("staging"),
                OsString::from("--current"),
            ])
        );
    }

    #[test]
    fn kubectl_prefixed_meta_print_config_diff_and_schema() {
        let Outcome::Exit {
            stdout: diff, code, ..
        } = KubectlCli::parse_from(
            ["--clic-print-config-diff", "-n", "staging", "get", "nodes"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap()
        else {
            panic!("expected Exit");
        };
        assert_eq!(code, 0);
        assert!(diff.contains("namespace = \"staging\""), "{diff}");
        assert!(!diff.contains("format = \"text\""), "{diff}");

        let Outcome::Exit {
            stdout: schema,
            code,
            ..
        } = KubectlCli::parse_from(["--clic-print-schema"], Vec::<(&str, &str)>::new()).unwrap()
        else {
            panic!("expected Exit");
        };
        assert_eq!(code, 0);
        assert!(schema.contains("2020-12/schema"), "{schema}");
        assert!(schema.contains("\"kubeconfig\""), "{schema}");

        let unprefixed =
            KubectlCli::parse_from(["--print-schema"], Vec::<(&str, &str)>::new()).unwrap_err();
        assert_eq!(unprefixed.kind(), ErrorKind::Usage);
    }
}
