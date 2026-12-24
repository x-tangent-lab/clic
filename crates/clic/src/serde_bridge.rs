//! Optional `serde` bridge (`serde` feature) allowing any `serde::Deserialize`
//! type to be read from `clic`'s merged tree via [`Serde<T>`].
//!
//! Enable the opt-in `serde` Cargo feature and wrap any
//! `serde::de::DeserializeOwned` type in [`Serde<T>`] inside a
//! `#[derive(Clic)]` struct to deserialize directly from `clic`'s merged
//! TOML/JSON/YAML/env/CLI tree while preserving provenance on errors.
//!
//! ```rust
//! use std::path::PathBuf;
//! use clic::Serde;
//! use clic::tree::{Entry, Node, Origin, Scalar};
//! use clic::value::{ReadCtx, Value};
//!
//! let entry = Entry::new(
//!     Node::List(vec![
//!         Entry::new(Node::Scalar(Scalar::Int(10)), Origin::cli("10", PathBuf::from(".")), None),
//!         Entry::new(Node::Scalar(Scalar::Int(20)), Origin::cli("20", PathBuf::from(".")), None),
//!     ]),
//!     Origin::cli("[10, 20]", PathBuf::from(".")),
//!     None,
//! );
//! let mut ctx = ReadCtx::new();
//! let parsed = Serde::<Vec<u16>>::read(&entry, &mut ctx).unwrap();
//! assert_eq!(parsed.into_inner(), [10, 20]);
//! assert!(ctx.finish().is_ok());
//! ```

use std::fmt::{self, Display};
use std::ops::{Deref, DerefMut};

use serde::de::{
    self, DeserializeOwned, DeserializeSeed, EnumAccess, IntoDeserializer, MapAccess, SeqAccess,
    VariantAccess, Visitor,
};

use crate::error::ErrorKind;
use crate::schema::TypeSpec;
use crate::tree::{Entry, Node, Scalar};
use crate::value::{ReadCtx, Value, is_explicit_non_finite};

/// Wrapper allowing any [`serde::de::DeserializeOwned`] type to be used as a
/// field in a `#[derive(Clic)]` struct when the `serde` feature is enabled.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Serde<T>(pub T);

impl<T> Serde<T> {
    /// Extracts the inner deserialized value.
    pub fn into_inner(self) -> T {
        self.0
    }
}

impl<T> Deref for Serde<T> {
    type Target = T;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<T> DerefMut for Serde<T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl<T> From<T> for Serde<T> {
    fn from(value: T) -> Self {
        Self(value)
    }
}

impl<T: DeserializeOwned> Value for Serde<T> {
    const TYPE_SPEC: TypeSpec = TypeSpec::Custom("value");

    fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
        if ctx.has_active_source_rules() && !ctx.check_tree_sources(entry) {
            return None;
        }
        let in_secret = ctx.in_secret();
        match T::deserialize(EntryDeserializer { entry, in_secret }) {
            Ok(value) => Some(Self(value)),
            Err(mut err) => {
                err.path.reverse();
                for seg in &err.path {
                    ctx.push(seg.clone());
                }
                let target = err.entry.unwrap_or(entry);
                let message = if in_secret && !err.sanitized {
                    "invalid secret value".to_owned()
                } else {
                    err.message
                };
                ctx.error(target, err.kind, message);
                for _ in &err.path {
                    ctx.pop();
                }
                None
            }
        }
    }
}

#[derive(Debug)]
struct DeError<'a> {
    kind: ErrorKind,
    message: String,
    path: Vec<String>,
    entry: Option<&'a Entry>,
    sanitized: bool,
}

impl<'a> DeError<'a> {
    fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            path: Vec::new(),
            entry: None,
            sanitized: false,
        }
    }

    fn at(entry: &'a Entry, kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            path: Vec::new(),
            entry: Some(entry),
            sanitized: true,
        }
    }
}

impl Display for DeError<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for DeError<'_> {}

impl de::Error for DeError<'_> {
    fn custom<T: Display>(msg: T) -> Self {
        Self::new(ErrorKind::Deserialize, msg.to_string())
    }
}

struct EntryDeserializer<'a> {
    entry: &'a Entry,
    in_secret: bool,
}

impl<'a> EntryDeserializer<'a> {
    fn scalar_str(&self) -> Result<&'a str, DeError<'a>> {
        match &self.entry.node {
            Node::Scalar(Scalar::String(s)) | Node::Typed { value: s, .. } => Ok(s.as_str()),
            other => Err(DeError::at(
                self.entry,
                ErrorKind::Deserialize,
                format!("invalid type: {}, expected string", other.type_name()),
            )),
        }
    }

