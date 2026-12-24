//! Famous CLI example 16: `find`.
//! Exercises variadic positionals, `min`/`max`/`gt`/`lt` numeric bounds,
//! single-field newtype `#[derive(Clic)]` with container `validate`,
//! `impl_value_from_str!`, `impl_map_key_from_str!`, `hidden` flags,
//! `no_config`/`no_env`, and direct `.validate()`.

use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use clic::Clic;

fn check_glob(glob: &Glob) -> Result<(), String> {
    if glob.0.is_empty() {
        return Err("glob pattern must not be empty".to_owned());
    }
    if glob.0.contains('\0') {
        return Err("glob pattern must not contain NUL".to_owned());
    }
    Ok(())
}

#[derive(Debug, PartialEq, Eq, Clic)]
#[clic(validate = check_glob)]
pub struct Glob(pub String);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryType {
    File,
    Dir,
    Link,
}

impl FromStr for EntryType {
    type Err = String;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw {
            "f" | "file" => Ok(Self::File),
            "d" | "dir" => Ok(Self::Dir),
            "l" | "link" => Ok(Self::Link),
            other => Err(format!(
                "unknown entry type `{other}` (expected f, d, or l)"
            )),
        }
    }
}

clic::impl_value_from_str!(EntryType, "entry-type");

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum PermClass {
    User,
    Group,
    Other,
}

impl FromStr for PermClass {
    type Err = String;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw {
            "u" | "user" => Ok(Self::User),
            "g" | "group" => Ok(Self::Group),
            "o" | "other" => Ok(Self::Other),
            other => Err(format!("unknown permission class `{other}`")),
        }
    }
}

impl fmt::Display for PermClass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::User => f.write_str("user"),
            Self::Group => f.write_str("group"),
            Self::Other => f.write_str("other"),
        }
    }
}

clic::impl_map_key_from_str!(PermClass, "perm-class");

/// File hierarchy search CLI modeled after `find`.
#[derive(Debug, PartialEq, Clic)]
#[clic(name = "find", version = "4.10.0", no_config, no_env)]
pub struct FindCli {
    #[clic(min = 0, max = 64)]
    pub maxdepth: Option<u8>,
    #[clic(min = 0, max = 64)]
    pub mindepth: Option<u8>,
    #[clic(gt = 0)]
    pub min_bytes: Option<i64>,
    #[clic(lt = 10_000_000_000)]
    pub max_bytes: Option<i64>,
    pub name: Option<Glob>,
    #[clic(short = 't')]
    pub entry_type: Option<EntryType>,
    #[clic(default)]
    pub perms: BTreeMap<PermClass, String>,
    #[clic(hidden)]
    pub daystart: bool,
    #[clic(positional, default, value_hint = "dir")]
    pub roots: Vec<clic::Path>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use clic::{ErrorKind, Outcome};

    #[test]
    fn find_newtype_custom_from_str_map_key_and_hidden_flag() {
        let Outcome::Run(parsed) = FindCli::parse_from(
            [
                "--maxdepth",
                "4",
                "--min-bytes",
                "1",
                "--name",
                "*.rs",
                "-t",
                "f",
                "--perms.user=rw",
                "--perms.other=r",
                "--daystart",
                "src",
                "tests",
            ],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(parsed.value.maxdepth, Some(4));
        assert_eq!(parsed.value.min_bytes, Some(1));
        assert_eq!(parsed.value.name, Some(Glob("*.rs".into())));
        assert_eq!(parsed.value.entry_type, Some(EntryType::File));
        assert_eq!(parsed.value.perms[&PermClass::User], "rw");
        assert_eq!(parsed.value.perms[&PermClass::Other], "r");
        assert!(parsed.value.daystart);
        assert_eq!(parsed.value.roots.len(), 2);

        let help = clic::render_help::<FindCli>();
        assert!(!help.contains("daystart"), "{help}");
    }

    #[test]
    fn find_direct_validate_checks_bounds_and_newtype_validator() {
        let bad = FindCli {
            maxdepth: Some(99),
            mindepth: None,
            min_bytes: Some(0),
            max_bytes: Some(10_000_000_000),
            name: Some(Glob(String::new())),
            entry_type: None,
            perms: BTreeMap::new(),
            daystart: false,
            roots: Vec::new(),
        };
        let err = bad.validate().unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Validation);
        assert_eq!(err.issues().len(), 4);
    }
}
