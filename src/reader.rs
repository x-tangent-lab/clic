//! Reads the tree that a chain leaves into a description, and says where
//! what is wrong was written.
//!
//! A table gives a map or a struct. A list gives its values, each read on its
//! own with where it was written. A value that is written in TOML is read as
//! TOML reads it. A value that was typed in an operation is read as what its
//! key takes: text, a number, or one of two words.

use std::fmt::{self, Display};
use std::rc::Rc;

use serde::de::value::StrDeserializer;
use serde::de::{
    self, DeserializeSeed, EnumAccess, Error as _, IntoDeserializer, MapAccess, SeqAccess,
    Unexpected, VariantAccess, Visitor,
};
use serde::{Deserialize, Deserializer};
use toml::de::ValueDeserializer;

use crate::chain::{Entry, Node, Origin, Raw, Table, format_path};
use crate::placed::{self, WRITTEN};
use crate::{Error, ErrorKind};

/// What is wrong in a chain, for the description that was asked.
#[derive(Debug)]
pub(crate) struct Wrong {
    kind: ErrorKind,
    message: String,
    /// The keys that lead to what is wrong, the innermost first.
    keys: Vec<String>,
    /// How its origin is named, and the line of its file, once known.
    place: Option<(String, Option<String>)>,
}

impl Wrong {
    /// Builds a TOML syntax error without a place yet.
    fn syntax(message: impl Display) -> Wrong {
        Wrong {
            kind: ErrorKind::Syntax,
            message: message.to_string(),
            keys: Vec::new(),
            place: None,
        }
    }

    /// Formats what is wrong after where it was written: the file or the
    /// argument, then the keys that lead to it, and the line of a file.
    pub(crate) fn into_error(self) -> Error {
        let keys = match self.keys.as_slice() {
            [] => String::new(),
            keys => format!("`{}`: ", format_path(keys.iter().rev().map(String::as_str))),
        };
        let message = match self.place {
            Some((name, Some(line))) => format!("{name}: {keys}{}\n{line}", self.message),
            Some((name, None)) => format!("{name}: {keys}{}", self.message),
            None => format!("{keys}{}", self.message),
        };
        Error::new(self.kind, message)
    }

    /// Says where it was written, unless that is known more closely.
    fn at(mut self, entry: &Entry) -> Wrong {
        if self.place.is_none() && !entry.from.name.is_empty() {
            let line = entry.at.and_then(|at| entry.from.line(at));
            self.place = Some((entry.from.name.clone(), line));
        }
        self
    }

    /// Adds the key that leads to it.
    fn under(mut self, key: &str) -> Wrong {
        self.keys.push(key.to_owned());
        self
    }
}

impl Display for Wrong {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for Wrong {}

impl de::Error for Wrong {
    fn custom<T: Display>(message: T) -> Wrong {
        Wrong {
            kind: ErrorKind::Deserialize,
            message: message.to_string(),
            keys: Vec::new(),
            place: None,
        }
    }
}

/// What TOML says is wrong in a value, without where: the keys and the
/// place are added on the way out.
fn from_toml(error: toml::de::Error) -> Wrong {
    Wrong::custom(error.message())
}

/// Reads the tree of a chain into a description.
pub(crate) fn read<T: for<'de> Deserialize<'de>>(root: Table) -> Result<T, Wrong> {
    let root = Entry {
        node: Node::Table(root),
        from: Rc::new(Origin {
            name: String::new(),
            folder: Default::default(),
            text: None,
        }),
        at: None,
    };
    T::deserialize(Reader(&root))
}

/// Reads what one key holds.
struct Reader<'a>(&'a Entry);

