//! Internal zero-dependency syntax helpers shared by `x-tangent-lab-clic`
//! and `x-tangent-lab-clic-derive`. Not part of the public `clic` API.

#![warn(missing_docs)]

pub mod kebab;
pub mod remap_pattern;

/// Whether `ch` is a valid single-character short CLI flag (any printable
/// ASCII character except `-` and `=`).
pub const fn is_valid_short_flag(ch: char) -> bool {
    ch.is_ascii_graphic() && ch != '-' && ch != '='
}
