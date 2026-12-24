//! Famous CLI example 7: `tar`.
//! Exercises pure CLI mode (`no_config`, `no_env`, automatically freeing `-c`),
//! clustered short flags (`-czvf`), mutually exclusive mode flags
//! (`conflicts_with`), literal `PathBuf`, and lossless non-UTF-8 `OsString`
//! Unix paths.

use std::ffi::OsString;
use std::path::PathBuf;

use clic::Clic;

/// Tape archiver CLI modeled after `tar`.
#[derive(Debug, PartialEq, Clic)]
#[clic(name = "tar", version = "1.35", no_config, no_env)]
pub struct TarCli {
    #[clic(short = 'c', conflicts_with = "extract", conflicts_with = "list")]
    pub create: bool,
    #[clic(short = 'x', conflicts_with = "list")]
    pub extract: bool,
    #[clic(short = 't')]
    pub list: bool,
    #[clic(short = 'z', conflicts_with = "bzip2")]
    pub gzip: bool,
    #[clic(short = 'j')]
    pub bzip2: bool,
    #[clic(short = 'v', count)]
    pub verbose: u8,
    #[clic(short = 'f', value_hint = "path")]
    pub file: Option<PathBuf>,
    #[clic(short = 'C', value_hint = "dir")]
    pub directory: Option<PathBuf>,
    #[clic(positional, default)]
    pub members: Vec<OsString>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use clic::{ErrorKind, Outcome, ParseOptions};
    use std::os::unix::ffi::OsStringExt;

    #[test]
    fn tar_clustered_flags_literal_pathbuf_and_non_utf8_members() {
        let non_utf8 = OsString::from_vec(b"raw-\xff-entry.bin".to_vec());
        let args = vec![
            OsString::from("-czvvf"),
            OsString::from("rel/archive.tar.gz"),
            OsString::from("-C"),
            OsString::from("out"),
            OsString::from("src"),
            non_utf8.clone(),
        ];

        let Outcome::Run(parsed) = TarCli::parse_with(
            args,
            [("TAR_CREATE", "false"), ("TAR_VERBOSE", "9")],
            ParseOptions::new().with_cwd("/unrelated/cwd"),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert!(parsed.value.create);
        assert!(parsed.value.gzip);
        assert_eq!(parsed.value.verbose, 2);
        assert_eq!(parsed.value.file, Some(PathBuf::from("rel/archive.tar.gz")));
        assert_eq!(parsed.value.directory, Some(PathBuf::from("out")));
        assert_eq!(parsed.value.members, [OsString::from("src"), non_utf8]);
        assert!(parsed.warnings.is_empty());
    }

    #[test]
    fn tar_rejects_conflicting_modes_and_disabled_config_flag() {
        let mode_err = TarCli::parse_from(["-c", "-x"], Vec::<(&str, &str)>::new()).unwrap_err();
        assert_eq!(mode_err.kind(), ErrorKind::Validation);

        let comp_err =
            TarCli::parse_from(["-c", "-z", "-j"], Vec::<(&str, &str)>::new()).unwrap_err();
        assert_eq!(comp_err.kind(), ErrorKind::Validation);

        let cfg_err =
            TarCli::parse_from(["--config", "a.toml"], Vec::<(&str, &str)>::new()).unwrap_err();
        assert_eq!(cfg_err.kind(), ErrorKind::Usage);
    }
}
