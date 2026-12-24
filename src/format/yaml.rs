//! Optional YAML 1.2 configuration file parser backed by `saphyr`.

use std::rc::Rc;

use saphyr::{LoadableYamlNode, MarkedYaml, Scalar as YamlScalar, YamlData};

use crate::error::{Error, ErrorKind, Issue};
use crate::format::ConfigFormat;
use crate::tree::{Entry, MAX_TREE_DEPTH, Node, Origin, Scalar, Table};

/// Built-in `.yaml` / `.yml` format parser (enabled by the `yaml` feature).
pub struct YamlFormat;

impl ConfigFormat for YamlFormat {
    fn extensions(&self) -> &[&str] {
        &["yaml", "yml"]
    }

    fn parse(&self, origin: &Rc<Origin>, text: &str) -> Result<Table, Error> {
        let docs = MarkedYaml::load_from_str(text).map_err(|error| {
            let at = origin.line_start(error.marker().line());
            let mut issue =
                Issue::new(ErrorKind::Syntax, error.info()).with_origin(origin.name().to_owned());
            if let Some(line) = at.and_then(|offset| origin.line(offset)) {
                issue = issue.with_line(line);
            }
            Error::from_issue(issue)
        })?;
        match docs.as_slice() {
            [] => Ok(Table::new()),
            [doc] => match convert_yaml(doc, origin, 0)? {
                Node::Table(table) => Ok(table),
                Node::Scalar(Scalar::Null) => Ok(Table::new()),
                other => {
                    let at = origin.line_start(doc.span.start.line());
                    let mut issue = Issue::new(
                        ErrorKind::Syntax,
                        format!(
                            "expected a YAML mapping at top level, found {}",
                            other.type_name()
                        ),
                    )
                    .with_origin(origin.name().to_owned());
                    if let Some(line) = at.and_then(|offset| origin.line(offset)) {
                        issue = issue.with_line(line);
                    }
                    Err(Error::from_issue(issue))
                }
            },
            _ => Err(Error::from_issue(
                Issue::new(
                    ErrorKind::Syntax,
                    "multiple YAML documents in one config file are not supported",
                )
                .with_origin(origin.name().to_owned()),
            )),
        }
    }

    fn serialize(&self, table: &Table) -> Option<Result<String, Error>> {
        Some(crate::render::serialize_table_yaml(table))
    }
}

/// Parses an inline CLI/env value starting with `{`, `[`, `"`, or `'` as YAML
/// when both `toml` and `json` features are disabled. Falls back to
/// [`Node::Typed`] (retaining the YAML syntax error) if parsing fails.
#[cfg(all(not(feature = "toml"), not(feature = "json")))]
pub(crate) fn parse_inline_value(value: &str, origin: &Rc<Origin>) -> Result<Node, Error> {
    if !value.starts_with(['{', '[', '"', '\'']) {
        return Ok(Node::typed(value));
    }
    let docs = match MarkedYaml::load_from_str(value) {
        Ok(docs) => docs,
        Err(error) => {
            return Ok(Node::Typed {
                value: value.to_owned(),
                parse_error: Some(error.info().to_owned()),
            });
        }
    };
    match docs.as_slice() {
        [doc] => match convert_yaml(doc, origin, 0) {
            Ok(node) => Ok(node),
            Err(error) => Ok(Node::Typed {
                value: value.to_owned(),
                parse_error: Some(error.issues()[0].message().to_owned()),
            }),
        },
        _ => Ok(Node::Typed {
            value: value.to_owned(),
            parse_error: Some("expected a single inline YAML value".to_owned()),
        }),
    }
}

fn convert_yaml(yaml: &MarkedYaml<'_>, origin: &Rc<Origin>, depth: usize) -> Result<Node, Error> {
    if depth > MAX_TREE_DEPTH {
        let at = origin.line_start(yaml.span.start.line());
        let mut issue = Issue::new(ErrorKind::Syntax, "YAML nesting exceeds maximum depth")
            .with_origin(origin.name().to_owned());
        if let Some(line) = at.and_then(|offset| origin.line(offset)) {
            issue = issue.with_line(line);
        }
        return Err(Error::from_issue(issue));
    }
    match &yaml.data {
        YamlData::Mapping(map) => {
            let mut table = Table::new();
            for (key, value) in map {
                let key_text = yaml_key_string(key, origin)?;
                let at = origin.line_start(key.span.start.line());
                if table.contains_key(&key_text) {
                    let mut issue =
                        Issue::new(ErrorKind::Syntax, format!("duplicate key `{key_text}`"))
                            .with_origin(origin.name().to_owned());
                    if let Some(line) = at.and_then(|offset| origin.line(offset)) {
                        issue = issue.with_line(line);
                    }
                    return Err(Error::from_issue(issue));
                }
                let node = convert_yaml(value, origin, depth + 1)?;
                table.insert(key_text, Entry::new(node, Rc::clone(origin), at));
            }
            Ok(Node::Table(table))
        }
        YamlData::Sequence(items) => {
            let mut list = Vec::with_capacity(items.len());
            for item in items {
                let at = origin.line_start(item.span.start.line());
                let node = convert_yaml(item, origin, depth + 1)?;
                list.push(Entry::new(node, Rc::clone(origin), at));
            }
            Ok(Node::List(list))
        }
        YamlData::Value(scalar) => Ok(Node::Scalar(convert_scalar(scalar))),
        YamlData::Tagged(_, inner) => convert_yaml(inner, origin, depth + 1),
        YamlData::Representation(raw, _, _) => Ok(Node::Scalar(Scalar::String(raw.to_string()))),
        YamlData::Alias(_) | YamlData::BadValue => {
            let at = origin.line_start(yaml.span.start.line());
            let mut issue = Issue::new(ErrorKind::Syntax, "invalid YAML value")
                .with_origin(origin.name().to_owned());
            if let Some(line) = at.and_then(|offset| origin.line(offset)) {
                issue = issue.with_line(line);
            }
            Err(Error::from_issue(issue))
        }
    }
}

fn convert_scalar(scalar: &YamlScalar<'_>) -> Scalar {
    match scalar {
        YamlScalar::Null => Scalar::Null,
        YamlScalar::Boolean(b) => Scalar::Bool(*b),
        YamlScalar::Integer(i) => Scalar::Int(i128::from(*i)),
        YamlScalar::FloatingPoint(f) => Scalar::Float(f.into_inner()),
        YamlScalar::String(s) => Scalar::String(s.as_ref().to_owned()),
    }
}

fn yaml_key_string(key: &MarkedYaml<'_>, origin: &Rc<Origin>) -> Result<String, Error> {
    match &key.data {
        YamlData::Value(YamlScalar::String(s)) => Ok(s.as_ref().to_owned()),
        YamlData::Value(YamlScalar::Integer(i)) => Ok(i.to_string()),
        YamlData::Value(YamlScalar::Boolean(b)) => Ok(b.to_string()),
        _ => {
            let at = origin.line_start(key.span.start.line());
            let mut issue = Issue::new(ErrorKind::Syntax, "YAML mapping key must be a string")
                .with_origin(origin.name().to_owned());
            if let Some(line) = at.and_then(|offset| origin.line(offset)) {
                issue = issue.with_line(line);
            }
            Err(Error::from_issue(issue))
        }
    }
}
