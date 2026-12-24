//! Famous CLI example 12: `aws`.
//! Exercises multi-level service subcommands, derived pure unit enum as
//! `MapKey` (`BTreeMap<Region, Endpoint>`), custom `redacted`, programmatic
//! `ConfigLayer::before_discovered` and `optional_file`, and secret-line
//! snippet suppression in diagnostics.

use std::collections::BTreeMap;

use clic::{Clic, Secret};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Clic)]
pub enum Region {
    #[clic(name = "us-east-1")]
    UsEast1,
    #[clic(name = "us-west-2")]
    UsWest2,
    #[clic(name = "eu-west-1")]
    EuWest1,
    #[clic(name = "ap-northeast-1")]
    ApNortheast1,
}

#[derive(Debug, PartialEq, Clic)]
pub struct Endpoint {
    #[clic(non_empty)]
    pub url: String,
    #[clic(default = 3, min = 1, max = 10)]
    pub max_retries: u8,
}

#[derive(Debug, PartialEq, Clic)]
pub enum S3Cmd {
    /// Copy files to or from S3
    Cp {
        #[clic(positional, non_empty)]
        src: String,
        #[clic(positional, non_empty)]
        dst: String,
        recursive: bool,
    },
    /// List S3 objects
    Ls {
        #[clic(positional)]
        uri: Option<String>,
    },
}

#[derive(Debug, PartialEq, Clic)]
pub enum Ec2Cmd {
    /// Launch EC2 instances
    RunInstances {
        #[clic(non_empty)]
        image_id: String,
        #[clic(default = 1, min = 1, max = 100)]
        count: u16,
    },
}

#[derive(Debug, PartialEq, Clic)]
pub enum AwsService {
    /// Simple Storage Service
    S3 {
        #[clic(subcommand)]
        action: S3Cmd,
    },
    /// Elastic Compute Cloud
    Ec2 {
        #[clic(subcommand)]
        action: Ec2Cmd,
    },
}

/// Cloud provider CLI modeled after `aws`.
#[derive(Debug, PartialEq, Clic)]
#[clic(
    name = "aws",
    version = "2.22.0",
    discover(user),
    redacted = "REDACTED"
)]
pub struct AwsCli {
    #[clic(env = ["AWS_PROFILE", "AWS_DEFAULT_PROFILE"], default = "default")]
    pub profile: String,
    #[clic(default = Region::UsEast1)]
    pub region: Region,
    #[clic(env = "AWS_ACCESS_KEY_ID")]
    pub access_key: Option<Secret<String>>,
    #[clic(env = "AWS_SECRET_ACCESS_KEY")]
    pub secret_key: Option<Secret<String>>,
    #[clic(default)]
    pub endpoints: BTreeMap<Region, Endpoint>,
    #[clic(subcommand)]
    pub service: AwsService,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::famous_clis::support::TempDir;
    use clic::{ConfigLayer, ErrorKind, Outcome, ParseOptions};

    #[test]
    fn aws_enum_map_keys_and_programmatic_config_layers() {
        let tmp = TempDir::new("aws-layers");
        let xdg = tmp.path().join("xdg");
        tmp.write(
            "xdg/aws/config.toml",
            "region = \"eu-west-1\"\n[endpoints.eu-west-1]\nurl = \"https://s3.eu.internal\"\nmax_retries = 5\n",
        );

        let opts = ParseOptions::new()
            .with_cwd(tmp.path())
            .with_config_layer(
                ConfigLayer::str(
                    "toml",
                    "region = \"us-west-2\"\n[endpoints.us-east-1]\nurl = \"https://s3.us.internal\"\n",
                )
                .with_name("builtin-defaults")
                .before_discovered(),
            )
            .with_config_layer(ConfigLayer::optional_file(tmp.path().join("nonexistent.toml")));

        let Outcome::Run(parsed) = AwsCli::parse_with(
            ["s3", "cp", "local.bin", "s3://bucket/key", "--recursive"],
            [
                ("XDG_CONFIG_HOME", xdg.to_str().unwrap()),
                ("AWS_DEFAULT_PROFILE", "staging"),
                ("AWS_ACCESS_KEY_ID", "AKIAEXAMPLE"),
                ("AWS_SECRET_ACCESS_KEY", "super-secret-value"),
            ],
            opts,
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(parsed.value.profile, "staging");
        assert_eq!(parsed.value.region, Region::EuWest1);
        assert_eq!(
            parsed.value.endpoints[&Region::UsEast1].url,
            "https://s3.us.internal"
        );
        assert_eq!(parsed.value.endpoints[&Region::EuWest1].max_retries, 5);
        assert_eq!(
            parsed
                .value
                .secret_key
                .as_ref()
                .map(Secret::expose)
                .map(String::as_str),
            Some("super-secret-value")
        );

        let Outcome::Exit { stdout, code, .. } = AwsCli::parse_with(
            ["--print-config", "s3", "ls"],
            [("AWS_SECRET_ACCESS_KEY", "super-secret-value")],
            ParseOptions::new().with_cwd(tmp.path()),
        )
        .unwrap() else {
            panic!("expected Exit");
        };
        assert_eq!(code, 0);
        assert!(stdout.contains("secret_key = \"REDACTED\""), "{stdout}");
        assert!(!stdout.contains("super-secret-value"), "{stdout}");
    }

    #[test]
    fn aws_suppresses_secret_line_snippets_on_sibling_json_errors() {
        let tmp = TempDir::new("aws-secret-line");
        let cfg = tmp.write(
            "bad.json",
            r#"{"secret_key": "DO_NOT_LEAK_ME", "region": "mars-1"}"#,
        );

        let err = AwsCli::parse_with(
            [
                "-c",
                cfg.to_str().unwrap(),
                "ec2",
                "run-instances",
                "--image-id",
                "ami-1",
            ],
            Vec::<(&str, &str)>::new(),
            ParseOptions::new().with_cwd(tmp.path()),
        )
        .unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Deserialize);
        assert!(!err.to_string().contains("DO_NOT_LEAK_ME"), "{err}");
    }
}
