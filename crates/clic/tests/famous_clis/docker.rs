//! Famous CLI example 5: `docker` (27.3.1).
//! Exercises 2-level nested management subcommands, `Option<NestedStruct>` with
//! required fields (optional TLS group), `deprecated` subcommand and flag
//! warnings, `env_prefix`, root `local` flags reused by subcommands,
//! `meta(prefix = "clic", config = "clic-config", short_config = false)`,
//! `trailing` container command arguments, and `external` CLI plugins.

use std::collections::BTreeMap;
use std::ffi::OsString;

use clic::Clic;

/// Logging verbosity accepted by the Docker CLI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Clic)]
pub enum DockerLogLevel {
    Debug,
    Info,
    Warn,
    Error,
    Fatal,
}

/// Image pull policy for container creation and execution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Clic)]
pub enum PullPolicy {
    Always,
    Missing,
    Never,
}

/// Required TLS certificate paths when grouped under `--tls.*`.
#[derive(Debug, PartialEq, Clic)]
pub struct DockerTls {
    #[clic(value_hint = "path")]
    pub ca: clic::Path,
    #[clic(value_hint = "path")]
    pub cert: clic::Path,
    #[clic(value_hint = "path")]
    pub key: clic::Path,
}

/// Shared options for `docker run`, `docker container run`, `docker create`, and
/// `docker container create`.
#[derive(Debug, PartialEq, Clic)]
pub struct RunOpts {
    #[clic(default)]
    pub add_host: Vec<String>,
    #[clic(short = 'a', default)]
    pub attach: Vec<String>,
    pub blkio_weight: Option<u16>,
    #[clic(default)]
    pub cap_add: Vec<String>,
    #[clic(default)]
    pub cap_drop: Vec<String>,
    pub cgroup_parent: Option<String>,
    pub cgroupns: Option<String>,
    #[clic(value_hint = "path")]
    pub cidfile: Option<clic::Path>,
    pub cpu_period: Option<u64>,
    pub cpu_quota: Option<i64>,
    #[clic(short = 'c')]
    pub cpu_shares: Option<u64>,
    pub cpus: Option<f64>,
    pub cpuset_cpus: Option<String>,
    pub cpuset_mems: Option<String>,
    #[clic(short = 'd')]
    pub detach: bool,
    pub detach_keys: Option<String>,
    #[clic(default)]
    pub device: Vec<String>,
    #[clic(default)]
    pub dns: Vec<String>,
    #[clic(default)]
    pub dns_option: Vec<String>,
    #[clic(default)]
    pub dns_search: Vec<String>,
    pub domainname: Option<String>,
    pub entrypoint: Option<String>,
    #[clic(short = 'e', default)]
    pub env: BTreeMap<String, String>,
    #[clic(default, value_hint = "path")]
    pub env_file: Vec<clic::Path>,
    #[clic(default)]
    pub expose: Vec<String>,
    pub gpus: Option<String>,
    #[clic(default)]
    pub group_add: Vec<String>,
    pub health_cmd: Option<String>,
    pub health_interval: Option<String>,
    pub health_retries: Option<u32>,
    pub health_start_period: Option<String>,
    pub health_timeout: Option<String>,
    #[clic(short = 'h')]
    pub hostname: Option<String>,
    pub init: bool,
    #[clic(short = 'i')]
    pub interactive: bool,
    pub ip: Option<String>,
    pub ip6: Option<String>,
    pub ipc: Option<String>,
    pub isolation: Option<String>,
    pub kernel_memory: Option<String>,
    #[clic(short = 'l', default)]
    pub label: BTreeMap<String, String>,
    #[clic(default, value_hint = "path")]
    pub label_file: Vec<clic::Path>,
    #[clic(deprecated = "use user-defined networks instead")]
    pub link: Option<String>,
    pub log_driver: Option<String>,
    #[clic(default)]
    pub log_opt: Vec<String>,
    pub mac_address: Option<String>,
    #[clic(short = 'm')]
    pub memory: Option<String>,
    pub memory_reservation: Option<String>,
    pub memory_swap: Option<String>,
    pub memory_swappiness: Option<i8>,
    #[clic(default)]
    pub mount: Vec<String>,
    pub name: Option<String>,
    #[clic(alias = "net")]
    pub network: Option<String>,
    #[clic(default)]
    pub network_alias: Vec<String>,
    #[clic(no_negate)]
    pub no_healthcheck: bool,
    pub oom_kill_disable: bool,
    pub oom_score_adj: Option<i16>,
    pub pid: Option<String>,
    pub pids_limit: Option<i64>,
    pub platform: Option<String>,
    pub privileged: bool,
    #[clic(short = 'p', default)]
    pub publish: Vec<String>,
    #[clic(short = 'P')]
    pub publish_all: bool,
    pub pull: Option<PullPolicy>,
    #[clic(short = 'q')]
    pub quiet: bool,
    pub read_only: bool,
    pub restart: Option<String>,
    pub rm: bool,
    pub runtime: Option<String>,
    #[clic(default)]
    pub security_opt: Vec<String>,
    pub shm_size: Option<String>,
    #[clic(default = true)]
    pub sig_proxy: bool,
    pub stop_signal: Option<String>,
    pub stop_timeout: Option<u32>,
    #[clic(default)]
    pub storage_opt: Vec<String>,
    #[clic(default)]
    pub sysctl: BTreeMap<String, String>,
    #[clic(default)]
    pub tmpfs: Vec<String>,
    #[clic(short = 't')]
    pub tty: bool,
    #[clic(default)]
    pub ulimit: Vec<String>,
    #[clic(short = 'u')]
    pub user: Option<String>,
    pub userns: Option<String>,
    pub uts: Option<String>,
    #[clic(short = 'v', default)]
    pub volume: Vec<String>,
    pub volume_driver: Option<String>,
    #[clic(default)]
    pub volumes_from: Vec<String>,
    #[clic(short = 'w', value_hint = "dir")]
    pub workdir: Option<clic::Path>,
    #[clic(positional, non_empty)]
    pub image: String,
    #[clic(positional, trailing, default)]
    pub args: Vec<String>,
}

