//! Famous CLI example 20: `prometheus` (3.0.0).
//! Exercises exact literal dotted long flags (`--web.listen-address`,
//! `--storage.tsdb.path`, etc.), `i128` / `u128` numeric bounds,
//! `NonZeroUsize`, dynamic `remap("jobs.{1}.interval" => "interval.{1}")`,
//! `help_heading`, `write_outcome_colored`, `--print-config=json` /
//! `--print-default-config` / `--print-schema` round-trips, and
//! `clic::Serde<T>` under the `serde` feature.

use std::collections::BTreeMap;
use std::num::NonZeroUsize;

use clic::Clic;

#[derive(Debug, Default, Clone, Copy, PartialEq, Clic)]
pub enum PromLogLevel {
    Debug,
    #[default]
    Info,
    Warn,
    Error,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Clic)]
pub enum PromLogFormat {
    #[default]
    Logfmt,
    Json,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Clic)]
pub enum WalCompressionType {
    #[default]
    Snappy,
    Zstd,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Clic)]
pub enum NameEscapingScheme {
    #[default]
    #[clic(name = "allow-utf-8")]
    AllowUtf8,
    Underscores,
    Dots,
    Values,
}

#[derive(Debug, PartialEq, Clic)]
pub struct ScrapeJob {
    #[clic(default = 15, min = 1, max = 3600)]
    pub interval: u32,
    #[clic(default)]
    pub targets: Vec<String>,
}