    fn syntax_error_if_prefix(&self, prefix: char) -> Result<(), DeError<'a>> {
        if let Node::Typed {
            value,
            parse_error: Some(err),
        } = &self.entry.node
            && value.starts_with(prefix)
        {
            let msg = if self.in_secret {
                "invalid inline structured syntax".to_owned()
            } else {
                err.clone()
            };
            return Err(DeError::at(self.entry, ErrorKind::Syntax, msg));
        }
        Ok(())
    }
}

impl<'de> de::Deserializer<'de> for EntryDeserializer<'de> {
    type Error = DeError<'de>;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        match &self.entry.node {
            Node::Table(table) => visitor.visit_map(TableAccess {
                iter: table.iter(),
                pending: None,
                in_secret: self.in_secret,
            }),
            Node::List(items) => visitor.visit_seq(ListAccess {
                iter: items.iter(),
                index: 0,
                in_secret: self.in_secret,
            }),
            Node::Typed {
                value,
                parse_error: Some(err),
            } if value.starts_with('{') || value.starts_with('[') => {
                let msg = if self.in_secret {
                    "invalid inline structured syntax".to_owned()
                } else {
                    err.clone()
                };
                Err(DeError::at(self.entry, ErrorKind::Syntax, msg))
            }
            Node::Scalar(Scalar::String(s)) | Node::Typed { value: s, .. } => visitor.visit_str(s),
            Node::Scalar(Scalar::OsString(_)) => Err(DeError::at(
                self.entry,
                ErrorKind::Deserialize,
                "invalid type: non-UTF-8 string, expected UTF-8 value",
            )),
            Node::Scalar(Scalar::Bool(b)) => visitor.visit_bool(*b),
            Node::Scalar(Scalar::Int(v)) => {
                if let Ok(i) = i64::try_from(*v) {
                    visitor.visit_i64(i)
                } else {
                    visitor.visit_i128(*v)
                }
            }
            Node::Scalar(Scalar::Uint(v)) => {
                if let Ok(u) = u64::try_from(*v) {
                    visitor.visit_u64(u)
                } else {
                    visitor.visit_u128(*v)
                }
            }
            Node::Scalar(Scalar::Float(f)) => visitor.visit_f64(*f),
            Node::Scalar(Scalar::Null) => visitor.visit_unit(),
        }
    }

    fn deserialize_str<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        visitor.visit_borrowed_str(self.scalar_str()?)
    }

    fn deserialize_string<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        self.deserialize_str(visitor)
    }

    fn deserialize_bool<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        match &self.entry.node {
            Node::Scalar(Scalar::Bool(b)) => visitor.visit_bool(*b),
            Node::Typed { value, .. } => value
                .parse::<bool>()
                .map_err(|_| {
                    let msg = if self.in_secret {
                        "invalid bool".to_owned()
                    } else {
                        format!("invalid bool {value:?}")
                    };
                    DeError::at(self.entry, ErrorKind::Deserialize, msg)
                })
                .and_then(|b| visitor.visit_bool(b)),
            _ => self.deserialize_any(visitor),
        }
    }

    fn deserialize_i8<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        self.deserialize_typed_int(visitor, i8::from_str_radix, Visitor::visit_i8)
    }
    fn deserialize_i16<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        self.deserialize_typed_int(visitor, i16::from_str_radix, Visitor::visit_i16)
    }
    fn deserialize_i32<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        self.deserialize_typed_int(visitor, i32::from_str_radix, Visitor::visit_i32)
    }
    fn deserialize_i64<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        self.deserialize_typed_int(visitor, i64::from_str_radix, Visitor::visit_i64)
    }
    fn deserialize_i128<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        self.deserialize_typed_int(visitor, i128::from_str_radix, Visitor::visit_i128)
    }
    fn deserialize_u8<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        self.deserialize_typed_int(visitor, u8::from_str_radix, Visitor::visit_u8)
    }
    fn deserialize_u16<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        self.deserialize_typed_int(visitor, u16::from_str_radix, Visitor::visit_u16)
    }
    fn deserialize_u32<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        self.deserialize_typed_int(visitor, u32::from_str_radix, Visitor::visit_u32)
    }
    fn deserialize_u64<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        self.deserialize_typed_int(visitor, u64::from_str_radix, Visitor::visit_u64)
    }
    fn deserialize_u128<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        self.deserialize_typed_int(visitor, u128::from_str_radix, Visitor::visit_u128)
    }

    fn deserialize_f32<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        match &self.entry.node {
            Node::Scalar(Scalar::Float(v)) => {
                let n = *v as f32;
                if v.is_finite() && !n.is_finite() {
                    let msg = if self.in_secret {
                        "float is out of range for f32".to_owned()
                    } else {
                        format!("float {v} is out of range for f32")
                    };
                    return Err(DeError::at(self.entry, ErrorKind::Deserialize, msg));
                }
                visitor.visit_f32(n)
            }
            Node::Typed { value, .. } => {
                let v = value.parse::<f32>().map_err(|_| {
                    let msg = if self.in_secret {
                        "invalid f32".to_owned()
                    } else {
                        format!("invalid f32 {value:?}")
                    };
                    DeError::at(self.entry, ErrorKind::Deserialize, msg)
                })?;
                if !v.is_finite() && !is_explicit_non_finite(value) {
                    let msg = if self.in_secret {
                        "float is out of range for f32".to_owned()
                    } else {
                        format!("float {value:?} is out of range for f32")
                    };
                    return Err(DeError::at(self.entry, ErrorKind::Deserialize, msg));
                }
                visitor.visit_f32(v)
            }
            _ => de::Deserializer::deserialize_any(self, visitor),
        }
    }

    fn deserialize_f64<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        if let Node::Typed { value, .. } = &self.entry.node {
            let v = value.parse::<f64>().map_err(|_| {
                let msg = if self.in_secret {
                    "invalid f64".to_owned()
                } else {
                    format!("invalid f64 {value:?}")
                };
                DeError::at(self.entry, ErrorKind::Deserialize, msg)
            })?;
            if !v.is_finite() && !is_explicit_non_finite(value) {
                let msg = if self.in_secret {
                    "float is out of range for f64".to_owned()
                } else {
                    format!("float {value:?} is out of range for f64")
                };
                return Err(DeError::at(self.entry, ErrorKind::Deserialize, msg));
            }
            return visitor.visit_f64(v);
        }
        de::Deserializer::deserialize_any(self, visitor)
    }

    fn deserialize_char<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        let s = self.scalar_str()?;
        let ch = s.parse::<char>().map_err(|_| {
            let msg = if self.in_secret {
                "invalid char, expected single character".to_owned()
            } else {
                format!("invalid char {s:?}, expected single character")
            };
            DeError::at(self.entry, ErrorKind::Deserialize, msg)
        })?;
        visitor.visit_char(ch)
    }

    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        if matches!(self.entry.node, Node::Scalar(Scalar::Null)) {
            visitor.visit_none()
        } else {
            visitor.visit_some(self)
        }
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        visitor.visit_newtype_struct(self)
    }

    fn deserialize_seq<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        self.syntax_error_if_prefix('[')?;
        de::Deserializer::deserialize_any(self, visitor)
    }

    fn deserialize_map<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        self.syntax_error_if_prefix('{')?;
        de::Deserializer::deserialize_any(self, visitor)
    }

    fn deserialize_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        _fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        self.deserialize_map(visitor)
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        _name: &'static str,
        _variants: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        self.syntax_error_if_prefix('{')?;
        match &self.entry.node {
            Node::Scalar(Scalar::String(s)) | Node::Typed { value: s, .. } => {
                visitor.visit_enum(s.as_str().into_deserializer())
            }
            Node::Table(table) if table.len() == 1 => {
                let (key, val) = table.iter().next().unwrap();
                visitor.visit_enum(TableEnumAccess {
                    variant: key.as_str(),
                    payload: val,
                    in_secret: self.in_secret,
                })
            }
            other => Err(DeError::at(
                self.entry,
                ErrorKind::Deserialize,
                format!(
                    "invalid type: {}, expected enum string or single-key table",
                    other.type_name()
                ),
            )),
        }
    }

    serde::forward_to_deserialize_any! {
        bytes byte_buf unit unit_struct tuple tuple_struct identifier ignored_any
    }
}

