//! Famous CLI example 6: `kubectl` (1.31.0).
//! Exercises the full global options surface, all standard `kubectl`
//! subcommands and nested groups, `external` plugin subcommand, fallback env
//! list (`env = ["KUBECONFIG", "KUBE_CONFIG"]`), `BTreeMap` + `clic::ordered`,
//! `Verbosity` + `Format` packs, `meta(prefix)`, `last` container command
//! positionals, `--clic-print-config-diff`, and `--clic-print-schema`.

use std::collections::BTreeMap;
use std::ffi::OsString;

use clic::{Clic, Format, Secret, Verbosity};

/// Named kubeconfig context entry.
#[derive(Debug, PartialEq, Clic)]
pub struct KubeContext {
    #[clic(non_empty)]
    pub cluster: String,
    #[clic(non_empty)]
    pub user: String,
}

/// Strategy accepted by `--dry-run`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Clic)]
pub enum DryRunStrategy {
    None,
    Client,
    Server,
}

/// Shared manifest file / kustomize selection options.
#[derive(Debug, Default, PartialEq, Clic)]
pub struct FileOpts {
    #[clic(short = 'f', default, value_hint = "path")]
    pub filename: Vec<clic::Path>,
    #[clic(short = 'k', value_hint = "dir")]
    pub kustomize: Option<clic::Path>,
    #[clic(short = 'R')]
    pub recursive: bool,
}

/// Shared label / field selector and namespace scope options.
#[derive(Debug, Default, PartialEq, Clic)]
pub struct SelectorOpts {
    #[clic(short = 'l')]
    pub selector: Option<String>,
    pub field_selector: Option<String>,
    #[clic(short = 'A')]
    pub all_namespaces: bool,
}

/// Shared dry-run and server-side validation options.
#[derive(Debug, Default, PartialEq, Clic)]
pub struct MutationOpts {
    #[clic(default_missing_value = "client")]
    pub dry_run: Option<DryRunStrategy>,
    #[clic(default_missing_value = "strict")]
    pub validate: Option<String>,
    pub field_manager: Option<String>,
    pub force_conflicts: bool,
}

/// Shared resource output formatting options.
#[derive(Debug, Default, PartialEq, Clic)]
pub struct OutputOpts {
    #[clic(short = 'o')]
    pub output: Option<String>,
    pub template: Option<String>,
    pub show_managed_fields: bool,
}

/// Options for `kubectl get`.
#[derive(Debug, PartialEq, Clic)]
pub struct GetArgs {
    #[clic(flatten)]
    pub files: FileOpts,
    #[clic(flatten)]
    pub selectors: SelectorOpts,
    #[clic(flatten)]
    pub out: OutputOpts,
    #[clic(short = 'w')]
    pub watch: bool,
    pub watch_only: bool,
    pub output_watch_events: bool,
    pub show_labels: bool,
    pub show_kind: bool,
    pub sort_by: Option<String>,
    pub ignore_not_found: bool,
    #[clic(no_negate)]
    pub no_headers: bool,
    pub chunk_size: Option<u32>,
    pub raw: Option<String>,
    pub label_columns: Option<String>,
    pub subresource: Option<String>,
    #[clic(positional, default)]
    pub resources: Vec<String>,
}

/// Options for `kubectl create`.
#[derive(Debug, PartialEq, Clic)]
pub struct CreateArgs {
    #[clic(flatten)]
    pub files: FileOpts,
    #[clic(flatten)]
    pub mutation: MutationOpts,
    #[clic(flatten)]
    pub out: OutputOpts,
    pub edit: bool,
    pub raw: Option<String>,
    pub save_config: bool,
    pub windows_line_endings: bool,
    #[clic(positional, default)]
    pub args: Vec<String>,
}

/// Options for `kubectl expose`.
#[derive(Debug, PartialEq, Clic)]
pub struct ExposeArgs {
    #[clic(flatten)]
    pub files: FileOpts,
    #[clic(flatten)]
    pub mutation: MutationOpts,
    #[clic(flatten)]
    pub out: OutputOpts,
    pub cluster_ip: Option<String>,
    pub external_ip: Option<String>,
    pub load_balancer_ip: Option<String>,
    pub name: Option<String>,
    pub port: Option<String>,
    pub protocol: Option<String>,
    pub selector: Option<String>,
    pub session_affinity: Option<String>,
    pub target_port: Option<String>,
    #[clic(long = "type")]
    pub service_type: Option<String>,
    #[clic(positional, default)]
    pub resources: Vec<String>,
}

