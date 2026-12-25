//! Famous CLI example 2: `curl`.
//! Exercises `Secret<T>` with `secret_file` (`--*-file` and `*_FILE`), custom
//! `redacted`, `BTreeMap` via repeated `KEY=VALUE` flags, sibling and dotted
//! `conflicts_with` / `requires`, `help_heading`, `value_hint = "hostname"`,
//! and `meta(short_config = false)`.

use std::collections::BTreeMap;

use clic::{Clic, Secret};

#[derive(Debug, Default, PartialEq, Clic)]
pub enum HttpMethod {
    #[default]
    Get,
    Post,
    Put,
    Delete,
    Patch,
    Head,
}

#[derive(Debug, Default, PartialEq, Clic)]
pub struct CurlTls {
    #[clic(value_hint = "path")]
    pub cert: Option<clic::Path>,
    #[clic(requires = "cert", value_hint = "path")]
    pub key: Option<clic::Path>,
    pub insecure: bool,
    #[clic(conflicts_with = "insecure", value_hint = "path")]
    pub cacert: Option<clic::Path>,
}

/// URL transfer CLI modeled after `curl`.
#[derive(Debug, PartialEq, Clic)]
#[clic(
    name = "curl",
    version = "8.11.0",
    redacted = "<secret>",
    meta(short_config = false)
)]
pub struct CurlCli {
    #[clic(short = 'X', default = HttpMethod::Get, help_heading = "HTTP")]
    pub request: HttpMethod,
    #[clic(short = 'H', default, help_heading = "HTTP")]
    pub header: BTreeMap<String, String>,
    #[clic(short = 'd', help_heading = "HTTP", conflicts_with = "head_only")]
    pub data: Option<String>,
    #[clic(short = 'I', help_heading = "HTTP")]
    pub head_only: bool,
    #[clic(short = 'c', help_heading = "HTTP", value_hint = "path")]
    pub cookie_jar: Option<clic::Path>,
    #[clic(short = 'L', help_heading = "HTTP")]
    pub location: bool,
    #[clic(env = "CURL_TOKEN", secret_file, help_heading = "Auth")]
    pub token: Option<Secret<String>>,
    #[clic(help_heading = "TLS", requires = "tls.cert", requires = "tls.key")]
    pub mtls: bool,
    #[clic(help_heading = "TLS")]
    pub tls: CurlTls,
    #[clic(positional, value_hint = "hostname", non_empty)]
    pub url: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::famous_clis::support::TempDir;
    use clic::{ErrorKind, Outcome, ParseOptions};

    #[test]
    fn curl_headers_secret_file_and_help_headings() {
        let tmp = TempDir::new("curl-secret");
        let tok_file = tmp.write("tok.txt", "bearer-xyz\n");

        let Outcome::Run(parsed) = CurlCli::parse_with(
            [
                "-X",
                "post",
                "-H",
                "Content-Type=application/json",
                "-H",
                "Accept=text/plain",
                "-d",
                "{\"ok\":true}",
                "-c",
                "cookies.txt",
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
        assert_eq!(parsed.value.header["Content-Type"], "application/json");
        assert_eq!(parsed.value.header["Accept"], "text/plain");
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

        let help = clic::render_help::<CurlCli>();
        assert!(help.contains("HTTP:"), "{help}");
        assert!(help.contains("Auth:"), "{help}");
        assert!(help.contains("TLS:"), "{help}");
    }

    #[test]
    fn curl_secret_guards_and_dotted_relations() {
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
            ["--mtls", "--tls.cert", "client.pem", "https://example.com"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap_err();
        assert_eq!(mtls_err.kind(), ErrorKind::Validation);

        let tls_conflict = CurlCli::parse_from(
            [
                "--tls.insecure",
                "--tls.cacert",
                "ca.pem",
                "https://example.com",
            ],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap_err();
        assert_eq!(tls_conflict.kind(), ErrorKind::Validation);

        let direct_bad = CurlCli {
            request: HttpMethod::Get,
            header: BTreeMap::new(),
            data: None,
            head_only: false,
            cookie_jar: None,
            location: false,
            token: None,
            mtls: true,
            tls: CurlTls {
                cert: Some(clic::Path::from("client.pem")),
                key: None,
                insecure: false,
                cacert: None,
            },
            url: "https://example.com".into(),
        };
        assert_eq!(
            direct_bad.validate().unwrap_err().kind(),
            ErrorKind::Validation
        );
    }
}
