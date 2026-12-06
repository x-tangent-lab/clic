//! A string with the folder where it was written, for a description that holds
//! a path: one that has no root starts at the folder of the file that gives
//! it, or at the folder that the command works in when an argument gives it.

use std::borrow::Borrow;
#[cfg(feature = "chain")]
use std::cell::Cell;
use std::ffi::OsStr;
use std::fmt;
use std::ops::Deref;
use std::path::{self, PathBuf};

use serde::de::Visitor;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// The name under which a string is asked for with the folder where it was
/// written. A reader that does not know the name gives the string alone.
pub(crate) const WRITTEN: &str = "$clic::written";

#[cfg(feature = "chain")]
thread_local! {
    /// The folder of the entry currently handed to [`Text`] by the chain
    /// reader. Set only for the duration of that call so no other deserializer
    /// can spoof a folder and non-UTF-8 paths pass through losslessly.
    static FOLDER: Cell<Option<PathBuf>> = const { Cell::new(None) };
}

/// Runs `read` with `folder` available to [`Text`], restoring the previous
/// slot value on exit.
#[cfg(feature = "chain")]
pub(crate) fn with_folder<T>(folder: PathBuf, read: impl FnOnce() -> T) -> T {
    struct Reset(Option<PathBuf>);
    impl Drop for Reset {
        fn drop(&mut self) {
            FOLDER.with(|slot| slot.set(self.0.take()));
        }
    }
    let previous = FOLDER.with(|slot| slot.replace(Some(folder)));
    let _reset = Reset(previous);
    read()
}

fn take_folder() -> Option<PathBuf> {
    #[cfg(feature = "chain")]
    {
        FOLDER.with(Cell::take)
    }
    #[cfg(not(feature = "chain"))]
    {
        None
    }
}

/// A filesystem path resolved relative to the file or working directory where
/// it was written when deserialized from a chain.
///
/// Works directly as a field type or inside `Option`, `Vec`, `BTreeMap`, and
/// nested containers without `#[serde(deserialize_with = ...)]`.
#[derive(Debug, Default, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Path(pub PathBuf);

impl Path {
    /// Returns the inner [`PathBuf`].
    pub fn into_inner(self) -> PathBuf {
        self.0
    }
}

impl Deref for Path {
    type Target = path::Path;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl AsRef<path::Path> for Path {
    fn as_ref(&self) -> &path::Path {
        &self.0
    }
}

impl AsRef<OsStr> for Path {
    fn as_ref(&self) -> &OsStr {
        self.0.as_os_str()
    }
}

impl Borrow<path::Path> for Path {
    fn borrow(&self) -> &path::Path {
        &self.0
    }
}

impl From<PathBuf> for Path {
    fn from(path: PathBuf) -> Self {
        Self(path)
    }
}

impl From<&path::Path> for Path {
    fn from(path: &path::Path) -> Self {
        Self(path.to_path_buf())
    }
}

impl From<&str> for Path {
    fn from(path: &str) -> Self {
        Self(PathBuf::from(path))
    }
}

impl From<String> for Path {
    fn from(path: String) -> Self {
        Self(PathBuf::from(path))
    }
}

impl From<Path> for PathBuf {
    fn from(path: Path) -> Self {
        path.0
    }
}

impl PartialEq<PathBuf> for Path {
    fn eq(&self, other: &PathBuf) -> bool {
        self.0 == *other
    }
}

impl PartialEq<path::Path> for Path {
    fn eq(&self, other: &path::Path) -> bool {
        self.0 == other
    }
}

impl PartialEq<&path::Path> for Path {
    fn eq(&self, other: &&path::Path) -> bool {
        self.0 == *other
    }
}

impl Serialize for Path {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Path {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        path(deserializer).map(Self)
    }
}

/// Reads a string, with the folder where a path that it gives without a root
/// starts. That folder is known when the string comes from a chain of
/// arguments, and is `None` when it is read from anything else.
///
/// It is for a key that may hold a path of the host, in a description that
/// `serde` derives: `#[serde(deserialize_with = "clic::written")]`.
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

/// Reads a string, taking the folder set by the chain reader if any.
struct Text;

impl<'de> Visitor<'de> for Text {
    type Value = (String, Option<PathBuf>);

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a string")
    }

    fn visit_newtype_struct<D: Deserializer<'de>>(self, data: D) -> Result<Self::Value, D::Error> {
        data.deserialize_string(self)
    }

    fn visit_str<E>(self, text: &str) -> Result<Self::Value, E> {
        Ok((text.to_owned(), take_folder()))
    }

    fn visit_string<E>(self, text: String) -> Result<Self::Value, E> {
        Ok((text, take_folder()))
    }
}