/// Options for `kubectl run`.
#[derive(Debug, PartialEq, Clic)]
pub struct RunArgs {
    #[clic(flatten)]
    pub mutation: MutationOpts,
    #[clic(flatten)]
    pub out: OutputOpts,
    pub attach: bool,
    pub command: bool,
    #[clic(default)]
    pub env: BTreeMap<String, String>,
    pub expose: bool,
    pub image: Option<String>,
    pub image_pull_policy: Option<String>,
    #[clic(short = 'l')]
    pub labels: Option<String>,
    pub overrides: Option<String>,
    pub port: Option<String>,
    pub privileged: bool,
    pub restart: Option<String>,
    pub rm: bool,
    #[clic(short = 'i')]
    pub stdin: bool,
    #[clic(short = 't')]
    pub tty: bool,
    #[clic(positional, non_empty)]
    pub name: String,
    #[clic(positional, last, default)]
    pub args: Vec<String>,
}

/// Options for `kubectl delete`.
#[derive(Debug, PartialEq, Clic)]
pub struct DeleteArgs {
    #[clic(flatten)]
    pub files: FileOpts,
    #[clic(flatten)]
    pub selectors: SelectorOpts,
    pub all: bool,
    pub cascade: Option<String>,
    pub force: bool,
    pub grace_period: Option<i64>,
    pub ignore_not_found: bool,
    pub now: bool,
    pub raw: Option<String>,
    pub timeout: Option<String>,
    #[clic(default = true)]
    pub wait: bool,
    #[clic(positional, default)]
    pub resources: Vec<String>,
}

/// Options for `kubectl apply`.
#[derive(Debug, PartialEq, Clic)]
pub struct ApplyArgs {
    #[clic(flatten)]
    pub files: FileOpts,
    #[clic(flatten)]
    pub mutation: MutationOpts,
    #[clic(flatten)]
    pub out: OutputOpts,
    pub all: bool,
    pub force: bool,
    pub grace_period: Option<i64>,
    pub prune: bool,
    #[clic(default)]
    pub prune_allowlist: Vec<String>,
    #[clic(short = 'l')]
    pub selector: Option<String>,
    pub server_side: bool,
    pub subresource: Option<String>,
    pub timeout: Option<String>,
    pub wait: bool,
}

/// Options for `kubectl patch`.
#[derive(Debug, PartialEq, Clic)]
pub struct PatchArgs {
    #[clic(flatten)]
    pub files: FileOpts,
    #[clic(flatten)]
    pub mutation: MutationOpts,
    #[clic(flatten)]
    pub out: OutputOpts,
    pub local: bool,
    #[clic(short = 'p')]
    pub patch: Option<String>,
    #[clic(value_hint = "path")]
    pub patch_file: Option<clic::Path>,
    pub subresource: Option<String>,
    #[clic(long = "type", default = "strategic")]
    pub patch_type: String,
    #[clic(positional, default)]
    pub resources: Vec<String>,
}

/// Options for `kubectl logs`.
#[derive(Debug, PartialEq, Clic)]
pub struct LogsArgs {
    pub all_containers: bool,
    #[clic(short = 'c')]
    pub container: Option<String>,
    #[clic(short = 'f')]
    pub follow: bool,
    pub ignore_errors: bool,
    pub insecure_skip_tls_verify_backend: bool,
    pub limit_bytes: Option<i64>,
    pub max_log_requests: Option<u32>,
    pub pod_running_timeout: Option<String>,
    pub prefix: bool,
    #[clic(short = 'p')]
    pub previous: bool,
    #[clic(short = 'l')]
    pub selector: Option<String>,
    pub since: Option<String>,
    pub since_time: Option<String>,
    pub tail: Option<i64>,
    pub timestamps: bool,
    #[clic(positional, non_empty)]
    pub pod: String,
    #[clic(positional)]
    pub container_arg: Option<String>,
}

