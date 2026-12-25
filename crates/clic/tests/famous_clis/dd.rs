//! Famous CLI example 8: GNU coreutils `dd` 9.5.
//! Exercises `overrides = "bare"` (all operands passed as `key=value`,
//! reserving `--...` strictly for built-in meta-flags), bare-mode `alias`
//! (`iseek`/`oseek`), custom `#[clic(parse)]` GNU multiplicative size and
//! byte-count parsers, `delimiter = ','` on unit-enum lists with explicit
//! variant names, and `no_config` / `no_env`.

use std::path::PathBuf;

use clic::Clic;

/// Conversion symbols accepted by `conv=CONVS`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Clic)]
pub enum DdConv {
    Ascii,
    Ebcdic,
    Ibm,
    Block,
    Unblock,
    Lcase,
    Ucase,
    Sparse,
    Swab,
    Sync,
    Excl,
    Nocreat,
    Notrunc,
    Noerror,
    Fdatasync,
    Fsync,
}

/// Input flags accepted by `iflag=FLAGS`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Clic)]
pub enum DdIflag {
    Append,
    Direct,
    Directory,
    Dsync,
    Sync,
    Fullblock,
    Nonblock,
    Noatime,
    Nocache,
    Noctty,
    Nofollow,
    #[clic(name = "count_bytes")]
    CountBytes,
    #[clic(name = "skip_bytes")]
    SkipBytes,
}

/// Output flags accepted by `oflag=FLAGS`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Clic)]
pub enum DdOflag {
    Append,
    Direct,
    Directory,
    Dsync,
    Sync,
    Nonblock,
    Noatime,
    Nocache,
    Noctty,
    Nofollow,
    #[clic(name = "seek_bytes")]
    SeekBytes,
}

/// Transfer status verbosity accepted by `status=LEVEL`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Clic)]
pub enum DdStatus {
    None,
    Noxfer,
    Progress,
}

/// Parsed `count`, `skip`, or `seek` quantity, distinguishing block counts from
/// byte counts selected by a trailing `B` suffix.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct DdCount {
    pub value: u64,
    pub bytes: bool,
}

const KIB: u64 = 1024;
const MIB: u64 = KIB * 1024;
const GIB: u64 = MIB * 1024;
const TIB: u64 = GIB * 1024;
const PIB: u64 = TIB * 1024;
const EIB: u64 = PIB * 1024;

const KB: u64 = 1_000;
const MB: u64 = KB * 1_000;
const GB: u64 = MB * 1_000;
const TB: u64 = GB * 1_000;
const PB: u64 = TB * 1_000;
const EB: u64 = PB * 1_000;

/// Suffixes that already end in `'B'` and therefore also mark byte units on
/// `count`/`skip`/`seek`.
const BYTE_UNIT_SUFFIXES: &[(&str, u64)] = &[
    ("KiB", KIB),
    ("MiB", MIB),
    ("GiB", GIB),
    ("TiB", TIB),
    ("PiB", PIB),
    ("EiB", EIB),
    ("kB", KB),
    ("MB", MB),
    ("GB", GB),
    ("TB", TB),
    ("PB", PB),
    ("EB", EB),
];

/// Non-`B`-terminated GNU multiplicative suffixes.
const PLAIN_SUFFIXES: &[(&str, u64)] = &[
    ("xM", MIB),
    ("c", 1),
    ("w", 2),
    ("b", 512),
    ("K", KIB),
    ("M", MIB),
    ("G", GIB),
    ("T", TIB),
    ("P", PIB),
    ("E", EIB),
];

fn split_size_suffix(raw: &str) -> (&str, u64) {
    for &(sfx, mult) in BYTE_UNIT_SUFFIXES.iter().chain(PLAIN_SUFFIXES.iter()) {
        if let Some(digits) = raw.strip_suffix(sfx) {
            return (digits, mult);
        }
    }
    (raw, 1)
}

fn parse_size_factor(raw: &str, full: &str) -> Result<u64, String> {
    let (digits, mult) = split_size_suffix(raw);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!("invalid byte size `{full}`"));
    }
    let base: u64 = digits
        .parse()
        .map_err(|_| format!("byte size `{full}` overflows u64"))?;
    base.checked_mul(mult)
        .ok_or_else(|| format!("byte size `{full}` overflows u64"))
}

fn parse_byte_size(raw: &str) -> Result<u64, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("byte size must not be empty".to_owned());
    }
    if trimmed.ends_with("xM") {
        return parse_size_factor(trimmed, raw);
    }
    let mut acc: u64 = 1;
    for part in trimmed.split('x') {
        let factor = parse_size_factor(part, raw)?;
        acc = acc
            .checked_mul(factor)
            .ok_or_else(|| format!("byte size `{raw}` overflows u64"))?;
    }
    Ok(acc)
}