/// Shared options for `docker build`, `docker image build`, and `docker builder build`.
#[derive(Debug, PartialEq, Clic)]
pub struct BuildOpts {
    #[clic(default)]
    pub add_host: Vec<String>,
    #[clic(default)]
    pub build_arg: BTreeMap<String, String>,
    #[clic(default)]
    pub cache_from: Vec<String>,
    pub cgroup_parent: Option<String>,
    pub compress: bool,
    pub cpu_period: Option<u64>,
    pub cpu_quota: Option<i64>,
    #[clic(short = 'c')]
    pub cpu_shares: Option<u64>,
    pub cpuset_cpus: Option<String>,
    pub cpuset_mems: Option<String>,
    #[clic(default = true)]
    pub disable_content_trust: bool,
    #[clic(short = 'f', default = "Dockerfile", value_hint = "path")]
    pub file: clic::Path,
    pub force_rm: bool,
    #[clic(value_hint = "path")]
    pub iidfile: Option<clic::Path>,
    pub isolation: Option<String>,
    #[clic(default)]
    pub label: BTreeMap<String, String>,
    #[clic(short = 'm')]
    pub memory: Option<String>,
    pub memory_swap: Option<String>,
    pub network: Option<String>,
    #[clic(no_negate)]
    pub no_cache: bool,
    #[clic(short = 'o')]
    pub output: Option<String>,
    pub platform: Option<String>,
    pub progress: Option<String>,
    pub pull: bool,
    #[clic(short = 'q')]
    pub quiet: bool,
    #[clic(default = true)]
    pub rm: bool,
    #[clic(default)]
    pub secret: Vec<String>,
    #[clic(default)]
    pub security_opt: Vec<String>,
    pub shm_size: Option<String>,
    pub squash: bool,
    #[clic(default)]
    pub ssh: Vec<String>,
    #[clic(short = 't', default)]
    pub tag: Vec<String>,
    pub target: Option<String>,
    #[clic(default)]
    pub ulimit: Vec<String>,
    #[clic(positional, default = ".", value_hint = "dir")]
    pub context: clic::Path,
}

/// Shared options for `docker ps` and `docker container ls`.
#[derive(Debug, PartialEq, Clic)]
pub struct ContainerListOpts {
    #[clic(short = 'a')]
    pub all: bool,
    #[clic(short = 'f', default)]
    pub filter: Vec<String>,
    pub format: Option<String>,
    #[clic(short = 'n')]
    pub last: Option<i32>,
    #[clic(short = 'l')]
    pub latest: bool,
    #[clic(no_negate)]
    pub no_trunc: bool,
    #[clic(short = 'q')]
    pub quiet: bool,
    #[clic(short = 's')]
    pub size: bool,
}

/// Shared options for `docker exec` and `docker container exec`.
#[derive(Debug, PartialEq, Clic)]
pub struct ExecOpts {
    #[clic(short = 'd')]
    pub detach: bool,
    pub detach_keys: Option<String>,
    #[clic(short = 'e', default)]
    pub env: BTreeMap<String, String>,
    #[clic(default, value_hint = "path")]
    pub env_file: Vec<clic::Path>,
    #[clic(short = 'i')]
    pub interactive: bool,
    pub privileged: bool,
    #[clic(short = 't')]
    pub tty: bool,
    #[clic(short = 'u')]
    pub user: Option<String>,
    #[clic(short = 'w', value_hint = "dir")]
    pub workdir: Option<clic::Path>,
    #[clic(short = 'c')]
    pub command_shell: Option<String>,
    #[clic(positional, non_empty)]
    pub container: String,
    #[clic(positional, trailing, default)]
    pub command: Vec<String>,
}

/// Shared options for `docker attach` and `docker container attach`.
#[derive(Debug, PartialEq, Clic)]
pub struct AttachOpts {
    pub detach_keys: Option<String>,
    #[clic(no_negate)]
    pub no_stdin: bool,
    #[clic(default = true)]
    pub sig_proxy: bool,
    #[clic(positional, non_empty)]
    pub container: String,
}

/// Shared options for `docker commit` and `docker container commit`.
#[derive(Debug, PartialEq, Clic)]
pub struct CommitOpts {
    #[clic(short = 'a')]
    pub author: Option<String>,
    #[clic(short = 'c', default)]
    pub change: Vec<String>,
    #[clic(short = 'm')]
    pub message: Option<String>,
    #[clic(short = 'p', default = true)]
    pub pause: bool,
    #[clic(positional, non_empty)]
    pub container: String,
    #[clic(positional)]
    pub repository: Option<String>,
}

/// Shared options for `docker cp` and `docker container cp`.
#[derive(Debug, PartialEq, Clic)]
pub struct CpOpts {
    #[clic(short = 'a')]
    pub archive: bool,
    #[clic(short = 'L')]
    pub follow_link: bool,
    #[clic(short = 'q')]
    pub quiet: bool,
    #[clic(positional, non_empty)]
    pub src: String,
    #[clic(positional, non_empty)]
    pub dst: String,
}

/// Shared options for `docker diff` and `docker container diff`.
#[derive(Debug, PartialEq, Clic)]
pub struct DiffOpts {
    #[clic(positional, non_empty)]
    pub container: String,
}

/// Shared options for `docker export` and `docker container export`.
#[derive(Debug, PartialEq, Clic)]
pub struct ExportOpts {
    #[clic(short = 'o', value_hint = "path")]
    pub output: Option<clic::Path>,
    #[clic(positional, non_empty)]
    pub container: String,
}

/// Shared options for `docker inspect`, `docker container inspect`, `docker image inspect`,
/// `docker network inspect`, `docker volume inspect`, `docker config inspect`, and `docker secret inspect`.
#[derive(Debug, PartialEq, Clic)]
pub struct InspectOpts {
    #[clic(short = 'f')]
    pub format: Option<String>,
    #[clic(short = 's')]
    pub size: bool,
    #[clic(long = "type")]
    pub object_type: Option<String>,
    #[clic(positional, non_empty)]
    pub names: Vec<String>,
}

/// Shared options for `docker kill` and `docker container kill`.
#[derive(Debug, PartialEq, Clic)]
pub struct KillOpts {
    #[clic(short = 's')]
    pub signal: Option<String>,
    #[clic(positional, non_empty)]
    pub containers: Vec<String>,
}

/// Shared options for `docker logs` and `docker container logs`.
#[derive(Debug, PartialEq, Clic)]
pub struct LogsOpts {
    pub details: bool,
    #[clic(short = 'f')]
    pub follow: bool,
    pub since: Option<String>,
    #[clic(short = 'n')]
    pub tail: Option<String>,
    #[clic(short = 't')]
    pub timestamps: bool,
    pub until: Option<String>,
    #[clic(positional, non_empty)]
    pub container: String,
}

/// Shared options for `docker pause` / `unpause` / `wait` and container variants.
#[derive(Debug, PartialEq, Clic)]
pub struct ContainersArg {
    #[clic(positional, non_empty)]
    pub containers: Vec<String>,
}

/// Shared options for `docker port` and `docker container port`.
#[derive(Debug, PartialEq, Clic)]
pub struct PortOpts {
    #[clic(positional, non_empty)]
    pub container: String,
    #[clic(positional)]
    pub private_port: Option<String>,
}

/// Shared options for `docker rename` and `docker container rename`.
#[derive(Debug, PartialEq, Clic)]
pub struct RenameOpts {
    #[clic(positional, non_empty)]
    pub container: String,
    #[clic(positional, non_empty)]
    pub new_name: String,
}

/// Shared options for `docker restart` / `stop` and container variants.
#[derive(Debug, PartialEq, Clic)]
pub struct StopOpts {
    #[clic(short = 's')]
    pub signal: Option<String>,
    #[clic(short = 't')]
    pub time: Option<u32>,
    #[clic(positional, non_empty)]
    pub containers: Vec<String>,
}