/// Options for `kubectl exec`.
#[derive(Debug, PartialEq, Clic)]
pub struct ExecArgs {
    #[clic(short = 'c')]
    pub container: Option<String>,
    #[clic(short = 'f', default, value_hint = "path")]
    pub filename: Vec<clic::Path>,
    pub pod_running_timeout: Option<String>,
    #[clic(short = 'i')]
    pub stdin: bool,
    #[clic(short = 't')]
    pub tty: bool,
    #[clic(positional, non_empty)]
    pub pod: String,
    #[clic(positional, last, default)]
    pub command: Vec<String>,
}

/// Options for `kubectl drain`.
#[derive(Debug, PartialEq, Clic)]
pub struct DrainArgs {
    pub chunk_size: Option<u32>,
    pub delete_emptydir_data: bool,
    pub disable_eviction: bool,
    pub dry_run: Option<DryRunStrategy>,
    pub force: bool,
    pub grace_period: Option<i64>,
    pub ignore_daemonsets: bool,
    pub pod_selector: Option<String>,
    #[clic(short = 'l')]
    pub selector: Option<String>,
    pub skip_wait_for_delete_timeout: Option<u32>,
    pub timeout: Option<String>,
    #[clic(positional, default)]
    pub nodes: Vec<String>,
}

/// Options for `kubectl debug`.
#[derive(Debug, PartialEq, Clic)]
pub struct DebugArgs {
    pub arguments_only: bool,
    pub attach: bool,
    #[clic(short = 'c')]
    pub container: Option<String>,
    pub copy_to: Option<String>,
    #[clic(default)]
    pub env: BTreeMap<String, String>,
    pub image: Option<String>,
    pub image_pull_policy: Option<String>,
    pub replace: bool,
    pub same_node: bool,
    pub set_image: Option<String>,
    pub share_processes: bool,
    #[clic(short = 'i')]
    pub stdin: bool,
    pub target: Option<String>,
    #[clic(short = 't')]
    pub tty: bool,
    #[clic(positional, non_empty)]
    pub target_resource: String,
    #[clic(positional, last, default)]
    pub command: Vec<String>,
}

/// `kubectl rollout` subcommands.
#[derive(Debug, PartialEq, Clic)]
pub enum RolloutCmd {
    /// View rollout history
    History {
        #[clic(flatten)]
        files: FileOpts,
        #[clic(flatten)]
        out: OutputOpts,
        revision: Option<u64>,
        #[clic(positional, default)]
        targets: Vec<String>,
    },
    /// Mark the provided resource as paused
    Pause {
        #[clic(flatten)]
        files: FileOpts,
        #[clic(positional, default)]
        targets: Vec<String>,
    },
    /// Restart a resource
    Restart {
        #[clic(flatten)]
        files: FileOpts,
        #[clic(positional, default)]
        targets: Vec<String>,
    },
    /// Resume a paused resource
    Resume {
        #[clic(flatten)]
        files: FileOpts,
        #[clic(positional, default)]
        targets: Vec<String>,
    },
    /// Show the status of the rollout
    Status {
        #[clic(flatten)]
        files: FileOpts,
        revision: Option<u64>,
        timeout: Option<String>,
        #[clic(short = 'w', default = true)]
        watch: bool,
        #[clic(positional, default)]
        targets: Vec<String>,
    },
    /// Undo a previous rollout
    Undo {
        #[clic(flatten)]
        files: FileOpts,
        dry_run: Option<DryRunStrategy>,
        to_revision: Option<u64>,
        #[clic(positional, default)]
        targets: Vec<String>,
    },
}

/// `kubectl certificate` subcommands.
#[derive(Debug, PartialEq, Clic)]
pub enum CertificateCmd {
    /// Approve a certificate signing request
    Approve {
        #[clic(flatten)]
        files: FileOpts,
        force: bool,
        #[clic(positional, default)]
        names: Vec<String>,
    },
    /// Deny a certificate signing request
    Deny {
        #[clic(flatten)]
        files: FileOpts,
        force: bool,
        #[clic(positional, default)]
        names: Vec<String>,
    },
}

