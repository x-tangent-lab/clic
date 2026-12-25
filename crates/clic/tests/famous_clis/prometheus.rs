//! Famous CLI example 20: `prometheus`.
//! Exercises `i128` / `u128` numeric bounds, `NonZeroUsize`, dynamic
//! `remap("jobs.{1}.interval" => "interval.{1}")`, `help_heading`,
//! `write_outcome_colored`, `--print-config=json` / `--print-default-config` /
//! `--print-schema` round-trips, and `clic::Serde<T>` under the `serde` feature.

use std::collections::BTreeMap;
use std::num::NonZeroUsize;

use clic::Clic;

#[derive(Debug, PartialEq, Clic)]
pub struct ScrapeJob {
    #[clic(default = 15, min = 1, max = 3600)]
    pub interval: u32,
    #[clic(default)]
    pub targets: Vec<String>,
}

/// Time-series monitoring server modeled after `prometheus`.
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
    #[clic(default = "0.0.0.0:9090", help_heading = "Web")]
    pub listen_address: String,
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
    #[clic(default, help_heading = "Scrape")]
    pub jobs: BTreeMap<String, ScrapeJob>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use clic::{ErrorKind, Outcome, ParseOptions, write_outcome_colored};

    #[test]
    fn prometheus_128bit_bounds_remap_and_introspection_outputs() {
        let Outcome::Run(parsed) = PrometheusCli::parse_from(
            [
                "--no-config",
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
