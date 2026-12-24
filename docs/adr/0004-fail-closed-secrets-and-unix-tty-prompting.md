# ADR 0004: Fail-Closed Secrets and Direct Unix TTY Prompting

Scope: Explains why `clic` restricts secret inputs, suppresses secret line snippets, and implements no-echo terminal prompting directly via Unix `termios` and `sigaction`.

## Status

Accepted

## Context

CLI configuration libraries routinely leak credentials in four ways:
1. Users pass secrets on the command line where `ps` and shell history record them.
2. Config parse or validation errors print the offending source line, exposing a secret stored on that line (or on a sibling field sharing a compact JSON/TOML line).
3. Templates generated with a placeholder like `"<redacted>"` get committed or deployed unchanged without failing validation.
4. Interactive password prompts silently fall back to echoing plaintext when terminal control fails or leave the terminal stuck in `-echo` mode after `SIGINT`.

## Decision

1. **Fail-closed `Secret<T>` surface:** `Secret<T>` omits `Display`, redacts `Debug`, rejects CLI arguments unless `allow_cli` is explicitly set, supports file-backed secret loading (`secret_file` -> `<VAR>_FILE` / `--<flag>-file`), rejects values equal to the command's `redacted` marker, and volatile-zeros interactive prompt and secret-file buffers on drop.
2. **Line-level and file-level snippet suppression:** `mark_secret_lines` records every line containing a secret in `Origin` so sibling errors on the same line omit raw source snippets while keeping `file:line`. Syntax errors in files parsed for a command with secrets strip all source snippets.
3. **Direct Unix `termios` + `sigaction` with fail-closed fallback:** `TerminalPrompter` writes prompts to `stderr`, reads from `stdin` (or `/dev/tty` when `stdin` is piped), and disables echo directly via POSIX `termios` + `sigaction` on macOS and Linux (`gnu`/`musl` on `x86_64`, `aarch64`, `x86`, `arm`, `riscv64`, `riscv32`, `loongarch64`), falling back to `stty -echo` on other Unix targets. On `SIGINT` or EOF, terminal settings are restored before returning `ErrorKind::Cancelled` (exit `130`). If echo cannot be disabled, prompting returns `ErrorKind::Io` instead of reading plaintext. Custom `Prompter::prompt_secret` defaults to `io::ErrorKind::Unsupported`.

## Consequences

- `clic` requires zero third-party terminal crates while guaranteeing terminal state restoration on Ctrl-C and EOF across Linux and macOS.
- Platform support is restricted to Unix (`#[cfg(unix)]`).
- Callers that intentionally need plaintext CLI secret flags or custom prompter secret entry must opt in explicitly (`allow_cli`, implementing `Prompter::prompt_secret`).