/// Shared options for `docker rm` and `docker container rm`.
#[derive(Debug, PartialEq, Clic)]
pub struct ContainerRmOpts {
    #[clic(short = 'f')]
    pub force: bool,
    #[clic(short = 'l')]
    pub link: bool,
    #[clic(short = 'v')]
    pub volumes: bool,
    #[clic(positional, non_empty)]
    pub containers: Vec<String>,
}

/// Shared options for `docker start` and `docker container start`.
#[derive(Debug, PartialEq, Clic)]
pub struct StartOpts {
    #[clic(short = 'a')]
    pub attach: bool,
    pub detach_keys: Option<String>,
    #[clic(short = 'i')]
    pub interactive: bool,
    #[clic(positional, non_empty)]
    pub containers: Vec<String>,
}

/// Shared options for `docker stats` and `docker container stats`.
#[derive(Debug, PartialEq, Clic)]
pub struct StatsOpts {
    #[clic(short = 'a')]
    pub all: bool,
    pub format: Option<String>,
    #[clic(no_negate)]
    pub no_stream: bool,
    #[clic(no_negate)]
    pub no_trunc: bool,
    #[clic(positional, default)]
    pub containers: Vec<String>,
}

/// Shared options for `docker top` and `docker container top`.
#[derive(Debug, PartialEq, Clic)]
pub struct TopOpts {
    #[clic(positional, non_empty)]
    pub container: String,
    #[clic(positional, trailing, default)]
    pub ps_options: Vec<String>,
}

/// Shared options for `docker update` and `docker container update`.
#[derive(Debug, PartialEq, Clic)]
pub struct UpdateOpts {
    pub blkio_weight: Option<u16>,
    pub cpu_period: Option<u64>,
    pub cpu_quota: Option<i64>,
    #[clic(short = 'c')]
    pub cpu_shares: Option<u64>,
    pub cpus: Option<f64>,
    pub cpuset_cpus: Option<String>,
    pub cpuset_mems: Option<String>,
    #[clic(short = 'm')]
    pub memory: Option<String>,
    pub memory_reservation: Option<String>,
    pub memory_swap: Option<String>,
    pub pids_limit: Option<i64>,
    pub restart: Option<String>,
    #[clic(positional, non_empty)]
    pub containers: Vec<String>,
}

/// Shared options for `docker images` and `docker image ls`.
#[derive(Debug, PartialEq, Clic)]
pub struct ImageListOpts {
    #[clic(short = 'a')]
    pub all: bool,
    pub digests: bool,
    #[clic(short = 'f', default)]
    pub filter: Vec<String>,
    pub format: Option<String>,
    #[clic(no_negate)]
    pub no_trunc: bool,
    #[clic(short = 'q')]
    pub quiet: bool,
    pub tree: bool,
    #[clic(positional)]
    pub repository: Option<String>,
}

/// Shared options for `docker history` and `docker image history`.
#[derive(Debug, PartialEq, Clic)]
pub struct HistoryOpts {
    pub format: Option<String>,
    #[clic(default = true)]
    pub human: bool,
    #[clic(no_negate)]
    pub no_trunc: bool,
    #[clic(short = 'q')]
    pub quiet: bool,
    #[clic(positional, non_empty)]
    pub image: String,
}

/// Shared options for `docker import` and `docker image import`.
#[derive(Debug, PartialEq, Clic)]
pub struct ImportOpts {
    #[clic(short = 'c', default)]
    pub change: Vec<String>,
    #[clic(short = 'm')]
    pub message: Option<String>,
    pub platform: Option<String>,
    #[clic(positional, non_empty)]
    pub source: String,
    #[clic(positional)]
    pub repository: Option<String>,
}

/// Shared options for `docker load` and `docker image load`.
#[derive(Debug, PartialEq, Clic)]
pub struct LoadOpts {
    #[clic(short = 'i', value_hint = "path")]
    pub input: Option<clic::Path>,
    #[clic(short = 'q')]
    pub quiet: bool,
}

/// Shared options for `docker pull` and `docker image pull`.
#[derive(Debug, PartialEq, Clic)]
pub struct PullOpts {
    #[clic(short = 'a')]
    pub all_tags: bool,
    #[clic(default = true)]
    pub disable_content_trust: bool,
    pub platform: Option<String>,
    #[clic(short = 'q')]
    pub quiet: bool,
    #[clic(positional, non_empty)]
    pub name: String,
}

/// Shared options for `docker push` and `docker image push`.
#[derive(Debug, PartialEq, Clic)]
pub struct PushOpts {
    #[clic(short = 'a')]
    pub all_tags: bool,
    #[clic(default = true)]
    pub disable_content_trust: bool,
    #[clic(short = 'q')]
    pub quiet: bool,
    #[clic(positional, non_empty)]
    pub name: String,
}

/// Shared options for `docker rmi` and `docker image rm`.
#[derive(Debug, PartialEq, Clic)]
pub struct ImageRmOpts {
    #[clic(short = 'f')]
    pub force: bool,
    #[clic(no_negate)]
    pub no_prune: bool,
    #[clic(positional, non_empty)]
    pub images: Vec<String>,
}

/// Shared options for `docker save` and `docker image save`.
#[derive(Debug, PartialEq, Clic)]
pub struct SaveOpts {
    #[clic(short = 'o', value_hint = "path")]
    pub output: Option<clic::Path>,
    #[clic(positional, non_empty)]
    pub images: Vec<String>,
}

/// Shared options for `docker tag` and `docker image tag`.
#[derive(Debug, PartialEq, Clic)]
pub struct TagOpts {
    #[clic(positional, non_empty)]
    pub source_image: String,
    #[clic(positional, non_empty)]
    pub target_image: String,
}

/// Shared options for `docker events` and `docker system events`.
#[derive(Debug, PartialEq, Clic)]
pub struct EventsOpts {
    #[clic(short = 'f', default)]
    pub filter: Vec<String>,
    pub format: Option<String>,
    pub since: Option<String>,
    pub until: Option<String>,
}

/// Shared options for `docker info` and `docker system info`.
#[derive(Debug, PartialEq, Clic)]
pub struct InfoOpts {
    #[clic(short = 'f')]
    pub format: Option<String>,
}

/// Shared prune options (`--filter`, `--force`).
#[derive(Debug, PartialEq, Clic)]
pub struct PruneOpts {
    #[clic(default)]
    pub filter: Vec<String>,
    #[clic(short = 'f')]
    pub force: bool,
}

/// Shared simple list options (`--filter`, `--format`, `--quiet`).
#[derive(Debug, PartialEq, Clic)]
pub struct FilterListOpts {
    #[clic(short = 'f', default)]
    pub filter: Vec<String>,
    pub format: Option<String>,
    #[clic(short = 'q')]
    pub quiet: bool,
}

