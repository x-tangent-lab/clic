# clic

Unified CLI, environment variable, multi-format config file, and interactive prompt framework driven by a single typed Rust structure.

See [SPEC.md](SPEC.md) for the `1.0` design specification (currently in active milestone implementation).

## Example

```rust
use std::collections::BTreeMap;

// Order named entries explicitly with `clic::ordered`.
let steps: BTreeMap<String, u8> = [("wave".into(), 1), ("bow".into(), 2)].into();
let ordered = clic::ordered(steps, Some(vec!["wave".into(), "bow".into()])).unwrap();
assert_eq!(ordered, [1, 2]);

// Nearest-match suggestions and standardized exit codes.
assert_eq!(clic::suggest("litsen", ["listen", "port"]), Some("listen"));
assert_eq!(clic::exit::USAGE, 2);
assert_eq!(clic::exit::signaled(9), 137);
```
