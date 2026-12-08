//! Zero-dependency `#[derive(Clic)]` procedural macro generating runtime
//! schema descriptors, compile-time conflict checks, and direct typed tree
//! readers for `clic`.

mod codegen;
#[path = "../../src/kebab.rs"]
mod kebab;
mod parse;
#[path = "../../src/remap_pattern.rs"]
mod remap_pattern;

use proc_macro::TokenStream;

use crate::parse::{Item, compile_error_stream, parse_item};

/// Derives `clic::Clic`, `clic::Value`, and `clic::Flatten` (on structs) or
/// `clic::Value` and `clic::Subcommand` (on enums).
#[proc_macro_derive(Clic, attributes(clic))]
pub fn derive_clic(input: TokenStream) -> TokenStream {
    let item = match parse_item(input) {
        Ok(item) => item,
        Err(err) => return compile_error_stream(err),
    };
    let generated = match &item {
        Item::Struct(s) => codegen::expand_struct(s),
        Item::Enum(e) => codegen::expand_enum(e),
    };
    match generated {
        Ok(stream) => stream,
        Err(err) => compile_error_stream(err),
    }
}