/// `docker builder` subcommands.
#[derive(Debug, PartialEq, Clic)]
pub enum BuilderCmd {
    /// Build an image from a Dockerfile
    Build(Box<BuildOpts>),
    /// Remove build cache
    Prune {
        #[clic(short = 'a')]
        all: bool,
        #[clic(default)]
        filter: Vec<String>,
        #[clic(short = 'f')]
        force: bool,
        keep_storage: Option<String>,
    },
}

/// `docker checkpoint` subcommands.
#[derive(Debug, PartialEq, Clic)]
pub enum CheckpointCmd {
    /// Create a checkpoint from a running container
    Create {
        #[clic(value_hint = "dir")]
        checkpoint_dir: Option<clic::Path>,
        leave_running: bool,
        #[clic(positional, non_empty)]
        container: String,
        #[clic(positional, non_empty)]
        checkpoint: String,
    },
    /// List checkpoints for a container
    #[clic(alias = "list")]
    Ls {
        #[clic(value_hint = "dir")]
        checkpoint_dir: Option<clic::Path>,
        #[clic(positional, non_empty)]
        container: String,
    },
    /// Remove a checkpoint
    #[clic(alias = "remove")]
    Rm {
        #[clic(value_hint = "dir")]
        checkpoint_dir: Option<clic::Path>,
        #[clic(positional, non_empty)]
        container: String,
        #[clic(positional, non_empty)]
        checkpoint: String,
    },
}

/// `docker config` subcommands.
#[derive(Debug, PartialEq, Clic)]
pub enum ConfigCmd {
    /// Create a config from a file or STDIN
    Create {
        #[clic(short = 'l', default)]
        label: BTreeMap<String, String>,
        template_driver: Option<String>,
        #[clic(positional, non_empty)]
        config: String,
        #[clic(positional, value_hint = "path")]
        file: Option<clic::Path>,
    },
    /// Display detailed information on one or more configs
    Inspect {
        #[clic(short = 'f')]
        format: Option<String>,
        pretty: bool,
        #[clic(positional, non_empty)]
        configs: Vec<String>,
    },
    /// List configs
    #[clic(alias = "list")]
    Ls(Box<FilterListOpts>),
    /// Remove one or more configs
    #[clic(alias = "remove")]
    Rm {
        #[clic(positional, non_empty)]
        configs: Vec<String>,
    },
}

/// `docker container` subcommands.
#[derive(Debug, PartialEq, Clic)]
pub enum ContainerCmd {
    /// Attach local standard input, output, and error streams to a running container
    Attach(Box<AttachOpts>),
    /// Create a new image from a container's changes
    Commit(Box<CommitOpts>),
    /// Copy files/folders between a container and the local filesystem
    Cp(Box<CpOpts>),
    /// Create a new container
    Create(Box<RunOpts>),
    /// Inspect changes to files or directories on a container's filesystem
    Diff(Box<DiffOpts>),
    /// Execute a command in a running container
    Exec(Box<ExecOpts>),
    /// Export a container's filesystem as a tar archive
    Export(Box<ExportOpts>),
    /// Display detailed information on one or more containers
    Inspect(Box<InspectOpts>),
    /// Kill one or more running containers
    Kill(Box<KillOpts>),
    /// List containers
    #[clic(alias = "ls", alias = "ps")]
    List(Box<ContainerListOpts>),
    /// Fetch the logs of a container
    Logs(Box<LogsOpts>),
    /// Pause all processes within one or more containers
    Pause(Box<ContainersArg>),
    /// List port mappings or a specific mapping for the container
    Port(Box<PortOpts>),
    /// Remove all stopped containers
    Prune(Box<PruneOpts>),
    /// Rename a container
    Rename(Box<RenameOpts>),
    /// Restart one or more containers
    Restart(Box<StopOpts>),
    /// Remove one or more containers
    #[clic(alias = "remove")]
    Rm(Box<ContainerRmOpts>),
    /// Create and run a new container from an image
    Run(Box<RunOpts>),
    /// Start one or more stopped containers
    Start(Box<StartOpts>),
    /// Display a live stream of container(s) resource usage statistics
    Stats(Box<StatsOpts>),
    /// Stop one or more running containers
    Stop(Box<StopOpts>),
    /// Display the running processes of a container
    Top(Box<TopOpts>),
    /// Unpause all processes within one or more containers
    Unpause(Box<ContainersArg>),
    /// Update configuration of one or more containers
    Update(Box<UpdateOpts>),
    /// Block until one or more containers stop, then print their exit codes
    Wait(Box<ContainersArg>),
}

/// `docker context` subcommands.
#[derive(Debug, PartialEq, Clic)]
pub enum ContextCmd {
    /// Create a context
    Create {
        description: Option<String>,
        #[clic(default)]
        docker: BTreeMap<String, String>,
        from: Option<String>,
        #[clic(positional, non_empty)]
        context: String,
    },
    /// Export a context to a tar archive FILE or a tar stream on STDOUT
    Export {
        #[clic(positional, non_empty)]
        context: String,
        #[clic(positional, value_hint = "path")]
        file: Option<clic::Path>,
    },
    /// Import a context from a tar or zip file
    Import {
        #[clic(positional, non_empty)]
        context: String,
        #[clic(positional, value_hint = "path")]
        file: clic::Path,
    },
    /// Display detailed information on one or more contexts
    Inspect {
        #[clic(short = 'f')]
        format: Option<String>,
        #[clic(positional, default)]
        contexts: Vec<String>,
    },
    /// List contexts
    #[clic(alias = "list")]
    Ls {
        format: Option<String>,
        #[clic(short = 'q')]
        quiet: bool,
    },
    /// Remove one or more contexts
    #[clic(alias = "remove")]
    Rm {
        #[clic(short = 'f')]
        force: bool,
        #[clic(positional, non_empty)]
        contexts: Vec<String>,
    },
    /// Print the name of the current context
    Show,
    /// Update a context
    Update {
        description: Option<String>,
        #[clic(default)]
        docker: BTreeMap<String, String>,
        #[clic(positional, non_empty)]
        context: String,
    },
    /// Set the current docker context
    Use {
        #[clic(positional, non_empty)]
        context: String,
    },
}

/// `docker image` subcommands.
#[derive(Debug, PartialEq, Clic)]
pub enum ImageCmd {
    /// Build an image from a Dockerfile
    Build(Box<BuildOpts>),
    /// Show the history of an image
    History(Box<HistoryOpts>),
    /// Import the contents from a tarball to create a filesystem image
    Import(Box<ImportOpts>),
    /// Display detailed information on one or more images
    Inspect(Box<InspectOpts>),
    /// Load an image from a tar archive or STDIN
    Load(Box<LoadOpts>),
    /// List images
    #[clic(alias = "list", alias = "images")]
    Ls(Box<ImageListOpts>),
    /// Remove unused images
    Prune {
        #[clic(short = 'a')]
        all: bool,
        #[clic(default)]
        filter: Vec<String>,
        #[clic(short = 'f')]
        force: bool,
    },
    /// Download an image from a registry
    Pull(Box<PullOpts>),
    /// Upload an image to a registry
    Push(Box<PushOpts>),
    /// Remove one or more images
    #[clic(alias = "remove", alias = "rmi")]
    Rm(Box<ImageRmOpts>),
    /// Save one or more images to a tar archive
    Save(Box<SaveOpts>),
    /// Create a tag TARGET_IMAGE that refers to SOURCE_IMAGE
    Tag(Box<TagOpts>),
}

