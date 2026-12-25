//! Famous CLI example 8: `dd`.
//! Exercises `overrides = "bare"` (all user options passed as `key=value`,
//! reserving `--...` strictly for built-in meta-flags), custom `#[clic(parse)]`
//! byte-size parser, `delimiter = ','` on unit-enum lists, and `no_config` /
//! `no_env`.

use std::path::PathBuf;

use clic::Clic;

#[derive(Debug, PartialEq, Clic)]
pub enum DdConv {
    Ascii,
    Ebcdic,
    Sync,
    Noerror,
    Notrunc,
    Fsync,
}

fn parse_byte_size(raw: &str) -> Result<u64, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("byte size must not be empty".to_owned());
    }
    let (digits, mult): (&str, u64) = if let Some(n) = trimmed.strip_suffix("kB") {
        (n, 1_000)
    } else if let Some(n) = trimmed.strip_suffix("MB") {
        (n, 1_000_000)
    } else if let Some(n) = trimmed.strip_suffix('K') {
        (n, 1024)
    } else if let Some(n) = trimmed.strip_suffix('M') {
        (n, 1024 * 1024)
    } else if let Some(n) = trimmed.strip_suffix('G') {
        (n, 1024 * 1024 * 1024)
    } else {
        (trimmed, 1)
    };
    let base: u64 = digits
        .parse()
        .map_err(|_| format!("invalid byte size `{raw}`"))?;
    base.checked_mul(mult)
        .ok_or_else(|| format!("byte size `{raw}` overflows u64"))
}

fn nonzero_bs(n: &u64) -> Result<(), String> {
    if *n == 0 {
        return Err("block size must be at least 1 byte".to_owned());
    }
    Ok(())
}

/// Block-copy CLI modeled after `dd`.
#[derive(Debug, PartialEq, Clic)]
#[clic(name = "dd", version = "9.5", overrides = "bare", no_config, no_env)]
pub struct DdCli {
    #[clic(value_hint = "path")]
    pub r#if: Option<PathBuf>,
    #[clic(long = "of", value_hint = "path")]
    pub output: Option<PathBuf>,
    #[clic(default = 512, parse = parse_byte_size, validate = nonzero_bs)]
    pub bs: u64,
    #[clic(min = 0)]
    pub count: Option<u64>,
    #[clic(default = 0)]
    pub skip: u64,
    #[clic(default = 0)]
    pub seek: u64,
    #[clic(delimiter = ',', default)]
    pub conv: Vec<DdConv>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use clic::{ErrorKind, Outcome};

    #[test]
    fn dd_bare_overrides_custom_byte_size_and_enum_delimiter() {
        let Outcome::Run(parsed) = DdCli::parse_from(
            [
                "if=/dev/zero",
                "of=/tmp/image.bin",
                "bs=4M",
                "count=10",
                "conv=sync,noerror",
            ],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(parsed.value.r#if, Some(PathBuf::from("/dev/zero")));
        assert_eq!(parsed.value.output, Some(PathBuf::from("/tmp/image.bin")));
        assert_eq!(parsed.value.bs, 4 * 1024 * 1024);
        assert_eq!(parsed.value.count, Some(10));
        assert_eq!(parsed.value.conv, [DdConv::Sync, DdConv::Noerror]);

        let Outcome::Exit { stdout, code, .. } =
            DdCli::parse_from(["--version"], Vec::<(&str, &str)>::new()).unwrap()
        else {
            panic!("expected Exit");
        };
        assert_eq!(code, 0);
        assert_eq!(stdout, "dd 9.5\n");

        let help = clic::render_help::<DdCli>();
        assert!(
            help.contains("possible values: ascii, ebcdic, sync, noerror, notrunc, fsync"),
            "{help}"
        );
        assert!(!help.contains("--print-config"), "{help}");
    }

    #[test]
    fn dd_rejects_posix_user_flags_and_invalid_sizes() {
        let flag_err = DdCli::parse_from(["--bs=4M"], Vec::<(&str, &str)>::new()).unwrap_err();
        assert_eq!(flag_err.kind(), ErrorKind::Usage);

        let zero_err = DdCli::parse_from(["bs=0"], Vec::<(&str, &str)>::new()).unwrap_err();
        assert_eq!(zero_err.kind(), ErrorKind::Validation);

        let bad_unit = DdCli::parse_from(["bs=4TB"], Vec::<(&str, &str)>::new()).unwrap_err();
        assert_eq!(bad_unit.kind(), ErrorKind::Deserialize);
    }
}
