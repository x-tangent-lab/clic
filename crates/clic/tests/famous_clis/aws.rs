//! Famous CLI example 12: `aws` (AWS CLI v2 static surface + external dynamic services).
//! Exercises multi-level service subcommands, `external` dynamic botocore
//! service dispatch, custom `negate_long` boolean flags, derived pure unit
//! enum as `MapKey` (`BTreeMap<Region, Endpoint>`), custom `redacted`,
//! programmatic `ConfigLayer::before_discovered` and `optional_file`, and
//! secret-line snippet suppression in diagnostics.

use std::collections::BTreeMap;
use std::ffi::OsString;

use clic::{Clic, Secret};

/// AWS region identifier usable as a typed map key.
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

/// Output formatting modes supported by AWS CLI v2.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Clic)]
pub enum AwsOutput {
    Json,
    Text,
    Table,
    Yaml,
    #[clic(name = "yaml-stream")]
    YamlStream,
}

/// Terminal color preference for AWS CLI v2.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Clic)]
pub enum AwsColor {
    On,
    Off,
    Auto,
}

/// Binary blob input encoding for AWS CLI v2.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Clic)]
pub enum CliBinaryFormat {
    Base64,
    #[clic(name = "raw-in-base64-out")]
    RawInBase64Out,
}

/// Custom per-region service endpoint override.
#[derive(Debug, PartialEq, Clic)]
pub struct Endpoint {
    #[clic(non_empty)]
    pub url: String,
    #[clic(default = 3, min = 1, max = 10)]
    pub max_retries: u8,
}

/// Shared options for `aws s3 cp`, `mv`, and `sync`.
#[derive(Debug, PartialEq, Clic)]
pub struct S3TransferOpts {
    pub dryrun: bool,
    pub quiet: bool,
    #[clic(default)]
    pub include: Vec<String>,
    #[clic(default)]
    pub exclude: Vec<String>,
    pub acl: Option<String>,
    #[clic(default = true)]
    pub follow_symlinks: bool,
    #[clic(no_negate)]
    pub no_guess_mime_type: bool,
    pub sse: Option<String>,
    pub sse_c: Option<String>,
    pub sse_c_key: Option<Secret<String>>,
    pub sse_kms_key_id: Option<String>,
    pub storage_class: Option<String>,
    #[clic(default)]
    pub grants: Vec<String>,
    pub website_redirect: Option<String>,
    pub content_type: Option<String>,
    pub cache_control: Option<String>,
    pub content_disposition: Option<String>,
    pub content_encoding: Option<String>,
    pub content_language: Option<String>,
    pub expires: Option<String>,
    pub source_region: Option<Region>,
    pub only_show_errors: bool,
    #[clic(no_negate)]
    pub no_progress: bool,
    pub page_size: Option<u32>,
    pub ignore_glacier_warnings: bool,
    pub force_glacier_transfer: bool,
    pub request_payer: Option<String>,
    #[clic(default)]
    pub metadata: BTreeMap<String, String>,
    pub metadata_directive: Option<String>,
    pub expected_size: Option<u64>,
}

/// Options for `aws s3 cp` and `aws s3 mv`.
#[derive(Debug, PartialEq, Clic)]
pub struct S3CopyArgs {
    #[clic(flatten)]
    pub transfer: S3TransferOpts,
    pub recursive: bool,
    #[clic(positional, non_empty)]
    pub src: String,
    #[clic(positional, non_empty)]
    pub dst: String,
}

/// Options for `aws s3 sync`.
#[derive(Debug, PartialEq, Clic)]
pub struct S3SyncArgs {
    #[clic(flatten)]
    pub transfer: S3TransferOpts,
    pub delete: bool,
    pub exact_timestamps: bool,
    pub size_only: bool,
    #[clic(positional, non_empty)]
    pub src: String,
    #[clic(positional, non_empty)]
    pub dst: String,
}