/// `docker manifest` subcommands.
#[derive(Debug, PartialEq, Clic)]
pub enum ManifestCmd {
    /// Add additional information to a local image manifest
    Annotate {
        arch: Option<String>,
        os: Option<String>,
        #[clic(default)]
        os_features: Vec<String>,
        os_version: Option<String>,
        variant: Option<String>,
        #[clic(positional, non_empty)]
        manifest_list: String,
        #[clic(positional, non_empty)]
        manifest: String,
    },
    /// Create a local manifest list for annotating and pushing to a registry
    Create {
        #[clic(short = 'a')]
        amend: bool,
        insecure: bool,
        #[clic(positional, non_empty)]
        manifest_list: String,
        #[clic(positional, non_empty)]
        manifests: Vec<String>,
    },
    /// Display an image manifest, or manifest list
    Inspect {
        insecure: bool,
        #[clic(short = 'v')]
        verbose: bool,
        #[clic(positional, non_empty)]
        manifest: String,
    },
    /// Push a manifest list to a repository
    Push {
        insecure: bool,
        #[clic(short = 'p')]
        purge: bool,
        #[clic(positional, non_empty)]
        manifest_list: String,
    },
    /// Delete one or more manifest lists from local storage
    Rm {
        #[clic(positional, non_empty)]
        manifest_lists: Vec<String>,
    },
}

/// Options for `docker network create`.
#[derive(Debug, PartialEq, Clic)]
pub struct NetworkCreateOpts {
    pub attachable: bool,
    #[clic(default)]
    pub aux_address: BTreeMap<String, String>,
    pub config_from: Option<String>,
    pub config_only: bool,
    #[clic(short = 'd', default = "bridge")]
    pub driver: String,
    #[clic(default)]
    pub gateway: Vec<String>,
    pub ingress: bool,
    pub internal: bool,
    #[clic(default)]
    pub ip_range: Vec<String>,
    pub ipam_driver: Option<String>,
    #[clic(default)]
    pub ipam_opt: BTreeMap<String, String>,
    pub ipv6: bool,
    #[clic(default)]
    pub label: BTreeMap<String, String>,
    #[clic(short = 'o', default)]
    pub opt: BTreeMap<String, String>,
    pub scope: Option<String>,
    #[clic(default)]
    pub subnet: Vec<String>,
    #[clic(positional, non_empty)]
    pub network: String,
}

/// `docker network` subcommands.
#[derive(Debug, PartialEq, Clic)]
pub enum NetworkCmd {
    /// Connect a container to a network
    Connect {
        #[clic(default)]
        alias: Vec<String>,
        #[clic(default)]
        driver_opt: Vec<String>,
        ip: Option<String>,
        ip6: Option<String>,
        #[clic(default)]
        link: Vec<String>,
        #[clic(default)]
        link_local_ip: Vec<String>,
        #[clic(positional, non_empty)]
        network: String,
        #[clic(positional, non_empty)]
        container: String,
    },
    /// Create a network
    Create(Box<NetworkCreateOpts>),
    /// Disconnect a container from a network
    Disconnect {
        #[clic(short = 'f')]
        force: bool,
        #[clic(positional, non_empty)]
        network: String,
        #[clic(positional, non_empty)]
        container: String,
    },
    /// Display detailed information on one or more networks
    Inspect {
        #[clic(short = 'f')]
        format: Option<String>,
        #[clic(short = 'v')]
        verbose: bool,
        #[clic(positional, non_empty)]
        networks: Vec<String>,
    },
    /// List networks
    #[clic(alias = "list")]
    Ls {
        #[clic(short = 'f', default)]
        filter: Vec<String>,
        format: Option<String>,
        #[clic(no_negate)]
        no_trunc: bool,
        #[clic(short = 'q')]
        quiet: bool,
    },
    /// Remove all unused networks
    Prune(Box<PruneOpts>),
    /// Remove one or more networks
    #[clic(alias = "remove")]
    Rm {
        #[clic(short = 'f')]
        force: bool,
        #[clic(positional, non_empty)]
        networks: Vec<String>,
    },
}

/// `docker plugin` subcommands.
#[derive(Debug, PartialEq, Clic)]
pub enum PluginCmd {
    /// Create a plugin from a rootfs and configuration
    Create {
        compress: bool,
        #[clic(positional, non_empty)]
        plugin: String,
        #[clic(positional, value_hint = "dir")]
        plugin_data_dir: clic::Path,
    },
    /// Disable a plugin
    Disable {
        #[clic(short = 'f')]
        force: bool,
        #[clic(positional, non_empty)]
        plugin: String,
    },
    /// Enable a plugin
    Enable {
        #[clic(default = 30)]
        timeout: u32,
        #[clic(positional, non_empty)]
        plugin: String,
    },
    /// Display detailed information on one or more plugins
    Inspect {
        #[clic(short = 'f')]
        format: Option<String>,
        #[clic(positional, non_empty)]
        plugins: Vec<String>,
    },
    /// Install a plugin
    Install {
        alias: Option<String>,
        disable: bool,
        #[clic(default = true)]
        disable_content_trust: bool,
        grant_all_permissions: bool,
        #[clic(positional, non_empty)]
        plugin: String,
        #[clic(positional, default)]
        settings: Vec<String>,
    },
    /// List plugins
    #[clic(alias = "list")]
    Ls {
        #[clic(short = 'f', default)]
        filter: Vec<String>,
        format: Option<String>,
        #[clic(no_negate)]
        no_trunc: bool,
        #[clic(short = 'q')]
        quiet: bool,
    },
    /// Push a plugin to a registry
    Push {
        #[clic(default = true)]
        disable_content_trust: bool,
        #[clic(positional, non_empty)]
        plugin: String,
    },
    /// Remove one or more plugins
    #[clic(alias = "remove")]
    Rm {
        #[clic(short = 'f')]
        force: bool,
        #[clic(positional, non_empty)]
        plugins: Vec<String>,
    },
    /// Change settings for a plugin
    Set {
        #[clic(positional, non_empty)]
        plugin: String,
        #[clic(positional, non_empty)]
        settings: Vec<String>,
    },
    /// Upgrade an existing plugin
    Upgrade {
        #[clic(default = true)]
        disable_content_trust: bool,
        grant_all_permissions: bool,
        skip_remote_check: bool,
        #[clic(positional, non_empty)]
        plugin: String,
        #[clic(positional)]
        remote: Option<String>,
    },
}

