//! Famous CLI example 17: `rsync`.
//! Exercises `meta(prefix = "clic", short_config = false, short_help = false)`
//! (freeing `-h` for `--human-readable` and `-c` for `--checksum`), ordered
//! positionals, `count` (`-v`), 3-way `conflicts_with`, `delimiter = ','`,
//! and `value_hint = "path"`.

use std::collections::BTreeMap;

use clic::Clic;

/// File synchronization CLI modeled after `rsync`.
#[derive(Debug, PartialEq, Clic)]
#[clic(
    name = "rsync",
    version = "3.3.0",
    meta(prefix = "clic", short_config = false, short_help = false)
)]
pub struct RsyncCli {
    #[clic(short = 'a')]
    pub archive: bool,
    #[clic(short = 'v', count)]
    pub verbose: u8,
    #[clic(short = 'z')]
    pub compress: bool,
    #[clic(short = 'h')]
    pub human_readable: bool,
    #[clic(short = 'c')]
    pub checksum: bool,
    #[clic(conflicts_with = "delete_during", conflicts_with = "delete_after")]
    pub delete_before: bool,
    #[clic(conflicts_with = "delete_after")]
    pub delete_during: bool,
    pub delete_after: bool,
    #[clic(delimiter = ',', default)]
    pub info: Vec<String>,
    #[clic(default)]
    pub filters: BTreeMap<String, String>,
    #[clic(positional, value_hint = "path")]
    pub source: clic::Path,
    #[clic(positional, value_hint = "path")]
    pub dest: clic::Path,
}

#[cfg(test)]
mod tests {
    use super::*;
    use clic::{ErrorKind, Outcome};

    #[test]
    fn rsync_freed_short_h_and_c_clustered_flags_and_positionals() {
        let Outcome::Run(parsed) = RsyncCli::parse_from(
            [
                "-avvhzc",
                "--delete-during",
                "--info",
                "progress2,stats1",
                "src/",
                "backup/dst/",
            ],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert!(parsed.value.archive);
        assert_eq!(parsed.value.verbose, 2);
        assert!(parsed.value.human_readable);
        assert!(parsed.value.compress);
        assert!(parsed.value.checksum);
        assert!(parsed.value.delete_during);
        assert_eq!(parsed.value.info, ["progress2", "stats1"]);

        let Outcome::Exit { stdout, code, .. } =
            RsyncCli::parse_from(["--help"], Vec::<(&str, &str)>::new()).unwrap()
        else {
            panic!("expected Exit");
        };
        assert_eq!(code, 0);
        assert!(stdout.contains("-h, --human-readable"), "{stdout}");
        assert!(stdout.contains("-c, --checksum"), "{stdout}");
        assert!(stdout.contains("--clic-print-config"), "{stdout}");
    }

    #[test]
    fn rsync_rejects_conflicting_delete_modes() {
        let err = RsyncCli::parse_from(
            ["--delete-before", "--delete-after", "a", "b"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Validation);
    }
}
