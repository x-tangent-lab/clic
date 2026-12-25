//! Famous CLI example 2: `curl` 8.11.0.
//! Exercises the full ~269-flag `curl` surface, literal dotted long flags
//! (`--http0.9`, `--http1.0`, `--http1.1`, `--proxy1.0`, `--tlsv1.0`..`1.3`),
//! punctuation short flags (`-#`), explicit `no_negate` on `--no-*` options,
//! `trigger` + `parse_args` chained multi-request `-:` / `--next` parsing,
//! `Secret<T>` with `secret_file` and custom `redacted`, `BTreeMap` variables,
//! `conflicts_with` / `requires`, `help_heading`, and `meta(prefix = "clic",
//! config = "clic-config", short_config = false)`.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};

use clic::{Clic, Outcome, Secret};

#[derive(Debug, Default, PartialEq, Clic)]
pub enum HttpMethod {
    #[default]
    Get,
    Post,
    Put,
    Delete,
    Patch,
    Head,
    Options,
    Trace,
    Connect,
}

fn is_curl_next(tok: &OsStr) -> bool {
    tok == "-:" || tok == "--next"
}

fn parse_curl_next_chain(args: &[OsString]) -> Result<Vec<CurlCli>, String> {
    let mut segments: Vec<Vec<OsString>> = Vec::new();
    let mut current: Vec<OsString> = Vec::new();
    for tok in args {
        if is_curl_next(tok) {
            if !current.is_empty() {
                segments.push(std::mem::take(&mut current));
            }
        } else {
            current.push(tok.clone());
        }
    }
    if !current.is_empty() {
        segments.push(current);
    }

    let mut parsed_chain = Vec::with_capacity(segments.len());
    for seg in segments {
        match CurlCli::parse_from(seg, Vec::<(&str, &str)>::new()) {
            Ok(Outcome::Run(parsed)) => parsed_chain.push(parsed.value),
            Ok(_) => {
                return Err("help/version/meta flag is not allowed inside `--next`".to_owned());
            }
            Err(err) => return Err(err.to_string()),
        }
    }
    Ok(parsed_chain)
}