/// `docker secret` subcommands.
#[derive(Debug, PartialEq, Clic)]
pub enum SecretCmd {
    /// Create a secret from a file or STDIN as content
    Create {
        #[clic(short = 'd')]
        driver: Option<String>,
        #[clic(short = 'l', default)]
        label: BTreeMap<String, String>,
        template_driver: Option<String>,
        #[clic(positional, non_empty)]
        secret: String,
        #[clic(positional, value_hint = "path")]
        file: Option<clic::Path>,
    },
    /// Display detailed information on one or more secrets
    Inspect {
        #[clic(short = 'f')]
        format: Option<String>,
        pretty: bool,
        #[clic(positional, non_empty)]
        secrets: Vec<String>,
    },
    /// List secrets
    #[clic(alias = "list")]
    Ls(Box<FilterListOpts>),
    /// Remove one or more secrets
    #[clic(alias = "remove")]
    Rm {
        #[clic(positional, non_empty)]
        secrets: Vec<String>,
    },
}

/// Options for `docker swarm init`.
#[derive(Debug, PartialEq, Clic)]
pub struct SwarmInitOpts {
    pub advertise_addr: Option<String>,
    pub autolock: bool,
    pub availability: Option<String>,
    pub cert_expiry: Option<String>,
    pub data_path_addr: Option<String>,
    pub data_path_port: Option<u16>,
    #[clic(default)]
    pub default_addr_pool: Vec<String>,
    pub default_addr_pool_mask_length: Option<u8>,
    pub dispatcher_heartbeat: Option<String>,
    #[clic(default)]
    pub external_ca: Vec<String>,
    pub force_new_cluster: bool,
    pub listen_addr: Option<String>,
    pub max_snapshots: Option<u64>,
    pub snapshot_interval: Option<u64>,
    pub task_history_limit: Option<i64>,
}

/// `docker swarm` subcommands.
#[derive(Debug, PartialEq, Clic)]
pub enum SwarmCmd {
    /// Display and rotate the root CA
    Ca {
        #[clic(value_hint = "path")]
        ca_cert: Option<clic::Path>,
        #[clic(value_hint = "path")]
        ca_key: Option<clic::Path>,
        cert_expiry: Option<String>,
        #[clic(short = 'd')]
        detach: bool,
        #[clic(default)]
        external_ca: Vec<String>,
        #[clic(short = 'q')]
        quiet: bool,
        rotate: bool,
    },
    /// Initialize a swarm
    Init(Box<SwarmInitOpts>),
    /// Join a swarm as a node and/or manager
    Join {
        advertise_addr: Option<String>,
        availability: Option<String>,
        data_path_addr: Option<String>,
        listen_addr: Option<String>,
        token: Option<String>,
        #[clic(positional, non_empty)]
        host_port: String,
    },
    /// Manage join tokens
    JoinToken {
        #[clic(short = 'q')]
        quiet: bool,
        rotate: bool,
        #[clic(positional, non_empty)]
        role: String,
    },
    /// Leave the swarm
    Leave {
        #[clic(short = 'f')]
        force: bool,
    },
    /// Unlock swarm
    Unlock,
    /// Manage the unlock key
    UnlockKey {
        #[clic(short = 'q')]
        quiet: bool,
        rotate: bool,
    },
    /// Update the swarm
    Update {
        autolock: Option<bool>,
        cert_expiry: Option<String>,
        dispatcher_heartbeat: Option<String>,
        #[clic(default)]
        external_ca: Vec<String>,
        max_snapshots: Option<u64>,
        snapshot_interval: Option<u64>,
        task_history_limit: Option<i64>,
    },
}

/// `docker system` subcommands.
#[derive(Debug, PartialEq, Clic)]
pub enum SystemCmd {
    /// Show docker disk usage
    Df {
        format: Option<String>,
        #[clic(short = 'v')]
        verbose: bool,
    },
    /// Get real time events from the server
    Events(Box<EventsOpts>),
    /// Display system-wide information
    Info(Box<InfoOpts>),
    /// Remove unused data
    Prune {
        #[clic(short = 'a')]
        all: bool,
        #[clic(default)]
        filter: Vec<String>,
        #[clic(short = 'f')]
        force: bool,
        volumes: bool,
    },
}

/// `docker trust key` subcommands.
#[derive(Debug, PartialEq, Clic)]
pub enum TrustKeyCmd {
    /// Generate and load a signing key-pair
    Generate {
        #[clic(value_hint = "dir")]
        dir: Option<clic::Path>,
        #[clic(positional, non_empty)]
        name: String,
    },
    /// Load a private key file for signing
    Load {
        name: Option<String>,
        #[clic(positional, value_hint = "path")]
        keyfile: clic::Path,
    },
}

/// `docker trust signer` subcommands.
#[derive(Debug, PartialEq, Clic)]
pub enum TrustSignerCmd {
    /// Add a signer
    Add {
        #[clic(default, value_hint = "path")]
        key: Vec<clic::Path>,
        #[clic(positional, non_empty)]
        name: String,
        #[clic(positional, non_empty)]
        repositories: Vec<String>,
    },
    /// Remove a signer
    Remove {
        #[clic(short = 'f')]
        force: bool,
        #[clic(positional, non_empty)]
        name: String,
        #[clic(positional, non_empty)]
        repositories: Vec<String>,
    },
}

/// `docker trust` subcommands.
#[derive(Debug, PartialEq, Clic)]
pub enum TrustCmd {
    /// Return low-level information about keys and signatures
    Inspect {
        pretty: bool,
        #[clic(positional, non_empty)]
        images: Vec<String>,
    },
    /// Manage keys for signing Docker images
    Key {
        #[clic(subcommand)]
        action: TrustKeyCmd,
    },
    /// Remove trust for an image
    Revoke {
        #[clic(short = 'y')]
        yes: bool,
        #[clic(positional, non_empty)]
        image: String,
    },
    /// Sign an image
    Sign {
        local: bool,
        #[clic(positional, non_empty)]
        image: String,
    },
    /// Manage entities who can sign Docker images
    Signer {
        #[clic(subcommand)]
        action: TrustSignerCmd,
    },
}

/// `docker volume` subcommands.
#[derive(Debug, PartialEq, Clic)]
pub enum VolumeCmd {
    /// Create a volume
    Create {
        availability: Option<String>,
        #[clic(short = 'd')]
        driver: Option<String>,
        group: Option<String>,
        #[clic(default)]
        label: BTreeMap<String, String>,
        limit_bytes: Option<String>,
        #[clic(short = 'o', default)]
        opt: BTreeMap<String, String>,
        required_bytes: Option<String>,
        scope: Option<String>,
        #[clic(positional)]
        volume: Option<String>,
    },
    /// Display detailed information on one or more volumes
    Inspect {
        #[clic(short = 'f')]
        format: Option<String>,
        #[clic(positional, non_empty)]
        volumes: Vec<String>,
    },
    /// List volumes
    #[clic(alias = "list")]
    Ls {
        cluster: bool,
        #[clic(short = 'f', default)]
        filter: Vec<String>,
        format: Option<String>,
        #[clic(short = 'q')]
        quiet: bool,
    },
    /// Remove unused local volumes
    Prune {
        #[clic(short = 'a')]
        all: bool,
        #[clic(default)]
        filter: Vec<String>,
        #[clic(short = 'f')]
        force: bool,
    },
    /// Remove one or more volumes
    #[clic(alias = "remove")]
    Rm {
        #[clic(short = 'f')]
        force: bool,
        #[clic(positional, non_empty)]
        volumes: Vec<String>,
    },
    /// Update a volume (cluster volumes only)
    Update {
        availability: Option<String>,
        #[clic(positional, non_empty)]
        volume: String,
    },
}

