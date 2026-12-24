//! Built-in zero-dependency RFC 8259 JSON parser with exact byte offsets for
//! `file.json:line` diagnostics.

use std::rc::Rc;

use crate::error::{Error, ErrorKind, Issue};
use crate::format::ConfigFormat;
use crate::tree::{Entry, MAX_TREE_DEPTH, Node, Origin, Scalar, Table};

/// Built-in `.json` format parser.
pub struct JsonFormat;

impl ConfigFormat for JsonFormat {
    fn extensions(&self) -> &[&str] {
        &["json"]
    }

    fn parse(&self, origin: &Rc<Origin>, text: &str) -> Result<Table, Error> {
        let mut parser = Parser::new(text, origin, true);
        parser.skip_ws();
        let start = parser.pos;
        let node = parser.parse_value(0)?;
        parser.skip_ws();
        if parser.pos < parser.bytes.len() {
            return Err(parser.syntax_at(parser.pos, "unexpected trailing characters"));
        }
        match node {
            Node::Table(table) => Ok(table),
            other => Err(parser.syntax_at(
                start,
                format!(
                    "expected a JSON object at top level, found {}",
                    other.type_name()
                ),
            )),
        }
    }

    fn serialize(&self, table: &Table) -> Option<Result<String, Error>> {
        Some(crate::render::serialize_table_json(table))
    }
}

/// Parses any RFC 8259 JSON value (scalar, array, or object).
pub(crate) fn parse_value(text: &str, origin: &Rc<Origin>) -> Result<Node, Error> {
    let mut parser = Parser::new(text, origin, false);
    parser.skip_ws();
    let node = parser.parse_value(0)?;
    parser.skip_ws();
    if parser.pos < parser.bytes.len() {
        return Err(parser.syntax_at(parser.pos, "unexpected trailing characters"));
    }
    Ok(node)
}

/// Parses an inline JSON value when the `toml` feature is disabled.
#[cfg(not(feature = "toml"))]
pub(crate) fn parse_inline_value(value: &str, origin: &Rc<Origin>) -> Result<Node, Error> {
    if !value.starts_with(['{', '[', '"']) {
        return Ok(Node::typed(value));
    }
    let mut parser = Parser::new(value, origin, false);
    parser.skip_ws();
    match parser.parse_value(0) {
        Ok(node) => {
            parser.skip_ws();
            if parser.pos < parser.bytes.len() {
                Ok(Node::Typed {
                    value: value.to_owned(),
                    parse_error: Some("unexpected trailing characters".to_owned()),
                })
            } else {
                Ok(node)
            }
        }
        Err(error) => Ok(Node::Typed {
            value: value.to_owned(),
            parse_error: Some(error.issues()[0].message().to_owned()),
        }),
    }
}

struct Parser<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
    origin: &'a Rc<Origin>,
    placed: bool,
}