/// URL transfer CLI modeled after `curl` 8.11.0.
#[derive(Debug, Default, PartialEq, Clic)]
#[clic(
    name = "curl",
    version = "8.11.0",
    redacted = "<secret>",
    meta(prefix = "clic", config = "clic-config", short_config = false)
)]
pub struct CurlCli {
    // HTTP
    #[clic(short = 'X', default = HttpMethod::Get, help_heading = "HTTP")]
    pub request: HttpMethod,
    #[clic(short = 'H', default, help_heading = "HTTP")]
    pub header: Vec<String>,
    #[clic(short = 'd', default, help_heading = "HTTP", conflicts_with = "head")]
    pub data: Vec<String>,
    #[clic(default, help_heading = "HTTP")]
    pub data_ascii: Vec<String>,
    #[clic(default, help_heading = "HTTP")]
    pub data_binary: Vec<String>,
    #[clic(default, help_heading = "HTTP")]
    pub data_raw: Vec<String>,
    #[clic(default, help_heading = "HTTP")]
    pub data_urlencode: Vec<String>,
    #[clic(default, help_heading = "HTTP")]
    pub json: Vec<String>,
    #[clic(short = 'F', default, help_heading = "HTTP")]
    pub form: Vec<String>,
    #[clic(help_heading = "HTTP")]
    pub form_escape: bool,
    #[clic(default, help_heading = "HTTP")]
    pub form_string: Vec<String>,
    #[clic(short = 'G', help_heading = "HTTP")]
    pub get: bool,
    #[clic(short = 'I', help_heading = "HTTP")]
    pub head: bool,
    #[clic(short = 'L', help_heading = "HTTP")]
    pub location: bool,
    #[clic(help_heading = "HTTP")]
    pub location_trusted: bool,
    #[clic(help_heading = "HTTP")]
    pub max_redirs: Option<i32>,
    #[clic(help_heading = "HTTP")]
    pub post301: bool,
    #[clic(help_heading = "HTTP")]
    pub post302: bool,
    #[clic(help_heading = "HTTP")]
    pub post303: bool,
    #[clic(short = 'A', help_heading = "HTTP")]
    pub user_agent: Option<String>,
    #[clic(short = 'e', help_heading = "HTTP")]
    pub referer: Option<String>,
    #[clic(short = 'b', default, help_heading = "HTTP")]
    pub cookie: Vec<String>,
    #[clic(short = 'c', value_hint = "path", help_heading = "HTTP")]
    pub cookie_jar: Option<clic::Path>,
    #[clic(short = 'j', help_heading = "HTTP")]
    pub junk_session_cookies: bool,
    #[clic(value_hint = "path", help_heading = "HTTP")]
    pub alt_svc: Option<clic::Path>,
    #[clic(default, value_hint = "path", help_heading = "HTTP")]
    pub hsts: Vec<clic::Path>,
    #[clic(help_heading = "HTTP")]
    pub compressed: bool,
    #[clic(help_heading = "HTTP")]
    pub tr_encoding: bool,
    #[clic(value_hint = "path", help_heading = "HTTP")]
    pub etag_compare: Option<clic::Path>,
    #[clic(value_hint = "path", help_heading = "HTTP")]
    pub etag_save: Option<clic::Path>,
    #[clic(help_heading = "HTTP")]
    pub expect100_timeout: Option<f64>,
    #[clic(short = 'f', help_heading = "HTTP")]
    pub fail: bool,
    #[clic(help_heading = "HTTP")]
    pub fail_with_body: bool,
    #[clic(long = "http0.9", help_heading = "HTTP")]
    pub http0_9: bool,
    #[clic(short = '0', long = "http1.0", help_heading = "HTTP")]
    pub http1_0: bool,
    #[clic(long = "http1.1", help_heading = "HTTP")]
    pub http1_1: bool,
    #[clic(help_heading = "HTTP")]
    pub http2: bool,
    #[clic(help_heading = "HTTP")]
    pub http2_prior_knowledge: bool,
    #[clic(help_heading = "HTTP")]
    pub http3: bool,
    #[clic(help_heading = "HTTP")]
    pub http3_only: bool,
    #[clic(help_heading = "HTTP")]
    pub ignore_content_length: bool,
    #[clic(help_heading = "HTTP")]
    pub path_as_is: bool,
    #[clic(help_heading = "HTTP")]
    pub raw: bool,
    #[clic(help_heading = "HTTP")]
    pub request_target: Option<String>,
    #[clic(default, help_heading = "HTTP")]
    pub url_query: Vec<String>,

