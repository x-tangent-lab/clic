//! A text with the place where it was written, for a description that holds
//! a path: one that has no root starts at the folder of the file that gives
//! it, or at the folder that the command works in when an argument gives
//! it.

use std::fmt;
use std::path::PathBuf;

use serde::Deserializer;
use serde::de::{SeqAccess, Visitor};

/// The name under which a text is asked for with the place where it was
/// written. A reader that does not know the name gives the text alone.
pub(crate) const WRITTEN: &str = "$cli_support::written";

/// Reads a text, with the folder where a path that it gives without a root
/// starts. That folder is known when the text comes from a chain of
/// arguments, and is `None` when it is read from anything else.
///
/// It is for a key that may hold a path of the host, in a description that
/// `serde` derives: `#[serde(deserialize_with = "cli_support::written")]`.
pub fn written<'de, D: Deserializer<'de>>(data: D) -> Result<(String, Option<PathBuf>), D::Error> {
    data.deserialize_newtype_struct(WRITTEN, Text)
}

/// Reads a path of the host. One that has no root starts where it was
/// written, when that is known.
pub fn path<'de, D: Deserializer<'de>>(data: D) -> Result<PathBuf, D::Error> {
    let (text, folder) = written(data)?;
    Ok(match folder {
        Some(folder) => folder.join(text),
        None => text.into(),
    })
}

/// Reads a text alone, or a list of a text and of a folder.
struct Text;

impl<'de> Visitor<'de> for Text {
    type Value = (String, Option<PathBuf>);

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a text")
    }

    fn visit_newtype_struct<D: Deserializer<'de>>(self, data: D) -> Result<Self::Value, D::Error> {
        data.deserialize_any(self)
    }

    fn visit_str<E>(self, text: &str) -> Result<Self::Value, E> {
        Ok((text.to_owned(), None))
    }

    fn visit_string<E>(self, text: String) -> Result<Self::Value, E> {
        Ok((text, None))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut placed: A) -> Result<Self::Value, A::Error> {
        let missing = || <A::Error as serde::de::Error>::custom("a text is missing");
        let text = placed.next_element()?.ok_or_else(missing)?;
        Ok((text, placed.next_element()?))
    }
}