/// `kubectl top` subcommands.
#[derive(Debug, PartialEq, Clic)]
pub enum TopCmd {
    /// Display resource (CPU/memory) usage of nodes
    #[clic(alias = "nodes", alias = "no")]
    Node {
        #[clic(no_negate)]
        no_headers: bool,
        #[clic(short = 'l')]
        selector: Option<String>,
        show_capacity: bool,
        sort_by: Option<String>,
        use_protocol_buffers: bool,
        #[clic(positional)]
        name: Option<String>,
    },
    /// Display resource (CPU/memory) usage of pods
    #[clic(alias = "pods", alias = "po")]
    Pod {
        #[clic(flatten)]
        selectors: SelectorOpts,
        containers: bool,
        #[clic(no_negate)]
        no_headers: bool,
        sort_by: Option<String>,
        sum: bool,
        use_protocol_buffers: bool,
        #[clic(positional)]
        name: Option<String>,
    },
}

/// `kubectl auth` subcommands.
#[derive(Debug, PartialEq, Clic)]
pub enum AuthCmd {
    /// Check whether an action is allowed
    CanI {
        #[clic(short = 'A')]
        all_namespaces: bool,
        list: bool,
        #[clic(no_negate)]
        no_headers: bool,
        subresource: Option<String>,
        #[clic(positional)]
        verb: Option<String>,
        #[clic(positional)]
        resource: Option<String>,
    },
    /// Reconciles rules for RBAC role, role binding, cluster role, and cluster role binding objects
    Reconcile {
        #[clic(flatten)]
        files: FileOpts,
        dry_run: Option<DryRunStrategy>,
        remove_extra_permissions: bool,
        remove_extra_subjects: bool,
    },
    /// Experimental: Check who you are and your attributes
    Whoami {
        #[clic(flatten)]
        out: OutputOpts,
    },
}

/// `kubectl config` subcommands.
#[derive(Debug, PartialEq, Clic)]
pub enum ConfigCmd {
    /// Display merged kubeconfig settings or a specified kubeconfig file
    View {
        #[clic(flatten)]
        out: OutputOpts,
        flatten: bool,
        merge: bool,
        minify: bool,
        raw: bool,
    },
    /// Set the current-context in a kubeconfig file
    UseContext {
        #[clic(positional, non_empty)]
        context_name: String,
    },
    /// Display the current-context
    CurrentContext,
    /// Describe one or many contexts
    GetContexts {
        #[clic(no_negate)]
        no_headers: bool,
        #[clic(short = 'o')]
        output: Option<String>,
        #[clic(positional, default)]
        names: Vec<String>,
    },
    /// Set a context entry in kubeconfig
    SetContext {
        current: bool,
        #[clic(positional)]
        name: Option<String>,
    },
    /// Set a cluster entry in kubeconfig
    SetCluster {
        embed_certs: bool,
        proxy_url: Option<String>,
        #[clic(positional, non_empty)]
        name: String,
    },
    /// Set a user entry in kubeconfig
    SetCredentials {
        auth_provider: Option<String>,
        embed_certs: bool,
        exec_api_version: Option<String>,
        exec_command: Option<String>,
        #[clic(positional, non_empty)]
        name: String,
    },
    /// Display clusters defined in the kubeconfig
    GetClusters,
    /// Display users defined in the kubeconfig
    GetUsers,
    /// Delete the specified context from the kubeconfig
    DeleteContext {
        #[clic(positional, non_empty)]
        name: String,
    },
    /// Delete the specified cluster from the kubeconfig
    DeleteCluster {
        #[clic(positional, non_empty)]
        name: String,
    },
    /// Delete the specified user from the kubeconfig
    DeleteUser {
        #[clic(positional, non_empty)]
        name: String,
    },
    /// Rename a context from the kubeconfig file
    RenameContext {
        #[clic(positional, non_empty)]
        old_name: String,
        #[clic(positional, non_empty)]
        new_name: String,
    },
    /// Set an individual value in a kubeconfig file
    Set {
        set_raw_bytes: bool,
        #[clic(positional, non_empty)]
        property_name: String,
        #[clic(positional)]
        property_value: Option<String>,
    },
    /// Unset an individual value in a kubeconfig file
    Unset {
        #[clic(positional, non_empty)]
        property_name: String,
    },
}

