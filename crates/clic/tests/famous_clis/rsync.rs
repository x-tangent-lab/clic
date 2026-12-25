//! Famous CLI example 17: `rsync` 3.3.0.
//! Exercises the full ~140-flag `rsync` surface, `meta(prefix = "clic",
//! short_config = false, short_help = false)` (freeing `-h` for
//! `--human-readable` and `-c` for `--checksum`), punctuation short flag `-@`,
//! digit short flags `-0`/`-4`/`-6`/`-8`, aliases (`--del`, `--protect-args`,
//! `--ignore-non-existing`), `count` flags (`-v`, `-h`, `-y`, `-F`), 4-way
//! delete-timing `conflicts_with`, `delimiter = ','`, `BTreeMap` filters, and
//! variadic `min_len = 1` path positionals.

use std::collections::BTreeMap;

use clic::Clic;

/// File synchronization CLI modeled after `rsync` 3.3.0.
#[derive(Debug, PartialEq, Clic)]
#[clic(
    name = "rsync",
    version = "3.3.0",
    meta(prefix = "clic", short_config = false, short_help = false)
)]
pub struct RsyncCli {
    // Verbosity and diagnostics
    #[clic(short = 'v', count, help_heading = "Diagnostics")]
    pub verbose: u8,
    #[clic(short = 'q', help_heading = "Diagnostics")]
    pub quiet: bool,
    #[clic(no_negate, help_heading = "Diagnostics")]
    pub no_motd: bool,
    #[clic(delimiter = ',', default, help_heading = "Diagnostics")]
    pub info: Vec<String>,
    #[clic(delimiter = ',', default, help_heading = "Diagnostics")]
    pub debug: Vec<String>,
    #[clic(help_heading = "Diagnostics")]
    pub stderr: Option<String>,
    #[clic(help_heading = "Diagnostics")]
    pub msgs2stderr: bool,
    #[clic(help_heading = "Diagnostics")]
    pub stats: bool,
    #[clic(short = '8', long = "8-bit-output", help_heading = "Diagnostics")]
    pub eight_bit_output: bool,
    #[clic(short = 'h', count, help_heading = "Diagnostics")]
    pub human_readable: u8,
    #[clic(help_heading = "Diagnostics")]
    pub progress: bool,
    #[clic(short = 'P', help_heading = "Diagnostics")]
    pub partial_progress: bool,
    #[clic(short = 'i', help_heading = "Diagnostics")]
    pub itemize_changes: bool,
    #[clic(help_heading = "Diagnostics")]
    pub out_format: Option<String>,
    #[clic(value_hint = "path", help_heading = "Diagnostics")]
    pub log_file: Option<clic::Path>,
    #[clic(help_heading = "Diagnostics")]
    pub log_file_format: Option<String>,

