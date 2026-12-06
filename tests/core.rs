//! Tests for the crate surface that works without the `chain` feature:
//! `path` and `written` read outside a chain, `chain`, `ordered`, and exit
//! statuses.

use std::path::PathBuf;

use serde::Deserialize;

#[derive(Debug, PartialEq, Deserialize)]
struct Outside {
    #[serde(deserialize_with = "clic::path")]
    path: PathBuf,
    #[serde(deserialize_with = "clic::written")]
    written: (String, Option<PathBuf>),
}

/// Outside a chain, `clic::path` and `clic::written` read plain strings with no
/// base folder and refuse non-string values such as arrays.
#[test]
fn placed_outside_a_chain_refuses_non_strings() {
    let read: Outside = toml::from_str("path = 'rel/file'\nwritten = 'name'\n").unwrap();
    assert_eq!(read.path, PathBuf::from("rel/file"));
    assert_eq!(read.written, ("name".into(), None));

    // A sequence must not be mistaken for `(text, folder)`.
    for bad in [
        "path = ['evil', '/etc']\nwritten = 'ok'\n",
        "path = ['only']\nwritten = 'ok'\n",
        "path = []\nwritten = 'ok'\n",
        "path = 42\nwritten = 'ok'\n",
        "path = 'ok'\nwritten = ['evil', '/etc']\n",
        "path = 'ok'\nwritten = { a = 'b' }\n",
    ] {
        assert!(toml::from_str::<Outside>(bad).is_err(), "accepted: {bad}");
    }
}