/// `kubectl plugin` subcommands.
#[derive(Debug, PartialEq, Clic)]
pub enum PluginMgmtCmd {
    /// List all visible plugin executables on a user's PATH
    List { name_only: bool },
}

/// All standard `kubectl` subcommands plus external `kubectl-*` plugins.
#[derive(Debug, PartialEq, Clic)]
pub enum KubectlCommand {
    /// Create a resource from a file or from stdin
    Create(Box<CreateArgs>),
    /// Take a replication controller, service, deployment or pod and expose it as a new Kubernetes service
    Expose(Box<ExposeArgs>),
    /// Run a particular image on the cluster
    Run(Box<RunArgs>),
    /// Set specific features on objects
    Set {
        #[clic(flatten)]
        files: FileOpts,
        #[clic(flatten)]
        mutation: MutationOpts,
        #[clic(flatten)]
        out: OutputOpts,
        all: bool,
        local: bool,
        #[clic(short = 'l')]
        selector: Option<String>,
        #[clic(positional, default)]
        args: Vec<String>,
    },
    /// Get documentation for a resource
    Explain {
        api_version: Option<String>,
        output: Option<String>,
        recursive: bool,
        #[clic(positional, non_empty)]
        resource: String,
    },
    /// Display one or many resources
    Get(Box<GetArgs>),
    /// Edit a resource on the server
    Edit {
        #[clic(flatten)]
        files: FileOpts,
        #[clic(flatten)]
        out: OutputOpts,
        save_config: bool,
        subresource: Option<String>,
        windows_line_endings: bool,
        #[clic(positional, default)]
        resources: Vec<String>,
    },
    /// Delete resources by file names, stdin, resources and names, or by resources and label selector
    Delete(Box<DeleteArgs>),

    /// Manage the rollout of a resource
    Rollout {
        #[clic(subcommand)]
        action: RolloutCmd,
    },
    /// Set a new size for a deployment, replica set, or replication controller
    Scale {
        #[clic(flatten)]
        files: FileOpts,
        #[clic(flatten)]
        out: OutputOpts,
        all: bool,
        current_replicas: Option<i32>,
        replicas: i32,
        resource_version: Option<String>,
        #[clic(short = 'l')]
        selector: Option<String>,
        timeout: Option<String>,
        #[clic(positional, default)]
        resources: Vec<String>,
    },
    /// Auto-scale a deployment, replica set, stateful set, or replication controller
    Autoscale {
        #[clic(flatten)]
        files: FileOpts,
        #[clic(flatten)]
        mutation: MutationOpts,
        #[clic(flatten)]
        out: OutputOpts,
        cpu_percent: Option<i32>,
        max: i32,
        min: Option<i32>,
        name: Option<String>,
        save_config: bool,
        #[clic(positional, default)]
        resources: Vec<String>,
    },

    /// Modify certificate resources
    Certificate {
        #[clic(subcommand)]
        action: CertificateCmd,
    },
    /// Display cluster information
    ClusterInfo {
        #[clic(positional)]
        subaction: Option<String>,
        #[clic(short = 'A')]
        all_namespaces: bool,
        #[clic(value_hint = "dir")]
        output_directory: Option<clic::Path>,
    },
    /// Display resource (CPU/memory) usage
    Top {
        #[clic(subcommand)]
        action: TopCmd,
    },
    /// Mark node as unschedulable
    Cordon {
        dry_run: Option<DryRunStrategy>,
        #[clic(short = 'l')]
        selector: Option<String>,
        #[clic(positional, default)]
        nodes: Vec<String>,
    },
    /// Mark node as schedulable
    Uncordon {
        dry_run: Option<DryRunStrategy>,
        #[clic(short = 'l')]
        selector: Option<String>,
        #[clic(positional, default)]
        nodes: Vec<String>,
    },
    /// Drain node in preparation for maintenance
    Drain(Box<DrainArgs>),
    /// Update the taints on one or more nodes
    Taint {
        #[clic(flatten)]
        mutation: MutationOpts,
        #[clic(flatten)]
        out: OutputOpts,
        all: bool,
        overwrite: bool,
        #[clic(short = 'l')]
        selector: Option<String>,
        #[clic(positional, default)]
        args: Vec<String>,
    },

