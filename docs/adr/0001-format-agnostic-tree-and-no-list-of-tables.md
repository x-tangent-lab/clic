# ADR 0001: Format-Agnostic Origin-Tracked Tree and No Lists of Tables

Scope: Explains why `clic` merges all inputs into one format-agnostic tree before materialization and forbids lists of tables across every format.

## Status

Accepted

## Context

Applications using `clic` combine settings from multiple heterogeneous layers: TOML, JSON, YAML, custom formats, environment variables, CLI flags, and interactive prompts. Merging already-deserialized Rust structs per layer loses provenance (`file:line` vs `env VAR` vs CLI flag), breaks partial overrides on required fields across layers, and makes multi-error reporting inconsistent.

Positional lists of structured objects (`[[routes]]` in TOML or `[{"host": ...}]` in JSON/YAML) compound the problem: there is no unambiguous key to override one field of element 2 from an environment variable or CLI flag, nor to merge a local config file onto a system config file without silently overwriting or duplicating list entries.

## Decision

1. **Merge into one origin-tracked tree (`Table = BTreeMap<String, Entry>`):** Every parser and layer writes into `Node::{Table, List, Scalar, Typed}` paired with `Rc<Origin>` and optional byte offset. Recursive table merging (`lay`), `Null` key removal, and `--unset` execute on this tree before type conversion runs once.
2. **Forbid lists of tables everywhere:** `validate_no_table_in_list` rejects any `Node::Table` inside a `Node::List` (at any depth) across all config formats and inline CLI/env values with `ErrorKind::Deserialize`.
3. **Model structured collections as named maps (`BTreeMap<K, V>`):** Each entry has a stable key (`[routes.api]`, `APP_ROUTES__API__ADDR`, `--routes.api.addr`), allowing surgical overrides across layers. When deterministic execution order matters, callers pair the map with an optional `order: Option<Vec<String>>` validated by `clic::ordered`.

## Consequences

- Every diagnostic and `--print-config` comment reports exact provenance (`file:line`, `env VAR`, `cli`, `prompt`, `default`) regardless of how many layers participated.
- Relative `clic::Path` and `clic::Written` values resolve against the directory of the exact config file that supplied that leaf entry.
- Adding a new config format only requires implementing `ConfigFormat::parse` into `Table`; merging, validation, provenance, and redaction work automatically.
- Schemas that traditionally used `[[items]]` arrays of tables must instead name entries under a map (and supply `order` when sequence matters).