/// Top-level `docker` management groups, common commands, and external CLI plugins.
#[derive(Debug, PartialEq, Clic)]
pub enum DockerCommand {
    /// Manage builds
    Builder {
        #[clic(subcommand)]
        action: BuilderCmd,
    },
    /// Manage checkpoints
    Checkpoint {
        #[clic(subcommand)]
        action: CheckpointCmd,
    },
    /// Manage Swarm configs
    Config {
        #[clic(subcommand)]
        action: ConfigCmd,
    },
    /// Manage containers
    Container {
        #[clic(subcommand)]
        action: ContainerCmd,
    },
    /// Manage contexts
    Context {
        #[clic(subcommand)]
        action: ContextCmd,
    },
    /// Manage images
    Image {
        #[clic(subcommand)]
        action: ImageCmd,
    },
    /// Manage Docker image manifests and manifest lists
    Manifest {
        #[clic(subcommand)]
        action: ManifestCmd,
    },
    /// Manage networks
    Network {
        #[clic(subcommand)]
        action: NetworkCmd,
    },
    /// Manage plugins
    Plugin {
        #[clic(subcommand)]
        action: PluginCmd,
    },
    /// Manage Swarm secrets
    Secret {
        #[clic(subcommand)]
        action: SecretCmd,
    },
    /// Manage Swarm
    Swarm {
        #[clic(subcommand)]
        action: SwarmCmd,
    },
    /// Manage Docker
    System {
        #[clic(subcommand)]
        action: SystemCmd,
    },
    /// Manage trust on Docker images
    Trust {
        #[clic(subcommand)]
        action: TrustCmd,
    },
    /// Manage volumes
    Volume {
        #[clic(subcommand)]
        action: VolumeCmd,
    },

    /// Attach local standard input, output, and error streams to a running container
    Attach(Box<AttachOpts>),
    /// Build an image from a Dockerfile
    Build(Box<BuildOpts>),
    /// Create a new image from a container's changes
    Commit(Box<CommitOpts>),
    /// Copy files/folders between a container and the local filesystem
    Cp(Box<CpOpts>),
    /// Create a new container
    Create(Box<RunOpts>),
    /// Inspect changes to files or directories on a container's filesystem
    Diff(Box<DiffOpts>),
    /// Get real time events from the server
    Events(Box<EventsOpts>),
    /// Execute a command in a running container
    Exec(Box<ExecOpts>),
    /// Export a container's filesystem as a tar archive
    Export(Box<ExportOpts>),
    /// Show the history of an image
    History(Box<HistoryOpts>),
    /// List images
    Images(Box<ImageListOpts>),
    /// Import the contents from a tarball to create a filesystem image
    Import(Box<ImportOpts>),
    /// Display system-wide information
    Info(Box<InfoOpts>),
    /// Return low-level information on Docker objects
    Inspect(Box<InspectOpts>),
    /// Kill one or more running containers
    Kill(Box<KillOpts>),
    /// Load an image from a tar archive or STDIN
    Load(Box<LoadOpts>),
    /// Log in to a registry
    Login {
        #[clic(short = 'p', allow_cli)]
        password: Option<clic::Secret<String>>,
        password_stdin: bool,
        #[clic(short = 'u')]
        username: Option<String>,
        #[clic(positional)]
        server: Option<String>,
    },
    /// Log out from a registry
    Logout {
        #[clic(positional)]
        server: Option<String>,
    },
    /// Fetch the logs of a container
    Logs(Box<LogsOpts>),
    /// Pause all processes within one or more containers
    Pause(Box<ContainersArg>),
    /// List port mappings or a specific mapping for the container
    Port(Box<PortOpts>),
    /// List containers (deprecated top-level alias)
    #[clic(deprecated = "use `docker container list`")]
    Ps(Box<ContainerListOpts>),
    /// Download an image from a registry
    Pull(Box<PullOpts>),
    /// Upload an image to a registry
    Push(Box<PushOpts>),
    /// Rename a container
    Rename(Box<RenameOpts>),
    /// Restart one or more containers
    Restart(Box<StopOpts>),
    /// Remove one or more containers
    Rm(Box<ContainerRmOpts>),
    /// Remove one or more images
    Rmi(Box<ImageRmOpts>),
    /// Create and run a new container from an image
    Run(Box<RunOpts>),
    /// Save one or more images to a tar archive
    Save(Box<SaveOpts>),
    /// Search Docker Hub for images
    Search {
        #[clic(short = 'f', default)]
        filter: Vec<String>,
        format: Option<String>,
        limit: Option<u16>,
        #[clic(no_negate)]
        no_trunc: bool,
        #[clic(positional, non_empty)]
        term: String,
    },
    /// Start one or more stopped containers
    Start(Box<StartOpts>),
    /// Display a live stream of container(s) resource usage statistics
    Stats(Box<StatsOpts>),
    /// Stop one or more running containers
    Stop(Box<StopOpts>),
    /// Create a tag TARGET_IMAGE that refers to SOURCE_IMAGE
    Tag(Box<TagOpts>),
    /// Display the running processes of a container
    Top(Box<TopOpts>),
    /// Unpause all processes within one or more containers
    Unpause(Box<ContainersArg>),
    /// Update configuration of one or more containers
    Update(Box<UpdateOpts>),
    /// Show the Docker version information
    Version {
        #[clic(short = 'f')]
        format: Option<String>,
    },
    /// Block until one or more containers stop, then print their exit codes
    Wait(Box<ContainersArg>),

    /// Forward unknown commands to Docker CLI plugins (such as `compose` or `buildx`)
    #[clic(external)]
    ExternalPlugin(Vec<OsString>),
}