impl<'a> Parser<'a> {
    fn new(src: &'a str, origin: &'a Rc<Origin>, placed: bool) -> Self {
        Self {
            src,
            bytes: src.as_bytes(),
            pos: 0,
            origin,
            placed,
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn skip_ws(&mut self) {
        while let Some(b) = self.peek() {
            if matches!(b, b' ' | b'\t' | b'\n' | b'\r') {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn syntax_at(&self, at: usize, message: impl Into<String>) -> Error {
        let mut issue =
            Issue::new(ErrorKind::Syntax, message).with_origin(self.origin.name().to_owned());
        if self.placed
            && let Some(line) = self.origin.line(at)
        {
            issue = issue.with_line(line);
        }
        Error::from_issue(issue)
    }

    fn parse_value(&mut self, depth: usize) -> Result<Node, Error> {
        if depth > MAX_TREE_DEPTH {
            return Err(self.syntax_at(self.pos, "JSON nesting exceeds maximum depth"));
        }
        self.skip_ws();
        let Some(byte) = self.peek() else {
            return Err(self.syntax_at(self.pos, "unexpected end of JSON input"));
        };
        match byte {
            b'{' => self.parse_object(depth + 1).map(Node::Table),
            b'[' => self.parse_array(depth + 1).map(Node::List),
            b'"' => self.parse_string().map(|s| Node::Scalar(Scalar::String(s))),
            b't' => self.expect_literal(b"true", Scalar::Bool(true)),
            b'f' => self.expect_literal(b"false", Scalar::Bool(false)),
            b'n' => self.expect_literal(b"null", Scalar::Null),
            b'-' | b'0'..=b'9' => self.parse_number().map(Node::Scalar),
            _ => {
                let shown = self.src[self.pos..]
                    .chars()
                    .next()
                    .map_or_else(|| format!("0x{byte:02x}"), |c| c.to_string());
                Err(self.syntax_at(self.pos, format!("unexpected character `{shown}`")))
            }
        }
    }

    fn expect_literal(&mut self, expected: &[u8], scalar: Scalar) -> Result<Node, Error> {
        let start = self.pos;
        if self.bytes[self.pos..].starts_with(expected) {
            self.pos += expected.len();
            Ok(Node::Scalar(scalar))
        } else {
            Err(self.syntax_at(
                start,
                format!("expected `{}`", std::str::from_utf8(expected).unwrap()),
            ))
        }
    }

    fn parse_object(&mut self, depth: usize) -> Result<Table, Error> {
        self.pos += 1; // '{'
        let mut table = Table::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(table);
        }
        loop {
            self.skip_ws();
            let key_start = self.pos;
            if self.peek() != Some(b'"') {
                return Err(self.syntax_at(key_start, "expected string key in JSON object"));
            }
            let key = self.parse_string()?;
            if table.contains_key(&key) {
                return Err(self.syntax_at(key_start, format!("duplicate key `{key}`")));
            }
            self.skip_ws();
            if self.peek() != Some(b':') {
                return Err(self.syntax_at(self.pos, "expected `:` after object key"));
            }
            self.pos += 1;
            let node = self.parse_value(depth)?;
            let at = self.placed.then_some(key_start);
            table.insert(key, Entry::new(node, Rc::clone(self.origin), at));
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(table);
                }
                _ => return Err(self.syntax_at(self.pos, "expected `,` or `}` in JSON object")),
            }
        }
    }

    fn parse_array(&mut self, depth: usize) -> Result<Vec<Entry>, Error> {
        self.pos += 1; // '['
        let mut items = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(items);
        }
        loop {
            self.skip_ws();
            let item_start = self.pos;
            let node = self.parse_value(depth)?;
            let at = self.placed.then_some(item_start);
            items.push(Entry::new(node, Rc::clone(self.origin), at));
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return Ok(items);
                }
                _ => return Err(self.syntax_at(self.pos, "expected `,` or `]` in JSON array")),
            }
        }
    }

    fn parse_string(&mut self) -> Result<String, Error> {
        let quote_start = self.pos;
        self.pos += 1; // '"'
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            let byte = self.bytes[self.pos];
            match byte {
                b'"' => {
                    self.pos += 1;
                    return Ok(out);
                }
                b'\\' => {
                    self.pos += 1;
                    let esc_pos = self.pos;
                    let Some(esc) = self.peek() else {
                        return Err(self.syntax_at(quote_start, "unterminated string escape"));
                    };
                    self.pos += 1;
                    match esc {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{0008}'),
                        b'f' => out.push('\u{000C}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let code = self.parse_hex4(esc_pos)?;
                            let ch = if (0xD800..=0xDBFF).contains(&code) {
                                // High surrogate: must be followed by `\uXXXX` low surrogate.
                                if !self.bytes[self.pos..].starts_with(b"\\u") {
                                    return Err(self.syntax_at(
                                        esc_pos,
                                        "unpaired UTF-16 high surrogate in JSON string",
                                    ));
                                }
                                self.pos += 2;
                                let low = self.parse_hex4(self.pos - 2)?;
                                if !(0xDC00..=0xDFFF).contains(&low) {
                                    return Err(self.syntax_at(
                                        esc_pos,
                                        "invalid UTF-16 low surrogate in JSON string",
                                    ));
                                }
                                let combined = 0x10000
                                    + (((code as u32 - 0xD800) << 10) | (low as u32 - 0xDC00));
                                char::from_u32(combined).ok_or_else(|| {
                                    self.syntax_at(esc_pos, "invalid Unicode scalar value")
                                })?
                            } else {
                                char::from_u32(code as u32).ok_or_else(|| {
                                    self.syntax_at(
                                        esc_pos,
                                        "unpaired UTF-16 low surrogate in JSON string",
                                    )
                                })?
                            };
                            out.push(ch);
                        }
                        _ => {
                            let shown = self.src[self.pos - 1..]
                                .chars()
                                .next()
                                .map_or_else(|| format!("0x{esc:02x}"), |c| c.to_string());
                            return Err(self.syntax_at(
                                esc_pos,
                                format!("invalid escape sequence `\\{shown}`"),
                            ));
                        }
                    }
                }
                0x00..=0x1F => {
                    return Err(self.syntax_at(self.pos, "unescaped control character in string"));
                }
                _ => {
                    let chunk_start = self.pos;
                    while self.pos < self.bytes.len() {
                        let b = self.bytes[self.pos];
                        if b == b'"' || b == b'\\' || b < 0x20 {
                            break;
                        }
                        self.pos += 1;
                    }
                    out.push_str(&self.src[chunk_start..self.pos]);
                }
            }
        }
        Err(self.syntax_at(quote_start, "unterminated JSON string"))
    }

    fn parse_hex4(&mut self, at: usize) -> Result<u16, Error> {
        if self.pos + 4 > self.bytes.len() {
            return Err(self.syntax_at(at, "incomplete `\\uXXXX` escape"));
        }
        let raw = &self.bytes[self.pos..self.pos + 4];
        if !raw.iter().all(u8::is_ascii_hexdigit) {
            return Err(self.syntax_at(at, "invalid hex digits in `\\uXXXX` escape"));
        }
        let slice = &self.src[self.pos..self.pos + 4];
        let code = u16::from_str_radix(slice, 16)
            .map_err(|_| self.syntax_at(at, format!("invalid hex escape `\\u{slice}`")))?;
        self.pos += 4;
        Ok(code)
    }

    fn parse_number(&mut self) -> Result<Scalar, Error> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        match self.peek() {
            Some(b'0') => {
                self.pos += 1;
                if matches!(self.peek(), Some(b'0'..=b'9')) {
                    return Err(self.syntax_at(start, "leading zeros are not allowed in JSON"));
                }
            }
            Some(b'1'..=b'9') => {
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.pos += 1;
                }
            }
            _ => return Err(self.syntax_at(start, "invalid JSON number")),
        }

        let mut is_float = false;
        if self.peek() == Some(b'.') {
            is_float = true;
            self.pos += 1;
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(self.syntax_at(self.pos, "expected digit after decimal point"));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            is_float = true;
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(self.syntax_at(self.pos, "expected digit in exponent"));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }

        let raw = &self.src[start..self.pos];
        if is_float {
            let parsed = raw
                .parse::<f64>()
                .map_err(|_| self.syntax_at(start, format!("invalid float `{raw}`")))?;
            if !parsed.is_finite() {
                return Err(self.syntax_at(start, format!("float `{raw}` overflowed")));
            }
            Ok(Scalar::Float(parsed))
        } else if let Ok(v) = raw.parse::<i128>() {
            Ok(Scalar::Int(v))
        } else if let Ok(v) = raw.parse::<u128>() {
            Ok(Scalar::Uint(v))
        } else {
            let parsed = raw
                .parse::<f64>()
                .map_err(|_| self.syntax_at(start, format!("number `{raw}` overflowed")))?;
            if !parsed.is_finite() {
                return Err(self.syntax_at(start, format!("number `{raw}` overflowed")));
            }
            Ok(Scalar::Float(parsed))
        }
    }
}