    // Transfer modes and attributes
    #[clic(short = 'c', help_heading = "Transfer")]
    pub checksum: bool,
    #[clic(short = 'a', help_heading = "Transfer")]
    pub archive: bool,
    #[clic(short = 'r', help_heading = "Transfer")]
    pub recursive: bool,
    #[clic(short = 'R', help_heading = "Transfer")]
    pub relative: bool,
    #[clic(default = true, help_heading = "Transfer")]
    pub implied_dirs: bool,
    #[clic(short = 'b', help_heading = "Transfer")]
    pub backup: bool,
    #[clic(value_hint = "dir", help_heading = "Transfer")]
    pub backup_dir: Option<clic::Path>,
    #[clic(help_heading = "Transfer")]
    pub suffix: Option<String>,
    #[clic(short = 'u', help_heading = "Transfer")]
    pub update: bool,
    #[clic(help_heading = "Transfer")]
    pub inplace: bool,
    #[clic(help_heading = "Transfer")]
    pub append: bool,
    #[clic(help_heading = "Transfer")]
    pub append_verify: bool,
    #[clic(short = 'd', help_heading = "Transfer")]
    pub dirs: bool,
    #[clic(alias = "old-d", help_heading = "Transfer")]
    pub old_dirs: bool,
    #[clic(help_heading = "Transfer")]
    pub mkpath: bool,
    #[clic(short = 'l', help_heading = "Transfer")]
    pub links: bool,
    #[clic(short = 'L', help_heading = "Transfer")]
    pub copy_links: bool,
    #[clic(help_heading = "Transfer")]
    pub copy_unsafe_links: bool,
    #[clic(help_heading = "Transfer")]
    pub safe_links: bool,
    #[clic(help_heading = "Transfer")]
    pub munge_links: bool,
    #[clic(short = 'k', help_heading = "Transfer")]
    pub copy_dirlinks: bool,
    #[clic(short = 'K', help_heading = "Transfer")]
    pub keep_dirlinks: bool,
    #[clic(short = 'H', help_heading = "Transfer")]
    pub hard_links: bool,
    #[clic(short = 'p', help_heading = "Transfer")]
    pub perms: bool,
    #[clic(short = 'E', help_heading = "Transfer")]
    pub executability: bool,
    #[clic(delimiter = ',', default, help_heading = "Transfer")]
    pub chmod: Vec<String>,
    #[clic(short = 'A', help_heading = "Transfer")]
    pub acls: bool,
    #[clic(short = 'X', help_heading = "Transfer")]
    pub xattrs: bool,
    #[clic(short = 'o', help_heading = "Transfer")]
    pub owner: bool,
    #[clic(short = 'g', help_heading = "Transfer")]
    pub group: bool,
    #[clic(help_heading = "Transfer")]
    pub devices: bool,
    #[clic(help_heading = "Transfer")]
    pub copy_devices: bool,
    #[clic(help_heading = "Transfer")]
    pub write_devices: bool,
    #[clic(help_heading = "Transfer")]
    pub specials: bool,
    #[clic(short = 'D', help_heading = "Transfer")]
    pub devices_and_specials: bool,
    #[clic(short = 't', help_heading = "Transfer")]
    pub times: bool,
    #[clic(short = '@', help_heading = "Transfer")]
    pub modify_window: Option<u64>,
    #[clic(short = 'O', help_heading = "Transfer")]
    pub omit_dir_times: bool,
    #[clic(short = 'J', help_heading = "Transfer")]
    pub omit_link_times: bool,
    #[clic(short = 'N', help_heading = "Transfer")]
    pub crtimes: bool,
    #[clic(help_heading = "Transfer")]
    pub open_noatime: bool,
    #[clic(long = "super", help_heading = "Transfer")]
    pub super_user: bool,
    #[clic(help_heading = "Transfer")]
    pub fake_super: bool,
    #[clic(short = 'S', help_heading = "Transfer")]
    pub sparse: bool,
    #[clic(help_heading = "Transfer")]
    pub preallocate: bool,
    #[clic(short = 'n', help_heading = "Transfer")]
    pub dry_run: bool,
    #[clic(short = 'W', help_heading = "Transfer")]
    pub whole_file: bool,
    #[clic(help_heading = "Transfer")]
    pub checksum_choice: Option<String>,
    #[clic(short = 'x', help_heading = "Transfer")]
    pub one_file_system: bool,
    #[clic(short = 'B', help_heading = "Transfer")]
    pub block_size: Option<u64>,
    #[clic(short = 'e', value_hint = "command", help_heading = "Transfer")]
    pub rsh: Option<String>,
    #[clic(value_hint = "command", help_heading = "Transfer")]
    pub rsync_path: Option<String>,