    // TLS
    #[clic(help_heading = "TLS", requires = "cert", requires = "key")]
    pub mtls: bool,
    #[clic(short = 'E', value_hint = "path", help_heading = "TLS")]
    pub cert: Option<clic::Path>,
    #[clic(requires = "cert", value_hint = "path", help_heading = "TLS")]
    pub key: Option<clic::Path>,
    #[clic(short = 'k', help_heading = "TLS")]
    pub insecure: bool,
    #[clic(conflicts_with = "insecure", value_hint = "path", help_heading = "TLS")]
    pub cacert: Option<clic::Path>,
    #[clic(value_hint = "dir", help_heading = "TLS")]
    pub capath: Option<clic::Path>,
    #[clic(help_heading = "TLS")]
    pub ca_native: bool,
    #[clic(help_heading = "TLS")]
    pub cert_status: bool,
    #[clic(help_heading = "TLS")]
    pub cert_type: Option<String>,
    #[clic(help_heading = "TLS")]
    pub ciphers: Option<String>,
    #[clic(value_hint = "path", help_heading = "TLS")]
    pub crlfile: Option<clic::Path>,
    #[clic(help_heading = "TLS")]
    pub curves: Option<String>,
    #[clic(help_heading = "TLS")]
    pub doh_cert_status: bool,
    #[clic(help_heading = "TLS")]
    pub doh_insecure: bool,
    #[clic(help_heading = "TLS")]
    pub dump_ca_embed: bool,
    #[clic(help_heading = "TLS")]
    pub ech: Option<String>,
    #[clic(value_hint = "path", help_heading = "TLS")]
    pub egd_file: Option<clic::Path>,
    #[clic(help_heading = "TLS")]
    pub engine: Option<String>,
    #[clic(help_heading = "TLS")]
    pub false_start: bool,
    #[clic(help_heading = "TLS")]
    pub hostpubmd5: Option<String>,
    #[clic(help_heading = "TLS")]
    pub hostpubsha256: Option<String>,
    #[clic(help_heading = "TLS")]
    pub key_type: Option<String>,
    #[clic(no_negate, help_heading = "TLS")]
    pub no_alpn: bool,
    #[clic(no_negate, help_heading = "TLS")]
    pub no_npn: bool,
    #[clic(no_negate, help_heading = "TLS")]
    pub no_sessionid: bool,
    #[clic(help_heading = "TLS")]
    pub pass: Option<String>,
    #[clic(help_heading = "TLS")]
    pub pinnedpubkey: Option<String>,
    #[clic(value_hint = "path", help_heading = "TLS")]
    pub random_file: Option<clic::Path>,
    #[clic(help_heading = "TLS")]
    pub sigalgs: Option<String>,
    #[clic(help_heading = "TLS")]
    pub ssl: bool,
    #[clic(help_heading = "TLS")]
    pub ssl_allow_beast: bool,
    #[clic(help_heading = "TLS")]
    pub ssl_auto_client_cert: bool,
    #[clic(help_heading = "TLS")]
    pub ssl_no_revoke: bool,
    #[clic(help_heading = "TLS")]
    pub ssl_reqd: bool,
    #[clic(help_heading = "TLS")]
    pub ssl_revoke_best_effort: bool,
    #[clic(value_hint = "path", help_heading = "TLS")]
    pub ssl_sessions: Option<clic::Path>,
    #[clic(short = '2', help_heading = "TLS")]
    pub sslv2: bool,
    #[clic(short = '3', help_heading = "TLS")]
    pub sslv3: bool,
    #[clic(help_heading = "TLS")]
    pub tls_earlydata: bool,
    #[clic(help_heading = "TLS")]
    pub tls_max: Option<String>,
    #[clic(help_heading = "TLS")]
    pub tls13_ciphers: Option<String>,
    #[clic(help_heading = "TLS")]
    pub tlsauthtype: Option<String>,
    #[clic(help_heading = "TLS")]
    pub tlspassword: Option<String>,
    #[clic(help_heading = "TLS")]
    pub tlsuser: Option<String>,
    #[clic(short = '1', help_heading = "TLS")]
    pub tlsv1: bool,
    #[clic(long = "tlsv1.0", help_heading = "TLS")]
    pub tlsv1_0: bool,
    #[clic(long = "tlsv1.1", help_heading = "TLS")]
    pub tlsv1_1: bool,
    #[clic(long = "tlsv1.2", help_heading = "TLS")]
    pub tlsv1_2: bool,
    #[clic(long = "tlsv1.3", help_heading = "TLS")]
    pub tlsv1_3: bool,

    // Auth
    #[clic(env = "CURL_TOKEN", secret_file, help_heading = "Auth")]
    pub token: Option<Secret<String>>,
    #[clic(short = 'u', help_heading = "Auth")]
    pub user: Option<String>,
    #[clic(help_heading = "Auth")]
    pub anyauth: bool,
    #[clic(help_heading = "Auth")]
    pub aws_sigv4: Option<String>,
    #[clic(help_heading = "Auth")]
    pub basic: bool,
    #[clic(help_heading = "Auth")]
    pub delegation: Option<String>,
    #[clic(help_heading = "Auth")]
    pub digest: bool,
    #[clic(help_heading = "Auth")]
    pub disallow_username_in_url: bool,
    #[clic(help_heading = "Auth")]
    pub krb: Option<String>,
    #[clic(help_heading = "Auth")]
    pub login_options: Option<String>,
    #[clic(help_heading = "Auth")]
    pub negotiate: bool,
    #[clic(short = 'n', help_heading = "Auth")]
    pub netrc: bool,
    #[clic(value_hint = "path", help_heading = "Auth")]
    pub netrc_file: Option<clic::Path>,
    #[clic(help_heading = "Auth")]
    pub netrc_optional: bool,
    #[clic(help_heading = "Auth")]
    pub ntlm: bool,
    #[clic(help_heading = "Auth")]
    pub ntlm_wb: bool,
    #[clic(help_heading = "Auth")]
    pub oauth2_bearer: Option<String>,
    #[clic(value_hint = "path", help_heading = "Auth")]
    pub pubkey: Option<clic::Path>,
    #[clic(help_heading = "Auth")]
    pub sasl_authzid: Option<String>,
    #[clic(help_heading = "Auth")]
    pub sasl_ir: bool,
    #[clic(help_heading = "Auth")]
    pub service_name: Option<String>,

