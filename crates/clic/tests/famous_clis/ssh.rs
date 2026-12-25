//! Famous CLI example 4: OpenSSH 9.9 `ssh`.
//! Exercises all 45 OpenSSH flags (`negate_short`/`negate_long`, `count` with
//! bounds, conflicts, repeated `Vec` and `BTreeMap` flags), `trailing` variadic
//! positional, dynamic reordered `remap` (`forwards.{1}.{2}` => `fwd.{2}.{1}`),
//! concrete `exclusive` remap, `SocketAddr`, `IpAddr`, `NonZeroU16`,
//! `meta(short_config = false, short_version = false, short_help = false)`,
//! container `validate`, and a custom `ConfigFormat` with `serialize()`.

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

/// Control commands accepted by `-O ctl_cmd`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Clic)]
pub enum SshCtlCmd {
    Check,
    Forward,
    Cancel,
    Proxy,
    Exit,
    Stop,
}

fn validate_ssh(cli: &SshCli) -> Result<(), String> {
    if cli.destination.as_deref() == Some("") {
        return Err("destination must not be empty".to_owned());
    }
    if cli.destination.is_some() || cli.query_option.is_some() || cli.show_ssh_version {
        return Ok(());
    }
    Err("destination host is required unless `-Q` or `-V` is specified".to_owned())
}

