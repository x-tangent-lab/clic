//! Famous CLI example 14: `nginx` (1.27.2).
//! Exercises config-first root `no_cli` with selective `#[clic(cli)]` opt-ins,
//! `meta(short_version = false)` (freeing `-V`), punctuation short flag `-?`,
//! integer (`u16`) and `IpAddr` `MapKey`s, config-relative `clic::Path`,
//! `clic::Written`, `--unset` removing inherited tables, and `clic::ordered`.

use std::collections::BTreeMap;
use std::net::IpAddr;

use clic::{Clic, Written};

#[derive(Debug, Clone, Copy, PartialEq, Clic)]
pub enum Signal {
    Stop,
    Quit,
    Reopen,
    Reload,
}

#[derive(Debug, PartialEq, Clic)]
pub struct Upstream {
    #[clic(non_empty)]
    pub backend: String,
    #[clic(default = 1, min = 1)]
    pub weight: u16,
}

/// Config-first HTTP server modeled after `nginx` 1.27.2.
#[derive(Debug, PartialEq, Clic)]
#[clic(
    name = "nginx",
    version = "1.27.2",
    discover(system, local),
    no_cli,
    meta(short_version = false)
)]
pub struct NginxCli {
    /// Test configuration and exit
    #[clic(cli, short = 't', cli_only)]
    pub test_config: bool,
    /// Test configuration, dump it and exit
    #[clic(cli, short = 'T', cli_only)]
    pub test_and_dump: bool,
    /// Suppress non-error messages during configuration testing
    #[clic(cli, short = 'q', cli_only)]
    pub quiet: bool,
    /// Send signal to a master process
    #[clic(cli, short = 's', cli_only)]
    pub signal: Option<Signal>,
    /// Set prefix path
    #[clic(cli, short = 'p', value_hint = "dir")]
    pub prefix: Option<clic::Path>,
    /// Set error log file
    #[clic(cli, short = 'e', value_hint = "path")]
    pub error_log: Option<String>,
    /// Set global directives out of configuration file
    #[clic(cli, short = 'g', cli_only, default)]
    pub global_directives: Vec<String>,
    /// Show version and exit
    #[clic(cli, short = 'v', cli_only)]
    pub show_version: bool,
    /// Show version and configure options then exit
    #[clic(cli, short = 'V', cli_only)]
    pub show_configure_args: bool,
    /// Show usage summary
    #[clic(cli, short = '?', long = "usage", cli_only)]
    pub usage: bool,

    #[clic(default = 4, min = 1, max = 512)]
    pub worker_processes: u16,
    #[clic(default = 1024, min = 1)]
    pub worker_connections: u32,
    #[clic(min = 1)]
    pub worker_rlimit_nofile: Option<u32>,
    pub pid: Option<clic::Path>,
    pub user: Option<String>,
    #[clic(default = "html")]
    pub root: clic::Path,
    pub access_log: Option<Written>,
    #[clic(default = 65)]
    pub keepalive_timeout: u32,
    #[clic(default = "1m")]
    pub client_max_body_size: String,
    pub gzip: bool,
    #[clic(default = true)]
    pub server_tokens: bool,
    #[clic(default)]
    pub listeners: BTreeMap<u16, Upstream>,
    #[clic(default)]
    pub rate_limits: BTreeMap<IpAddr, u32>,
    #[clic(default)]
    pub middleware: BTreeMap<String, String>,
    pub middleware_order: Option<Vec<String>>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::famous_clis::support::TempDir;
    use clic::{ErrorKind, Outcome, ParseOptions};