    // Proxy
    #[clic(short = 'x', help_heading = "Proxy")]
    pub proxy: Option<String>,
    #[clic(help_heading = "Proxy")]
    pub preproxy: Option<String>,
    #[clic(help_heading = "Proxy")]
    pub noproxy: Option<String>,
    #[clic(long = "proxy1.0", help_heading = "Proxy")]
    pub proxy1_0: Option<String>,
    #[clic(short = 'p', help_heading = "Proxy")]
    pub proxytunnel: bool,
    #[clic(short = 'U', help_heading = "Proxy")]
    pub proxy_user: Option<String>,
    #[clic(help_heading = "Proxy")]
    pub proxy_anyauth: bool,
    #[clic(help_heading = "Proxy")]
    pub proxy_basic: bool,
    #[clic(help_heading = "Proxy")]
    pub proxy_ca_native: bool,
    #[clic(value_hint = "path", help_heading = "Proxy")]
    pub proxy_cacert: Option<clic::Path>,
    #[clic(value_hint = "dir", help_heading = "Proxy")]
    pub proxy_capath: Option<clic::Path>,
    #[clic(help_heading = "Proxy")]
    pub proxy_cert: Option<String>,
    #[clic(help_heading = "Proxy")]
    pub proxy_cert_type: Option<String>,
    #[clic(help_heading = "Proxy")]
    pub proxy_ciphers: Option<String>,
    #[clic(value_hint = "path", help_heading = "Proxy")]
    pub proxy_crlfile: Option<clic::Path>,
    #[clic(help_heading = "Proxy")]
    pub proxy_digest: bool,
    #[clic(default, help_heading = "Proxy")]
    pub proxy_header: Vec<String>,
    #[clic(help_heading = "Proxy")]
    pub proxy_http2: bool,
    #[clic(help_heading = "Proxy")]
    pub proxy_insecure: bool,
    #[clic(value_hint = "path", help_heading = "Proxy")]
    pub proxy_key: Option<clic::Path>,
    #[clic(help_heading = "Proxy")]
    pub proxy_key_type: Option<String>,
    #[clic(help_heading = "Proxy")]
    pub proxy_negotiate: bool,
    #[clic(help_heading = "Proxy")]
    pub proxy_ntlm: bool,
    #[clic(help_heading = "Proxy")]
    pub proxy_pass: Option<String>,
    #[clic(help_heading = "Proxy")]
    pub proxy_pinnedpubkey: Option<String>,
    #[clic(help_heading = "Proxy")]
    pub proxy_service_name: Option<String>,
    #[clic(help_heading = "Proxy")]
    pub proxy_ssl_allow_beast: bool,
    #[clic(help_heading = "Proxy")]
    pub proxy_ssl_auto_client_cert: bool,
    #[clic(help_heading = "Proxy")]
    pub proxy_tls13_ciphers: Option<String>,
    #[clic(help_heading = "Proxy")]
    pub proxy_tlsauthtype: Option<String>,
    #[clic(help_heading = "Proxy")]
    pub proxy_tlspassword: Option<String>,
    #[clic(help_heading = "Proxy")]
    pub proxy_tlsuser: Option<String>,
    #[clic(help_heading = "Proxy")]
    pub proxy_tlsv1: bool,
    #[clic(help_heading = "Proxy")]
    pub socks4: Option<String>,
    #[clic(help_heading = "Proxy")]
    pub socks4a: Option<String>,
    #[clic(help_heading = "Proxy")]
    pub socks5: Option<String>,
    #[clic(help_heading = "Proxy")]
    pub socks5_basic: bool,
    #[clic(help_heading = "Proxy")]
    pub socks5_gssapi: bool,
    #[clic(help_heading = "Proxy")]
    pub socks5_gssapi_nec: bool,
    #[clic(help_heading = "Proxy")]
    pub socks5_gssapi_service: Option<String>,
    #[clic(help_heading = "Proxy")]
    pub socks5_hostname: Option<String>,
    #[clic(help_heading = "Proxy")]
    pub suppress_connect_headers: bool,