impl<'de> EntryDeserializer<'de> {
    fn deserialize_typed_int<T, V: Visitor<'de>>(
        self,
        visitor: V,
        parse: fn(&str, u32) -> Result<T, std::num::ParseIntError>,
        visit: fn(V, T) -> Result<V::Value, DeError<'de>>,
    ) -> Result<V::Value, DeError<'de>> {
        if let Node::Typed { value, .. } = &self.entry.node {
            let parsed = parse(value, 10).map_err(|_| {
                let msg = if self.in_secret {
                    "invalid integer".to_owned()
                } else {
                    format!("invalid integer {value:?}")
                };
                DeError::at(self.entry, ErrorKind::Deserialize, msg)
            })?;
            return visit(visitor, parsed);
        }
        de::Deserializer::deserialize_any(self, visitor)
    }
}

struct TableAccess<'a> {
    iter: std::collections::btree_map::Iter<'a, String, Entry>,
    pending: Option<(&'a str, &'a Entry)>,
    in_secret: bool,
}

impl<'de> MapAccess<'de> for TableAccess<'de> {
    type Error = DeError<'de>;

    fn next_key_seed<K: DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, Self::Error> {
        let Some((key, val)) = self.iter.next() else {
            return Ok(None);
        };
        self.pending = Some((key.as_str(), val));
        seed.deserialize(key.as_str().into_deserializer()).map(Some)
    }

    fn next_value_seed<V: DeserializeSeed<'de>>(
        &mut self,
        seed: V,
    ) -> Result<V::Value, Self::Error> {
        let (key, entry) = self
            .pending
            .take()
            .expect("MapAccess::next_value_seed called without next_key_seed");
        seed.deserialize(EntryDeserializer {
            entry,
            in_secret: self.in_secret,
        })
        .map_err(|mut err| {
            err.path.push(key.to_owned());
            if err.entry.is_none() {
                err.entry = Some(entry);
            }
            err
        })
    }

    fn size_hint(&self) -> Option<usize> {
        Some(self.iter.len())
    }
}