    /// Show details of a specific resource or group of resources
    Describe {
        #[clic(flatten)]
        files: FileOpts,
        #[clic(flatten)]
        selectors: SelectorOpts,
        chunk_size: Option<u32>,
        #[clic(default = true)]
        show_events: bool,
        #[clic(positional, default)]
        resources: Vec<String>,
    },
    /// Print the logs for a container in a pod
    Logs(Box<LogsArgs>),
    /// Attach to a running container
    Attach {
        #[clic(short = 'c')]
        container: Option<String>,
        pod_running_timeout: Option<String>,
        #[clic(short = 'i')]
        stdin: bool,
        #[clic(short = 't')]
        tty: bool,
        #[clic(positional, non_empty)]
        pod: String,
    },
    /// Execute a command in a container
    Exec(Box<ExecArgs>),
    /// Forward one or more local ports to a pod
    PortForward {
        #[clic(default)]
        address: Vec<String>,
        pod_running_timeout: Option<String>,
        #[clic(positional, non_empty)]
        target: String,
        #[clic(positional, non_empty)]
        ports: Vec<String>,
    },
    /// Run a proxy to the Kubernetes API server
    Proxy {
        accept_hosts: Option<String>,
        accept_paths: Option<String>,
        address: Option<String>,
        api_prefix: Option<String>,
        disable_filter: bool,
        keepalive: Option<String>,
        #[clic(short = 'p')]
        port: Option<u16>,
        reject_methods: Option<String>,
        reject_paths: Option<String>,
        #[clic(short = 'u', value_hint = "path")]
        unix_socket: Option<clic::Path>,
        #[clic(short = 'w', value_hint = "dir")]
        www: Option<clic::Path>,
        #[clic(short = 'P')]
        www_prefix: Option<String>,
    },
    /// Copy files and directories to and from containers
    Cp {
        #[clic(short = 'c')]
        container: Option<String>,
        #[clic(no_negate)]
        no_preserve: bool,
        retries: Option<u32>,
        #[clic(positional, non_empty)]
        src: String,
        #[clic(positional, non_empty)]
        dst: String,
    },
    /// Inspect authorization
    Auth {
        #[clic(subcommand)]
        action: AuthCmd,
    },
    /// Create debugging sessions for troubleshooting workloads and nodes
    Debug(Box<DebugArgs>),
    /// List events
    Events {
        #[clic(flatten)]
        out: OutputOpts,
        #[clic(short = 'A')]
        all_namespaces: bool,
        #[clic(long = "for")]
        for_object: Option<String>,
        #[clic(no_negate)]
        no_headers: bool,
        types: Option<String>,
        #[clic(short = 'w')]
        watch: bool,
    },

    /// Diff the live version against a would-be applied version
    Diff {
        #[clic(flatten)]
        files: FileOpts,
        field_manager: Option<String>,
        force_conflicts: bool,
        prune: bool,
        #[clic(short = 'l')]
        selector: Option<String>,
        server_side: bool,
        #[clic(default = true)]
        show_managed_fields: bool,
    },
    /// Apply a configuration to a resource by file name or stdin
    Apply(Box<ApplyArgs>),
    /// Update fields of a resource
    Patch(Box<PatchArgs>),
    /// Replace a resource by file name or stdin
    Replace {
        #[clic(flatten)]
        files: FileOpts,
        #[clic(flatten)]
        mutation: MutationOpts,
        #[clic(flatten)]
        out: OutputOpts,
        cascade: Option<String>,
        force: bool,
        grace_period: Option<i64>,
        raw: Option<String>,
        save_config: bool,
        subresource: Option<String>,
        timeout: Option<String>,
        wait: bool,
    },
    /// Experimental: Wait for a specific condition on one or many resources
    Wait {
        #[clic(flatten)]
        files: FileOpts,
        #[clic(flatten)]
        selectors: SelectorOpts,
        #[clic(flatten)]
        out: OutputOpts,
        all: bool,
        #[clic(long = "for")]
        for_condition: Option<String>,
        timeout: Option<String>,
        #[clic(positional, default)]
        resources: Vec<String>,
    },
    /// Build a kustomization target from a directory or URL
    Kustomize {
        as_current_user: bool,
        enable_alpha_plugins: bool,
        enable_helm: bool,
        enable_managedby_label: bool,
        #[clic(default)]
        env: Vec<String>,
        helm_command: Option<String>,
        load_restrictor: Option<String>,
        network: bool,
        #[clic(short = 'o', value_hint = "path")]
        output: Option<clic::Path>,
        reorder: Option<String>,
        #[clic(positional, default = ".", value_hint = "dir")]
        dir: clic::Path,
    },