    // FTP/Mail
    #[clic(help_heading = "FTP/Mail")]
    pub disable_eprt: bool,
    #[clic(help_heading = "FTP/Mail")]
    pub disable_epsv: bool,
    #[clic(help_heading = "FTP/Mail")]
    pub ftp_account: Option<String>,
    #[clic(help_heading = "FTP/Mail")]
    pub ftp_alternative_to_user: Option<String>,
    #[clic(help_heading = "FTP/Mail")]
    pub ftp_create_dirs: bool,
    #[clic(help_heading = "FTP/Mail")]
    pub ftp_method: Option<String>,
    #[clic(help_heading = "FTP/Mail")]
    pub ftp_pasv: bool,
    #[clic(short = 'P', help_heading = "FTP/Mail")]
    pub ftp_port: Option<String>,
    #[clic(help_heading = "FTP/Mail")]
    pub ftp_pret: bool,
    #[clic(help_heading = "FTP/Mail")]
    pub ftp_skip_pasv_ip: bool,
    #[clic(help_heading = "FTP/Mail")]
    pub ftp_ssl_ccc: bool,
    #[clic(help_heading = "FTP/Mail")]
    pub ftp_ssl_ccc_mode: Option<String>,
    #[clic(help_heading = "FTP/Mail")]
    pub ftp_ssl_control: bool,
    #[clic(short = 'l', help_heading = "FTP/Mail")]
    pub list_only: bool,
    #[clic(help_heading = "FTP/Mail")]
    pub mail_auth: Option<String>,
    #[clic(help_heading = "FTP/Mail")]
    pub mail_from: Option<String>,
    #[clic(default, help_heading = "FTP/Mail")]
    pub mail_rcpt: Vec<String>,
    #[clic(help_heading = "FTP/Mail")]
    pub mail_rcpt_allowfails: bool,
    #[clic(short = 'Q', default, help_heading = "FTP/Mail")]
    pub quote: Vec<String>,
    #[clic(help_heading = "FTP/Mail")]
    pub upload_flags: Option<String>,

    // Output
    #[clic(short = 'o', default, value_hint = "path", help_heading = "Output")]
    pub output: Vec<clic::Path>,
    #[clic(value_hint = "dir", help_heading = "Output")]
    pub output_dir: Option<clic::Path>,
    #[clic(short = 'O', help_heading = "Output")]
    pub remote_name: bool,
    #[clic(help_heading = "Output")]
    pub remote_name_all: bool,
    #[clic(short = 'J', help_heading = "Output")]
    pub remote_header_name: bool,
    #[clic(short = 'R', help_heading = "Output")]
    pub remote_time: bool,
    #[clic(help_heading = "Output")]
    pub remove_on_error: bool,
    #[clic(help_heading = "Output")]
    pub create_dirs: bool,
    #[clic(help_heading = "Output")]
    pub create_file_mode: Option<String>,
    #[clic(short = 'D', value_hint = "path", help_heading = "Output")]
    pub dump_header: Option<clic::Path>,
    #[clic(short = 'N', no_negate, help_heading = "Output")]
    pub no_buffer: bool,
    #[clic(no_negate, help_heading = "Output")]
    pub no_clobber: bool,
    #[clic(no_negate, help_heading = "Output")]
    pub no_progress_meter: bool,
    #[clic(short = '#', help_heading = "Output")]
    pub progress_bar: bool,
    #[clic(short = 'S', help_heading = "Output")]
    pub show_error: bool,
    #[clic(short = 'i', alias = "include", help_heading = "Output")]
    pub show_headers: bool,
    #[clic(short = 's', help_heading = "Output")]
    pub silent: bool,
    #[clic(help_heading = "Output")]
    pub skip_existing: bool,
    #[clic(help_heading = "Output")]
    pub styled_output: bool,
    #[clic(short = 'w', help_heading = "Output")]
    pub write_out: Option<String>,
    #[clic(help_heading = "Output")]
    pub xattr: bool,