fn parse_dd_count(raw: &str) -> Result<DdCount, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("count must not be empty".to_owned());
    }
    if BYTE_UNIT_SUFFIXES
        .iter()
        .any(|(sfx, _)| trimmed.ends_with(sfx))
    {
        return Ok(DdCount {
            value: parse_byte_size(trimmed)?,
            bytes: true,
        });
    }
    if let Some(without_b) = trimmed.strip_suffix('B') {
        if without_b.ends_with('B') {
            return Err(format!("invalid count `{raw}`"));
        }
        return Ok(DdCount {
            value: parse_byte_size(without_b)?,
            bytes: true,
        });
    }
    Ok(DdCount {
        value: parse_byte_size(trimmed)?,
        bytes: false,
    })
}

fn nonzero_bs(n: &u64) -> Result<(), String> {
    if *n == 0 {
        return Err("block size must be at least 1 byte".to_owned());
    }
    Ok(())
}

fn nonzero_opt_bs(n: &Option<u64>) -> Result<(), String> {
    if let Some(v) = n {
        nonzero_bs(v)?;
    }
    Ok(())
}

/// Block-copy CLI modeled after GNU coreutils `dd` 9.5.
#[derive(Debug, PartialEq, Clic)]
#[clic(name = "dd", version = "9.5", overrides = "bare", no_config, no_env)]
pub struct DdCli {
    /// Read from FILE instead of stdin
    #[clic(value_hint = "path")]
    pub r#if: Option<PathBuf>,
    /// Write to FILE instead of stdout
    #[clic(long = "of", value_hint = "path")]
    pub output: Option<PathBuf>,
    /// Read up to BYTES bytes at a time
    #[clic(default = 512, parse = parse_byte_size, validate = nonzero_bs)]
    pub ibs: u64,
    /// Write BYTES bytes at a time
    #[clic(default = 512, parse = parse_byte_size, validate = nonzero_bs)]
    pub obs: u64,
    /// Read and write up to BYTES bytes at a time; overrides ibs and obs
    #[clic(parse = parse_byte_size, validate = nonzero_opt_bs)]
    pub bs: Option<u64>,
    /// Convert BYTES bytes at a time
    #[clic(parse = parse_byte_size, validate = nonzero_opt_bs)]
    pub cbs: Option<u64>,
    /// Skip N ibs-sized input blocks (or bytes with trailing B)
    #[clic(alias = "iseek", default, parse = parse_dd_count)]
    pub skip: DdCount,
    /// Skip N obs-sized output blocks (or bytes with trailing B)
    #[clic(alias = "oseek", default, parse = parse_dd_count)]
    pub seek: DdCount,
    /// Copy only N input blocks (or bytes with trailing B)
    #[clic(parse = parse_dd_count)]
    pub count: Option<DdCount>,
    /// Convert the file as per the comma-separated symbol list
    #[clic(delimiter = ',', default)]
    pub conv: Vec<DdConv>,
    /// Read as per the comma-separated symbol list
    #[clic(delimiter = ',', default)]
    pub iflag: Vec<DdIflag>,
    /// Write as per the comma-separated symbol list
    #[clic(delimiter = ',', default)]
    pub oflag: Vec<DdOflag>,
    /// Level of transfer information to print to stderr
    pub status: Option<DdStatus>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use clic::{ErrorKind, Outcome};

