//! Famous CLI example 11: `psql`.
//! Exercises `interactive` prompting with `Secret<String>` `prompt(confirm)`
//! and live re-prompting `validate`, `no_env` root with explicit per-field
//! `env = [...]` opt-ins, `cli_only` / `config_only` / `env_only` source
//! controls, `meta(short_config = false)`, and `ErrorKind::Cancelled` (130).

use clic::{Clic, Secret};

fn strong_password(secret: &Secret<String>) -> Result<(), String> {
    if secret.expose().len() < 8 {
        return Err("password must be at least 8 characters".to_owned());
    }
    Ok(())
}

/// Interactive SQL terminal modeled after `psql`.
#[derive(Debug, PartialEq, Clic)]
#[clic(
    name = "psql",
    version = "17.0",
    no_env,
    interactive,
    meta(short_config = false, short_help = false)
)]
pub struct PsqlCli {
    #[clic(short = 'h', env = ["PGHOST", "POSTGRES_HOST"], default = "localhost")]
    pub host: String,
    #[clic(short = 'p', env = "PGPORT", default = 5432, min = 1, max = 65535)]
    pub port: u16,
    #[clic(short = 'U', env = "PGUSER", prompt = "Database user")]
    pub username: String,
    #[clic(short = 'd', env = "PGDATABASE", default = "postgres")]
    pub dbname: String,
    #[clic(env = "PGPASSWORD", prompt(confirm, label = "Password"), validate = strong_password)]
    pub password: Secret<String>,
    #[clic(short = 'c', cli_only)]
    pub command: Option<String>,
    #[clic(config_only, default = 30_000, min = 100)]
    pub statement_timeout_ms: u32,
    #[clic(env_only, env = "PGAPPNAME", default = "psql")]
    pub app_name: String,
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
            ["-c", "SELECT 1"],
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
        assert_eq!(parsed.value.command.as_deref(), Some("SELECT 1"));
        assert_eq!(parsed.value.statement_timeout_ms, 5000);
        assert_eq!(parsed.value.app_name, "analytics");
    }

    #[test]
    fn psql_source_restrictions_and_cancel_exit_code() {
        let cli_only_err = PsqlCli::parse_with(
            ["-U", "bob"],
            [("PGPASSWORD", "longenough")],
            ParseOptions::new().with_config_str("toml", "command = \"SELECT 1\"\n"),
        )
        .unwrap_err();
        assert_eq!(cli_only_err.kind(), ErrorKind::Operation);

        let cfg_only_err = PsqlCli::parse_from(
            ["-U", "bob", "--statement-timeout-ms", "1000"],
            [("PGPASSWORD", "longenough")],
        )
        .unwrap_err();
        assert_eq!(cfg_only_err.kind(), ErrorKind::Usage);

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
