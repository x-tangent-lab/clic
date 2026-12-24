//! Famous CLI example 3: `rg` (`ripgrep`).
//! Exercises `discover(user, walk_up, local, stop_at = [".git"])`, multi-stem
//! `config_name`, `env_prefix`, `count` (`-uuu`), `delimiter = ','`,
//! `no_negate`, `Color` pack, and `meta(short_config = false)`.

use clic::{Clic, Color};

/// Recursive regex search CLI modeled after `rg`.
#[derive(Debug, PartialEq, Clic)]
#[clic(
    name = "rg",
    version = "14.1.0",
    env_prefix = "RIPGREP",
    discover(user, walk_up, local, stop_at = [".git"]),
    config_name = [".ripgreprc", "rg"],
    meta(short_config = false)
)]
pub struct RgCli {
    #[clic(flatten)]
    pub color: Color,
    #[clic(short = 'i', conflicts_with = "case_sensitive")]
    pub ignore_case: bool,
    #[clic(short = 's')]
    pub case_sensitive: bool,
    #[clic(short = 'c', conflicts_with = "files_with_matches")]
    pub count: bool,
    #[clic(short = 'l', conflicts_with = "files_without_match")]
    pub files_with_matches: bool,
    pub files_without_match: bool,
    #[clic(short = 'u', count)]
    pub unrestricted: u8,
    #[clic(no_negate)]
    pub no_ignore: bool,
    #[clic(no_negate)]
    pub no_heading: bool,
    #[clic(short = 't', delimiter = ',', default)]
    pub types: Vec<String>,
    #[clic(short = 'g', delimiter = ',', default)]
    pub glob: Vec<String>,
    #[clic(short = 'j', min = 1, max = 256)]
    pub threads: Option<u16>,
    #[clic(positional, non_empty)]
    pub pattern: String,
    #[clic(positional, default, value_hint = "path")]
    pub paths: Vec<clic::Path>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::famous_clis::support::TempDir;
    use clic::{ErrorKind, Outcome, ParseOptions};

    #[test]
    fn rg_walk_up_stop_at_git_delimiter_count_and_color() {
        let tmp = TempDir::new("rg-walk");
        tmp.write("rg.toml", "threads = 99\n");
        tmp.write("repo/.git/HEAD", "ref: refs/heads/main\n");
        tmp.write("repo/.ripgreprc.toml", "threads = 8\nno_heading = true\n");
        let sub = tmp.path().join("repo/crates/app");
        std::fs::create_dir_all(&sub).unwrap();

        let Outcome::Run(parsed) = RgCli::parse_with(
            ["-uuuc", "--color=always", "TODO", "src"],
            [("RIPGREP_TYPES", "rust,toml")],
            ParseOptions::new().with_cwd(&sub),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(parsed.value.threads, Some(8));
        assert!(parsed.value.no_heading);
        assert_eq!(parsed.value.unrestricted, 3);
        assert!(parsed.value.count);
        assert_eq!(parsed.value.color, Color::Always);
        assert_eq!(parsed.value.types, ["rust", "toml"]);
        assert_eq!(parsed.value.pattern, "TODO");
        assert_eq!(parsed.value.paths.len(), 1);
    }

    #[test]
    fn rg_rejects_ambiguous_stems_and_conflicting_flags() {
        let tmp = TempDir::new("rg-ambig");
        tmp.write(".ripgreprc.toml", "threads = 2\n");
        tmp.write("rg.toml", "threads = 4\n");

        let ambig = RgCli::parse_with(
            ["needle"],
            Vec::<(&str, &str)>::new(),
            ParseOptions::new().with_cwd(tmp.path()),
        )
        .unwrap_err();
        assert_eq!(ambig.kind(), ErrorKind::Usage);

        let conflict = RgCli::parse_from(
            ["--no-config", "-c", "-l", "needle"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap_err();
        assert_eq!(conflict.kind(), ErrorKind::Validation);
    }
}