    #[test]
    fn nginx_config_first_typed_map_keys_relative_paths_and_unset() {
        let tmp = TempDir::new("nginx-cfg");
        let sys = tmp.path().join("etc");
        let work = tmp.path().join("work");
        std::fs::create_dir_all(&work).unwrap();
        tmp.write(
            "etc/nginx/config.toml",
            r#"
worker_processes = 8
worker_connections = 4096
worker_rlimit_nofile = 65535
pid = "run/nginx.pid"
user = "www-data"
root = "www"
access_log = "logs/access.log"
keepalive_timeout = 30
client_max_body_size = "16m"
gzip = true
server_tokens = false
middleware_order = ["auth", "gzip"]

[listeners.80]
backend = "127.0.0.1:8000"

[listeners.443]
backend = "127.0.0.1:8443"
weight = 4

[rate_limits]
"10.0.0.1" = 100

[middleware]
auth = "jwt"
gzip = "level6"
"#,
        );
        tmp.write(
            "work/nginx.toml",
            "middleware_order = [\"gzip\", \"auth\"]\n",
        );

        let Outcome::Run(parsed) = NginxCli::parse_with(
            ["-t", "-s", "reload", "--unset", "listeners.80"],
            Vec::<(&str, &str)>::new(),
            ParseOptions::new()
                .with_cwd(&work)
                .with_system_config_dir(&sys),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert!(parsed.value.test_config);
        assert_eq!(parsed.value.signal, Some(Signal::Reload));
        assert_eq!(parsed.value.worker_processes, 8);
        assert_eq!(parsed.value.worker_connections, 4096);
        assert_eq!(parsed.value.worker_rlimit_nofile, Some(65535));
        assert_eq!(
            parsed.value.pid.as_ref().unwrap().0,
            sys.join("nginx/run/nginx.pid")
        );
        assert_eq!(parsed.value.user.as_deref(), Some("www-data"));
        assert_eq!(parsed.value.root.0, sys.join("nginx/www"));
        assert_eq!(parsed.value.keepalive_timeout, 30);
        assert_eq!(parsed.value.client_max_body_size, "16m");
        assert!(parsed.value.gzip);
        assert!(!parsed.value.server_tokens);
        let log = parsed.value.access_log.as_ref().unwrap();
        assert_eq!(log.text, "logs/access.log");
        assert_eq!(log.resolve(), sys.join("nginx/logs/access.log"));
        assert!(!parsed.value.listeners.contains_key(&80));
        assert_eq!(parsed.value.listeners[&443].weight, 4);
        assert_eq!(parsed.value.rate_limits[&"10.0.0.1".parse().unwrap()], 100);
        let ordered =
            clic::ordered(parsed.value.middleware, parsed.value.middleware_order).unwrap();
        assert_eq!(ordered, ["level6", "jwt"]);
    }

    #[test]
    fn nginx_full_cli_flags_including_uppercase_v_and_question_mark() {
        let tmp = TempDir::new("nginx-flags");
        let cfg = tmp.write("custom.toml", "worker_processes = 2\n");

        let Outcome::Run(parsed) = NginxCli::parse_with(
            [
                "-c",
                cfg.to_str().unwrap(),
                "-T",
                "-q",
                "-p",
                "/srv/nginx",
                "-e",
                "stderr",
                "-g",
                "daemon off;",
                "-g",
                "master_process on;",
                "-v",
                "-V",
                "-?",
            ],
            Vec::<(&str, &str)>::new(),
            ParseOptions::new().with_cwd(tmp.path()),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(parsed.value.worker_processes, 2);
        assert!(parsed.value.test_and_dump);
        assert!(parsed.value.quiet);
        assert_eq!(
            parsed.value.prefix.as_ref().unwrap().0,
            std::path::PathBuf::from("/srv/nginx")
        );
        assert_eq!(parsed.value.error_log.as_deref(), Some("stderr"));
        assert_eq!(
            parsed.value.global_directives,
            ["daemon off;", "master_process on;"]
        );
        assert!(parsed.value.show_version);
        assert!(parsed.value.show_configure_args);
        assert!(parsed.value.usage);
    }

    #[test]
    fn nginx_root_no_cli_blocks_non_opted_fields() {
        for flag in [
            ["--worker-processes", "2"],
            ["--worker-connections", "2048"],
            ["--keepalive-timeout", "10"],
        ] {
            let err = NginxCli::parse_from(flag, Vec::<(&str, &str)>::new()).unwrap_err();
            assert_eq!(err.kind(), ErrorKind::Usage);
        }
        let err = NginxCli::parse_from(["--gzip"], Vec::<(&str, &str)>::new()).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Usage);
    }
}