impl<'a> Reader<'a> {
    /// Reads a value that is written in TOML as TOML reads it.
    fn toml(&self, raw: &'a Raw) -> Result<ValueDeserializer<'a>, Wrong> {
        ValueDeserializer::parse(self.0.raw(raw)).map_err(from_toml)
    }

    /// The text of a value, for a key that takes a text.
    fn text(&self) -> Result<String, Wrong> {
        match &self.0.node {
            Node::Typed { value, .. } => Ok(value.clone()),
            Node::Toml(text) => String::deserialize(self.toml(text)?).map_err(from_toml),
            Node::Table(_) => Err(Wrong::invalid_type(Unexpected::Map, &"a string")),
            Node::List(_) => Err(Wrong::invalid_type(Unexpected::Seq, &"a string")),
        }
    }
}

/// Reads a number of one kind: a value that was typed is parsed as it.
macro_rules! number {
    ($($method:ident $visit:ident $kind:ty,)*) => {$(
        fn $method<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Wrong> {
            match &self.0.node {
                Node::Typed { value: typed, .. } => match typed.parse::<$kind>() {
                    Ok(number) => visitor.$visit(number),
                    Err(_) => Err(Wrong::invalid_value(Unexpected::Str(typed), &visitor)),
                },
                Node::Toml(text) => self.toml(text)?.$method(visitor).map_err(from_toml),
                Node::Table(_) => Err(Wrong::invalid_type(Unexpected::Map, &visitor)),
                Node::List(_) => Err(Wrong::invalid_type(Unexpected::Seq, &visitor)),
            }
        }
    )*};
}

/// Reads a text of one kind: a value that was typed is the text.
macro_rules! text {
    ($($method:ident,)*) => {$(
        fn $method<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Wrong> {
            match &self.0.node {
                Node::Typed { value: typed, .. } => visitor.visit_str(typed),
                Node::Toml(text) => self.toml(text)?.$method(visitor).map_err(from_toml),
                Node::Table(_) => Err(Wrong::invalid_type(Unexpected::Map, &visitor)),
                Node::List(_) => Err(Wrong::invalid_type(Unexpected::Seq, &visitor)),
            }
        }
    )*};
}

impl<'de> Deserializer<'de> for Reader<'de> {
    type Error = Wrong;

    number! {
        deserialize_bool visit_bool bool,
        deserialize_i8 visit_i8 i8,
        deserialize_i16 visit_i16 i16,
        deserialize_i32 visit_i32 i32,
        deserialize_i64 visit_i64 i64,
        deserialize_i128 visit_i128 i128,
        deserialize_u8 visit_u8 u8,
        deserialize_u16 visit_u16 u16,
        deserialize_u32 visit_u32 u32,
        deserialize_u64 visit_u64 u64,
        deserialize_u128 visit_u128 u128,
        deserialize_f32 visit_f32 f32,
        deserialize_f64 visit_f64 f64,
        deserialize_char visit_char char,
    }

    text! {
        deserialize_str,
        deserialize_string,
        deserialize_identifier,
    }

    fn deserialize_bytes<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Wrong> {
        match &self.0.node {
            Node::Typed { value: typed, .. } => visitor.visit_bytes(typed.as_bytes()),
            Node::Toml(text) => self
                .toml(text)?
                .deserialize_bytes(visitor)
                .map_err(from_toml),
            Node::Table(_) => Err(Wrong::invalid_type(Unexpected::Map, &visitor)),
            Node::List(_) => self.deserialize_any(visitor),
        }
    }

    fn deserialize_byte_buf<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Wrong> {
        self.deserialize_bytes(visitor)
    }

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Wrong> {
        match &self.0.node {
            Node::Table(table) => visitor.visit_map(Keys::new(table)),
            Node::List(list) => visitor.visit_seq(Items(list.iter())),
            Node::Toml(text) => self.toml(text)?.deserialize_any(visitor).map_err(from_toml),
            Node::Typed { value: typed, .. } => visitor.visit_str(typed),
        }
    }