    // Deletion and file lifecycle
    #[clic(alias = "ignore-non-existing", help_heading = "Deletion")]
    pub existing: bool,
    #[clic(help_heading = "Deletion")]
    pub ignore_existing: bool,
    #[clic(help_heading = "Deletion")]
    pub remove_source_files: bool,
    #[clic(help_heading = "Deletion")]
    pub delete: bool,
    #[clic(
        conflicts_with = "delete_during",
        conflicts_with = "delete_delay",
        conflicts_with = "delete_after",
        help_heading = "Deletion"
    )]
    pub delete_before: bool,
    #[clic(
        alias = "del",
        conflicts_with = "delete_delay",
        conflicts_with = "delete_after",
        help_heading = "Deletion"
    )]
    pub delete_during: bool,
    #[clic(conflicts_with = "delete_after", help_heading = "Deletion")]
    pub delete_delay: bool,
    #[clic(help_heading = "Deletion")]
    pub delete_after: bool,
    #[clic(help_heading = "Deletion")]
    pub delete_excluded: bool,
    #[clic(help_heading = "Deletion")]
    pub ignore_missing_args: bool,
    #[clic(help_heading = "Deletion")]
    pub delete_missing_args: bool,
    #[clic(help_heading = "Deletion")]
    pub ignore_errors: bool,
    #[clic(help_heading = "Deletion")]
    pub force: bool,
    #[clic(help_heading = "Deletion")]
    pub max_delete: Option<u64>,
    #[clic(help_heading = "Deletion")]
    pub max_size: Option<String>,
    #[clic(help_heading = "Deletion")]
    pub min_size: Option<String>,
    #[clic(help_heading = "Deletion")]
    pub max_alloc: Option<String>,
    #[clic(help_heading = "Deletion")]
    pub partial: bool,
    #[clic(value_hint = "dir", help_heading = "Deletion")]
    pub partial_dir: Option<clic::Path>,
    #[clic(help_heading = "Deletion")]
    pub delay_updates: bool,
    #[clic(short = 'm', help_heading = "Deletion")]
    pub prune_empty_dirs: bool,

    // Ownership, delta, and compression
    #[clic(help_heading = "Delta & Compression")]
    pub numeric_ids: bool,
    #[clic(help_heading = "Delta & Compression")]
    pub usermap: Option<String>,
    #[clic(help_heading = "Delta & Compression")]
    pub groupmap: Option<String>,
    #[clic(help_heading = "Delta & Compression")]
    pub chown: Option<String>,
    #[clic(short = 'I', help_heading = "Delta & Compression")]
    pub ignore_times: bool,
    #[clic(short = 'M', default, help_heading = "Delta & Compression")]
    pub remote_option: Vec<String>,
    #[clic(help_heading = "Delta & Compression")]
    pub size_only: bool,
    #[clic(short = 'T', value_hint = "dir", help_heading = "Delta & Compression")]
    pub temp_dir: Option<clic::Path>,
    #[clic(short = 'y', count, help_heading = "Delta & Compression")]
    pub fuzzy: u8,
    #[clic(default, value_hint = "dir", help_heading = "Delta & Compression")]
    pub compare_dest: Vec<clic::Path>,
    #[clic(default, value_hint = "dir", help_heading = "Delta & Compression")]
    pub copy_dest: Vec<clic::Path>,
    #[clic(default, value_hint = "dir", help_heading = "Delta & Compression")]
    pub link_dest: Vec<clic::Path>,
    #[clic(short = 'z', help_heading = "Delta & Compression")]
    pub compress: bool,
    #[clic(alias = "zc", help_heading = "Delta & Compression")]
    pub compress_choice: Option<String>,
    #[clic(alias = "zl", help_heading = "Delta & Compression")]
    pub compress_level: Option<u8>,
    #[clic(help_heading = "Delta & Compression")]
    pub skip_compress: Option<String>,

    // Filtering
    #[clic(short = 'C', help_heading = "Filtering")]
    pub cvs_exclude: bool,
    #[clic(short = 'f', default, help_heading = "Filtering")]
    pub filter: Vec<String>,
    #[clic(short = 'F', count, help_heading = "Filtering")]
    pub filter_rule: u8,
    #[clic(default, help_heading = "Filtering")]
    pub exclude: Vec<String>,
    #[clic(default, value_hint = "path", help_heading = "Filtering")]
    pub exclude_from: Vec<clic::Path>,
    #[clic(default, help_heading = "Filtering")]
    pub include: Vec<String>,
    #[clic(default, value_hint = "path", help_heading = "Filtering")]
    pub include_from: Vec<clic::Path>,
    #[clic(value_hint = "path", help_heading = "Filtering")]
    pub files_from: Option<clic::Path>,
    #[clic(short = '0', help_heading = "Filtering")]
    pub from0: bool,
    #[clic(default, help_heading = "Filtering")]
    pub filters: BTreeMap<String, String>,

    // Network, batching, and limits
    #[clic(short = 's', alias = "protect-args", help_heading = "Network & Batch")]
    pub secluded_args: bool,
    #[clic(help_heading = "Network & Batch")]
    pub trust_sender: bool,
    #[clic(help_heading = "Network & Batch")]
    pub copy_as: Option<String>,
    #[clic(help_heading = "Network & Batch")]
    pub address: Option<String>,
    #[clic(help_heading = "Network & Batch")]
    pub port: Option<u16>,
    #[clic(help_heading = "Network & Batch")]
    pub sockopts: Option<String>,
    #[clic(help_heading = "Network & Batch")]
    pub blocking_io: bool,
    #[clic(help_heading = "Network & Batch")]
    pub outbuf: Option<String>,
    #[clic(help_heading = "Network & Batch")]
    pub timeout: Option<u64>,
    #[clic(help_heading = "Network & Batch")]
    pub contimeout: Option<u64>,
    #[clic(value_hint = "path", help_heading = "Network & Batch")]
    pub password_file: Option<clic::Path>,
    #[clic(value_hint = "path", help_heading = "Network & Batch")]
    pub early_input: Option<clic::Path>,
    #[clic(help_heading = "Network & Batch")]
    pub list_only: bool,
    #[clic(help_heading = "Network & Batch")]
    pub bwlimit: Option<String>,
    #[clic(help_heading = "Network & Batch")]
    pub stop_at: Option<String>,
    #[clic(help_heading = "Network & Batch")]
    pub time_limit: Option<u64>,
    #[clic(help_heading = "Network & Batch")]
    pub fsync: bool,
    #[clic(value_hint = "path", help_heading = "Network & Batch")]
    pub write_batch: Option<clic::Path>,
    #[clic(value_hint = "path", help_heading = "Network & Batch")]
    pub only_write_batch: Option<clic::Path>,
    #[clic(value_hint = "path", help_heading = "Network & Batch")]
    pub read_batch: Option<clic::Path>,
    #[clic(help_heading = "Network & Batch")]
    pub protocol: Option<u32>,
    #[clic(help_heading = "Network & Batch")]
    pub iconv: Option<String>,
    #[clic(help_heading = "Network & Batch")]
    pub checksum_seed: Option<u32>,
    #[clic(short = '4', conflicts_with = "ipv6", help_heading = "Network & Batch")]
    pub ipv4: bool,
    #[clic(short = '6', help_heading = "Network & Batch")]
    pub ipv6: bool,

    // Positional source(s) and destination
    #[clic(positional, min_len = 1, value_hint = "path")]
    pub paths: Vec<clic::Path>,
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
        assert_eq!(parsed.value.human_readable, 1);
        assert!(parsed.value.compress);
        assert!(parsed.value.checksum);
        assert!(parsed.value.delete_during);
        assert_eq!(parsed.value.info, ["progress2", "stats1"]);
        assert_eq!(parsed.value.paths.len(), 2);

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
    fn rsync_punctuation_short_aliases_counts_and_negation() {
        let Outcome::Run(parsed) = RsyncCli::parse_from(
            [
                "-@2",
                "-hh",
                "-yy",
                "-FF",
                "-8",
                "--del",
                "--protect-args",
                "--ignore-non-existing",
                "--no-implied-dirs",
                "--super",
                "--filters",
                "rule=exclude",
                "a/",
                "b/",
                "dst/",
            ],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(parsed.value.modify_window, Some(2));
        assert_eq!(parsed.value.human_readable, 2);
        assert_eq!(parsed.value.fuzzy, 2);
        assert_eq!(parsed.value.filter_rule, 2);
        assert!(parsed.value.eight_bit_output);
        assert!(parsed.value.delete_during);
        assert!(parsed.value.secluded_args);
        assert!(parsed.value.existing);
        assert!(!parsed.value.implied_dirs);
        assert!(parsed.value.super_user);
        assert_eq!(parsed.value.filters["rule"], "exclude");
        assert_eq!(parsed.value.paths.len(), 3);
    }

    #[test]
    fn rsync_rejects_conflicting_delete_modes_and_empty_paths() {
        let err = RsyncCli::parse_from(
            ["--delete-before", "--delete-after", "a", "b"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Validation);

        let ip_err =
            RsyncCli::parse_from(["-4", "-6", "a", "b"], Vec::<(&str, &str)>::new()).unwrap_err();
        assert_eq!(ip_err.kind(), ErrorKind::Validation);

        let missing_err = RsyncCli::parse_from(["-a"], Vec::<(&str, &str)>::new()).unwrap_err();
        assert_eq!(missing_err.kind(), ErrorKind::Deserialize);

        let empty_cfg_err = RsyncCli::parse_with(
            Vec::<&str>::new(),
            Vec::<(&str, &str)>::new(),
            clic::ParseOptions::new().with_config_str("toml", "paths = []\n"),
        )
        .unwrap_err();
        assert_eq!(empty_cfg_err.kind(), ErrorKind::Validation);
    }
}