    /// Update the labels on a resource
    Label {
        #[clic(flatten)]
        files: FileOpts,
        #[clic(flatten)]
        mutation: MutationOpts,
        #[clic(flatten)]
        out: OutputOpts,
        all: bool,
        #[clic(short = 'A')]
        all_namespaces: bool,
        list: bool,
        local: bool,
        overwrite: bool,
        resource_version: Option<String>,
        #[clic(short = 'l')]
        selector: Option<String>,
        #[clic(positional, default)]
        args: Vec<String>,
    },
    /// Update the annotations on a resource
    Annotate {
        #[clic(flatten)]
        files: FileOpts,
        #[clic(flatten)]
        mutation: MutationOpts,
        #[clic(flatten)]
        out: OutputOpts,
        all: bool,
        #[clic(short = 'A')]
        all_namespaces: bool,
        list: bool,
        local: bool,
        overwrite: bool,
        resource_version: Option<String>,
        #[clic(short = 'l')]
        selector: Option<String>,
        #[clic(positional, default)]
        args: Vec<String>,
    },
    /// Output shell completion code for the specified shell
    Completion {
        #[clic(positional, non_empty)]
        shell: String,
    },
    /// Print the supported API resources on the server
    ApiResources {
        api_group: Option<String>,
        cached: bool,
        categories: Option<String>,
        namespaced: Option<bool>,
        #[clic(no_negate)]
        no_headers: bool,
        #[clic(short = 'o')]
        output: Option<String>,
        sort_by: Option<String>,
        #[clic(default)]
        verbs: Vec<String>,
    },
    /// Print the supported API versions on the server
    ApiVersions,
    /// Modify kubeconfig files
    Config {
        #[clic(subcommand)]
        action: ConfigCmd,
    },
    /// Provides utilities for interacting with plugins
    #[clic(name = "plugin")]
    PluginCmd {
        #[clic(subcommand)]
        action: PluginMgmtCmd,
    },
    /// Print the client and server version information
    Version {
        client: bool,
        #[clic(short = 'o')]
        output: Option<String>,
    },
    /// Print the list of flags inherited by all commands
    Options,

    /// Forward unknown subcommands to `kubectl-*` plugins
    #[clic(external, name = "external-plugin")]
    Plugin(Vec<OsString>),
}