    fn deserialize_map<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Wrong> {
        match &self.0.node {
            Node::Table(table) => visitor.visit_map(Keys::new(table)),
            Node::List(_) => Err(Wrong::invalid_type(Unexpected::Seq, &visitor)),
            Node::Toml(text) => self.toml(text)?.deserialize_map(visitor).map_err(from_toml),
            Node::Typed {
                value,
                toml_error: Some(error),
            } if value.starts_with('{') => Err(Wrong::syntax(error)),
            Node::Typed { value: typed, .. } => {
                Err(Wrong::invalid_type(Unexpected::Str(typed), &visitor))
            }
        }
    }

    fn deserialize_struct<V: Visitor<'de>>(
        self,
        name: &'static str,
        fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Wrong> {
        match &self.0.node {
            Node::Toml(text) => self
                .toml(text)?
                .deserialize_struct(name, fields, visitor)
                .map_err(from_toml),
            _ => self.deserialize_map(visitor),
        }
    }

    fn deserialize_seq<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Wrong> {
        match &self.0.node {
            Node::Table(_) => Err(Wrong::invalid_type(Unexpected::Map, &visitor)),
            Node::List(_) => self.deserialize_any(visitor),
            Node::Toml(text) => self.toml(text)?.deserialize_seq(visitor).map_err(from_toml),
            Node::Typed {
                value,
                toml_error: Some(error),
            } if value.starts_with('[') => Err(Wrong::syntax(error)),
            Node::Typed { value: typed, .. } => {
                Err(Wrong::invalid_type(Unexpected::Str(typed), &visitor))
            }
        }
    }

    fn deserialize_tuple<V: Visitor<'de>>(
        self,
        _length: usize,
        visitor: V,
    ) -> Result<V::Value, Wrong> {
        self.deserialize_seq(visitor)
    }

    fn deserialize_tuple_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        _length: usize,
        visitor: V,
    ) -> Result<V::Value, Wrong> {
        self.deserialize_seq(visitor)
    }

    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Wrong> {
        visitor.visit_some(self)
    }

    fn deserialize_unit<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Wrong> {
        self.deserialize_any(visitor)
    }

    fn deserialize_unit_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        visitor: V,
    ) -> Result<V::Value, Wrong> {
        self.deserialize_any(visitor)
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        name: &'static str,
        visitor: V,
    ) -> Result<V::Value, Wrong> {
        if name != WRITTEN {
            return visitor.visit_newtype_struct(self);
        }
        // A string that is asked for with where it was written.
        let text = self.text()?;
        placed::with_folder(self.0.from.folder.clone(), || visitor.visit_string(text))
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        name: &'static str,
        variants: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Wrong> {
        match &self.0.node {
            // A table that holds one key is the variant of that name.
            Node::Table(table) => match table.iter().next() {
                Some((variant, entry)) if table.len() == 1 => {
                    visitor.visit_enum(Variant { variant, entry })
                }
                _ => Err(Wrong::custom("a table that holds one key was expected")),
            },
            Node::List(_) => Err(Wrong::invalid_type(Unexpected::Seq, &visitor)),
            Node::Toml(text) => {
                let read = self.toml(text)?.deserialize_enum(name, variants, visitor);
                read.map_err(from_toml)
            }
            Node::Typed {
                value,
                toml_error: Some(error),
            } if value.starts_with('{') => Err(Wrong::syntax(error)),
            Node::Typed { value: typed, .. } => {
                let named: StrDeserializer<'_, Wrong> = typed.as_str().into_deserializer();
                visitor.visit_enum(named)
            }
        }
    }

    fn deserialize_ignored_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Wrong> {
        visitor.visit_unit()
    }
}

/// The keys of a table, read one after another in their order as a map.
struct Keys<'a> {
    entries: std::collections::btree_map::Iter<'a, String, Entry>,
    /// The one whose value is read next.
    held: Option<(&'a String, &'a Entry)>,
}

impl<'a> Keys<'a> {
    fn new(table: &'a Table) -> Keys<'a> {
        let (entries, held) = (table.iter(), None);
        Keys { entries, held }
    }
}

impl<'de> MapAccess<'de> for Keys<'de> {
    type Error = Wrong;