/// High-level `aws s3` subcommands.
#[derive(Debug, PartialEq, Clic)]
pub enum S3Cmd {
    /// Copies a local file or S3 object to another location locally or in S3
    Cp(Box<S3CopyArgs>),
    /// List S3 objects and common prefixes under a prefix or all S3 buckets
    Ls {
        recursive: bool,
        page_size: Option<u32>,
        human_readable: bool,
        summarize: bool,
        request_payer: Option<String>,
        #[clic(positional)]
        uri: Option<String>,
    },
    /// Creates an S3 bucket
    Mb {
        #[clic(positional, non_empty)]
        s3_uri: String,
    },
    /// Moves a local file or S3 object to another location locally or in S3
    Mv(Box<S3CopyArgs>),
    /// Generate a pre-signed URL for an Amazon S3 object
    Presign {
        #[clic(default = 3600)]
        expires_in: u32,
        #[clic(positional, non_empty)]
        s3_uri: String,
    },
    /// Deletes an empty S3 bucket
    Rb {
        force: bool,
        #[clic(positional, non_empty)]
        s3_uri: String,
    },
    /// Deletes an S3 object
    Rm {
        dryrun: bool,
        quiet: bool,
        recursive: bool,
        #[clic(default)]
        include: Vec<String>,
        #[clic(default)]
        exclude: Vec<String>,
        only_show_errors: bool,
        page_size: Option<u32>,
        request_payer: Option<String>,
        #[clic(positional, non_empty)]
        s3_uri: String,
    },
    /// Syncs directories and S3 prefixes
    Sync(Box<S3SyncArgs>),
    /// Set the website configuration for a bucket
    Website {
        index_document: Option<String>,
        error_document: Option<String>,
        #[clic(positional, non_empty)]
        s3_uri: String,
    },
}

/// `aws configure` subcommands.
#[derive(Debug, PartialEq, Clic)]
pub enum ConfigureCmd {
    /// Get a configuration value from the config file
    Get {
        #[clic(positional, non_empty)]
        varname: String,
    },
    /// Set a configuration value from the config file
    Set {
        #[clic(positional, non_empty)]
        varname: String,
        #[clic(positional, non_empty)]
        value: String,
    },
    /// List the AWS CLI configuration data
    List,
    /// List the profiles available to the AWS CLI
    ListProfiles,
    /// Configure AWS IAM Identity Center (SSO)
    Sso { use_device_code: bool },
    /// Import CSV credentials generated from the AWS web console
    Import {
        #[clic(value_hint = "path")]
        csv: clic::Path,
    },
}

/// Options for `aws ec2 run-instances`.
#[derive(Debug, PartialEq, Clic)]
pub struct RunInstancesArgs {
    #[clic(non_empty)]
    pub image_id: String,
    pub instance_type: Option<String>,
    #[clic(default = 1, min = 1, max = 100)]
    pub count: u16,
    pub key_name: Option<String>,
    #[clic(default)]
    pub security_group_ids: Vec<String>,
    pub subnet_id: Option<String>,
    pub user_data: Option<String>,
    pub iam_instance_profile: Option<String>,
    #[clic(default)]
    pub tag_specifications: Vec<String>,
    pub dry_run: bool,
}

/// `aws ec2` subcommands.
#[derive(Debug, PartialEq, Clic)]
pub enum Ec2Cmd {
    /// Launch EC2 instances
    RunInstances(Box<RunInstancesArgs>),
    /// Describe the specified instances or all instances
    DescribeInstances {
        #[clic(default)]
        instance_ids: Vec<String>,
        #[clic(default)]
        filters: Vec<String>,
        max_items: Option<u32>,
        starting_token: Option<String>,
        dry_run: bool,
    },
    /// Start stopped Amazon EBS-backed instances
    StartInstances {
        #[clic(default)]
        instance_ids: Vec<String>,
        additional_info: Option<String>,
        dry_run: bool,
    },
    /// Stop running Amazon EBS-backed instances
    StopInstances {
        #[clic(default)]
        instance_ids: Vec<String>,
        hibernate: bool,
        force: bool,
        dry_run: bool,
    },
    /// Shut down the specified instances
    TerminateInstances {
        #[clic(default)]
        instance_ids: Vec<String>,
        dry_run: bool,
    },
    /// Describe the Regions that are enabled for your account
    DescribeRegions {
        #[clic(default)]
        region_names: Vec<String>,
        #[clic(default)]
        filters: Vec<String>,
        all_regions: bool,
        dry_run: bool,
    },
}