    #[test]
    fn dd_bare_overrides_aliases_enums_and_byte_counts() {
        let Outcome::Run(parsed) = DdCli::parse_from(
            [
                "if=/dev/zero",
                "of=/tmp/image.bin",
                "ibs=4K",
                "obs=8KiB",
                "bs=4M",
                "cbs=512c",
                "iseek=16B",
                "oseek=2MiB",
                "count=10kB",
                "conv=ascii,ebcdic,ibm,block,unblock,lcase,ucase,sparse,swab,sync,excl,nocreat,notrunc,noerror,fdatasync,fsync",
                "iflag=append,direct,directory,dsync,sync,fullblock,nonblock,noatime,nocache,noctty,nofollow,count_bytes,skip_bytes",
                "oflag=append,direct,directory,dsync,sync,nonblock,noatime,nocache,noctty,nofollow,seek_bytes",
                "status=progress",
            ],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        let v = parsed.value;
        assert_eq!(v.r#if, Some(PathBuf::from("/dev/zero")));
        assert_eq!(v.output, Some(PathBuf::from("/tmp/image.bin")));
        assert_eq!(v.ibs, 4 * KIB);
        assert_eq!(v.obs, 8 * KIB);
        assert_eq!(v.bs, Some(4 * MIB));
        assert_eq!(v.cbs, Some(512));
        assert_eq!(
            v.skip,
            DdCount {
                value: 16,
                bytes: true,
            }
        );
        assert_eq!(
            v.seek,
            DdCount {
                value: 2 * MIB,
                bytes: true,
            }
        );
        assert_eq!(
            v.count,
            Some(DdCount {
                value: 10 * KB,
                bytes: true,
            })
        );
        assert_eq!(v.conv.len(), 16);
        assert_eq!(v.conv[0], DdConv::Ascii);
        assert_eq!(v.conv[15], DdConv::Fsync);
        assert_eq!(v.iflag.len(), 13);
        assert_eq!(v.iflag[5], DdIflag::Fullblock);
        assert_eq!(v.iflag[11], DdIflag::CountBytes);
        assert_eq!(v.iflag[12], DdIflag::SkipBytes);
        assert_eq!(v.oflag.len(), 11);
        assert_eq!(v.oflag[10], DdOflag::SeekBytes);
        assert_eq!(v.status, Some(DdStatus::Progress));

        let Outcome::Exit { stdout, code, .. } =
            DdCli::parse_from(["--version"], Vec::<(&str, &str)>::new()).unwrap()
        else {
            panic!("expected Exit");
        };
        assert_eq!(code, 0);
        assert_eq!(stdout, "dd 9.5\n");

        let help = clic::render_help::<DdCli>();
        assert!(help.contains("aliases: iseek"), "{help}");
        assert!(help.contains("aliases: oseek"), "{help}");
        assert!(
            help.contains("possible values: none, noxfer, progress"),
            "{help}"
        );
        assert!(help.contains("count_bytes"), "{help}");
        assert!(help.contains("seek_bytes"), "{help}");
        assert!(!help.contains("--print-config"), "{help}");
    }

    #[test]
    fn dd_parses_all_gnu_size_suffixes_and_status_variants() {
        let cases: &[(&str, u64)] = &[
            ("10", 10),
            ("10c", 10),
            ("3w", 6),
            ("2b", 1024),
            ("3kB", 3 * KB),
            ("3K", 3 * KIB),
            ("3KiB", 3 * KIB),
            ("2MB", 2 * MB),
            ("2M", 2 * MIB),
            ("2MiB", 2 * MIB),
            ("2xM", 2 * MIB),
            ("4GB", 4 * GB),
            ("4G", 4 * GIB),
            ("4GiB", 4 * GIB),
            ("5TB", 5 * TB),
            ("5T", 5 * TIB),
            ("5TiB", 5 * TIB),
            ("6PB", 6 * PB),
            ("6P", 6 * PIB),
            ("6PiB", 6 * PIB),
            ("7EB", 7 * EB),
            ("7E", 7 * EIB),
            ("7EiB", 7 * EIB),
            ("2x4K", 8 * KIB),
        ];
        for &(raw, expected) in cases {
            let arg = format!("bs={raw}");
            let Outcome::Run(p) = DdCli::parse_from([arg.as_str()], Vec::<(&str, &str)>::new())
                .unwrap_or_else(|e| panic!("failed to parse {arg}: {e}"))
            else {
                panic!("expected Run");
            };
            assert_eq!(p.value.bs, Some(expected), "suffix {raw}");
        }

        let Outcome::Run(block_counts) = DdCli::parse_from(
            ["count=4K", "skip=2", "seek=3xM", "status=noxfer"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(
            block_counts.value.count,
            Some(DdCount {
                value: 4 * KIB,
                bytes: false,
            })
        );
        assert_eq!(
            block_counts.value.skip,
            DdCount {
                value: 2,
                bytes: false,
            }
        );
        assert_eq!(
            block_counts.value.seek,
            DdCount {
                value: 3 * MIB,
                bytes: false,
            }
        );
        assert_eq!(block_counts.value.status, Some(DdStatus::Noxfer));

        let Outcome::Run(status_none) =
            DdCli::parse_from(["status=none"], Vec::<(&str, &str)>::new()).unwrap()
        else {
            panic!("expected Run");
        };
        assert_eq!(status_none.value.status, Some(DdStatus::None));
    }

    #[test]
    fn dd_rejects_posix_flags_zero_block_sizes_overflows_and_bad_suffixes() {
        let flag_err = DdCli::parse_from(["--bs=4M"], Vec::<(&str, &str)>::new()).unwrap_err();
        assert_eq!(flag_err.kind(), ErrorKind::Usage);

        for zero_arg in ["bs=0", "ibs=0", "obs=0", "cbs=0"] {
            let err = DdCli::parse_from([zero_arg], Vec::<(&str, &str)>::new()).unwrap_err();
            assert_eq!(err.kind(), ErrorKind::Validation, "{zero_arg}: {err}");
        }

        for bad in [
            "bs=4ZB",
            "bs=-4M",
            "bs=M",
            "bs=16E",
            "bs=19EB",
            "count=1KiBB",
            "count=10BB",
            "oflag=fullblock",
            "iflag=seek_bytes",
            "status=verbose",
        ] {
            let err = DdCli::parse_from([bad], Vec::<(&str, &str)>::new()).unwrap_err();
            assert_eq!(err.kind(), ErrorKind::Deserialize, "{bad}: {err}");
        }
    }
}