    // Connection
    #[clic(help_heading = "Connection")]
    pub abstract_unix_socket: Option<String>,
    #[clic(value_hint = "path", help_heading = "Connection")]
    pub unix_socket: Option<clic::Path>,
    #[clic(help_heading = "Connection")]
    pub compressed_ssh: bool,
    #[clic(help_heading = "Connection")]
    pub connect_timeout: Option<f64>,
    #[clic(default, help_heading = "Connection")]
    pub connect_to: Vec<String>,
    #[clic(help_heading = "Connection")]
    pub dns_interface: Option<String>,
    #[clic(help_heading = "Connection")]
    pub dns_ipv4_addr: Option<String>,
    #[clic(help_heading = "Connection")]
    pub dns_ipv6_addr: Option<String>,
    #[clic(help_heading = "Connection")]
    pub dns_servers: Option<String>,
    #[clic(help_heading = "Connection")]
    pub doh_url: Option<String>,
    #[clic(help_heading = "Connection")]
    pub happy_eyeballs_timeout_ms: Option<u64>,
    #[clic(help_heading = "Connection")]
    pub haproxy_clientip: Option<String>,
    #[clic(help_heading = "Connection")]
    pub haproxy_protocol: bool,
    #[clic(help_heading = "Connection")]
    pub interface: Option<String>,
    #[clic(help_heading = "Connection")]
    pub ip_tos: Option<String>,
    #[clic(short = '4', conflicts_with = "ipv6", help_heading = "Connection")]
    pub ipv4: bool,
    #[clic(short = '6', help_heading = "Connection")]
    pub ipv6: bool,
    #[clic(help_heading = "Connection")]
    pub keepalive_cnt: Option<u32>,
    #[clic(help_heading = "Connection")]
    pub keepalive_time: Option<u64>,
    #[clic(no_negate, help_heading = "Connection")]
    pub no_keepalive: bool,
    #[clic(help_heading = "Connection")]
    pub local_port: Option<String>,
    #[clic(help_heading = "Connection")]
    pub mptcp: bool,
    #[clic(help_heading = "Connection")]
    pub proto: Option<String>,
    #[clic(help_heading = "Connection")]
    pub proto_default: Option<String>,
    #[clic(help_heading = "Connection")]
    pub proto_redir: Option<String>,
    #[clic(default, help_heading = "Connection")]
    pub resolve: Vec<String>,
    #[clic(help_heading = "Connection")]
    pub tcp_fastopen: bool,
    #[clic(help_heading = "Connection")]
    pub tcp_nodelay: bool,
    #[clic(short = 't', default, help_heading = "Connection")]
    pub telnet_option: Vec<String>,
    #[clic(help_heading = "Connection")]
    pub vlan_priority: Option<u8>,

    // Transfer
    #[clic(short = 'a', help_heading = "Transfer")]
    pub append: bool,
    #[clic(short = 'K', default, value_hint = "path", help_heading = "Transfer")]
    pub config: Vec<clic::Path>,
    #[clic(short = 'C', help_heading = "Transfer")]
    pub continue_at: Option<String>,
    #[clic(help_heading = "Transfer")]
    pub crlf: bool,
    #[clic(short = 'q', help_heading = "Transfer")]
    pub disable: bool,
    #[clic(help_heading = "Transfer")]
    pub fail_early: bool,
    #[clic(short = 'g', help_heading = "Transfer")]
    pub globoff: bool,
    #[clic(help_heading = "Transfer")]
    pub ipfs_gateway: Option<String>,
    #[clic(help_heading = "Transfer")]
    pub limit_rate: Option<String>,
    #[clic(help_heading = "Transfer")]
    pub max_filesize: Option<u64>,
    #[clic(short = 'm', help_heading = "Transfer")]
    pub max_time: Option<f64>,
    #[clic(help_heading = "Transfer")]
    pub metalink: bool,
    #[clic(short = 'Z', help_heading = "Transfer")]
    pub parallel: bool,
    #[clic(help_heading = "Transfer")]
    pub parallel_immediate: bool,
    #[clic(help_heading = "Transfer")]
    pub parallel_max: Option<u32>,
    #[clic(short = 'r', help_heading = "Transfer")]
    pub range: Option<String>,
    #[clic(help_heading = "Transfer")]
    pub rate: Option<String>,
    #[clic(help_heading = "Transfer")]
    pub retry: Option<u32>,
    #[clic(help_heading = "Transfer")]
    pub retry_all_errors: bool,
    #[clic(help_heading = "Transfer")]
    pub retry_connrefused: bool,
    #[clic(help_heading = "Transfer")]
    pub retry_delay: Option<u64>,
    #[clic(help_heading = "Transfer")]
    pub retry_max_time: Option<u64>,
    #[clic(short = 'Y', help_heading = "Transfer")]
    pub speed_limit: Option<u64>,
    #[clic(short = 'y', help_heading = "Transfer")]
    pub speed_time: Option<u64>,
    #[clic(help_heading = "Transfer")]
    pub tftp_blksize: Option<u32>,
    #[clic(help_heading = "Transfer")]
    pub tftp_no_options: bool,
    #[clic(short = 'z', help_heading = "Transfer")]
    pub time_cond: Option<String>,
    #[clic(short = 'T', default, value_hint = "path", help_heading = "Transfer")]
    pub upload_file: Vec<clic::Path>,
    #[clic(default, value_hint = "hostname", help_heading = "Transfer")]
    pub url: Vec<String>,
    #[clic(short = 'B', help_heading = "Transfer")]
    pub use_ascii: bool,
    #[clic(default, help_heading = "Transfer")]
    pub variable: BTreeMap<String, String>,