/// Static AWS CLI v2 services plus dynamic botocore service catch-all.
#[derive(Debug, PartialEq, Clic)]
pub enum AwsService {
    /// Simple Storage Service
    S3 {
        #[clic(subcommand)]
        action: S3Cmd,
    },
    /// Configure AWS CLI options
    Configure {
        #[clic(subcommand)]
        action: ConfigureCmd,
    },
    /// Elastic Compute Cloud
    Ec2 {
        #[clic(subcommand)]
        action: Ec2Cmd,
    },
    /// Forward dynamically generated botocore services (such as `dynamodb`, `iam`, `lambda`, `sts`)
    #[clic(external)]
    Service(Vec<OsString>),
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
    pub debug: bool,
    pub endpoint_url: Option<String>,
    #[clic(no_negate)]
    pub no_verify_ssl: bool,
    #[clic(no_negate)]
    pub no_paginate: bool,
    #[clic(default = AwsOutput::Json)]
    pub output: AwsOutput,
    pub query: Option<String>,
    #[clic(env = ["AWS_PROFILE", "AWS_DEFAULT_PROFILE"], default = "default")]
    pub profile: String,
    #[clic(env = ["AWS_REGION", "AWS_DEFAULT_REGION"], default = Region::UsEast1)]
    pub region: Region,
    #[clic(default = AwsColor::Auto)]
    pub color: AwsColor,
    #[clic(no_negate)]
    pub no_sign_request: bool,
    #[clic(value_hint = "path")]
    pub ca_bundle: Option<clic::Path>,
    pub cli_read_timeout: Option<u32>,
    pub cli_connect_timeout: Option<u32>,
    pub cli_binary_format: Option<CliBinaryFormat>,
    #[clic(negate_long = "no-cli-pager", default = true)]
    pub cli_pager: bool,
    #[clic(negate_long = "no-cli-auto-prompt")]
    pub cli_auto_prompt: bool,
    pub cli_error_format: Option<String>,
    pub cli_input_json: Option<String>,
    pub cli_input_yaml: Option<String>,
    #[clic(default_missing_value = "input")]
    pub generate_cli_skeleton: Option<String>,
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
    fn aws_global_options_static_services_and_external_botocore_dispatch() {
        let Outcome::Run(sync) = AwsCli::parse_from(
            [
                "--no-cli-pager",
                "--cli-auto-prompt",
                "--output",
                "yaml-stream",
                "--color",
                "off",
                "--cli-binary-format",
                "raw-in-base64-out",
                "--no-verify-ssl",
                "s3",
                "sync",
                "--delete",
                "--exclude",
                "*.tmp",
                "./dist",
                "s3://assets/dist",
            ],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert!(!sync.value.cli_pager);
        assert!(sync.value.cli_auto_prompt);
        assert_eq!(sync.value.output, AwsOutput::YamlStream);
        assert_eq!(sync.value.color, AwsColor::Off);
        assert_eq!(
            sync.value.cli_binary_format,
            Some(CliBinaryFormat::RawInBase64Out)
        );
        assert!(sync.value.no_verify_ssl);
        let AwsService::S3 {
            action: S3Cmd::Sync(args),
        } = sync.value.service
        else {
            panic!("expected S3::Sync");
        };
        assert!(args.delete);
        assert_eq!(args.transfer.exclude, ["*.tmp"]);
        assert_eq!(args.src, "./dist");
        assert_eq!(args.dst, "s3://assets/dist");

        let Outcome::Run(cfg) = AwsCli::parse_from(
            ["configure", "set", "region", "eu-west-1"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(
            cfg.value.service,
            AwsService::Configure {
                action: ConfigureCmd::Set {
                    varname: "region".into(),
                    value: "eu-west-1".into(),
                }
            }
        );

        let Outcome::Run(sts) = AwsCli::parse_from(
            ["sts", "get-caller-identity", "--output", "table"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(
            sts.value.service,
            AwsService::Service(vec![
                OsString::from("sts"),
                OsString::from("get-caller-identity"),
                OsString::from("--output"),
                OsString::from("table"),
            ])
        );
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