/// Kubernetes cluster CLI modeled after `kubectl`.
#[derive(Debug, PartialEq, Clic)]
#[clic(
    name = "kubectl",
    version = "1.31.0",
    discover(user),
    meta(prefix, short_config = false)
)]
pub struct KubectlCli {
    #[clic(flatten)]
    pub verbosity: Verbosity,
    #[clic(flatten)]
    pub format: Format,
    #[clic(long = "as")]
    pub as_user: Option<String>,
    #[clic(default)]
    pub as_group: Vec<String>,
    pub as_uid: Option<String>,
    #[clic(value_hint = "dir")]
    pub cache_dir: Option<clic::Path>,
    #[clic(value_hint = "path")]
    pub certificate_authority: Option<clic::Path>,
    #[clic(value_hint = "path")]
    pub client_certificate: Option<clic::Path>,
    #[clic(value_hint = "path")]
    pub client_key: Option<clic::Path>,
    pub cluster: Option<String>,
    pub context: Option<String>,
    pub default_not_ready_toleration_seconds: Option<i64>,
    pub default_unreachable_toleration_seconds: Option<i64>,
    pub disable_compression: bool,
    pub insecure_skip_tls_verify: bool,
    #[clic(env = ["KUBECONFIG", "KUBE_CONFIG"], value_hint = "path")]
    pub kubeconfig: Option<clic::Path>,
    pub match_server_version: bool,
    #[clic(short = 'n', default = "default")]
    pub namespace: String,
    #[clic(allow_cli)]
    pub password: Option<Secret<String>>,
    pub profile: Option<String>,
    #[clic(value_hint = "path")]
    pub profile_output: Option<clic::Path>,
    pub request_timeout: Option<String>,
    #[clic(short = 's')]
    pub server: Option<String>,
    pub tls_server_name: Option<String>,
    #[clic(allow_cli)]
    pub token: Option<Secret<String>>,
    pub user: Option<String>,
    pub username: Option<String>,
    pub warnings_as_errors: bool,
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
                "--as",
                "system:admin",
                "--as-group",
                "system:masters",
                "--token",
                "eyJ-token",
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
        assert_eq!(parsed.value.as_user.as_deref(), Some("system:admin"));
        assert_eq!(parsed.value.as_group, ["system:masters"]);
        assert_eq!(
            parsed
                .value
                .token
                .as_ref()
                .map(Secret::expose)
                .map(String::as_str),
            Some("eyJ-token")
        );
        assert_eq!(
            parsed.value.kubeconfig.unwrap().0,
            std::path::Path::new("/etc/kube/primary")
        );
        let ordered = clic::ordered(parsed.value.contexts, parsed.value.context_order).unwrap();
        assert_eq!(ordered[0].cluster, "us-1");
        assert_eq!(ordered[1].cluster, "eu-1");

        let Outcome::Run(fallback) = KubectlCli::parse_from(
            [
                "get",
                "pods",
                "-A",
                "-o",
                "wide",
                "-l",
                "app=api",
                "--show-labels",
            ],
            [("KUBE_CONFIG", "/etc/kube/legacy")],
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(
            fallback.value.kubeconfig.unwrap().0,
            std::path::Path::new("/etc/kube/legacy")
        );
        let KubectlCommand::Get(get_args) = fallback.value.cmd else {
            panic!("expected Get");
        };
        assert!(get_args.selectors.all_namespaces);
        assert_eq!(get_args.selectors.selector.as_deref(), Some("app=api"));
        assert_eq!(get_args.out.output.as_deref(), Some("wide"));
        assert!(get_args.show_labels);
        assert_eq!(get_args.resources, ["pods"]);

        let Outcome::Run(exec) = KubectlCli::parse_from(
            [
                "exec", "-it", "-c", "app", "pod/api", "--", "sh", "-c", "id",
            ],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        let KubectlCommand::Exec(exec_args) = exec.value.cmd else {
            panic!("expected Exec");
        };
        assert!(exec_args.stdin && exec_args.tty);
        assert_eq!(exec_args.container.as_deref(), Some("app"));
        assert_eq!(exec_args.pod, "pod/api");
        assert_eq!(exec_args.command, ["sh", "-c", "id"]);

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
    fn kubectl_nested_config_auth_top_and_prefixed_meta() {
        let Outcome::Run(can_i) = KubectlCli::parse_from(
            ["auth", "can-i", "create", "deployments", "-A"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(
            can_i.value.cmd,
            KubectlCommand::Auth {
                action: AuthCmd::CanI {
                    all_namespaces: true,
                    list: false,
                    no_headers: false,
                    subresource: None,
                    verb: Some("create".into()),
                    resource: Some("deployments".into()),
                }
            }
        );

        let Outcome::Run(top) = KubectlCli::parse_from(
            ["top", "po", "-A", "--containers"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert!(matches!(
            top.value.cmd,
            KubectlCommand::Top {
                action: TopCmd::Pod {
                    containers: true,
                    ..
                }
            }
        ));

        let Outcome::Run(cfg) = KubectlCli::parse_from(
            ["config", "use-context", "prod-eu"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(
            cfg.value.cmd,
            KubectlCommand::Config {
                action: ConfigCmd::UseContext {
                    context_name: "prod-eu".into(),
                }
            }
        );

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
