//! Famous CLI example 4: `ssh`.
//! Exercises `trailing` variadic positional, dynamic reordered `remap`
//! (`forwards.{1}.{2}` => `fwd.{2}.{1}`), concrete `short`/`exclusive` remap,
//! `SocketAddr`, `IpAddr`, `NonZeroU16`, `meta(short_config = false,
//! short_version = false)`, and a custom `ConfigFormat` with `serialize()`.

use std::collections::BTreeMap;
use std::net::{IpAddr, SocketAddr};
use std::num::NonZeroU16;
use std::rc::Rc;

use clic::tree::{Entry, Node, Origin, Scalar, Table, set_at};
use clic::{Clic, ConfigFormat, Error, ErrorKind, Issue};

#[derive(Debug, PartialEq, Clic)]
pub struct PortForward {
    pub bind: SocketAddr,
    #[clic(default = "127.0.0.1:80")]
    pub target: String,
}

/// OpenSSH-like client CLI modeled after `ssh`.
#[derive(Debug, PartialEq, Clic)]
#[clic(
    name = "ssh",
    version = "9.9",
    meta(short_config = false, short_version = false),
    remap("forwards.local.bind" => "local-bind", short = 'L', exclusive),
    remap("forwards.{1}.{2}" => "fwd.{2}.{1}")
)]
pub struct SshCli {
    #[clic(short = 'p', default = NonZeroU16::new(22).unwrap())]
    pub port: NonZeroU16,
    #[clic(short = 'i', value_hint = "path")]
    pub identity_file: Option<clic::Path>,
    #[clic(short = 'c')]
    pub cipher: Option<String>,
    #[clic(short = 'V')]
    pub print_client_banner: bool,
    #[clic(short = 'b')]
    pub bind_address: Option<IpAddr>,
    #[clic(default)]
    pub forwards: BTreeMap<String, PortForward>,
    #[clic(positional, value_hint = "hostname", non_empty)]
    pub destination: String,
    #[clic(positional, trailing, default)]
    pub command: Vec<String>,
}

/// Space-separated dotted `key value` format (`.sshcfg`) supporting round-trip serialization.
pub struct SshCfgFormat;

impl ConfigFormat for SshCfgFormat {
    fn extensions(&self) -> &[&str] {
        &["sshcfg"]
    }

    fn parse(&self, origin: &Rc<Origin>, text: &str) -> Result<Table, Error> {
        let mut root = Table::new();
        let mut issues = Vec::new();
        for (idx, line) in text.lines().enumerate() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let Some((raw_key, raw_val)) = trimmed.split_once(char::is_whitespace) else {
                issues.push(
                    Issue::new(ErrorKind::Syntax, "expected `key value` pair")
                        .with_origin(format!("{}:{}", origin.name(), idx + 1)),
                );
                continue;
            };
            let path: Vec<String> = raw_key.split('.').map(str::to_owned).collect();
            let val = raw_val.trim();
            let entry = Entry::new(
                Node::typed(val),
                Rc::clone(origin),
                origin.line_start(idx + 1),
            );
            if let Err(issue) = set_at(&mut root, &path, entry) {
                issues.push(issue);
            }
        }
        match Error::from_issues(issues) {
            Some(err) => Err(err),
            None => Ok(root),
        }
    }

    fn serialize(&self, table: &Table) -> Option<Result<String, Error>> {
        fn emit(prefix: &str, table: &Table, out: &mut String) {
            for (k, entry) in table {
                let key = if prefix.is_empty() {
                    k.clone()
                } else {
                    format!("{prefix}.{k}")
                };
                match &entry.node {
                    Node::Table(sub) => emit(&key, sub, out),
                    Node::Scalar(Scalar::String(s)) | Node::Typed { value: s, .. } => {
                        out.push_str(&format!("{key} {s}\n"));
                    }
                    Node::Scalar(Scalar::Int(n)) => out.push_str(&format!("{key} {n}\n")),
                    Node::Scalar(Scalar::Uint(n)) => out.push_str(&format!("{key} {n}\n")),
                    Node::Scalar(Scalar::Bool(b)) => out.push_str(&format!("{key} {b}\n")),
                    _ => {}
                }
            }
        }
        let mut out = String::new();
        emit("", table, &mut out);
        Some(Ok(out))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::famous_clis::support::TempDir;
    use clic::{Outcome, ParseOptions};

    #[test]
    fn ssh_trailing_command_remaps_and_custom_format() {
        let tmp = TempDir::new("ssh-cfg");
        let cfg = tmp.write(
            "host.sshcfg",
            "port 2222\ncipher aes256-gcm\nbind_address 127.0.0.1\n",
        );

        let Outcome::Run(parsed) = SshCli::parse_with(
            [
                "--config",
                cfg.to_str().unwrap(),
                "-V",
                "-L",
                "127.0.0.1:8080",
                "--fwd.bind.api=127.0.0.1:9090",
                "--fwd.target.api=10.0.0.5:443",
                "alice@prod.internal",
                "ls",
                "-la",
                "--color=always",
                "-p",
                "9999",
            ],
            Vec::<(&str, &str)>::new(),
            ParseOptions::new()
                .with_cwd(tmp.path())
                .with_format(SshCfgFormat),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(parsed.value.port.get(), 2222);
        assert!(parsed.value.print_client_banner);
        assert_eq!(parsed.value.cipher.as_deref(), Some("aes256-gcm"));
        assert_eq!(
            parsed.value.bind_address,
            Some("127.0.0.1".parse().unwrap())
        );
        assert_eq!(
            parsed.value.forwards["local"].bind,
            "127.0.0.1:8080".parse().unwrap()
        );
        assert_eq!(parsed.value.forwards["api"].target, "10.0.0.5:443");
        assert_eq!(parsed.value.destination, "alice@prod.internal");
        assert_eq!(
            parsed.value.command,
            ["ls", "-la", "--color=always", "-p", "9999"]
        );

        let Outcome::Exit { stdout, code, .. } = SshCli::parse_with(
            [
                "--config",
                cfg.to_str().unwrap(),
                "--print-config=sshcfg",
                "alice@prod.internal",
            ],
            Vec::<(&str, &str)>::new(),
            ParseOptions::new()
                .with_cwd(tmp.path())
                .with_format(SshCfgFormat),
        )
        .unwrap() else {
            panic!("expected Exit");
        };
        assert_eq!(code, 0);
        assert!(stdout.contains("port 2222"), "{stdout}");
        assert!(stdout.contains("cipher aes256-gcm"), "{stdout}");
    }

    #[test]
    fn ssh_exclusive_remap_and_nonzero_port_rejected() {
        let excl = SshCli::parse_from(
            ["--forwards.local.bind=127.0.0.1:8080", "host"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap_err();
        assert_eq!(excl.kind(), ErrorKind::Usage);
        assert!(excl.to_string().contains("--local-bind"), "{excl}");

        let zero_port =
            SshCli::parse_from(["-p", "0", "host"], Vec::<(&str, &str)>::new()).unwrap_err();
        assert_eq!(zero_port.kind(), ErrorKind::Validation);
    }
}