/// Time-series monitoring server modeled after `prometheus` 3.0.0.
#[derive(Debug, PartialEq, Clic)]
#[clic(
    name = "prometheus",
    version = "3.0.0",
    discover(system, user, local),
    remap("jobs.{1}.interval" => "interval.{1}"),
    before_help = "Metrics collection and alerting server.",
    after_help = "Storage retention is specified in nanoseconds."
)]
pub struct PrometheusCli {
    /// Prometheus configuration file path
    #[clic(
        long = "config.file",
        default = "prometheus.yml",
        value_hint = "path",
        help_heading = "Config"
    )]
    pub config_file: String,
    /// Enable automatic configuration reloading on file change
    #[clic(long = "config.auto-reload", help_heading = "Config")]
    pub config_auto_reload: bool,
    /// Interval for checking configuration file changes
    #[clic(
        long = "config.auto-reload-interval",
        default = "30s",
        help_heading = "Config"
    )]
    pub config_auto_reload_interval: String,

    /// Address to listen on for UI, API, and telemetry
    #[clic(
        long = "web.listen-address",
        alias = "listen-address",
        default = "0.0.0.0:9090",
        help_heading = "Web"
    )]
    pub listen_address: String,
    /// Path to configuration file that can enable TLS or authentication
    #[clic(long = "web.config.file", value_hint = "path", help_heading = "Web")]
    pub web_config_file: Option<String>,
    /// Maximum duration before timing out read of the request
    #[clic(long = "web.read-timeout", default = "5m", help_heading = "Web")]
    pub web_read_timeout: String,
    /// Maximum number of simultaneous connections
    #[clic(
        long = "web.max-connections",
        default = 512,
        min = 1,
        help_heading = "Web"
    )]
    pub web_max_connections: u32,
    /// URL under which Prometheus is externally reachable
    #[clic(long = "web.external-url", help_heading = "Web")]
    pub web_external_url: Option<String>,
    /// Prefix for the internal routes of web endpoints
    #[clic(long = "web.route-prefix", help_heading = "Web")]
    pub web_route_prefix: Option<String>,
    /// Path to static asset directory, available at /user
    #[clic(long = "web.user-assets", value_hint = "dir", help_heading = "Web")]
    pub web_user_assets: Option<String>,
    /// Enable shutdown and reload via HTTP request
    #[clic(long = "web.enable-lifecycle", help_heading = "Web")]
    pub web_enable_lifecycle: bool,
    /// Enable API endpoints for admin control actions
    #[clic(long = "web.enable-admin-api", help_heading = "Web")]
    pub web_enable_admin_api: bool,
    /// Enable API endpoint accepting remote write requests
    #[clic(long = "web.enable-remote-write-receiver", help_heading = "Web")]
    pub web_enable_remote_write_receiver: bool,
    /// List of accepted remote write protobuf message types
    #[clic(
        long = "web.remote-write-receiver.accepted-protobuf-messages",
        delimiter = ',',
        default,
        help_heading = "Web"
    )]
    pub web_remote_write_accepted_protobuf_messages: Vec<String>,
    /// Enable API endpoint accepting OTLP write requests
    #[clic(long = "web.enable-otlp-receiver", help_heading = "Web")]
    pub web_enable_otlp_receiver: bool,
    /// Path to the console template directory
    #[clic(
        long = "web.console.templates",
        default = "consoles",
        value_hint = "dir",
        help_heading = "Web"
    )]
    pub web_console_templates: String,
    /// Path to the console library directory
    #[clic(
        long = "web.console.libraries",
        default = "console_libraries",
        value_hint = "dir",
        help_heading = "Web"
    )]
    pub web_console_libraries: String,
    /// Regex for CORS origin
    #[clic(long = "web.cors.origin", default = ".*", help_heading = "Web")]
    pub web_cors_origin: String,
    /// Document title of Prometheus instance
    #[clic(
        long = "web.page-title",
        default = "Prometheus Time Series Collection and Processing Server",
        help_heading = "Web"
    )]
    pub web_page_title: String,

    /// Base path for metrics storage
    #[clic(
        long = "storage.tsdb.path",
        default = "data/",
        value_hint = "dir",
        help_heading = "Storage"
    )]
    pub storage_tsdb_path: String,
    /// How long to retain samples in storage
    #[clic(
        long = "storage.tsdb.retention.time",
        default = "15d",
        help_heading = "Storage"
    )]
    pub storage_tsdb_retention_time: String,
    /// Maximum number of bytes that can be stored for blocks
    #[clic(long = "storage.tsdb.retention.size", help_heading = "Storage")]
    pub storage_tsdb_retention_size: Option<String>,
    /// Do not create lockfile in data directory
    #[clic(long = "storage.tsdb.no-lockfile", no_negate, help_heading = "Storage")]
    pub storage_tsdb_no_lockfile: bool,
    /// Compress the tsdb WAL
    #[clic(
        long = "storage.tsdb.wal-compression",
        default = true,
        help_heading = "Storage"
    )]
    pub storage_tsdb_wal_compression: bool,
    /// Compression algorithm for the tsdb WAL
    #[clic(
        long = "storage.tsdb.wal-compression-type",
        default = WalCompressionType::Snappy,
        help_heading = "Storage"
    )]
    pub storage_tsdb_wal_compression_type: WalCompressionType,
    /// Size at which to split the tsdb WAL segment files
    #[clic(long = "storage.tsdb.wal-segment-size", help_heading = "Storage")]
    pub storage_tsdb_wal_segment_size: Option<String>,
    /// Minimum duration of a block before being persisted
    #[clic(
        long = "storage.tsdb.min-block-duration",
        default = "2h",
        help_heading = "Storage"
    )]
    pub storage_tsdb_min_block_duration: String,
    /// Maximum duration compacted blocks may span
    #[clic(long = "storage.tsdb.max-block-duration", help_heading = "Storage")]
    pub storage_tsdb_max_block_duration: Option<String>,
    /// How often TSDB should reload blocks from disk
    #[clic(
        long = "storage.tsdb.block-reload-interval",
        default = "1m",
        help_heading = "Storage"
    )]
    pub storage_tsdb_block_reload_interval: String,
    /// Size of the queue through which chunks are written to disk
    #[clic(
        long = "storage.tsdb.head-chunks-write-queue-size",
        default = 0_usize,
        help_heading = "Storage"
    )]
    pub storage_tsdb_head_chunks_write_queue_size: usize,
    /// Target number of samples per chunk
    #[clic(
        long = "storage.tsdb.samples-per-chunk",
        default = 120,
        min = 1,
        help_heading = "Storage"
    )]
    pub storage_tsdb_samples_per_chunk: u32,
    /// Time window for accepting out-of-order samples
    #[clic(
        long = "storage.tsdb.out-of-order-time-window",
        default = "0s",
        help_heading = "Storage"
    )]
    pub storage_tsdb_out_of_order_time_window: String,
    /// Allow overlapping blocks, which in turn enables vertical compaction
    #[clic(
        long = "storage.tsdb.allow-overlapping-blocks",
        help_heading = "Storage"
    )]
    pub storage_tsdb_allow_overlapping_blocks: bool,
    #[clic(
        default = 1_296_000_000_000_000_u128,
        min = 1_000_000_000_u128,
        max = 315_360_000_000_000_000_u128,
        help_heading = "Storage"
    )]
    pub retention_ns: u128,
    #[clic(
        default = 0_i128,
        min = -60_000_000_000_i128,
        max = 60_000_000_000_i128,
        help_heading = "Storage"
    )]
    pub clock_skew_ns: i128,
    #[clic(default = NonZeroUsize::new(4).unwrap(), help_heading = "Storage")]
    pub shards: NonZeroUsize,

    /// Base path for agent WAL storage
    #[clic(
        long = "storage.agent.path",
        default = "data-agent/",
        value_hint = "dir",
        help_heading = "Agent"
    )]
    pub storage_agent_path: String,
    /// Do not create lockfile in agent data directory
    #[clic(long = "storage.agent.no-lockfile", no_negate, help_heading = "Agent")]
    pub storage_agent_no_lockfile: bool,
    /// Compress the agent WAL
    #[clic(
        long = "storage.agent.wal-compression",
        default = true,
        help_heading = "Agent"
    )]
    pub storage_agent_wal_compression: bool,
    /// Minimum age samples may be before being considered for deletion in agent mode
    #[clic(long = "storage.agent.retention.min-time", help_heading = "Agent")]
    pub storage_agent_retention_min_time: Option<String>,
    /// Maximum age samples may be before being forcibly deleted in agent mode
    #[clic(long = "storage.agent.retention.max-time", help_heading = "Agent")]
    pub storage_agent_retention_max_time: Option<String>,
    /// Run Prometheus in agent mode
    #[clic(help_heading = "Agent")]
    pub agent: bool,

    /// How long to wait flushing sample on shutdown or config reload
    #[clic(
        long = "storage.remote.flush-deadline",
        default = "1m",
        help_heading = "Remote"
    )]
    pub storage_remote_flush_deadline: String,
    /// Maximum overall number of samples to return via the remote read interface
    #[clic(
        long = "storage.remote.read-sample-limit",
        default = 50_000_000_u64,
        help_heading = "Remote"
    )]
    pub storage_remote_read_sample_limit: u64,
    /// Maximum number of concurrent remote read calls
    #[clic(
        long = "storage.remote.read-concurrent-limit",
        default = 10,
        min = 1,
        help_heading = "Remote"
    )]
    pub storage_remote_read_concurrent_limit: u32,
    /// Maximum number of bytes in a single frame for streaming remote read responses
    #[clic(
        long = "storage.remote.read-max-bytes-in-frame",
        default = 1_048_576_u64,
        help_heading = "Remote"
    )]
    pub storage_remote_read_max_bytes_in_frame: u64,

    /// Max time to tolerate prometheus outage for restoring 'for' state of alert
    #[clic(
        long = "rules.alert.for-outage-tolerance",
        default = "1h",
        help_heading = "Rules"
    )]
    pub rules_alert_for_outage_tolerance: String,
    /// Minimum duration between alert and restored 'for' state
    #[clic(
        long = "rules.alert.for-grace-period",
        default = "10m",
        help_heading = "Rules"
    )]
    pub rules_alert_for_grace_period: String,
    /// Minimum amount of time to wait before resending an alert to Alertmanager
    #[clic(
        long = "rules.alert.resend-delay",
        default = "1m",
        help_heading = "Rules"
    )]
    pub rules_alert_resend_delay: String,
    /// Maximum number of rule groups evaluated concurrently
    #[clic(
        long = "rules.max-concurrent-evals",
        default = 4,
        min = 1,
        help_heading = "Rules"
    )]
    pub rules_max_concurrent_evals: u32,

    /// The capacity of the queue for pending Alertmanager notifications
    #[clic(
        long = "alertmanager.notification-queue-capacity",
        default = 10_000,
        min = 1,
        help_heading = "Alertmanager"
    )]
    pub alertmanager_notification_queue_capacity: u32,
    /// Timeout for sending alerts to Alertmanager
    #[clic(
        long = "alertmanager.timeout",
        default = "10s",
        help_heading = "Alertmanager"
    )]
    pub alertmanager_timeout: String,

    /// Maximum lookback duration for retrieving metrics during expression evaluations
    #[clic(long = "query.lookback-delta", default = "5m", help_heading = "Query")]
    pub query_lookback_delta: String,
    /// Maximum time a query may take before being aborted
    #[clic(long = "query.timeout", default = "2m", help_heading = "Query")]
    pub query_timeout: String,
    /// Maximum number of queries executed concurrently
    #[clic(
        long = "query.max-concurrency",
        default = 20,
        min = 1,
        help_heading = "Query"
    )]
    pub query_max_concurrency: u32,
    /// Maximum number of samples a single query can load into memory
    #[clic(
        long = "query.max-samples",
        default = 50_000_000_u64,
        min = 1,
        help_heading = "Query"
    )]
    pub query_max_samples: u64,

    /// Interval used by scrape manager to throttle target groups updates
    #[clic(
        long = "scrape.discovery-reload-interval",
        default = "5s",
        help_heading = "Scrape"
    )]
    pub scrape_discovery_reload_interval: String,
    /// Timestamp tolerance for aligning scrape timestamps
    #[clic(
        long = "scrape.timestamp-tolerance",
        default = "2ms",
        help_heading = "Scrape"
    )]
    pub scrape_timestamp_tolerance: String,
    /// Adjust scrape timestamps on minor clock drift
    #[clic(
        long = "scrape.adjust-timestamps",
        default = true,
        help_heading = "Scrape"
    )]
    pub scrape_adjust_timestamps: bool,
    /// Escaping scheme for metric and label names
    #[clic(
        long = "scrape.name-escaping-scheme",
        default = NameEscapingScheme::AllowUtf8,
        help_heading = "Scrape"
    )]
    pub scrape_name_escaping_scheme: NameEscapingScheme,
    #[clic(default, help_heading = "Scrape")]
    pub jobs: BTreeMap<String, ScrapeJob>,

    /// Only log messages with the given severity or above
    #[clic(
        long = "log.level",
        default = PromLogLevel::Info,
        help_heading = "Logging"
    )]
    pub log_level: PromLogLevel,
    /// Output format of log messages
    #[clic(
        long = "log.format",
        default = PromLogFormat::Logfmt,
        help_heading = "Logging"
    )]
    pub log_format: PromLogFormat,
    /// Comma separated feature names to enable
    #[clic(
        long = "enable-feature",
        delimiter = ',',
        default,
        help_heading = "Features"
    )]
    pub enable_feature: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use clic::{ErrorKind, Outcome, ParseOptions, write_outcome_colored};

    #[test]
    fn prometheus_128bit_bounds_remap_dotted_flags_and_introspection_outputs() {
        let Outcome::Run(parsed) = PrometheusCli::parse_from(
            [
                "--no-config",
                "--config.file",
                "/etc/prometheus/prometheus.yml",
                "--web.listen-address",
                "127.0.0.1:9091",
                "--web.enable-lifecycle",
                "--storage.tsdb.path",
                "/var/lib/prometheus",
                "--storage.tsdb.retention.time=30d",
                "--storage.tsdb.no-lockfile",
                "--no-storage.tsdb.wal-compression",
                "--storage.tsdb.wal-compression-type=zstd",
                "--query.max-concurrency",
                "64",
                "--log.level=debug",
                "--log.format=json",
                "--enable-feature=native-histograms,otlp-write-receiver",
                "--retention-ns",
                "86400000000000",
                "--clock-skew-ns",
                "-5000000000",
                "--shards",
                "8",
                "--interval.node",
                "30",
                "--jobs.node.targets=[\"127.0.0.1:9100\"]",
            ],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(parsed.value.config_file, "/etc/prometheus/prometheus.yml");
        assert_eq!(parsed.value.listen_address, "127.0.0.1:9091");
        assert!(parsed.value.web_enable_lifecycle);
        assert_eq!(parsed.value.storage_tsdb_path, "/var/lib/prometheus");
        assert_eq!(parsed.value.storage_tsdb_retention_time, "30d");
        assert!(parsed.value.storage_tsdb_no_lockfile);
        assert!(!parsed.value.storage_tsdb_wal_compression);
        assert_eq!(
            parsed.value.storage_tsdb_wal_compression_type,
            WalCompressionType::Zstd
        );
        assert_eq!(parsed.value.query_max_concurrency, 64);
        assert_eq!(parsed.value.log_level, PromLogLevel::Debug);
        assert_eq!(parsed.value.log_format, PromLogFormat::Json);
        assert_eq!(
            parsed.value.enable_feature,
            ["native-histograms", "otlp-write-receiver"]
        );
        assert_eq!(parsed.value.retention_ns, 86_400_000_000_000);
        assert_eq!(parsed.value.clock_skew_ns, -5_000_000_000);
        assert_eq!(parsed.value.shards.get(), 8);
        assert_eq!(parsed.value.jobs["node"].interval, 30);
        assert_eq!(parsed.value.jobs["node"].targets, ["127.0.0.1:9100"]);

        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let json_res = PrometheusCli::parse_from(
            ["--no-config", "--print-config=json", "--shards", "12"],
            Vec::<(&str, &str)>::new(),
        );
        let exit_code =
            write_outcome_colored(json_res, &mut stdout, &mut stderr, true, true).unwrap_err();
        assert_eq!(exit_code, 0);
        let json_text = String::from_utf8(stdout).unwrap();
        assert!(
            !json_text.contains("\x1b["),
            "JSON must stay uncolored: {json_text}"
        );
        assert!(json_text.contains("\"shards\": 12"), "{json_text}");

        let default_toml = clic::render_default_config::<PrometheusCli>(Some("toml")).unwrap();
        assert!(
            default_toml.contains("listen_address = \"0.0.0.0:9090\""),
            "{default_toml}"
        );
        let Outcome::Run(from_default) = PrometheusCli::parse_with(
            ["--no-config"],
            Vec::<(&str, &str)>::new(),
            ParseOptions::new().with_config_str("toml", &default_toml),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(from_default.value.listen_address, "0.0.0.0:9090");
        assert_eq!(from_default.value.shards.get(), 4);

        let schema = clic::render_schema::<PrometheusCli>();
        assert!(schema.contains("2020-12/schema"), "{schema}");
        assert!(schema.contains("\"retention_ns\""), "{schema}");

        let skew_err = PrometheusCli::parse_from(
            ["--no-config", "--clock-skew-ns", "-999999999999"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap_err();
        assert_eq!(skew_err.kind(), ErrorKind::Validation);

        let Outcome::Exit {
            stdout: printed_toml,
            code,
            ..
        } = PrometheusCli::parse_from(
            [
                "--no-config",
                "--print-config=toml",
                "--config.file",
                "/etc/prometheus/prometheus.yml",
                "--web.listen-address",
                "127.0.0.1:9091",
                "--web.enable-lifecycle",
                "--storage.tsdb.path",
                "/var/lib/prometheus",
                "--storage.tsdb.retention.time=30d",
                "--storage.tsdb.no-lockfile",
                "--no-storage.tsdb.wal-compression",
                "--storage.tsdb.wal-compression-type=zstd",
                "--query.max-concurrency",
                "64",
                "--log.level=debug",
                "--log.format=json",
                "--enable-feature=native-histograms,otlp-write-receiver",
                "--retention-ns",
                "86400000000000",
                "--clock-skew-ns",
                "-5000000000",
                "--shards",
                "8",
                "--interval.node",
                "30",
                "--jobs.node.targets=[\"127.0.0.1:9100\"]",
            ],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap()
        else {
            panic!("expected Exit");
        };
        assert_eq!(code, 0);
        let Outcome::Run(round_trip) = PrometheusCli::parse_with(
            ["--no-config"],
            Vec::<(&str, &str)>::new(),
            ParseOptions::new().with_config_str("toml", printed_toml),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(round_trip.value, parsed.value);
    }

    #[cfg(feature = "serde")]
    #[test]
    fn prometheus_serde_adapter_deserializes_external_metadata() {
        #[derive(Debug, PartialEq, Clic)]
        #[clic(name = "prom-relabel")]
        struct PromRelabel {
            labels: clic::Serde<BTreeMap<String, Vec<String>>>,
        }

        let Outcome::Run(parsed) = PromRelabel::parse_with(
            Vec::<&str>::new(),
            Vec::<(&str, &str)>::new(),
            ParseOptions::new()
                .with_config_str("toml", "[labels]\nsource = [\"__name__\", \"job\"]\n"),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(
            parsed.value.labels.into_inner()["source"],
            vec!["__name__".to_owned(), "job".to_owned()]
        );
    }
}
