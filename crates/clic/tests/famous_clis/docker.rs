//! Famous CLI example 5: `docker`.
//! Exercises 2-level nested subcommands, `Option<NestedStruct>` with required
//! fields (optional TLS group), `deprecated` subcommand and flag warnings,
//! `env_prefix`, and `trailing` container command arguments.

use std::collections::BTreeMap;

use clic::Clic;

#[derive(Debug, PartialEq, Clic)]
pub struct DockerTls {
    #[clic(value_hint = "path")]
    pub ca: clic::Path,
    #[clic(value_hint = "path")]
    pub cert: clic::Path,
    #[clic(value_hint = "path")]
    pub key: clic::Path,
}

#[derive(Debug, PartialEq, Clic)]
pub enum ContainerCmd {
    /// Create and run a new container from an image
    Run {
        #[clic(short = 'd')]
        detach: bool,
        #[clic(short = 'e', default)]
        env: BTreeMap<String, String>,
        #[clic(deprecated = "use user-defined networks instead")]
        link: Option<String>,
        #[clic(positional, non_empty)]
        image: String,
        #[clic(positional, trailing, default)]
        args: Vec<String>,
    },
    /// List containers
    #[clic(alias = "ls")]
    List {
        #[clic(short = 'a')]
        all: bool,
    },
}

#[derive(Debug, PartialEq, Clic)]
pub enum ImageCmd {
    /// Build an image from a Dockerfile
    Build {
        #[clic(short = 't', default)]
        tag: Vec<String>,
        #[clic(short = 'f', default = "Dockerfile", value_hint = "path")]
        file: clic::Path,
        #[clic(default)]
        build_arg: BTreeMap<String, String>,
        #[clic(positional, default = ".", value_hint = "dir")]
        context: clic::Path,
    },
}

#[derive(Debug, PartialEq, Clic)]
pub enum DockerCommand {
    /// Manage containers
    Container {
        #[clic(subcommand)]
        action: ContainerCmd,
    },
    /// Manage images
    Image {
        #[clic(subcommand)]
        action: ImageCmd,
    },
    /// List containers (deprecated top-level alias)
    #[clic(deprecated = "use `docker container list`")]
    Ps {
        #[clic(short = 'a')]
        all: bool,
    },
}

/// Container runtime CLI modeled after `docker`.
#[derive(Debug, PartialEq, Clic)]
#[clic(name = "docker", version = "27.3.1", env_prefix = "DOCKER")]
pub struct DockerCli {
    #[clic(short = 'H')]
    pub host: Option<String>,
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
            action:
                ContainerCmd::Run {
                    detach,
                    env,
                    args,
                    image,
                    ..
                },
        } = parsed.value.cmd
        else {
            panic!("expected Container::Run");
        };
        assert!(detach);
        assert_eq!(env["APP_ENV"], "prod");
        assert_eq!(image, "alpine:3.20");
        assert_eq!(args, ["sh", "-c", "echo -d"]);

        let Outcome::Run(ps) =
            DockerCli::parse_from(["ps", "-a"], Vec::<(&str, &str)>::new()).unwrap()
        else {
            panic!("expected Run");
        };
        assert_eq!(ps.warnings.len(), 1);
        assert_eq!(ps.warnings[0].kind(), WarningKind::Deprecated);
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
            action: ImageCmd::Build { tag, .. },
        } = full.value.cmd
        else {
            panic!("expected Image::Build");
        };
        assert_eq!(tag, ["app:1", "app:latest"]);
    }
}