    // Debug
    #[clic(value_hint = "path", help_heading = "Debug")]
    pub libcurl: Option<clic::Path>,
    #[clic(short = 'M', help_heading = "Debug")]
    pub manual: bool,
    #[clic(value_hint = "path", help_heading = "Debug")]
    pub stderr: Option<clic::Path>,
    #[clic(value_hint = "path", help_heading = "Debug")]
    pub trace: Option<clic::Path>,
    #[clic(value_hint = "path", help_heading = "Debug")]
    pub trace_ascii: Option<clic::Path>,
    #[clic(help_heading = "Debug")]
    pub trace_config: Option<String>,
    #[clic(help_heading = "Debug")]
    pub trace_ids: bool,
    #[clic(help_heading = "Debug")]
    pub trace_time: bool,
    #[clic(short = 'v', help_heading = "Debug")]
    pub verbose: bool,

    // Positionals & chained multi-request tail (`-:` / `--next`)
    #[clic(positional, default, value_hint = "hostname")]
    pub urls: Vec<String>,
    #[clic(
        positional,
        trailing,
        trigger = is_curl_next,
        parse_args = parse_curl_next_chain,
        default
    )]
    pub next: Vec<CurlCli>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::famous_clis::support::TempDir;
    use clic::{ErrorKind, Outcome, ParseOptions};

    #[test]
    fn curl_headers_secret_file_dotted_flags_and_help_headings() {
        let tmp = TempDir::new("curl-secret");
        let tok_file = tmp.write("tok.txt", "bearer-xyz\n");

        let Outcome::Run(parsed) = CurlCli::parse_with(
            [
                "-X",
                "post",
                "-H",
                "Content-Type: application/json",
                "-H",
                "Accept: text/plain",
                "-d",
                "{\"ok\":true}",
                "-c",
                "cookies.txt",
                "-K",
                "curl.cfg",
                "-#",
                "--http1.0",
                "--http1.1",
                "--tlsv1.3",
                "--no-keepalive",
                "--variable",
                "host=api.example.com",
                "--token-file",
                tok_file.to_str().unwrap(),
                "https://api.example.com/v1",
            ],
            Vec::<(&str, &str)>::new(),
            ParseOptions::new().with_cwd(tmp.path()),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(parsed.value.request, HttpMethod::Post);
        assert_eq!(
            parsed.value.header,
            ["Content-Type: application/json", "Accept: text/plain"]
        );
        assert_eq!(parsed.value.data, ["{\"ok\":true}"]);
        assert!(parsed.value.progress_bar);
        assert!(parsed.value.http1_0);
        assert!(parsed.value.http1_1);
        assert!(parsed.value.tlsv1_3);
        assert!(parsed.value.no_keepalive);
        assert_eq!(parsed.value.variable["host"], "api.example.com");
        assert_eq!(
            parsed
                .value
                .token
                .as_ref()
                .map(Secret::expose)
                .map(String::as_str),
            Some("bearer-xyz")
        );
        assert_eq!(
            parsed.value.cookie_jar.unwrap().as_path(),
            tmp.path().join("cookies.txt")
        );
        assert_eq!(parsed.value.config.len(), 1);
        assert_eq!(
            parsed.value.config[0].as_path(),
            tmp.path().join("curl.cfg")
        );
        assert_eq!(parsed.value.urls, ["https://api.example.com/v1"]);

        let help = clic::render_help::<CurlCli>();
        for heading in [
            "HTTP:",
            "TLS:",
            "Auth:",
            "Proxy:",
            "FTP/Mail:",
            "Output:",
            "Connection:",
            "Transfer:",
            "Debug:",
        ] {
            assert!(help.contains(heading), "{help}");
        }
        assert!(help.contains("--http1.0"), "{help}");
        assert!(help.contains("--tlsv1.3"), "{help}");
        assert!(help.contains("-#, --progress-bar"), "{help}");
        assert!(help.contains("--clic-config"), "{help}");
        assert!(!help.contains("--no-no-keepalive"), "{help}");

        let Outcome::Exit { stdout: schema, .. } =
            CurlCli::parse_from(["--clic-print-schema"], Vec::<(&str, &str)>::new()).unwrap()
        else {
            panic!("expected Exit");
        };
        assert!(schema.contains("\"$schema\""), "{schema}");

        #[cfg(feature = "completions")]
        for shell in ["bash", "zsh", "fish"] {
            let Outcome::Exit { stdout: comp, .. } =
                CurlCli::parse_from(["--clic-completions", shell], Vec::<(&str, &str)>::new())
                    .unwrap()
            else {
                panic!("expected Exit");
            };
            assert!(!comp.is_empty(), "{shell}");
        }
    }

    #[test]
    fn curl_next_chain_parses_distinct_segments() {
        let Outcome::Run(parsed) = CurlCli::parse_from(
            [
                "-X",
                "get",
                "-H",
                "Accept: application/json",
                "https://a.example.com",
                "--next",
                "-X",
                "post",
                "-d",
                "payload=1",
                "--http1.1",
                "https://b.example.com/submit",
                "-:",
                "-I",
                "-#",
                "--tlsv1.3",
                "https://c.example.com/health",
            ],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };

        assert_eq!(parsed.value.request, HttpMethod::Get);
        assert_eq!(parsed.value.header, ["Accept: application/json"]);
        assert_eq!(parsed.value.urls, ["https://a.example.com"]);
        assert_eq!(parsed.value.next.len(), 2);

        let second = &parsed.value.next[0];
        assert_eq!(second.request, HttpMethod::Post);
        assert_eq!(second.data, ["payload=1"]);
        assert!(second.http1_1);
        assert_eq!(second.urls, ["https://b.example.com/submit"]);

        let third = &parsed.value.next[1];
        assert!(third.head);
        assert!(third.progress_bar);
        assert!(third.tlsv1_3);
        assert_eq!(third.urls, ["https://c.example.com/health"]);
    }

    #[test]
    fn curl_secret_guards_and_relations() {
        let tmp = TempDir::new("curl-guards");
        let tok_file = tmp.write("tok.txt", "from-file\n");

        let cli_err = CurlCli::parse_from(
            ["--token", "leaked", "https://example.com"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap_err();
        assert_eq!(cli_err.kind(), ErrorKind::Operation);

        let both_env = CurlCli::parse_with(
            ["https://example.com"],
            [
                ("CURL_TOKEN", "direct"),
                ("CURL_TOKEN_FILE", tok_file.to_str().unwrap()),
            ],
            ParseOptions::new().with_cwd(tmp.path()),
        )
        .unwrap_err();
        assert_eq!(both_env.kind(), ErrorKind::Usage);

        let redacted_err =
            CurlCli::parse_from(["https://example.com"], [("CURL_TOKEN", "<secret>")]).unwrap_err();
        assert_eq!(redacted_err.kind(), ErrorKind::Validation);

        let mtls_err = CurlCli::parse_from(
            ["--mtls", "--cert", "client.pem", "https://example.com"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap_err();
        assert_eq!(mtls_err.kind(), ErrorKind::Validation);

        let tls_conflict = CurlCli::parse_from(
            ["-k", "--cacert", "ca.pem", "https://example.com"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap_err();
        assert_eq!(tls_conflict.kind(), ErrorKind::Validation);

        let data_head_conflict = CurlCli::parse_from(
            ["-I", "-d", "x=1", "https://example.com"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap_err();
        assert_eq!(data_head_conflict.kind(), ErrorKind::Validation);

        let no_neg_err = CurlCli::parse_from(
            ["--no-no-keepalive", "https://example.com"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap_err();
        assert_eq!(no_neg_err.kind(), ErrorKind::Usage);

        let direct_bad = CurlCli {
            mtls: true,
            cert: Some(clic::Path::from("client.pem")),
            urls: vec!["https://example.com".into()],
            ..Default::default()
        };
        assert_eq!(
            direct_bad.validate().unwrap_err().kind(),
            ErrorKind::Validation
        );
    }
}