    fn next_key_seed<K: DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, Wrong> {
        self.held = self.entries.next();
        let Some((key, entry)) = self.held else {
            return Ok(None);
        };
        let named: StrDeserializer<'_, Wrong> = key.as_str().into_deserializer();
        // A key that the description does not have is shown where it is.
        let read = seed.deserialize(named).map_err(|wrong| wrong.at(entry))?;
        Ok(Some(read))
    }

    fn next_value_seed<V: DeserializeSeed<'de>>(&mut self, seed: V) -> Result<V::Value, Wrong> {
        let (key, entry) = self
            .held
            .take()
            .ok_or_else(|| Wrong::custom("no key was read"))?;
        let read = seed.deserialize(Reader(entry));
        read.map_err(|wrong| wrong.at(entry).under(key))
    }
}

/// The values of a list, read one after another.
struct Items<'a>(std::slice::Iter<'a, Entry>);

impl<'de> SeqAccess<'de> for Items<'de> {
    type Error = Wrong;

    fn next_element_seed<T: DeserializeSeed<'de>>(
        &mut self,
        seed: T,
    ) -> Result<Option<T::Value>, Wrong> {
        let Some(entry) = self.0.next() else {
            return Ok(None);
        };
        let read = seed.deserialize(Reader(entry));
        read.map(Some).map_err(|wrong| wrong.at(entry))
    }
}

/// A variant of an enum that is given as a table of one key.
struct Variant<'a> {
    variant: &'a str,
    entry: &'a Entry,
}

impl<'de> EnumAccess<'de> for Variant<'de> {
    type Error = Wrong;
    type Variant = Variant<'de>;

    fn variant_seed<V: DeserializeSeed<'de>>(
        self,
        seed: V,
    ) -> Result<(V::Value, Variant<'de>), Wrong> {
        let named: StrDeserializer<'_, Wrong> = self.variant.into_deserializer();
        let variant = seed
            .deserialize(named)
            .map_err(|wrong| wrong.at(self.entry))?;
        Ok((variant, self))
    }
}

impl<'de> VariantAccess<'de> for Variant<'de> {
    type Error = Wrong;

    fn unit_variant(self) -> Result<(), Wrong> {
        let reader = Reader(self.entry);
        match &self.entry.node {
            Node::Table(table) if table.is_empty() => Ok(()),
            Node::Table(_) => Err(Wrong::custom("expected empty table")),
            Node::List(_) => Err(Wrong::invalid_type(Unexpected::Seq, &"unit variant")),
            Node::Toml(text) => reader.toml(text)?.deserialize_any(Unit).map_err(from_toml),
            Node::Typed { value: typed, .. } => {
                Err(Wrong::invalid_type(Unexpected::Str(typed), &"unit variant"))
            }
        }
        .map_err(|wrong| wrong.at(self.entry).under(self.variant))
    }

    fn newtype_variant_seed<T: DeserializeSeed<'de>>(self, seed: T) -> Result<T::Value, Wrong> {
        seed.deserialize(Reader(self.entry))
            .map_err(|wrong| wrong.at(self.entry).under(self.variant))
    }

    fn tuple_variant<V: Visitor<'de>>(self, _length: usize, visitor: V) -> Result<V::Value, Wrong> {
        Reader(self.entry)
            .deserialize_seq(visitor)
            .map_err(|wrong| wrong.at(self.entry).under(self.variant))
    }

    fn struct_variant<V: Visitor<'de>>(
        self,
        _fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Wrong> {
        Reader(self.entry)
            .deserialize_map(visitor)
            .map_err(|wrong| wrong.at(self.entry).under(self.variant))
    }
}

/// Refuses any scalar value where a unit variant was expected.
struct Unit;

impl<'de> Visitor<'de> for Unit {
    type Value = ();

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("unit variant")
    }
}
