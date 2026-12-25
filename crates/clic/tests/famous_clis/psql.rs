//! Famous CLI example 11: PostgreSQL 17 `psql`.
//! Exercises the full `psql` flag surface, `interactive` prompting with
//! `Secret<String>` `prompt(confirm)` and live re-prompting `validate`,
//! `no_env` root with explicit per-field `env = [...]` opt-ins, `cli_only` /
//! `config_only` / `env_only` / `no_cli` source controls, `alias` (`--set` /
//! `--variable`), `BTreeMap` flags (`-v`, `-P`), digit short flags (`-1`,
//! `-0`), `meta(short_config = false, short_help = false)`, and
//! `ErrorKind::Cancelled` (130).

use std::collections::BTreeMap;
use std::path::PathBuf;

use clic::{Clic, Secret};

fn strong_password(secret: &Secret<String>) -> Result<(), String> {
    if secret.expose().len() < 8 {
        return Err("password must be at least 8 characters".to_owned());
    }
    Ok(())
}

/// Interactive SQL terminal modeled after PostgreSQL 17 `psql`.
#[derive(Debug, PartialEq, Clic)]
#[clic(
    name = "psql",
    version = "17.0",
    no_env,
    interactive,
    meta(short_config = false, short_help = false)
)]
pub struct PsqlCli {
    // Connection
    #[clic(
        short = 'h',
        env = ["PGHOST", "POSTGRES_HOST"],
        default = "localhost",
        help_heading = "Connection"
    )]
    pub host: String,
    #[clic(
        short = 'p',
        env = "PGPORT",
        default = 5432,
        min = 1,
        max = 65535,
        help_heading = "Connection"
    )]
    pub port: u16,
    #[clic(
        short = 'U',
        env = "PGUSER",
        prompt = "Database user",
        help_heading = "Connection"
    )]
    pub username: String,
    #[clic(
        short = 'd',
        env = "PGDATABASE",
        default = "postgres",
        help_heading = "Connection"
    )]
    pub dbname: String,
    #[clic(
        short = 'w',
        no_negate,
        conflicts_with = "force_password",
        help_heading = "Connection"
    )]
    pub no_password: bool,
    #[clic(short = 'W', long = "password", no_negate, help_heading = "Connection")]
    pub force_password: bool,
    #[clic(env = "PGSERVICE", help_heading = "Connection")]
    pub service: Option<String>,
    #[clic(
        no_cli,
        env = "PGPASSWORD",
        prompt(confirm, label = "Password"),
        validate = strong_password,
        help_heading = "Connection"
    )]
    pub password: Secret<String>,

    // General
    #[clic(short = 'c', cli_only, default, help_heading = "General")]
    pub command: Vec<String>,
    #[clic(short = 'f', value_hint = "path", help_heading = "General")]
    pub file: Option<PathBuf>,
    #[clic(short = 'l', help_heading = "General")]
    pub list: bool,
    #[clic(
        short = 'v',
        long = "set",
        alias = "variable",
        default,
        help_heading = "General"
    )]
    pub set: BTreeMap<String, String>,
    #[clic(short = 'X', no_negate, help_heading = "General")]
    pub no_psqlrc: bool,
    #[clic(short = '1', help_heading = "General")]
    pub single_transaction: bool,
    #[clic(help_heading = "General")]
    pub restrict_key: Option<String>,

    // Input and output
    #[clic(short = 'a', help_heading = "Input and output")]
    pub echo_all: bool,
    #[clic(short = 'b', help_heading = "Input and output")]
    pub echo_errors: bool,
    #[clic(short = 'e', help_heading = "Input and output")]
    pub echo_queries: bool,
    #[clic(short = 'E', help_heading = "Input and output")]
    pub echo_hidden: bool,
    #[clic(short = 'L', value_hint = "path", help_heading = "Input and output")]
    pub log_file: Option<PathBuf>,
    #[clic(short = 'n', no_negate, help_heading = "Input and output")]
    pub no_readline: bool,
    #[clic(short = 'o', value_hint = "path", help_heading = "Input and output")]
    pub output: Option<PathBuf>,
    #[clic(short = 'q', help_heading = "Input and output")]
    pub quiet: bool,
    #[clic(short = 's', help_heading = "Input and output")]
    pub single_step: bool,
    #[clic(short = 'S', help_heading = "Input and output")]
    pub single_line: bool,

    // Formatting
    #[clic(short = 'A', no_negate, help_heading = "Output format")]
    pub no_align: bool,
    #[clic(help_heading = "Output format")]
    pub csv: bool,
    #[clic(short = 'F', help_heading = "Output format")]
    pub field_separator: Option<String>,
    #[clic(short = 'H', help_heading = "Output format")]
    pub html: bool,
    #[clic(short = 'P', default, help_heading = "Output format")]
    pub pset: BTreeMap<String, String>,
    #[clic(short = 'R', help_heading = "Output format")]
    pub record_separator: Option<String>,
    #[clic(short = 't', help_heading = "Output format")]
    pub tuples_only: bool,
    #[clic(short = 'T', help_heading = "Output format")]
    pub table_attr: Option<String>,
    #[clic(short = 'x', help_heading = "Output format")]
    pub expanded: bool,
    #[clic(short = 'z', help_heading = "Output format")]
    pub field_separator_zero: bool,
    #[clic(short = '0', help_heading = "Output format")]
    pub record_separator_zero: bool,

    // Config-only and env-only settings
    #[clic(config_only, default = 30_000, min = 100)]
    pub statement_timeout_ms: u32,
    #[clic(env_only, env = "PGAPPNAME", default = "psql")]
    pub app_name: String,

    // Optional positionals
    #[clic(positional)]
    pub pos_dbname: Option<String>,
    #[clic(positional)]
    pub pos_username: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::famous_clis::support::MockPrompter;
    use clic::{ErrorKind, Outcome, ParseOptions, exit};

    #[test]
    fn psql_interactive_live_reprompt_and_confirm() {
        let prompter = MockPrompter::new([
            Some("alice"),
            Some("short"),
            Some("correcthorse"),
            Some("wrongconfirm"),
            Some("correcthorse"),
            Some("correcthorse"),
        ]);

        let Outcome::Run(parsed) = PsqlCli::parse_with(
            ["-c", "SELECT 1", "-c", "SELECT 2"],
            [("POSTGRES_HOST", "db.internal"), ("PGAPPNAME", "analytics")],
            ParseOptions::new()
                .with_config_str("toml", "statement_timeout_ms = 5000\n")
                .with_prompter(prompter),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(parsed.value.host, "db.internal");
        assert_eq!(parsed.value.username, "alice");
        assert_eq!(parsed.value.password.expose(), "correcthorse");
        assert_eq!(parsed.value.command, ["SELECT 1", "SELECT 2"]);
        assert_eq!(parsed.value.statement_timeout_ms, 5000);
        assert_eq!(parsed.value.app_name, "analytics");
    }

    #[test]
    fn psql_flags_formatting_maps_and_positionals() {
        let Outcome::Run(parsed) = PsqlCli::parse_from(
            [
                "-h",
                "pg.local",
                "-p",
                "5433",
                "-U",
                "dba",
                "-W",
                "-X",
                "-1",
                "-A",
                "-t",
                "-x",
                "-0",
                "-v",
                "ON_ERROR_STOP=1",
                "--variable",
                "schema=public",
                "-P",
                "pager=off",
                "--csv",
                "-f",
                "migrate.sql",
                "appdb",
                "appuser",
            ],
            [("PGPASSWORD", "longenough"), ("PGSERVICE", "prod")],
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(parsed.value.host, "pg.local");
        assert_eq!(parsed.value.port, 5433);
        assert_eq!(parsed.value.username, "dba");
        assert!(parsed.value.force_password);
        assert!(parsed.value.no_psqlrc);
        assert!(parsed.value.single_transaction);
        assert!(parsed.value.no_align);
        assert!(parsed.value.tuples_only);
        assert!(parsed.value.expanded);
        assert!(parsed.value.record_separator_zero);
        assert!(parsed.value.csv);
        assert_eq!(parsed.value.set["ON_ERROR_STOP"], "1");
        assert_eq!(parsed.value.set["schema"], "public");
        assert_eq!(parsed.value.pset["pager"], "off");
        assert_eq!(parsed.value.file, Some(PathBuf::from("migrate.sql")));
        assert_eq!(parsed.value.service.as_deref(), Some("prod"));
        assert_eq!(parsed.value.pos_dbname.as_deref(), Some("appdb"));
        assert_eq!(parsed.value.pos_username.as_deref(), Some("appuser"));
    }

    #[test]
    fn psql_source_restrictions_conflicts_and_cancel_exit_code() {
        let cli_only_err = PsqlCli::parse_with(
            ["-U", "bob"],
            [("PGPASSWORD", "longenough")],
            ParseOptions::new().with_config_str("toml", "command = [\"SELECT 1\"]\n"),
        )
        .unwrap_err();
        assert_eq!(cli_only_err.kind(), ErrorKind::Operation);

        let cfg_only_err = PsqlCli::parse_from(
            ["-U", "bob", "--statement-timeout-ms", "1000"],
            [("PGPASSWORD", "longenough")],
        )
        .unwrap_err();
        assert_eq!(cfg_only_err.kind(), ErrorKind::Usage);

        let pw_conflict =
            PsqlCli::parse_from(["-U", "bob", "-w", "-W"], [("PGPASSWORD", "longenough")])
                .unwrap_err();
        assert_eq!(pw_conflict.kind(), ErrorKind::Validation);

        let cancel_err = PsqlCli::parse_with(
            Vec::<&str>::new(),
            Vec::<(&str, &str)>::new(),
            ParseOptions::new().with_prompter(MockPrompter::new([None::<&str>])),
        )
        .unwrap_err();
        assert_eq!(cancel_err.kind(), ErrorKind::Cancelled);
        assert_eq!(cancel_err.exit_code(), exit::signaled(2));
    }
}
