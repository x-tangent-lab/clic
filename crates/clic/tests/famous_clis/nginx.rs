//! Famous CLI example 14: `nginx`.
//! Exercises config-first root `no_cli` with selective `#[clic(cli)]` opt-ins,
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

/// Config-first HTTP server modeled after `nginx`.
#[derive(Debug, PartialEq, Clic)]
#[clic(name = "nginx", version = "1.27.2", discover(system, local), no_cli)]
pub struct NginxCli {
    #[clic(cli, short = 't', cli_only)]
    pub test_config: bool,
    #[clic(cli, short = 's', cli_only)]
    pub signal: Option<Signal>,
    #[clic(cli, short = 'p', value_hint = "dir")]
    pub prefix: Option<clic::Path>,
    #[clic(default = 4, min = 1, max = 512)]
    pub worker_processes: u16,
    #[clic(default = "html")]
    pub root: clic::Path,
    pub access_log: Option<Written>,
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
root = "www"
access_log = "logs/access.log"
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
        assert_eq!(parsed.value.root.0, sys.join("nginx/www"));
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
    fn nginx_root_no_cli_blocks_non_opted_fields() {
        let err = NginxCli::parse_from(["--worker-processes", "2"], Vec::<(&str, &str)>::new())
            .unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Usage);
    }
}