/// Container runtime CLI modeled after `docker`.
#[derive(Debug, PartialEq, Clic)]
#[clic(
    name = "docker",
    version = "27.3.1",
    env_prefix = "DOCKER",
    meta(
        prefix = "clic",
        config = "clic-config",
        short_config = false,
        short_help = false,
        short_version = false
    )
)]
pub struct DockerCli {
    #[clic(long = "config", local, value_hint = "dir")]
    pub config_dir: Option<clic::Path>,
    #[clic(short = 'c', long = "context", local)]
    pub active_context: Option<String>,
    #[clic(short = 'D')]
    pub debug: bool,
    #[clic(short = 'H', env = "DOCKER_HOST")]
    pub host: Option<String>,
    #[clic(short = 'l', local, default = DockerLogLevel::Info)]
    pub log_level: DockerLogLevel,
    #[clic(long = "use-tls", alias = "tls-enable")]
    pub use_tls: bool,
    #[clic(value_hint = "path")]
    pub tlscacert: Option<clic::Path>,
    #[clic(value_hint = "path")]
    pub tlscert: Option<clic::Path>,
    #[clic(value_hint = "path")]
    pub tlskey: Option<clic::Path>,
    pub tlsverify: bool,
    pub tls: Option<DockerTls>,
    #[clic(subcommand)]
    pub cmd: DockerCommand,
}

#[cfg(test)]
mod tests {
    use super::*;
    use clic::{ErrorKind, Outcome, WarningKind};

    #[test]
    fn docker_nested_run_and_deprecations() {
        let Outcome::Run(parsed) = DockerCli::parse_from(
            [
                "container",
                "run",
                "-d",
                "-e",
                "APP_ENV=prod",
                "--link",
                "db:db",
                "alpine:3.20",
                "sh",
                "-c",
                "echo -d",
            ],
            [("DOCKER_HOST", "unix:///var/run/docker.sock")],
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(
            parsed.value.host.as_deref(),
            Some("unix:///var/run/docker.sock")
        );
        assert!(parsed.value.tls.is_none());
        assert_eq!(parsed.warnings.len(), 1);
        assert_eq!(parsed.warnings[0].kind(), WarningKind::Deprecated);
        let DockerCommand::Container {
            action: ContainerCmd::Run(opts),
        } = parsed.value.cmd
        else {
            panic!("expected Container::Run");
        };
        assert!(opts.detach);
        assert_eq!(opts.env["APP_ENV"], "prod");
        assert_eq!(opts.image, "alpine:3.20");
        assert_eq!(opts.args, ["sh", "-c", "echo -d"]);

        let Outcome::Run(ps) =
            DockerCli::parse_from(["ps", "-a", "-l"], Vec::<(&str, &str)>::new()).unwrap()
        else {
            panic!("expected Run");
        };
        assert_eq!(ps.warnings.len(), 1);
        assert_eq!(ps.warnings[0].kind(), WarningKind::Deprecated);
        let DockerCommand::Ps(ps_opts) = ps.value.cmd else {
            panic!("expected Ps");
        };
        assert!(ps_opts.all);
        assert!(ps_opts.latest);
    }

    #[test]
    fn docker_optional_tls_struct_requires_all_fields_when_present() {
        let partial = DockerCli::parse_from(
            ["--tls.ca", "ca.pem", "container", "ls"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap_err();
        assert_eq!(partial.kind(), ErrorKind::Deserialize);
        assert_eq!(partial.issues().len(), 2);

        let Outcome::Run(full) = DockerCli::parse_from(
            [
                "--tls.ca",
                "ca.pem",
                "--tls.cert",
                "cert.pem",
                "--tls.key",
                "key.pem",
                "image",
                "build",
                "-t",
                "app:1",
                "-t",
                "app:latest",
            ],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert!(full.value.tls.is_some());
        let DockerCommand::Image {
            action: ImageCmd::Build(opts),
        } = full.value.cmd
        else {
            panic!("expected Image::Build");
        };
        assert_eq!(opts.tag, ["app:1", "app:latest"]);
    }

    #[test]
    fn docker_local_root_flags_management_groups_and_cli_plugins() {
        let Outcome::Run(run) = DockerCli::parse_from(
            [
                "--config",
                "/etc/docker-cli",
                "-c",
                "prod-ctx",
                "-l",
                "debug",
                "--tls-enable",
                "run",
                "-c",
                "512",
                "-h",
                "web-01",
                "-it",
                "-l",
                "tier=edge",
                "--net",
                "app-net",
                "nginx:1.27",
                "nginx",
                "-g",
                "daemon off;",
            ],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(
            run.value.config_dir.as_ref().map(|p| p.0.as_path()),
            Some(std::path::Path::new("/etc/docker-cli"))
        );
        assert_eq!(run.value.active_context.as_deref(), Some("prod-ctx"));
        assert_eq!(run.value.log_level, DockerLogLevel::Debug);
        assert!(run.value.use_tls);
        let DockerCommand::Run(opts) = run.value.cmd else {
            panic!("expected Run");
        };
        assert_eq!(opts.cpu_shares, Some(512));
        assert_eq!(opts.hostname.as_deref(), Some("web-01"));
        assert!(opts.interactive && opts.tty);
        assert_eq!(opts.label["tier"], "edge");
        assert_eq!(opts.network.as_deref(), Some("app-net"));
        assert_eq!(opts.args, ["nginx", "-g", "daemon off;"]);

        let Outcome::Run(exec) = DockerCli::parse_from(
            ["-c", "staging", "exec", "-it", "-c", "sh", "web", "id"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(exec.value.active_context.as_deref(), Some("staging"));
        let DockerCommand::Exec(exec_opts) = exec.value.cmd else {
            panic!("expected Exec");
        };
        assert_eq!(exec_opts.command_shell.as_deref(), Some("sh"));
        assert_eq!(exec_opts.container, "web");
        assert_eq!(exec_opts.command, ["id"]);

        let local_after =
            DockerCli::parse_from(["version", "--context", "prod"], Vec::<(&str, &str)>::new())
                .unwrap_err();
        assert_eq!(local_after.kind(), ErrorKind::Usage);

        let Outcome::Run(net) = DockerCli::parse_from(
            [
                "network",
                "create",
                "-d",
                "overlay",
                "--attachable",
                "--subnet",
                "10.10.0.0/16",
                "mesh",
            ],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        let DockerCommand::Network {
            action: NetworkCmd::Create(net_opts),
        } = net.value.cmd
        else {
            panic!("expected Network::Create");
        };
        assert_eq!(net_opts.driver, "overlay");
        assert!(net_opts.attachable);
        assert_eq!(net_opts.subnet, ["10.10.0.0/16"]);
        assert_eq!(net_opts.network, "mesh");

        let Outcome::Run(vol) =
            DockerCli::parse_from(["volume", "prune", "-a", "-f"], Vec::<(&str, &str)>::new())
                .unwrap()
        else {
            panic!("expected Run");
        };
        assert_eq!(
            vol.value.cmd,
            DockerCommand::Volume {
                action: VolumeCmd::Prune {
                    all: true,
                    filter: Vec::new(),
                    force: true,
                }
            }
        );

        let Outcome::Run(compose) = DockerCli::parse_from(
            ["compose", "up", "-d", "--build"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(
            compose.value.cmd,
            DockerCommand::ExternalPlugin(vec![
                OsString::from("compose"),
                OsString::from("up"),
                OsString::from("-d"),
                OsString::from("--build"),
            ])
        );
    }
}