/// OpenSSH 9.9 client CLI modeled after `ssh`.
#[derive(Debug, PartialEq, Clic)]
#[clic(
    name = "ssh",
    version = "9.9",
    meta(short_config = false, short_version = false, short_help = false),
    remap("forwards.local.bind" => "local-bind", exclusive),
    remap("forwards.{1}.{2}" => "fwd.{2}.{1}"),
    validate = validate_ssh
)]
pub struct SshCli {
    /// Force IPv4 addresses only
    #[clic(short = '4', conflicts_with = "ipv6")]
    pub ipv4: bool,
    /// Force IPv6 addresses only
    #[clic(short = '6')]
    pub ipv6: bool,
    /// Enable authentication agent forwarding
    #[clic(short = 'A', negate_short = 'a', negate_long = "no-forward-agent")]
    pub forward_agent: bool,
    /// Request compression of all data
    #[clic(short = 'C')]
    pub compression: bool,
    /// Go to background just before command execution
    #[clic(short = 'f')]
    pub background: bool,
    /// Print evaluated configuration and exit
    #[clic(short = 'G')]
    pub print_config_ssh: bool,
    /// Allow remote hosts to connect to local forwarded ports
    #[clic(short = 'g')]
    pub gateway_ports: bool,
    /// Enable GSSAPI authentication and credential forwarding
    #[clic(short = 'K', negate_short = 'k', negate_long = "no-gssapi-delegate")]
    pub gssapi_delegate: bool,
    /// Place ssh client into multiplexing master mode (repeat to require askpass)
    #[clic(short = 'M', count)]
    pub master: u8,
    /// Do not execute a remote command
    #[clic(short = 'N')]
    pub no_command: bool,
    /// Redirect stdin from /dev/null
    #[clic(short = 'n')]
    pub stdin_null: bool,
    /// Quiet mode
    #[clic(short = 'q')]
    pub quiet: bool,
    /// Request invocation of a subsystem on the remote system
    #[clic(short = 's')]
    pub subsystem: bool,
    /// Disable pseudo-terminal allocation
    #[clic(short = 'T', conflicts_with = "force_tty")]
    pub disable_tty: bool,
    /// Force pseudo-terminal allocation (repeat to force even without local tty)
    #[clic(short = 't', count)]
    pub force_tty: u8,
    /// Display OpenSSH client version and exit
    #[clic(short = 'V')]
    pub show_ssh_version: bool,
    /// Increase debugging verbosity (up to 3 times)
    #[clic(short = 'v', count, max = 3)]
    pub verbose: u8,
    /// Enable X11 forwarding
    #[clic(short = 'X', negate_short = 'x', negate_long = "no-forward-x11")]
    pub forward_x11: bool,
    /// Enable trusted X11 forwarding
    #[clic(short = 'Y')]
    pub trusted_x11: bool,
    /// Send log information via syslog
    #[clic(short = 'y')]
    pub syslog: bool,
    /// Bind to address of bind_interface before connecting
    #[clic(short = 'B')]
    pub bind_interface: Option<String>,
    /// Local source address for the connection
    #[clic(short = 'b')]
    pub bind_address: Option<IpAddr>,
    /// Comma-separated cipher specification
    #[clic(short = 'c')]
    pub cipher: Option<String>,
    /// Local dynamic application-level SOCKS port forward (`[bind_address:]port`)
    #[clic(short = 'D', default)]
    pub dynamic_forward: Vec<String>,
    /// Append debug logs to file instead of stderr
    #[clic(short = 'E', value_hint = "path")]
    pub log_file: Option<clic::Path>,
    /// Escape character for sessions with a pty (or `none`)
    #[clic(short = 'e')]
    pub escape_char: Option<String>,
    /// Alternative per-user configuration file (or `none`)
    #[clic(short = 'F', value_hint = "path")]
    pub config_file: Option<clic::Path>,
    /// PKCS#11 shared library path
    #[clic(short = 'I', value_hint = "path")]
    pub pkcs11: Option<clic::Path>,
    /// Identity (private key) files
    #[clic(short = 'i', default, value_hint = "path")]
    pub identity_file: Vec<clic::Path>,
    /// Jump host specification (`[user@]host[:port],...`)
    #[clic(short = 'J')]
    pub jump_host: Option<String>,
    /// Local port/socket forward (`[bind_address:]port:host:hostport`)
    #[clic(short = 'L', default)]
    pub local_forward: Vec<String>,
    /// User to log in as on the remote machine
    #[clic(short = 'l')]
    pub login_name: Option<String>,
    /// Comma-separated MAC algorithm specification
    #[clic(short = 'm')]
    pub mac_spec: Option<String>,
    /// Control an active connection multiplexing master process
    #[clic(short = 'O')]
    pub ctl_cmd: Option<SshCtlCmd>,
    /// Configuration option in `Key=Value` ssh_config format
    #[clic(short = 'o', default)]
    pub option: BTreeMap<String, String>,
    /// Configuration tag name
    #[clic(short = 'P')]
    pub tag: Option<String>,
    /// Port to connect to on the remote host
    #[clic(short = 'p', default = NonZeroU16::new(22).unwrap())]
    pub port: NonZeroU16,
    /// Query supported algorithms for the given feature
    #[clic(short = 'Q')]
    pub query_option: Option<String>,
    /// Remote port/socket forward (`[bind_address:]port[:host:hostport]`)
    #[clic(short = 'R', default)]
    pub remote_forward: Vec<String>,
    /// Control socket path for connection sharing (or `none`)
    #[clic(short = 'S')]
    pub ctl_path: Option<String>,
    /// Forward client stdio to `host:port` over the secure channel
    #[clic(short = 'W')]
    pub stdio_forward: Option<String>,
    /// Tunnel device forwarding (`local_tun[:remote_tun]`)
    #[clic(short = 'w')]
    pub tunnel_device: Option<String>,
    /// Named port-forward table (supports remaps and `.sshcfg`)
    #[clic(default)]
    pub forwards: BTreeMap<String, PortForward>,
    /// Remote destination (`[user@]hostname` or `ssh://...`)
    #[clic(positional, value_hint = "hostname")]
    pub destination: Option<String>,
    /// Remote command and arguments passed verbatim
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
                "--local-bind",
                "127.0.0.1:8080",
                "--fwd.bind.api=127.0.0.1:9090",
                "--fwd.target.api=10.0.0.5:443",
                "-L",
                "127.0.0.1:5432:db.internal:5432",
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
        assert!(parsed.value.show_ssh_version);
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
        assert_eq!(
            parsed.value.local_forward,
            ["127.0.0.1:5432:db.internal:5432"]
        );
        assert_eq!(
            parsed.value.destination.as_deref(),
            Some("alice@prod.internal")
        );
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
        assert!(stdout.contains("bind_address 127.0.0.1"), "{stdout}");
    }

    #[test]
    fn ssh_full_flag_surface_negations_counts_forwards_and_query_mode() {
        let Outcome::Run(parsed) = SshCli::parse_from(
            [
                "-4CfGgNnqsYy",
                "-Aa",
                "-xX",
                "-Kk",
                "-vvv",
                "-tt",
                "-MM",
                "-B",
                "eth0",
                "-b",
                "10.0.0.2",
                "-c",
                "chacha20-poly1305@openssh.com",
                "-D",
                "1080",
                "-D",
                "127.0.0.1:1081",
                "-E",
                "/tmp/ssh.log",
                "-e",
                "none",
                "-F",
                "/etc/ssh/custom_config",
                "-I",
                "/usr/lib/opensc-pkcs11.so",
                "-i",
                "~/.ssh/id_ed25519",
                "-i",
                "~/.ssh/id_rsa",
                "-J",
                "bastion1,bastion2",
                "-L",
                "8080:127.0.0.1:80",
                "-L",
                "/tmp/local.sock:/var/run/remote.sock",
                "-l",
                "deploy",
                "-m",
                "hmac-sha2-512-etm@openssh.com",
                "-O",
                "check",
                "-o",
                "StrictHostKeyChecking=no",
                "-o",
                "ServerAliveInterval=30",
                "-P",
                "prod",
                "-p",
                "2200",
                "-R",
                "9000:localhost:3000",
                "-S",
                "/tmp/mux.sock",
                "-W",
                "internal:22",
                "-w",
                "0:1",
                "web.example.com",
                "uptime",
                "-p",
            ],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        let v = parsed.value;
        assert!(v.ipv4 && !v.ipv6);
        assert!(!v.forward_agent);
        assert!(v.forward_x11);
        assert!(!v.gssapi_delegate);
        assert!(v.compression && v.background && v.print_config_ssh && v.gateway_ports);
        assert!(v.no_command && v.stdin_null && v.quiet && v.subsystem);
        assert!(v.trusted_x11 && v.syslog);
        assert_eq!(v.verbose, 3);
        assert_eq!(v.force_tty, 2);
        assert_eq!(v.master, 2);
        assert_eq!(v.bind_interface.as_deref(), Some("eth0"));
        assert_eq!(v.bind_address, Some("10.0.0.2".parse().unwrap()));
        assert_eq!(v.cipher.as_deref(), Some("chacha20-poly1305@openssh.com"));
        assert_eq!(v.dynamic_forward, ["1080", "127.0.0.1:1081"]);
        assert_eq!(v.escape_char.as_deref(), Some("none"));
        assert_eq!(v.identity_file.len(), 2);
        assert_eq!(v.jump_host.as_deref(), Some("bastion1,bastion2"));
        assert_eq!(
            v.local_forward,
            ["8080:127.0.0.1:80", "/tmp/local.sock:/var/run/remote.sock"]
        );
        assert_eq!(v.login_name.as_deref(), Some("deploy"));
        assert_eq!(v.mac_spec.as_deref(), Some("hmac-sha2-512-etm@openssh.com"));
        assert_eq!(v.ctl_cmd, Some(SshCtlCmd::Check));
        assert_eq!(v.option["StrictHostKeyChecking"], "no");
        assert_eq!(v.option["ServerAliveInterval"], "30");
        assert_eq!(v.tag.as_deref(), Some("prod"));
        assert_eq!(v.port.get(), 2200);
        assert_eq!(v.remote_forward, ["9000:localhost:3000"]);
        assert_eq!(v.ctl_path.as_deref(), Some("/tmp/mux.sock"));
        assert_eq!(v.stdio_forward.as_deref(), Some("internal:22"));
        assert_eq!(v.tunnel_device.as_deref(), Some("0:1"));
        assert_eq!(v.destination.as_deref(), Some("web.example.com"));
        assert_eq!(v.command, ["uptime", "-p"]);

        let Outcome::Run(query) =
            SshCli::parse_from(["-Q", "cipher"], Vec::<(&str, &str)>::new()).unwrap()
        else {
            panic!("expected Run");
        };
        assert_eq!(query.value.query_option.as_deref(), Some("cipher"));
        assert_eq!(query.value.destination, None);

        let Outcome::Run(ver) = SshCli::parse_from(["-V"], Vec::<(&str, &str)>::new()).unwrap()
        else {
            panic!("expected Run");
        };
        assert!(ver.value.show_ssh_version);
        assert_eq!(ver.value.destination, None);
    }

    #[test]
    fn ssh_rejects_exclusive_remap_conflicts_bounds_and_missing_destination() {
        let excl = SshCli::parse_from(
            ["--forwards.local.bind=127.0.0.1:8080", "host"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap_err();
        assert_eq!(excl.kind(), ErrorKind::Usage);
        assert!(excl.to_string().contains("--local-bind"), "{excl}");

        // `-h` is disabled via `short_help = false` (matching OpenSSH).
        let short_help = SshCli::parse_from(["-h"], Vec::<(&str, &str)>::new()).unwrap_err();
        assert_eq!(short_help.kind(), ErrorKind::Usage);

        for bad_args in [
            vec!["-p", "0", "host"],
            vec!["-4", "-6", "host"],
            vec!["-T", "-t", "host"],
            vec!["-vvvv", "host"],
            vec!["-C"],
            vec![""],
        ] {
            let err = SshCli::parse_from(&bad_args, Vec::<(&str, &str)>::new()).unwrap_err();
            assert_eq!(
                err.kind(),
                ErrorKind::Validation,
                "args {bad_args:?}: {err}"
            );
        }
    }
}