struct ListAccess<'a> {
    iter: std::slice::Iter<'a, Entry>,
    index: usize,
    in_secret: bool,
}

impl<'de> SeqAccess<'de> for ListAccess<'de> {
    type Error = DeError<'de>;

    fn next_element_seed<T: DeserializeSeed<'de>>(
        &mut self,
        seed: T,
    ) -> Result<Option<T::Value>, Self::Error> {
        let Some(entry) = self.iter.next() else {
            return Ok(None);
        };
        let idx = self.index;
        self.index += 1;
        seed.deserialize(EntryDeserializer {
            entry,
            in_secret: self.in_secret,
        })
        .map(Some)
        .map_err(|mut err| {
            err.path.push(idx.to_string());
            if err.entry.is_none() {
                err.entry = Some(entry);
            }
            err
        })
    }

    fn size_hint(&self) -> Option<usize> {
        Some(self.iter.len())
    }
}

struct TableEnumAccess<'a> {
    variant: &'a str,
    payload: &'a Entry,
    in_secret: bool,
}

impl<'de> EnumAccess<'de> for TableEnumAccess<'de> {
    type Error = DeError<'de>;
    type Variant = TableVariantAccess<'de>;

    fn variant_seed<V: DeserializeSeed<'de>>(
        self,
        seed: V,
    ) -> Result<(V::Value, Self::Variant), Self::Error> {
        let val = seed.deserialize(self.variant.into_deserializer())?;
        Ok((
            val,
            TableVariantAccess {
                variant: self.variant,
                entry: self.payload,
                in_secret: self.in_secret,
            },
        ))
    }
}

struct TableVariantAccess<'a> {
    variant: &'a str,
    entry: &'a Entry,
    in_secret: bool,
}

impl<'de> VariantAccess<'de> for TableVariantAccess<'de> {
    type Error = DeError<'de>;

    fn unit_variant(self) -> Result<(), Self::Error> {
        match &self.entry.node {
            Node::Table(t) if t.is_empty() => Ok(()),
            Node::Scalar(Scalar::Null) => Ok(()),
            other => Err(DeError::at(
                self.entry,
                ErrorKind::Deserialize,
                format!("invalid type: {}, expected unit variant", other.type_name()),
            )),
        }
    }

    fn newtype_variant_seed<T: DeserializeSeed<'de>>(
        self,
        seed: T,
    ) -> Result<T::Value, Self::Error> {
        seed.deserialize(EntryDeserializer {
            entry: self.entry,
            in_secret: self.in_secret,
        })
        .map_err(|mut err| {
            err.path.push(self.variant.to_owned());
            if err.entry.is_none() {
                err.entry = Some(self.entry);
            }
            err
        })
    }

    fn tuple_variant<V: Visitor<'de>>(
        self,
        _len: usize,
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        de::Deserializer::deserialize_seq(
            EntryDeserializer {
                entry: self.entry,
                in_secret: self.in_secret,
            },
            visitor,
        )
        .map_err(|mut err| {
            err.path.push(self.variant.to_owned());
            if err.entry.is_none() {
                err.entry = Some(self.entry);
            }
            err
        })
    }

    fn struct_variant<V: Visitor<'de>>(
        self,
        _fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        de::Deserializer::deserialize_map(
            EntryDeserializer {
                entry: self.entry,
                in_secret: self.in_secret,
            },
            visitor,
        )
        .map_err(|mut err| {
            err.path.push(self.variant.to_owned());
            if err.entry.is_none() {
                err.entry = Some(self.entry);
            }
            err
        })
    }
}
