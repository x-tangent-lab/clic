//! TOML configuration file and inline value parser backed by `toml`.

use std::rc::Rc;

use toml::Spanned;
use toml::de::{DeTable, DeValue};

use crate::error::{Error, ErrorKind, Issue};
use crate::format::ConfigFormat;
use crate::tree::{Entry, Node, Origin, Scalar, Table};

/// Built-in `.toml` format parser.
pub struct TomlFormat;

impl ConfigFormat for TomlFormat {
    fn extensions(&self) -> &[&str] {
        &["toml"]
    }

    fn parse(&self, origin: &Rc<Origin>, text: &str) -> Result<Table, Error> {
        let parsed = DeTable::parse(text).map_err(|error| {
            let mut issue = Issue::new(ErrorKind::Syntax, error.message())
                .with_origin(origin.name().to_owned());
            if let Some(line) = error.span().and_then(|sp| origin.line(sp.start)) {
                issue = issue.with_line(line);
            }
            Error::from_issue(issue)
        })?;
        convert_table(parsed.get_ref(), origin, true)
    }

    fn serialize(&self, table: &Table) -> Option<Result<String, Error>> {
        Some(crate::render::serialize_table_toml(table))
    }
}

/// Parses an inline CLI/env value starting with `{`, `[`, `"`, or `'` as TOML.
/// Falls back to [`Node::Typed`] (retaining the TOML syntax error) if parsing
/// fails, and validates that no inline list contains a table.
pub(crate) fn parse_inline_value(value: &str, origin: &Rc<Origin>) -> Result<Node, Error> {
    if !value.starts_with(['{', '[', '"', '\'']) {
        return Ok(Node::typed(value));
    }
    let parsed = match DeValue::parse(value) {
        Ok(parsed) => parsed,
        Err(error) => {
            return Ok(Node::Typed {
                value: value.to_owned(),
                parse_error: Some(error.message().to_owned()),
            });
        }
    };
    convert_value(&parsed, origin, false)
}

fn convert_table(parsed: &DeTable<'_>, origin: &Rc<Origin>, placed: bool) -> Result<Table, Error> {
    let mut table = Table::new();
    for (key, value) in parsed {
        let at = placed.then_some(key.span().start);
        let node = convert_value(value, origin, placed)?;
        table.insert(
            key.get_ref().to_string(),
            Entry::new(node, Rc::clone(origin), at),
        );
    }
    Ok(table)
}

fn convert_value(
    value: &Spanned<DeValue<'_>>,
    origin: &Rc<Origin>,
    placed: bool,
) -> Result<Node, Error> {
    match value.get_ref() {
        DeValue::Table(inner) => Ok(Node::Table(convert_table(inner, origin, placed)?)),
        DeValue::Array(items) => {
            let mut list = Vec::with_capacity(items.len());
            for item in items {
                let at = placed.then_some(item.span().start);
                let node = convert_value(item, origin, placed)?;
                list.push(Entry::new(node, Rc::clone(origin), at));
            }
            Ok(Node::List(list))
        }
        DeValue::String(s) => Ok(Node::Scalar(Scalar::String(s.as_ref().to_owned()))),
        DeValue::Boolean(b) => Ok(Node::Scalar(Scalar::Bool(*b))),
        DeValue::Datetime(dt) => Ok(Node::Scalar(Scalar::String(dt.to_string()))),
        DeValue::Integer(int) => {
            let s = int.as_str();
            let radix = int.radix();
            if let Ok(v) = i128::from_str_radix(s, radix) {
                Ok(Node::Scalar(Scalar::Int(v)))
            } else if let Ok(v) = u128::from_str_radix(s, radix) {
                Ok(Node::Scalar(Scalar::Uint(v)))
            } else {
                let at = placed.then_some(value.span().start);
                let mut issue =
                    Issue::new(ErrorKind::Syntax, format!("integer `{int}` overflowed"))
                        .with_origin(origin.name().to_owned());
                if let Some(line) = at.and_then(|offset| origin.line(offset)) {
                    issue = issue.with_line(line);
                }
                Err(Error::from_issue(issue))
            }
        }
        DeValue::Float(float) => {
            let s = float.as_str();
            match s.parse::<f64>() {
                Ok(v) if !v.is_infinite() || s.contains("inf") => {
                    Ok(Node::Scalar(Scalar::Float(v)))
                }
                _ => {
                    let at = placed.then_some(value.span().start);
                    let mut issue =
                        Issue::new(ErrorKind::Syntax, format!("float `{float}` overflowed"))
                            .with_origin(origin.name().to_owned());
                    if let Some(line) = at.and_then(|offset| origin.line(offset)) {
                        issue = issue.with_line(line);
                    }
                    Err(Error::from_issue(issue))
                }
            }
        }
    }
}
