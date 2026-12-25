//! Compile-time checks and Rust code generation for `#[derive(Clic)]` structs
//! and enums.

use std::collections::BTreeSet;
use std::fmt::{self, Write as _};

use proc_macro::{Delimiter, Group, Span, TokenStream, TokenTree};

use crate::kebab::to_kebab_case;
use crate::parse::{
    BoundNum, DefaultAttr, DeriveError, EnumItem, EnvPrefixAttr, FieldAttrs, FieldDef,
    FieldEnvAttr, FieldPromptAttr, LeafParserAttr, MetaAttrs, MetaFlagAttr, OverrideSyntaxAttr,
    RemapAttr, RemapSegAttr, StructBody, StructItem, ValueHintAttr, VariantDef, VariantKind,
    strip_raw_ident,
};

const SPLICE_PREFIX: &str = "__clic_derive_splice_";
const SPAN_PUSH_PREFIX: &str = "__clic_derive_span_push_";
const SPAN_POP_MARKER: &str = "__clic_derive_span_pop__";

/// Text template buffer that splices original user [`TokenTree`]s back with
/// their source spans and locates emitted code blocks at field/attribute spans.
struct CodeBuf {
    code: String,
    splices: Vec<Vec<TokenTree>>,
    spans: Vec<Span>,
}

impl CodeBuf {
    fn new() -> Self {
        Self {
            code: String::new(),
            splices: Vec::new(),
            spans: Vec::new(),
        }
    }

    fn splice(&mut self, tokens: &[TokenTree]) -> String {
        let id = self.splices.len();
        self.splices.push(tokens.to_vec());
        format!("{SPLICE_PREFIX}{id}__")
    }

    fn with_span(&mut self, span: Span, f: impl FnOnce(&mut Self)) {
        let id = self.spans.len();
        self.spans.push(span);
        let _ = write!(self.code, " {SPAN_PUSH_PREFIX}{id}__ ");
        f(self);
        let _ = write!(self.code, " {SPAN_POP_MARKER} ");
    }

    fn span_wrap(&mut self, span: Span, snippet: &str) -> String {
        let id = self.spans.len();
        self.spans.push(span);
        format!("{SPAN_PUSH_PREFIX}{id}__ {snippet} {SPAN_POP_MARKER}")
    }

    fn into_token_stream(self) -> TokenStream {
        let raw: TokenStream = self.code.parse().unwrap_or_else(|e| {
            panic!(
                "clic-derive emitted invalid Rust syntax: {e}\n{}",
                self.code
            )
        });
        let mut span_stack = vec![Span::call_site()];
        rewrite_stream(raw, &mut span_stack, &self.spans, &self.splices)
    }
}

impl fmt::Write for CodeBuf {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        self.code.push_str(s);
        Ok(())
    }
}

fn rewrite_stream(
    stream: TokenStream,
    span_stack: &mut Vec<Span>,
    spans: &[Span],
    splices: &[Vec<TokenTree>],
) -> TokenStream {
    let mut out = Vec::new();
    for tt in stream {
        let cur_span = *span_stack.last().expect("span stack underflow");
        match tt {
            TokenTree::Ident(id) => {
                let s = id.to_string();
                if s == SPAN_POP_MARKER {
                    if span_stack.len() > 1 {
                        span_stack.pop();
                    }
                    continue;
                }
                if let Some(idx) = parse_marker_idx(&s, SPAN_PUSH_PREFIX)
                    && let Some(&target) = spans.get(idx)
                {
                    span_stack.push(Span::call_site().located_at(target));
                    continue;
                }
                if let Some(idx) = parse_marker_idx(&s, SPLICE_PREFIX)
                    && let Some(tokens) = splices.get(idx)
                {
                    out.extend(tokens.iter().cloned());
                    continue;
                }
                let mut tt = TokenTree::Ident(id);
                tt.set_span(cur_span);
                out.push(tt);
            }
            TokenTree::Group(g) => {
                let inner = rewrite_stream(g.stream(), span_stack, spans, splices);
                let mut new_g = Group::new(g.delimiter(), inner);
                new_g.set_span(cur_span);
                out.push(TokenTree::Group(new_g));
            }
            TokenTree::Punct(mut p) => {
                p.set_span(cur_span);
                out.push(TokenTree::Punct(p));
            }
            TokenTree::Literal(mut l) => {
                l.set_span(cur_span);
                out.push(TokenTree::Literal(l));
            }
        }
    }
    out.into_iter().collect()
}

fn parse_marker_idx(ident: &str, prefix: &str) -> Option<usize> {
    ident
        .strip_prefix(prefix)
        .and_then(|rest| rest.strip_suffix("__"))
        .and_then(|digits| digits.parse::<usize>().ok())
}

pub fn expand_struct(item: &StructItem) -> Result<TokenStream, DeriveError> {
    let fields = match &item.body {
        StructBody::Named(fields) => fields,
        StructBody::Newtype(inner) => return expand_newtype_struct(item, inner),
    };
    validate_fields(
        fields,
        item.attrs.overrides != OverrideSyntaxAttr::Bare,
        item.attrs.no_cli,
        &item.attrs.remaps,
    )?;

    let subcommand = fields.iter().find(|f| f.attrs.subcommand);
    let scope_defaults = (item.attrs.no_cli, item.attrs.no_config, item.attrs.no_env);

    let ident = &item.ident;
    let mut out = CodeBuf::new();
    writeln!(out, "const _: () = {{").unwrap();

    emit_leaf_adapters(&mut out, "S", fields);
    emit_fields_const(&mut out, "S", "__FIELDS", fields, scope_defaults);
    emit_default_checks(&mut out, "S", fields);
    emit_constraint_checks(&mut out, "S", fields);
    emit_remaps_const(&mut out, "__REMAPS", &item.attrs.remaps);
    writeln!(
        out,
        "    const _: () = ::clic::__private::schema::assert_valid_positionals(__FIELDS);"
    )
    .unwrap();

    if let Some(sub) = subcommand {
        out.with_span(sub.span, |out| {
            let sub_ty = out.splice(&sub.ty);
            writeln!(
                out,
                "    const __SUBS: &'static [::clic::__private::schema::SubcommandSpec] = <{sub_ty} as ::clic::SubcommandField>::SUBCOMMANDS;"
            )
            .unwrap();
            writeln!(
                out,
                "    const __SUB_REQ: bool = <{sub_ty} as ::clic::SubcommandField>::REQUIRED;"
            )
            .unwrap();
            writeln!(
                out,
                "    const __SUB_VALID: bool = <{sub_ty} as ::clic::SubcommandField>::ALL_VALID_SCOPES;"
            )
            .unwrap();
        });
    } else {
        writeln!(
            out,
            "    const __SUBS: &'static [::clic::__private::schema::SubcommandSpec] = &[];"
        )
        .unwrap();
        writeln!(out, "    const __SUB_REQ: bool = false;").unwrap();
        writeln!(out, "    const __SUB_VALID: bool = true;").unwrap();
    }

    writeln!(out, "    impl ::clic::__private::Sealed for {ident} {{}}").unwrap();

    if subcommand.is_none() {
        writeln!(out, "    impl ::clic::Flatten for {ident} {{").unwrap();
        writeln!(
            out,
            "        const FIELDS: &'static [::clic::__private::schema::FieldSpec] = __FIELDS;"
        )
        .unwrap();
        writeln!(
            out,
            "        fn read_flattened(\n            __table: &::clic::tree::Table,\n            __container: ::core::option::Option<&::clic::tree::Entry>,\n            __ctx: &mut ::clic::value::ReadCtx,\n        ) -> ::core::option::Option<Self> {{"
        )
        .unwrap();
        if item.attrs.no_config {
            writeln!(
                out,
                "            __ctx.with_scope_no_config(true, |__ctx| {{"
            )
            .unwrap();
        }
        emit_read_fields_body(
            &mut out,
            "S",
            "Self",
            "__FIELDS",
            fields,
            false,
            &item.attrs.validators,
        );
        if item.attrs.no_config {
            writeln!(out, "            }})").unwrap();
        }
        writeln!(out, "        }}").unwrap();
        writeln!(
            out,
            "        fn validate_flattened(&self, __ctx: &mut ::clic::value::ReadCtx) {{\n            <Self as ::clic::Value>::validate_into(self, __ctx);\n        }}"
        )
        .unwrap();
        emit_flattened_field_active(&mut out, "S", fields);
        writeln!(out, "    }}").unwrap();
    }

    // A nested struct whose fields are all optional or defaulted can be omitted
    // from config/env/CLI and materialized from its field defaults.
    if subcommand.is_none() {
        writeln!(
            out,
            "    const __ALL_DEFAULTED: bool = {{\n        let mut __all = true;\n        let mut __i = 0usize;\n        while __i < __FIELDS.len() {{\n            if __FIELDS[__i].required {{\n                __all = false;\n                break;\n            }}\n            __i += 1;\n        }}\n        __all\n    }};"
        )
        .unwrap();
    } else {
        writeln!(out, "    const __ALL_DEFAULTED: bool = false;").unwrap();
    }

    writeln!(out, "    impl ::clic::Value for {ident} {{").unwrap();
    writeln!(
        out,
        "        const TYPE_SPEC: ::clic::__private::schema::TypeSpec = ::clic::__private::schema::TypeSpec::Struct(__FIELDS);"
    )
    .unwrap();
    writeln!(
        out,
        "        const HAS_IMPLICIT_DEFAULT: bool = __ALL_DEFAULTED;"
    )
    .unwrap();
    writeln!(out, "        const IS_SCOPE: bool = true;").unwrap();
    writeln!(
        out,
        "        const SCOPE_FIELDS: &'static [::clic::__private::schema::FieldSpec] = __FIELDS;"
    )
    .unwrap();
    writeln!(
        out,
        "        const SCOPE_SUBCOMMANDS: &'static [::clic::__private::schema::SubcommandSpec] = __SUBS;"
    )
    .unwrap();
    writeln!(
        out,
        "        const SCOPE_SUBCOMMAND_REQUIRED: bool = __SUB_REQ;"
    )
    .unwrap();
    writeln!(
        out,
        "        const SCOPE_NO_CLI: bool = {};",
        item.attrs.no_cli
    )
    .unwrap();
    writeln!(
        out,
        "        const SCOPE_NO_CONFIG: bool = {};",
        item.attrs.no_config
    )
    .unwrap();
    writeln!(
        out,
        "        const SCOPE_NO_ENV: bool = {};",
        item.attrs.no_env
    )
    .unwrap();
    writeln!(
        out,
        "        const SCOPE_REMAPS: &'static [::clic::__private::schema::RemapSpec] = __REMAPS;"
    )
    .unwrap();
    writeln!(
        out,
        "        fn implicit_default() -> ::core::option::Option<Self> {{\n            if !Self::HAS_IMPLICIT_DEFAULT {{\n                return ::core::option::Option::None;\n            }}\n            let __empty = ::clic::tree::Table::new();\n            let mut __ctx = ::clic::value::ReadCtx::new();\n            let __out = Self::read_scope(&__empty, &[], ::core::option::Option::None, &mut __ctx);\n            if __ctx.finish().is_ok() {{\n                __out\n            }} else {{\n                ::core::option::Option::None\n            }}\n        }}"
    )
    .unwrap();
    writeln!(
        out,
        "        fn read(\n            __entry: &::clic::tree::Entry,\n            __ctx: &mut ::clic::value::ReadCtx,\n        ) -> ::core::option::Option<Self> {{"
    )
    .unwrap();
    writeln!(
        out,
        "            let __table = ::clic::value::expect_table(__entry, __ctx)?;"
    )
    .unwrap();
    writeln!(
        out,
        "            Self::read_scope(__table, &[], ::core::option::Option::Some(__entry), __ctx)"
    )
    .unwrap();
    writeln!(out, "        }}").unwrap();
    writeln!(
        out,
        "        fn read_scope(\n            __table: &::clic::tree::Table,\n            __active_subcommands: &[::std::string::String],\n            __container: ::core::option::Option<&::clic::tree::Entry>,\n            __ctx: &mut ::clic::value::ReadCtx,\n        ) -> ::core::option::Option<Self> {{"
    )
    .unwrap();
    if subcommand.is_none() {
        writeln!(out, "            let _ = __active_subcommands;").unwrap();
    }
    writeln!(
        out,
        "            ::clic::value::check_unknown_keys(__table, Self::SCOPE_FIELDS, Self::SCOPE_SUBCOMMANDS, __ctx);"
    )
    .unwrap();
    if item.attrs.no_config {
        writeln!(
            out,
            "            __ctx.with_scope_no_config(true, |__ctx| {{"
        )
        .unwrap();
    }
    emit_read_fields_body(
        &mut out,
        "S",
        "Self",
        "__FIELDS",
        fields,
        subcommand.is_some(),
        &item.attrs.validators,
    );
    if item.attrs.no_config {
        writeln!(out, "            }})").unwrap();
    }
    writeln!(out, "        }}").unwrap();
    writeln!(
        out,
        "        fn validate_into(&self, __ctx: &mut ::clic::value::ReadCtx) {{"
    )
    .unwrap();
    emit_validate_fields_body(
        &mut out,
        "S",
        "__FIELDS",
        fields,
        &item.attrs.validators,
        true,
        "            ",
    );
    writeln!(out, "        }}").unwrap();
    if subcommand.is_none() {
        writeln!(
            out,
            "        fn field_active(&self, __path: &str) -> bool {{\n            <Self as ::clic::Flatten>::flattened_field_active(self, __path).unwrap_or(false)\n        }}"
        )
        .unwrap();
    }
    writeln!(
        out,
        "        fn to_node(&self) -> ::core::option::Option<::clic::tree::Node> {{"
    )
    .unwrap();
    emit_struct_to_node_body(&mut out, fields, true, "            ");
    writeln!(out, "        }}").unwrap();
    writeln!(out, "    }}").unwrap();

    // `impl Clic` for every struct (compile-time `assert_valid_spec` fires when
    // `<Self as Clic>::SPEC` is referenced by `parse`, `parse_from`, etc.).
    let fallback_name = to_kebab_case(strip_raw_ident(ident));
    let name_expr = match &item.attrs.name {
        Some(explicit) => rust_str(explicit),
        None => format!(
            "match ::core::option_env!(\"CARGO_BIN_NAME\") {{ ::core::option::Option::Some(n) if !n.is_empty() => n, _ => match ::core::option_env!(\"CARGO_PKG_NAME\") {{ ::core::option::Option::Some(n) if !n.is_empty() => n, _ => {} }} }}",
            rust_str(&fallback_name)
        ),
    };
    let version_expr = match &item.attrs.version {
        crate::parse::VersionAttr::None => "::core::option::Option::None".to_owned(),
        crate::parse::VersionAttr::CargoPkg => {
            "::core::option_env!(\"CARGO_PKG_VERSION\")".to_owned()
        }
        crate::parse::VersionAttr::Explicit(v) => {
            format!("::core::option::Option::Some({})", rust_str(v))
        }
    };
    let about_str = item.attrs.about.as_deref().unwrap_or(&item.doc);
    let env_prefix_expr = match &item.attrs.env_prefix {
        EnvPrefixAttr::Auto => "::clic::__private::schema::EnvPrefix::Auto".to_owned(),
        EnvPrefixAttr::Custom(p) => {
            format!(
                "::clic::__private::schema::EnvPrefix::Custom({})",
                rust_str(p)
            )
        }
        EnvPrefixAttr::Disabled => "::clic::__private::schema::EnvPrefix::Disabled".to_owned(),
    };
    let config_names_expr = str_slice_expr(&item.attrs.config_names);
    let stop_at_expr = str_slice_expr(&item.attrs.discover.stop_at);
    let overrides_expr = match item.attrs.overrides {
        OverrideSyntaxAttr::Flag => "::clic::__private::schema::OverrideSyntax::Flag",
        OverrideSyntaxAttr::Bare => "::clic::__private::schema::OverrideSyntax::Bare",
        OverrideSyntaxAttr::Both => "::clic::__private::schema::OverrideSyntax::Both",
    };
    let meta_expr = emit_meta_config_expr(&item.attrs.meta, item.attrs.interactive);
    let redacted_expr = match &item.attrs.redacted {
        Some(val) => rust_str(val),
        None => "::clic::__private::schema::DEFAULT_REDACTED".to_owned(),
    };

    writeln!(out, "    impl ::clic::Clic for {ident} {{").unwrap();
    writeln!(
        out,
        "        const SPEC: ::clic::__private::schema::CommandSpec = {{"
    )
    .unwrap();
    writeln!(
        out,
        "            const __RAW: ::clic::__private::schema::CommandSpec = ::clic::__private::schema::CommandSpec {{"
    )
    .unwrap();
    writeln!(out, "                name: {name_expr},").unwrap();
    writeln!(out, "                version: {version_expr},").unwrap();
    writeln!(out, "                about: {},", rust_str(about_str)).unwrap();
    writeln!(
        out,
        "                before_help: {},",
        rust_str(item.attrs.before_help.as_deref().unwrap_or(""))
    )
    .unwrap();
    writeln!(
        out,
        "                after_help: {},",
        rust_str(item.attrs.after_help.as_deref().unwrap_or(""))
    )
    .unwrap();
    writeln!(out, "                env_prefix: {env_prefix_expr},").unwrap();
    writeln!(
        out,
        "                strict_env: {},",
        item.attrs.strict_env
    )
    .unwrap();
    writeln!(
        out,
        "                discover: ::clic::__private::schema::Discover {{ system: {}, user: {}, walk_up: {}, local: {}, stop_at: {stop_at_expr} }},",
        item.attrs.discover.system,
        item.attrs.discover.user,
        item.attrs.discover.walk_up,
        item.attrs.discover.local
    )
    .unwrap();
    writeln!(out, "                config_names: {config_names_expr},").unwrap();
    writeln!(
        out,
        "                interactive: {},",
        item.attrs.interactive
    )
    .unwrap();
    writeln!(out, "                overrides: {overrides_expr},").unwrap();
    writeln!(out, "                meta: {meta_expr},").unwrap();
    writeln!(out, "                redacted: {redacted_expr},").unwrap();
    writeln!(out, "                no_cli: {},", item.attrs.no_cli).unwrap();
    writeln!(out, "                no_config: {},", item.attrs.no_config).unwrap();
    writeln!(out, "                no_env: {},", item.attrs.no_env).unwrap();
    writeln!(out, "                remaps: __REMAPS,").unwrap();
    writeln!(out, "                fields: __FIELDS,").unwrap();
    writeln!(out, "                subcommands: __SUBS,").unwrap();
    writeln!(out, "                subcommand_required: __SUB_REQ,").unwrap();
    writeln!(out, "            }};").unwrap();
    writeln!(
        out,
        "            if !__SUB_VALID {{\n                ::core::panic!(\"clic: subcommand enum variants must be unit, named struct, or single-field newtype wrapping a #[derive(Clic)] struct\");\n            }}"
    )
    .unwrap();
    writeln!(
        out,
        "            const __FINAL: ::clic::__private::schema::CommandSpec = ::clic::__private::schema::finalize_spec(__RAW);"
    )
    .unwrap();
    writeln!(
        out,
        "            ::clic::__private::schema::assert_valid_spec(&__FINAL);"
    )
    .unwrap();
    writeln!(out, "            __FINAL").unwrap();
    writeln!(out, "        }};").unwrap();
    writeln!(
        out,
        "        fn from_merged(\n            __table: &::clic::tree::Table,\n            __active_subcommands: &[::std::string::String],\n            __ctx: &mut ::clic::value::ReadCtx,\n        ) -> ::core::option::Option<Self> {{\n            <Self as ::clic::Value>::read_scope(__table, __active_subcommands, ::core::option::Option::None, __ctx)\n        }}"
    )
    .unwrap();
    writeln!(out, "    }}").unwrap();
    if item.attrs.has_root_attr {
        // Force compile-time `assert_valid_spec` immediately on root commands.
        writeln!(
            out,
            "    const _: ::clic::__private::schema::CommandSpec = <{ident} as ::clic::Clic>::SPEC;"
        )
        .unwrap();
    }
    writeln!(out, "}};").unwrap();

    Ok(out.into_token_stream())
}

fn expand_newtype_struct(item: &StructItem, inner: &FieldDef) -> Result<TokenStream, DeriveError> {
    if item.attrs.has_root_attr
        || item.attrs.about.is_some()
        || item.attrs.no_cli
        || item.attrs.no_config
        || item.attrs.no_env
        || !item.attrs.remaps.is_empty()
    {
        return Err(DeriveError::new(
            item.span,
            "newtype structs only support container-level `#[clic(validate = ...)]`",
        ));
    }
    if inner.attrs.short.is_some()
        || !inner.attrs.short_aliases.is_empty()
        || inner.attrs.long.is_some()
        || !inner.attrs.aliases.is_empty()
        || !inner.attrs.hidden_aliases.is_empty()
        || inner.attrs.negate_short.is_some()
        || inner.attrs.negate_long.is_some()
        || inner.attrs.local
        || inner.attrs.num_args.is_some()
        || inner.attrs.positional
        || inner.attrs.trailing
        || inner.attrs.trigger.is_some()
        || inner.attrs.last
        || inner.attrs.subcommand
        || inner.attrs.flatten
        || inner.attrs.count
        || !matches!(inner.attrs.default, DefaultAttr::None)
        || inner.attrs.has_any_source_modifier()
        || !inner.attrs.conflicts_with.is_empty()
        || !inner.attrs.requires.is_empty()
        || inner.attrs.hidden
        || inner.attrs.deprecated.is_some()
        || inner.attrs.no_negate
        || inner.attrs.secret_file
        || inner.attrs.prompt_confirm
        || matches!(
            inner.attrs.leaf_parser,
            Some(LeafParserAttr::ParseArgsFn(..))
        )
    {
        return Err(DeriveError::new(
            inner.span,
            "newtype inner field only supports `min`, `max`, `gt`, `lt`, `non_empty`, `min_len`, `max_len`, `unique`, `from_str`, `parse`, and `validate`",
        ));
    }

    let ident = &item.ident;
    let is_adapter = inner.attrs.leaf_parser.is_some();
    let unwrap = if is_adapter { ".map(|__w| __w.0)" } else { "" };
    let has_constraints = field_has_constraints(&inner.attrs);
    let constraints_expr = constraints_slice_expr(inner);
    let has_any_check =
        has_constraints || !inner.attrs.validate.is_empty() || !item.attrs.validators.is_empty();

    let mut out = CodeBuf::new();
    writeln!(out, "const _: () = {{").unwrap();

    emit_leaf_adapters(&mut out, "N", std::slice::from_ref(inner));
    emit_constraint_checks(&mut out, "N", std::slice::from_ref(inner));

    let val_ty = field_value_ty(&mut out, "N", 0, inner);

    writeln!(out, "    impl ::clic::__private::Sealed for {ident} {{}}").unwrap();
    writeln!(out, "    impl ::clic::Value for {ident} {{").unwrap();
    out.with_span(inner.span, |out| {
        writeln!(
            out,
            "        const TYPE_SPEC: ::clic::__private::schema::TypeSpec = <{val_ty} as ::clic::Value>::TYPE_SPEC;"
        )
        .unwrap();
        writeln!(
            out,
            "        const HAS_IMPLICIT_DEFAULT: bool = <{val_ty} as ::clic::Value>::HAS_IMPLICIT_DEFAULT;"
        )
        .unwrap();
        writeln!(
            out,
            "        const IMPLICIT_DEFAULT_DISPLAY: ::core::option::Option<&'static str> = <{val_ty} as ::clic::Value>::IMPLICIT_DEFAULT_DISPLAY;"
        )
        .unwrap();
        writeln!(
            out,
            "        const IS_SECRET: bool = <{val_ty} as ::clic::Value>::IS_SECRET;"
        )
        .unwrap();
        writeln!(
            out,
            "        const IS_SCOPE: bool = <{val_ty} as ::clic::Value>::IS_SCOPE;"
        )
        .unwrap();
        writeln!(
            out,
            "        const SCOPE_FIELDS: &'static [::clic::__private::schema::FieldSpec] = <{val_ty} as ::clic::Value>::SCOPE_FIELDS;"
        )
        .unwrap();
        writeln!(
            out,
            "        const SCOPE_SUBCOMMANDS: &'static [::clic::__private::schema::SubcommandSpec] = <{val_ty} as ::clic::Value>::SCOPE_SUBCOMMANDS;"
        )
        .unwrap();
        writeln!(
            out,
            "        const SCOPE_SUBCOMMAND_REQUIRED: bool = <{val_ty} as ::clic::Value>::SCOPE_SUBCOMMAND_REQUIRED;"
        )
        .unwrap();
        writeln!(
            out,
            "        const SCOPE_NO_CLI: bool = <{val_ty} as ::clic::Value>::SCOPE_NO_CLI;"
        )
        .unwrap();
        writeln!(
            out,
            "        const SCOPE_NO_CONFIG: bool = <{val_ty} as ::clic::Value>::SCOPE_NO_CONFIG;"
        )
        .unwrap();
        writeln!(
            out,
            "        const SCOPE_NO_ENV: bool = <{val_ty} as ::clic::Value>::SCOPE_NO_ENV;"
        )
        .unwrap();
        writeln!(
            out,
            "        const SCOPE_REMAPS: &'static [::clic::__private::schema::RemapSpec] = <{val_ty} as ::clic::Value>::SCOPE_REMAPS;"
        )
        .unwrap();
    });

    writeln!(
        out,
        "        fn implicit_default() -> ::core::option::Option<Self> {{"
    )
    .unwrap();
    if !has_any_check {
        writeln!(
            out,
            "            <{val_ty} as ::clic::Value>::implicit_default(){unwrap}.map(Self)"
        )
        .unwrap();
    } else {
        writeln!(
            out,
            "            let __inner = <{val_ty} as ::clic::Value>::implicit_default(){unwrap}?;"
        )
        .unwrap();
        writeln!(
            out,
            "            let mut __ctx = ::clic::value::ReadCtx::new();"
        )
        .unwrap();
        writeln!(out, "            let __self = Self(__inner);").unwrap();
        if has_constraints {
            writeln!(
                out,
                "            let _ = __ctx.check_value_constraints(&__self.0, {constraints_expr});"
            )
            .unwrap();
        }
        if inner.attrs.unique {
            writeln!(
                out,
                "            let _ = __ctx.check_value_unique(&__self.0);"
            )
            .unwrap();
        }
        for validate_path in &inner.attrs.validate {
            out.with_span(validate_path[0].span(), |out| {
                let vpath = out.splice(validate_path);
                writeln!(
                    out,
                    "            if let ::core::result::Result::Err(__msg) = ({vpath})(&__self.0) {{\n                __ctx.push_issue(::clic::Issue::new(::clic::ErrorKind::Validation, ::std::string::ToString::to_string(&__msg)));\n            }}"
                )
                .unwrap();
            });
        }
        for validate_path in &item.attrs.validators {
            out.with_span(validate_path[0].span(), |out| {
                let vpath = out.splice(validate_path);
                writeln!(
                    out,
                    "            if let ::core::result::Result::Err(__msg) = ({vpath})(&__self) {{\n                __ctx.push_issue(::clic::Issue::new(::clic::ErrorKind::Validation, ::std::string::ToString::to_string(&__msg)));\n            }}"
                )
                .unwrap();
            });
        }
        writeln!(
            out,
            "            if __ctx.finish().is_ok() {{ ::core::option::Option::Some(__self) }} else {{ ::core::option::Option::None }}"
        )
        .unwrap();
    }
    writeln!(out, "        }}").unwrap();

    writeln!(
        out,
        "        fn read(\n            __entry: &::clic::tree::Entry,\n            __ctx: &mut ::clic::value::ReadCtx,\n        ) -> ::core::option::Option<Self> {{"
    )
    .unwrap();
    writeln!(
        out,
        "            let __inner = __ctx.with_secret(<{val_ty} as ::clic::Value>::IS_SECRET, |__c| <{val_ty} as ::clic::Value>::read(__entry, __c)){unwrap}?;"
    )
    .unwrap();
    writeln!(out, "            let mut __ok = true;").unwrap();
    if has_constraints {
        writeln!(
            out,
            "            if !__ctx.with_secret(<{val_ty} as ::clic::Value>::IS_SECRET, |__c| ::clic::CheckConstraints::check_constraints(&__inner, __entry, {constraints_expr}, __c)) {{ __ok = false; }}"
        )
        .unwrap();
    }
    if inner.attrs.unique {
        writeln!(
            out,
            "            if !__ctx.with_secret(<{val_ty} as ::clic::Value>::IS_SECRET, |__c| ::clic::CheckUnique::check_unique(&__inner, __entry, __c)) {{ __ok = false; }}"
        )
        .unwrap();
    }
    for validate_path in &inner.attrs.validate {
        out.with_span(validate_path[0].span(), |out| {
            let vpath = out.splice(validate_path);
            writeln!(
                out,
                "            if let ::core::result::Result::Err(__msg) = ({vpath})(&__inner) {{\n                __ctx.with_secret(<{val_ty} as ::clic::Value>::IS_SECRET, |__c| __c.error(__entry, ::clic::ErrorKind::Validation, ::std::string::ToString::to_string(&__msg)));\n                __ok = false;\n            }}"
            )
            .unwrap();
        });
    }
    writeln!(out, "            let __self = Self(__inner);").unwrap();
    for validate_path in &item.attrs.validators {
        out.with_span(validate_path[0].span(), |out| {
            let vpath = out.splice(validate_path);
            writeln!(
                out,
                "            if let ::core::result::Result::Err(__msg) = ({vpath})(&__self) {{\n                __ctx.with_secret(<{val_ty} as ::clic::Value>::IS_SECRET, |__c| __c.error(__entry, ::clic::ErrorKind::Validation, ::std::string::ToString::to_string(&__msg)));\n                __ok = false;\n            }}"
            )
            .unwrap();
        });
    }
    writeln!(
        out,
        "            if __ok {{ ::core::option::Option::Some(__self) }} else {{ ::core::option::Option::None }}"
    )
    .unwrap();
    writeln!(out, "        }}").unwrap();

    if !is_adapter {
        writeln!(
            out,
            "        fn read_scope(\n            __table: &::clic::tree::Table,\n            __active_subcommands: &[::std::string::String],\n            __container: ::core::option::Option<&::clic::tree::Entry>,\n            __ctx: &mut ::clic::value::ReadCtx,\n        ) -> ::core::option::Option<Self> {{"
        )
        .unwrap();
        writeln!(
            out,
            "            let __inner = <{val_ty} as ::clic::Value>::read_scope(__table, __active_subcommands, __container, __ctx)?;"
        )
        .unwrap();
        writeln!(out, "            let mut __ok = true;").unwrap();
        if has_constraints {
            writeln!(
                out,
                "            if !__ctx.with_secret(<{val_ty} as ::clic::Value>::IS_SECRET, |__c| __c.check_value_constraints(&__inner, {constraints_expr})) {{ __ok = false; }}"
            )
            .unwrap();
        }
        if inner.attrs.unique {
            writeln!(
                out,
                "            if !__ctx.with_secret(<{val_ty} as ::clic::Value>::IS_SECRET, |__c| __c.check_value_unique(&__inner)) {{ __ok = false; }}"
            )
            .unwrap();
        }
        for validate_path in &inner.attrs.validate {
            emit_container_validator_check(
                &mut out,
                validate_path,
                "&__inner",
                "__container",
                "            ",
            );
        }
        writeln!(out, "            let __self = Self(__inner);").unwrap();
        for validate_path in &item.attrs.validators {
            emit_container_validator_check(
                &mut out,
                validate_path,
                "&__self",
                "__container",
                "            ",
            );
        }
        writeln!(
            out,
            "            if __ok {{ ::core::option::Option::Some(__self) }} else {{ ::core::option::Option::None }}"
        )
        .unwrap();
        writeln!(out, "        }}").unwrap();
    }

    writeln!(
        out,
        "        fn validate_into(&self, __ctx: &mut ::clic::value::ReadCtx) {{"
    )
    .unwrap();
    writeln!(
        out,
        "            __ctx.with_secret(<{val_ty} as ::clic::Value>::IS_SECRET, |__c| {{"
    )
    .unwrap();
    if has_constraints {
        writeln!(
            out,
            "                let _ = __c.check_value_constraints(&self.0, {constraints_expr});"
        )
        .unwrap();
    }
    if inner.attrs.unique {
        writeln!(
            out,
            "                let _ = __c.check_value_unique(&self.0);"
        )
        .unwrap();
    }
    for validate_path in &inner.attrs.validate {
        out.with_span(validate_path[0].span(), |out| {
            let vpath = out.splice(validate_path);
            writeln!(
                out,
                "                if let ::core::result::Result::Err(__msg) = ({vpath})(&self.0) {{\n                    __c.push_issue(::clic::Issue::new(::clic::ErrorKind::Validation, ::std::string::ToString::to_string(&__msg)).with_path(__c.path().to_vec()));\n                }}"
            )
            .unwrap();
        });
    }
    if is_adapter {
        writeln!(out, "                let _ = __c;").unwrap();
    } else {
        writeln!(
            out,
            "                <{val_ty} as ::clic::Value>::validate_into(&self.0, __c);"
        )
        .unwrap();
    }
    for validate_path in &item.attrs.validators {
        out.with_span(validate_path[0].span(), |out| {
            let vpath = out.splice(validate_path);
            writeln!(
                out,
                "                if let ::core::result::Result::Err(__msg) = ({vpath})(self) {{\n                    __c.push_issue(::clic::Issue::new(::clic::ErrorKind::Validation, ::std::string::ToString::to_string(&__msg)).with_path(__c.path().to_vec()));\n                }}"
            )
            .unwrap();
        });
    }
    writeln!(out, "            }});").unwrap();
    writeln!(out, "        }}").unwrap();

    writeln!(out, "        fn is_active(&self) -> bool {{").unwrap();
    if is_adapter {
        let adapter = leaf_adapter_name("N", 0);
        writeln!(out, "            {adapter}::__is_active(&self.0)").unwrap();
    } else {
        writeln!(
            out,
            "            <{val_ty} as ::clic::Value>::is_active(&self.0)"
        )
        .unwrap();
    }
    writeln!(out, "        }}").unwrap();
    if !is_adapter {
        writeln!(
            out,
            "        fn field_active(&self, __path: &str) -> bool {{\n            <{val_ty} as ::clic::Value>::field_active(&self.0, __path)\n        }}"
        )
        .unwrap();
    }

    writeln!(
        out,
        "        fn to_node(&self) -> ::core::option::Option<::clic::tree::Node> {{"
    )
    .unwrap();
    if is_adapter {
        writeln!(out, "            ::core::option::Option::None").unwrap();
    } else {
        writeln!(
            out,
            "            <{val_ty} as ::clic::Value>::to_node(&self.0)"
        )
        .unwrap();
    }
    writeln!(out, "        }}").unwrap();
    writeln!(out, "    }}").unwrap();

    // Forward `CheckConstraints` via zero-cost inherent-vs-trait dispatch so
    // `#[clic(min = ...)]` / `#[clic(non_empty)]` on fields of type `Self` work
    // whenever the inner type implements `CheckConstraints` while still
    // compiling when wrapping a struct/enum/custom type.
    writeln!(
        out,
        "    struct __ClicConstraintRef<'a, T>(&'a T);\n    impl<T: ::clic::CheckConstraints> __ClicConstraintRef<'_, T> {{\n        #[allow(dead_code)]\n        fn __check(\n            &self,\n            __entry: &::clic::tree::Entry,\n            __constraints: &[::clic::__private::schema::Constraint],\n            __ctx: &mut ::clic::value::ReadCtx,\n        ) -> bool {{\n            ::clic::CheckConstraints::check_constraints(self.0, __entry, __constraints, __ctx)\n        }}\n    }}\n    trait __ClicConstraintFallback {{\n        #[allow(dead_code)]\n        fn __check(\n            &self,\n            _entry: &::clic::tree::Entry,\n            _constraints: &[::clic::__private::schema::Constraint],\n            _ctx: &mut ::clic::value::ReadCtx,\n        ) -> bool {{\n            true\n        }}\n    }}\n    impl<T> __ClicConstraintFallback for __ClicConstraintRef<'_, T> {{}}\n    impl ::clic::CheckConstraints for {ident} {{\n        fn check_constraints(\n            &self,\n            __entry: &::clic::tree::Entry,\n            __constraints: &[::clic::__private::schema::Constraint],\n            __ctx: &mut ::clic::value::ReadCtx,\n        ) -> bool {{\n            __ClicConstraintRef(&self.0).__check(__entry, __constraints, __ctx)\n        }}\n    }}"
    )
    .unwrap();

    writeln!(out, "}};").unwrap();
    Ok(out.into_token_stream())
}

pub fn expand_enum(item: &EnumItem) -> Result<TokenStream, DeriveError> {
    let mut seen_cli = BTreeSet::new();
    let mut seen_keys = BTreeSet::new();
    for v in &item.variants {
        if !seen_cli.insert(v.cli_name.as_str()) {
            return Err(DeriveError::new(
                v.span,
                format!("duplicate enum variant CLI name `{}`", v.cli_name),
            ));
        }
        if !seen_keys.insert(v.config_key.as_str()) {
            return Err(DeriveError::new(
                v.span,
                format!("duplicate enum variant config key `{}`", v.config_key),
            ));
        }
        if let VariantKind::Struct(fields) = &v.kind {
            validate_fields(fields, true, v.no_cli, &v.remaps)?;
        }
    }

    let ident = &item.ident;
    let enum_label = to_kebab_case(strip_raw_ident(ident));
    let mut out = CodeBuf::new();
    writeln!(out, "const _: () = {{").unwrap();

    for (i, v) in item.variants.iter().enumerate() {
        match &v.kind {
            VariantKind::Unit => {
                emit_remaps_const(&mut out, &format!("__V{i}_REMAPS"), &v.remaps);
            }
            VariantKind::Newtype(ty) => {
                out.with_span(v.span, |out| {
                    let ty_s = out.splice(ty);
                    if v.remaps.is_empty() {
                        writeln!(
                            out,
                            "    const __V{i}_REMAPS: &'static [::clic::__private::schema::RemapSpec] = <{ty_s} as ::clic::Value>::SCOPE_REMAPS;"
                        )
                        .unwrap();
                    } else {
                        emit_remaps_const(out, &format!("__V{i}_OWN_REMAPS"), &v.remaps);
                        let own_len = v.remaps.len();
                        writeln!(
                            out,
                            "    const __V{i}_REMAPS_ARR: [::clic::__private::schema::RemapSpec; {own_len}usize + <{ty_s} as ::clic::Value>::SCOPE_REMAPS.len()] = {{\n        let mut __arr = [::clic::__private::schema::RemapSpec::PLACEHOLDER; {own_len}usize + <{ty_s} as ::clic::Value>::SCOPE_REMAPS.len()];\n        let mut __idx = 0usize;\n        while __idx < __V{i}_OWN_REMAPS.len() {{\n            __arr[__idx] = __V{i}_OWN_REMAPS[__idx];\n            __idx += 1;\n        }}\n        let __inner = <{ty_s} as ::clic::Value>::SCOPE_REMAPS;\n        let mut __j = 0usize;\n        while __j < __inner.len() {{\n            __arr[__idx] = __inner[__j];\n            __idx += 1;\n            __j += 1;\n        }}\n        __arr\n    }};"
                        )
                        .unwrap();
                        writeln!(
                            out,
                            "    const __V{i}_REMAPS: &'static [::clic::__private::schema::RemapSpec] = &__V{i}_REMAPS_ARR;"
                        )
                        .unwrap();
                    }
                });
            }
            VariantKind::Tuple(elems) => {
                emit_remaps_const(&mut out, &format!("__V{i}_REMAPS"), &v.remaps);
                out.with_span(v.span, |out| {
                    let elem_specs: Vec<String> = elems
                        .iter()
                        .map(|ty| {
                            let ty_s = out.splice(ty);
                            writeln!(
                                out,
                                "    const _: () = ::clic::__private::schema::assert_no_nested_remaps(<{ty_s} as ::clic::Value>::SCOPE_REMAPS);"
                            )
                            .unwrap();
                            format!("<{ty_s} as ::clic::Value>::TYPE_SPEC")
                        })
                        .collect();
                    writeln!(
                        out,
                        "    const __V{i}_TUPLE_SPEC: ::clic::__private::schema::TypeSpec = ::clic::__private::schema::TypeSpec::Tuple(&[{}]);",
                        elem_specs.join(", ")
                    )
                    .unwrap();
                });
            }
            VariantKind::Struct(fields) => {
                let scope_tag = format!("V{i}");
                emit_leaf_adapters(&mut out, &scope_tag, fields);
                emit_fields_const(
                    &mut out,
                    &scope_tag,
                    &format!("__V{i}_FIELDS"),
                    fields,
                    (v.no_cli, v.no_config, v.no_env),
                );
                emit_default_checks(&mut out, &scope_tag, fields);
                emit_constraint_checks(&mut out, &scope_tag, fields);
                emit_remaps_const(&mut out, &format!("__V{i}_REMAPS"), &v.remaps);
                writeln!(
                    out,
                    "    const _: () = ::clic::__private::schema::assert_valid_positionals(__V{i}_FIELDS);"
                )
                .unwrap();
                writeln!(
                    out,
                    "    const __V{i}_STRUCT_SPEC: ::clic::__private::schema::TypeSpec = ::clic::__private::schema::TypeSpec::Struct(__V{i}_FIELDS);"
                )
                .unwrap();
                if let Some(sub) = fields.iter().find(|f| f.attrs.subcommand) {
                    out.with_span(sub.span, |out| {
                        let sub_ty = out.splice(&sub.ty);
                        writeln!(
                            out,
                            "    const __V{i}_SUBS: &'static [::clic::__private::schema::SubcommandSpec] = <{sub_ty} as ::clic::SubcommandField>::SUBCOMMANDS;"
                        )
                        .unwrap();
                        writeln!(
                            out,
                            "    const __V{i}_SUB_REQ: bool = <{sub_ty} as ::clic::SubcommandField>::REQUIRED;"
                        )
                        .unwrap();
                        writeln!(
                            out,
                            "    const __V{i}_SUB_VALID: bool = <{sub_ty} as ::clic::SubcommandField>::ALL_VALID_SCOPES;"
                        )
                        .unwrap();
                    });
                } else {
                    writeln!(
                        out,
                        "    const __V{i}_SUBS: &'static [::clic::__private::schema::SubcommandSpec] = &[];"
                    )
                    .unwrap();
                    writeln!(out, "    const __V{i}_SUB_REQ: bool = false;").unwrap();
                    writeln!(out, "    const __V{i}_SUB_VALID: bool = true;").unwrap();
                }
            }
        }
    }

    writeln!(
        out,
        "    const __VARIANTS: &'static [::clic::__private::schema::VariantSpec] = &["
    )
    .unwrap();
    for (i, v) in item.variants.iter().enumerate() {
        out.with_span(v.span, |out| {
            let payload_expr = match &v.kind {
                VariantKind::Unit => "::core::option::Option::None".to_owned(),
                VariantKind::Newtype(ty) => {
                    let ty_s = out.splice(ty);
                    format!("::core::option::Option::Some(&<{ty_s} as ::clic::Value>::TYPE_SPEC)")
                }
                VariantKind::Tuple(_) => {
                    format!("::core::option::Option::Some(&__V{i}_TUPLE_SPEC)")
                }
                VariantKind::Struct(_) => {
                    format!("::core::option::Option::Some(&__V{i}_STRUCT_SPEC)")
                }
            };
            let dep_expr = opt_str(v.deprecated.as_deref());
            writeln!(
                out,
                "        ::clic::__private::schema::VariantSpec {{ name: {}, doc: {}, payload: {payload_expr}, deprecated: {dep_expr} }},",
                rust_str(&v.cli_name),
                rust_str(&v.doc)
            )
            .unwrap();
        });
    }
    writeln!(out, "    ];").unwrap();

    for (i, v) in item.variants.iter().enumerate() {
        if v.is_external
            && let VariantKind::Newtype(ty) = &v.kind
        {
            out.with_span(v.span, |out| {
                let ty_s = out.splice(ty);
                writeln!(
                    out,
                    "    const __V{i}_EXT_FIELDS: &'static [::clic::__private::schema::FieldSpec] = &[\n        ::clic::__private::schema::FieldSpec {{\n            name: \"args\",\n            type_spec: <{ty_s} as ::clic::Value>::TYPE_SPEC,\n            positional: true,\n            variadic: true,\n            env: ::clic::__private::schema::EnvBinding::Disabled,\n            source: ::clic::__private::schema::SourceRule::CliOnly,\n            prompt: ::clic::__private::schema::PromptMode::Never,\n            ..::clic::__private::schema::FieldSpec::PLACEHOLDER\n        }},\n    ];"
                )
                .unwrap();
            });
        }
    }
    writeln!(
        out,
        "    const __SUBCOMMANDS: &'static [::clic::__private::schema::SubcommandSpec] = &["
    )
    .unwrap();
    for (i, v) in item.variants.iter().enumerate() {
        out.with_span(v.span, |out| {
            let (
                name_str,
                fields_expr,
                subs_expr,
                req_expr,
                no_cli_expr,
                no_config_expr,
                no_env_expr,
            ) = if v.is_external {
                (
                    "",
                    format!("__V{i}_EXT_FIELDS"),
                    "&[]".to_owned(),
                    "false".to_owned(),
                    "false".to_owned(),
                    "true".to_owned(),
                    "true".to_owned(),
                )
            } else {
                match &v.kind {
                    VariantKind::Unit | VariantKind::Tuple(_) => (
                        v.cli_name.as_str(),
                        "&[]".to_owned(),
                        "&[]".to_owned(),
                        "false".to_owned(),
                        v.no_cli.to_string(),
                        v.no_config.to_string(),
                        v.no_env.to_string(),
                    ),
                    VariantKind::Newtype(ty) => {
                        let ty_s = out.splice(ty);
                        (
                            v.cli_name.as_str(),
                            format!("<{ty_s} as ::clic::Value>::SCOPE_FIELDS"),
                            format!("<{ty_s} as ::clic::Value>::SCOPE_SUBCOMMANDS"),
                            format!("<{ty_s} as ::clic::Value>::SCOPE_SUBCOMMAND_REQUIRED"),
                            format!("{} || <{ty_s} as ::clic::Value>::SCOPE_NO_CLI", v.no_cli),
                            format!(
                                "{} || <{ty_s} as ::clic::Value>::SCOPE_NO_CONFIG",
                                v.no_config
                            ),
                            format!("{} || <{ty_s} as ::clic::Value>::SCOPE_NO_ENV", v.no_env),
                        )
                    }
                    VariantKind::Struct(_) => (
                        v.cli_name.as_str(),
                        format!("__V{i}_FIELDS"),
                        format!("__V{i}_SUBS"),
                        format!("__V{i}_SUB_REQ"),
                        v.no_cli.to_string(),
                        v.no_config.to_string(),
                        v.no_env.to_string(),
                    ),
                }
            };
            let dep_expr = opt_str(v.deprecated.as_deref());
            let aliases_expr = str_slice_expr(&v.aliases);
            let hidden_aliases_expr = str_slice_expr(&v.hidden_aliases);
            writeln!(
                out,
                "        ::clic::__private::schema::SubcommandSpec {{\n            name: {},\n            aliases: {aliases_expr},\n            hidden_aliases: {hidden_aliases_expr},\n            config_key: {},\n            about: {},\n            before_help: {},\n            after_help: {},\n            hidden: {},\n            deprecated: {dep_expr},\n            is_default: {},\n            is_external: {},\n            no_cli: {no_cli_expr},\n            no_config: {no_config_expr},\n            no_env: {no_env_expr},\n            remaps: __V{i}_REMAPS,\n            fields: {fields_expr},\n            subcommands: {subs_expr},\n            subcommand_required: {req_expr},\n        }},",
                rust_str(name_str),
                rust_str(&v.config_key),
                rust_str(&v.doc),
                rust_str(v.before_help.as_deref().unwrap_or("")),
                rust_str(v.after_help.as_deref().unwrap_or("")),
                v.hidden,
                v.is_default,
                v.is_external,
            )
            .unwrap();
        });
    }
    writeln!(out, "    ];").unwrap();

    // Compile-time check that every newtype variant wraps a `#[derive(Clic)]` struct
    // (or a list for `#[clic(external)]`) and no multi-field tuple variants exist when
    // this enum is used as a `Subcommand`.
    let mut scope_checks = vec!["true".to_owned()];
    for (i, v) in item.variants.iter().enumerate() {
        match &v.kind {
            VariantKind::Unit => {}
            VariantKind::Newtype(ty) => {
                let ty_s = out.splice(ty);
                let check = if v.is_external {
                    out.span_wrap(
                        v.span,
                        &format!("<{ty_s} as ::clic::Value>::TYPE_SPEC.is_list()"),
                    )
                } else {
                    out.span_wrap(v.span, &format!("<{ty_s} as ::clic::Value>::IS_SCOPE"))
                };
                scope_checks.push(check);
            }
            VariantKind::Tuple(_) => {
                scope_checks.push("false".to_owned());
            }
            VariantKind::Struct(_) => {
                scope_checks.push(format!("__V{i}_SUB_VALID"));
            }
        }
    }
    writeln!(
        out,
        "    const __ALL_VALID_SCOPES: bool = {};",
        scope_checks.join(" && ")
    )
    .unwrap();

    writeln!(out, "    impl ::clic::__private::Sealed for {ident} {{}}").unwrap();

    writeln!(out, "    impl ::clic::Value for {ident} {{").unwrap();
    writeln!(
        out,
        "        const TYPE_SPEC: ::clic::__private::schema::TypeSpec = ::clic::__private::schema::TypeSpec::Enum(__VARIANTS);"
    )
    .unwrap();
    writeln!(
        out,
        "        fn read(\n            __entry: &::clic::tree::Entry,\n            __ctx: &mut ::clic::value::ReadCtx,\n        ) -> ::core::option::Option<Self> {{"
    )
    .unwrap();
    writeln!(
        out,
        "            let (__variant, __payload) = ::clic::value::extract_enum_variant(__entry, {}, __VARIANTS, __ctx)?;",
        rust_str(&enum_label)
    )
    .unwrap();
    writeln!(out, "            let __res = match __variant {{").unwrap();
    for (i, v) in item.variants.iter().enumerate() {
        emit_value_variant_arm(&mut out, i, v);
    }
    writeln!(out, "                _ => ::core::option::Option::None,").unwrap();
    writeln!(out, "            }};").unwrap();
    if item.validators.is_empty() {
        writeln!(out, "            __res").unwrap();
    } else {
        writeln!(out, "            let __val = __res?;").unwrap();
        writeln!(out, "            let mut __ok = true;").unwrap();
        for validate_path in &item.validators {
            out.with_span(validate_path[0].span(), |out| {
                let vpath = out.splice(validate_path);
                writeln!(
                    out,
                    "            if let ::core::result::Result::Err(__msg) = ({vpath})(&__val) {{\n                __ctx.error(__entry, ::clic::ErrorKind::Validation, ::std::string::ToString::to_string(&__msg));\n                __ok = false;\n            }}"
                )
                .unwrap();
            });
        }
        writeln!(
            out,
            "            if __ok {{ ::core::option::Option::Some(__val) }} else {{ ::core::option::Option::None }}"
        )
        .unwrap();
    }
    writeln!(out, "        }}").unwrap();
    writeln!(
        out,
        "        fn validate_into(&self, __ctx: &mut ::clic::value::ReadCtx) {{"
    )
    .unwrap();
    emit_enum_validate_body(&mut out, &item.variants, &item.validators, false);
    writeln!(out, "        }}").unwrap();
    writeln!(
        out,
        "        fn to_node(&self) -> ::core::option::Option<::clic::tree::Node> {{"
    )
    .unwrap();
    emit_enum_to_node_body(&mut out, &item.variants);
    writeln!(out, "        }}").unwrap();
    writeln!(out, "    }}").unwrap();

    writeln!(out, "    impl ::clic::Subcommand for {ident} {{").unwrap();
    writeln!(
        out,
        "        const SUBCOMMANDS: &'static [::clic::__private::schema::SubcommandSpec] = __SUBCOMMANDS;"
    )
    .unwrap();
    writeln!(
        out,
        "        const ALL_VALID_SCOPES: bool = __ALL_VALID_SCOPES;"
    )
    .unwrap();
    writeln!(
        out,
        "        fn read_subcommand(\n            __active_subcommands: &[::std::string::String],\n            __parent_table: &::clic::tree::Table,\n            __ctx: &mut ::clic::value::ReadCtx,\n        ) -> ::core::option::Option<Self> {{"
    )
    .unwrap();
    writeln!(
        out,
        "            let (__head, __tail) = __active_subcommands.split_first()?;"
    )
    .unwrap();
    writeln!(
        out,
        "            let __sub_entry = __parent_table.get(__head);"
    )
    .unwrap();
    writeln!(out, "            __ctx.push(__head.clone());").unwrap();
    writeln!(out, "            let __empty = ::clic::tree::Table::new();").unwrap();
    writeln!(
        out,
        "            let __table = match __sub_entry {{\n                ::core::option::Option::Some(__e) => match ::clic::value::expect_table(__e, __ctx) {{\n                    ::core::option::Option::Some(__t) => __t,\n                    ::core::option::Option::None => {{\n                        __ctx.pop();\n                        return ::core::option::Option::None;\n                    }}\n                }},\n                ::core::option::Option::None => &__empty,\n            }};"
    )
    .unwrap();
    writeln!(out, "            let __res = match __head.as_str() {{").unwrap();
    for (i, v) in item.variants.iter().enumerate() {
        emit_subcommand_variant_arm(&mut out, i, v);
    }
    writeln!(
        out,
        "                _ => {{\n                    __ctx.push_issue(::clic::Issue::new(::clic::ErrorKind::Usage, ::std::format!(\"unknown subcommand `{{__head}}`\")).with_path(__ctx.path().to_vec()));\n                    ::core::option::Option::None\n                }}"
    )
    .unwrap();
    writeln!(out, "            }};").unwrap();
    writeln!(out, "            __ctx.pop();").unwrap();
    if item.validators.is_empty() {
        writeln!(out, "            __res").unwrap();
    } else {
        writeln!(out, "            let __val = __res?;").unwrap();
        writeln!(out, "            let mut __ok = true;").unwrap();
        for validate_path in &item.validators {
            emit_container_validator_check(
                &mut out,
                validate_path,
                "&__val",
                "__sub_entry",
                "            ",
            );
        }
        writeln!(
            out,
            "            if __ok {{ ::core::option::Option::Some(__val) }} else {{ ::core::option::Option::None }}"
        )
        .unwrap();
    }
    writeln!(out, "        }}").unwrap();
    writeln!(
        out,
        "        fn validate_subcommand(&self, __ctx: &mut ::clic::value::ReadCtx) {{"
    )
    .unwrap();
    emit_enum_validate_body(&mut out, &item.variants, &item.validators, true);
    writeln!(out, "        }}").unwrap();
    writeln!(out, "    }}").unwrap();

    // Pure unit enums automatically implement `clic::MapKey` so they can be
    // used as keys in `BTreeMap<MyEnum, V>` and `HashMap<MyEnum, V>`.
    let all_unit = !item.variants.is_empty()
        && item
            .variants
            .iter()
            .all(|v| matches!(v.kind, VariantKind::Unit));
    if all_unit {
        writeln!(out, "    impl ::clic::MapKey for {ident} {{").unwrap();
        writeln!(
            out,
            "        const KEY_NAME: &'static str = {};",
            rust_str(&enum_label)
        )
        .unwrap();
        writeln!(
            out,
            "        fn parse_key(__raw: &str) -> ::core::result::Result<Self, ::std::string::String> {{"
        )
        .unwrap();
        writeln!(
            out,
            "            ::clic::value::parse_unit_enum_key(__raw, {}, __VARIANTS, |__s| match __s {{",
            rust_str(&enum_label)
        )
        .unwrap();
        for v in &item.variants {
            writeln!(
                out,
                "                {} => ::core::option::Option::Some(Self::{}),",
                rust_str(&v.cli_name),
                v.ident
            )
            .unwrap();
        }
        writeln!(out, "                _ => ::core::option::Option::None,").unwrap();
        writeln!(out, "            }})").unwrap();
        writeln!(out, "        }}").unwrap();
        writeln!(
            out,
            "        fn format_key(&self) -> ::std::string::String {{"
        )
        .unwrap();
        writeln!(out, "            match self {{").unwrap();
        for v in &item.variants {
            writeln!(
                out,
                "                Self::{} => ::std::string::String::from({}),",
                v.ident,
                rust_str(&v.cli_name)
            )
            .unwrap();
        }
        writeln!(out, "            }}").unwrap();
        writeln!(out, "        }}").unwrap();
        writeln!(out, "    }}").unwrap();
    }

    writeln!(out, "}};").unwrap();
    Ok(out.into_token_stream())
}

fn emit_value_variant_arm(out: &mut CodeBuf, idx: usize, v: &VariantDef) {
    let v_ident = &v.ident;
    let name_lit = rust_str(&v.cli_name);
    match &v.kind {
        VariantKind::Unit => {
            writeln!(out, "                {name_lit} => {{").unwrap();
            writeln!(
                out,
                "                    if __ctx.check_source(__entry, ::clic::__private::schema::SourceRule::Any)\n                        && ::clic::value::check_unit_variant_payload(__entry, __payload, {name_lit}, __ctx)\n                    {{"
            )
            .unwrap();
            if v.validators.is_empty() {
                writeln!(
                    out,
                    "                        ::core::option::Option::Some(Self::{v_ident})"
                )
                .unwrap();
            } else {
                writeln!(
                    out,
                    "                        let __built = Self::{v_ident};"
                )
                .unwrap();
                writeln!(out, "                        let mut __ok = true;").unwrap();
                for validate_path in &v.validators {
                    out.with_span(validate_path[0].span(), |out| {
                        let vpath = out.splice(validate_path);
                        writeln!(
                            out,
                            "                        if let ::core::result::Result::Err(__msg) = ({vpath})(&__built) {{\n                            __ctx.error(__entry, ::clic::ErrorKind::Validation, ::std::string::ToString::to_string(&__msg));\n                            __ok = false;\n                        }}"
                        )
                        .unwrap();
                    });
                }
                writeln!(
                    out,
                    "                        if __ok {{ ::core::option::Option::Some(__built) }} else {{ ::core::option::Option::None }}"
                )
                .unwrap();
            }
            writeln!(
                out,
                "                    }} else {{\n                        ::core::option::Option::None\n                    }}\n                }}"
            )
            .unwrap();
        }
        VariantKind::Newtype(ty) => {
            out.with_span(v.span, |out| {
                let ty_s = out.splice(ty);
                writeln!(out, "                {name_lit} => {{").unwrap();
                writeln!(
                    out,
                    "                    let ::core::option::Option::Some(__p) = __payload else {{\n                        __ctx.error(__entry, ::clic::ErrorKind::Deserialize, ::std::format!(\"variant `{{}}` requires a value\", {name_lit}));\n                        return ::core::option::Option::None;\n                    }};\n                    __ctx.push({name_lit});\n                    let __src_ok = if ::clic::__private::schema::type_has_config_opt_in(&<{ty_s} as ::clic::Value>::TYPE_SPEC) {{\n                        __ctx.check_source_allow_config_container(__p, ::clic::__private::schema::SourceRule::Any)\n                    }} else {{\n                        __ctx.check_source(__p, ::clic::__private::schema::SourceRule::Any)\n                    }};\n                    let __val = if __src_ok {{\n                        <{ty_s} as ::clic::Value>::read(__p, __ctx)\n                    }} else {{\n                        ::core::option::Option::None\n                    }};"
                )
                .unwrap();
                if v.validators.is_empty() {
                    writeln!(out, "                    __ctx.pop();").unwrap();
                    writeln!(out, "                    __val.map(Self::{v_ident})").unwrap();
                } else {
                    writeln!(
                        out,
                        "                    let __out = match __val {{\n                        ::core::option::Option::Some(__inner) => {{\n                            let __built = Self::{v_ident}(__inner);\n                            let mut __ok = true;"
                    )
                    .unwrap();
                    for validate_path in &v.validators {
                        out.with_span(validate_path[0].span(), |out| {
                            let vpath = out.splice(validate_path);
                            writeln!(
                                out,
                                "                            if let ::core::result::Result::Err(__msg) = ({vpath})(&__built) {{\n                                __ctx.error(__p, ::clic::ErrorKind::Validation, ::std::string::ToString::to_string(&__msg));\n                                __ok = false;\n                            }}"
                            )
                            .unwrap();
                        });
                    }
                    writeln!(
                        out,
                        "                            if __ok {{ ::core::option::Option::Some(__built) }} else {{ ::core::option::Option::None }}\n                        }}\n                        ::core::option::Option::None => ::core::option::Option::None,\n                    }};\n                    __ctx.pop();\n                    __out"
                    )
                    .unwrap();
                }
                writeln!(out, "                }}").unwrap();
            });
        }
        VariantKind::Tuple(elems) => {
            let n = elems.len();
            out.with_span(v.span, |out| {
                writeln!(out, "                {name_lit} => {{").unwrap();
                writeln!(
                    out,
                    "                    let ::core::option::Option::Some(__p) = __payload else {{\n                        __ctx.error(__entry, ::clic::ErrorKind::Deserialize, ::std::format!(\"variant `{{}}` requires a tuple of length {n}\", {name_lit}));\n                        return ::core::option::Option::None;\n                    }};"
                )
                .unwrap();
                writeln!(out, "                    __ctx.push({name_lit});").unwrap();
                writeln!(
                    out,
                    "                    let __src_ok = if ::clic::__private::schema::type_has_config_opt_in(&__V{idx}_TUPLE_SPEC) {{\n                        __ctx.check_source_allow_config_container(__p, ::clic::__private::schema::SourceRule::Any)\n                    }} else {{\n                        __ctx.check_source(__p, ::clic::__private::schema::SourceRule::Any)\n                    }};"
                )
                .unwrap();
                writeln!(
                    out,
                    "                    let __out = if !__src_ok {{\n                        ::core::option::Option::None\n                    }} else if let ::core::option::Option::Some(__items) = ::clic::value::read_tuple_items(__p, {n}, __ctx) {{"
                )
                .unwrap();
                for (ei, ety) in elems.iter().enumerate() {
                    let ty_s = out.splice(ety);
                    writeln!(out, "                        __ctx.push(\"{ei}\");").unwrap();
                    writeln!(
                        out,
                        "                        let __e{ei} = {{\n                            let __item = &__items[{ei}];\n                            let __esrc = if ::clic::__private::schema::type_has_config_opt_in(&<{ty_s} as ::clic::Value>::TYPE_SPEC) {{\n                                __ctx.check_source_allow_config_container(__item, ::clic::__private::schema::SourceRule::Any)\n                            }} else {{\n                                __ctx.check_source(__item, ::clic::__private::schema::SourceRule::Any)\n                            }};\n                            if __esrc {{\n                                __ctx.with_secret(<{ty_s} as ::clic::Value>::IS_SECRET, |__c| <{ty_s} as ::clic::Value>::read(__item, __c))\n                            }} else {{\n                                ::core::option::Option::None\n                            }}\n                        }};"
                    )
                    .unwrap();
                    writeln!(out, "                        __ctx.pop();").unwrap();
                }
                let tuple_vars: Vec<String> = (0..n).map(|ei| format!("__e{ei}")).collect();
                let some_pats: Vec<String> = (0..n)
                    .map(|ei| format!("::core::option::Option::Some(__e{ei})"))
                    .collect();
                writeln!(
                    out,
                    "                        match ({}) {{",
                    tuple_vars.join(", ")
                )
                .unwrap();
                writeln!(
                    out,
                    "                            ({}) => {{",
                    some_pats.join(", ")
                )
                .unwrap();
                writeln!(
                    out,
                    "                                let __built = Self::{v_ident}({});",
                    tuple_vars.join(", ")
                )
                .unwrap();
                if v.validators.is_empty() {
                    writeln!(
                        out,
                        "                                ::core::option::Option::Some(__built)"
                    )
                    .unwrap();
                } else {
                    writeln!(out, "                                let mut __ok = true;").unwrap();
                    for validate_path in &v.validators {
                        out.with_span(validate_path[0].span(), |out| {
                            let vpath = out.splice(validate_path);
                            writeln!(
                                out,
                                "                                if let ::core::result::Result::Err(__msg) = ({vpath})(&__built) {{\n                                    __ctx.error(__p, ::clic::ErrorKind::Validation, ::std::string::ToString::to_string(&__msg));\n                                    __ok = false;\n                                }}"
                            )
                            .unwrap();
                        });
                    }
                    writeln!(
                        out,
                        "                                if __ok {{ ::core::option::Option::Some(__built) }} else {{ ::core::option::Option::None }}"
                    )
                    .unwrap();
                }
                writeln!(out, "                            }}").unwrap();
                writeln!(
                    out,
                    "                            _ => ::core::option::Option::None,"
                )
                .unwrap();
                writeln!(out, "                        }}").unwrap();
                writeln!(
                    out,
                    "                    }} else {{\n                        ::core::option::Option::None\n                    }};"
                )
                .unwrap();
                writeln!(out, "                    __ctx.pop();").unwrap();
                writeln!(out, "                    __out").unwrap();
                writeln!(out, "                }}").unwrap();
            });
        }
        VariantKind::Struct(fields) => {
            let has_sub = fields.iter().any(|f| f.attrs.subcommand);
            writeln!(out, "                {name_lit} => {{").unwrap();
            writeln!(
                out,
                "                    let ::core::option::Option::Some(__p) = __payload else {{\n                        __ctx.error(__entry, ::clic::ErrorKind::Deserialize, ::std::format!(\"variant `{{}}` requires a table\", {name_lit}));\n                        return ::core::option::Option::None;\n                    }};"
            )
            .unwrap();
            writeln!(out, "                    __ctx.push({name_lit});").unwrap();
            writeln!(
                out,
                "                    let __src_ok = if ::clic::__private::schema::type_has_config_opt_in(&::clic::__private::schema::TypeSpec::Struct(__V{idx}_FIELDS)) {{\n                        __ctx.check_source_allow_config_container(__p, ::clic::__private::schema::SourceRule::Any)\n                    }} else {{\n                        __ctx.check_source(__p, ::clic::__private::schema::SourceRule::Any)\n                    }};"
            )
            .unwrap();
            writeln!(
                out,
                "                    let __out = if !__src_ok {{\n                        ::core::option::Option::None\n                    }} else {{ match ::clic::value::expect_table(__p, __ctx) {{"
            )
            .unwrap();
            writeln!(
                out,
                "                        ::core::option::Option::Some(__table) => {{"
            )
            .unwrap();
            writeln!(
                out,
                "                            ::clic::value::check_unknown_keys(__table, __V{idx}_FIELDS, __V{idx}_SUBS, __ctx);"
            )
            .unwrap();
            writeln!(
                out,
                "                            let __container = ::core::option::Option::Some(__p);"
            )
            .unwrap();
            if has_sub {
                writeln!(
                    out,
                    "                            let __active_subcommands: &[::std::string::String] = &[];"
                )
                .unwrap();
            }
            if v.no_config {
                writeln!(
                    out,
                    "                            __ctx.with_scope_no_config(true, |__ctx| {{"
                )
                .unwrap();
            }
            emit_read_fields_body(
                out,
                &format!("V{idx}"),
                &format!("Self::{v_ident}"),
                &format!("__V{idx}_FIELDS"),
                fields,
                has_sub,
                &v.validators,
            );
            if v.no_config {
                writeln!(out, "                            }})").unwrap();
            }
            writeln!(out, "                        }}").unwrap();
            writeln!(
                out,
                "                        ::core::option::Option::None => ::core::option::Option::None,"
            )
            .unwrap();
            writeln!(out, "                    }} }};").unwrap();
            writeln!(out, "                    __ctx.pop();").unwrap();
            writeln!(out, "                    __out").unwrap();
            writeln!(out, "                }}").unwrap();
        }
    }
}

fn emit_subcommand_variant_arm(out: &mut CodeBuf, idx: usize, v: &VariantDef) {
    let v_ident = &v.ident;
    let key_lit = rust_str(&v.config_key);
    match &v.kind {
        VariantKind::Unit => {
            writeln!(out, "                {key_lit} => {{").unwrap();
            writeln!(
                out,
                "                    ::clic::value::check_unknown_keys(__table, &[], &[], __ctx);"
            )
            .unwrap();
            if v.validators.is_empty() {
                writeln!(
                    out,
                    "                    ::core::option::Option::Some(Self::{v_ident})"
                )
                .unwrap();
            } else {
                writeln!(out, "                    let __built = Self::{v_ident};").unwrap();
                writeln!(out, "                    let mut __ok = true;").unwrap();
                for validate_path in &v.validators {
                    emit_container_validator_check(
                        out,
                        validate_path,
                        "&__built",
                        "__sub_entry",
                        "                    ",
                    );
                }
                writeln!(
                    out,
                    "                    if __ok {{ ::core::option::Option::Some(__built) }} else {{ ::core::option::Option::None }}"
                )
                .unwrap();
            }
            writeln!(out, "                }}").unwrap();
        }
        VariantKind::Newtype(ty) => {
            out.with_span(v.span, |out| {
                let ty_s = out.splice(ty);
                writeln!(out, "                {key_lit} => {{").unwrap();
                let read_call = if v.is_external {
                    format!(
                        "match __table.get(\"args\") {{\n                        ::core::option::Option::Some(__e) => <{ty_s} as ::clic::Value>::read(__e, __ctx),\n                        ::core::option::Option::None => <{ty_s} as ::clic::Value>::implicit_default(),\n                    }}"
                    )
                } else if v.no_config {
                    format!(
                        "__ctx.with_scope_no_config(true, |__ctx| <{ty_s} as ::clic::Value>::read_scope(__table, __tail, __sub_entry, __ctx))"
                    )
                } else {
                    format!("<{ty_s} as ::clic::Value>::read_scope(__table, __tail, __sub_entry, __ctx)")
                };
                if v.validators.is_empty() {
                    writeln!(out, "                    {read_call}.map(Self::{v_ident})").unwrap();
                } else {
                    writeln!(
                        out,
                        "                    match {read_call} {{\n                        ::core::option::Option::Some(__inner) => {{\n                            let __built = Self::{v_ident}(__inner);\n                            let mut __ok = true;"
                    )
                    .unwrap();
                    for validate_path in &v.validators {
                        emit_container_validator_check(
                            out,
                            validate_path,
                            "&__built",
                            "__sub_entry",
                            "                            ",
                        );
                    }
                    writeln!(
                        out,
                        "                            if __ok {{ ::core::option::Option::Some(__built) }} else {{ ::core::option::Option::None }}\n                        }}\n                        ::core::option::Option::None => ::core::option::Option::None,\n                    }}"
                    )
                    .unwrap();
                }
                writeln!(out, "                }}").unwrap();
            });
        }
        VariantKind::Tuple(_) => {
            writeln!(
                out,
                "                {key_lit} => ::core::option::Option::None,"
            )
            .unwrap();
        }
        VariantKind::Struct(fields) => {
            let has_sub = fields.iter().any(|f| f.attrs.subcommand);
            writeln!(out, "                {key_lit} => {{").unwrap();
            writeln!(
                out,
                "                    ::clic::value::check_unknown_keys(__table, __V{idx}_FIELDS, __V{idx}_SUBS, __ctx);"
            )
            .unwrap();
            writeln!(out, "                    let __container = __sub_entry;").unwrap();
            if has_sub {
                writeln!(
                    out,
                    "                    let __active_subcommands = __tail;"
                )
                .unwrap();
            }
            if v.no_config {
                writeln!(
                    out,
                    "                    __ctx.with_scope_no_config(true, |__ctx| {{"
                )
                .unwrap();
            }
            emit_read_fields_body(
                out,
                &format!("V{idx}"),
                &format!("Self::{v_ident}"),
                &format!("__V{idx}_FIELDS"),
                fields,
                has_sub,
                &v.validators,
            );
            if v.no_config {
                writeln!(out, "                    }})").unwrap();
            }
            writeln!(out, "                }}").unwrap();
        }
    }
}

fn emit_default_checks(out: &mut CodeBuf, scope_tag: &str, fields: &[FieldDef]) {
    for (idx, field) in fields.iter().enumerate() {
        if field.attrs.subcommand || field.attrs.flatten {
            continue;
        }
        let default_span = match &field.attrs.default {
            DefaultAttr::None => continue,
            DefaultAttr::TraitDefault(sp) | DefaultAttr::Expr { span: sp, .. } => *sp,
        };
        out.with_span(default_span, |out| {
            let val_ty = field_value_ty(out, scope_tag, idx, field);
            writeln!(
                out,
                "    const _: () = if <{val_ty} as ::clic::Value>::IS_SCOPE || ::core::matches!(<{val_ty} as ::clic::Value>::TYPE_SPEC.unwrap_secret(), ::clic::__private::schema::TypeSpec::Struct(_)) {{\n        ::core::panic!(\"clic: `#[clic(default)]` and `#[clic(default = ...)]` are not allowed on nested #[derive(Clic)] struct fields; define defaults on the nested struct's own fields (all-defaulted nested structs are optional automatically) or wrap the field in `Option<...>`\");\n    }};"
            )
            .unwrap();
        });
    }
}

fn emit_constraint_checks(out: &mut CodeBuf, scope_tag: &str, fields: &[FieldDef]) {
    for (idx, field) in fields.iter().enumerate() {
        if field.attrs.subcommand {
            continue;
        }
        out.with_span(field.span, |out| {
            let val_ty = field_value_ty(out, scope_tag, idx, field);
            writeln!(
                out,
                "    const _: () = ::clic::__private::schema::assert_no_nested_remaps(<{val_ty} as ::clic::Value>::SCOPE_REMAPS);"
            )
            .unwrap();
        });
        if field.attrs.flatten {
            continue;
        }
        if field.attrs.no_negate {
            out.with_span(field.span, |out| {
                let val_ty = field_value_ty(out, scope_tag, idx, field);
                writeln!(
                    out,
                    "    const _: () = if !<{val_ty} as ::clic::Value>::TYPE_SPEC.is_bool() {{\n        ::core::panic!(\"clic: `#[clic(no_negate)]` is only valid on boolean fields\");\n    }};"
                )
                .unwrap();
            });
        }
        let has_constraints = field_has_constraints(&field.attrs);
        if !has_constraints {
            continue;
        }
        let constraints_expr = constraints_slice_expr(field);
        out.with_span(field.span, |out| {
            let val_ty = field_value_ty(out, scope_tag, idx, field);
            writeln!(
                out,
                "    const _: () = ::clic::__private::schema::assert_valid_field_constraints(&<{val_ty} as ::clic::Value>::TYPE_SPEC, {constraints_expr});"
            )
            .unwrap();
        });
    }
}

fn emit_remaps_const(out: &mut CodeBuf, const_name: &str, remaps: &[RemapAttr]) {
    if remaps.is_empty() {
        writeln!(
            out,
            "    const {const_name}: &'static [::clic::__private::schema::RemapSpec] = &[];"
        )
        .unwrap();
        return;
    }
    writeln!(
        out,
        "    const {const_name}: &'static [::clic::__private::schema::RemapSpec] = &["
    )
    .unwrap();
    for remap in remaps {
        let from_expr = remap_segments_expr(&remap.from);
        let to_expr = remap_segments_expr(&remap.to);
        let short_expr = match remap.short {
            Some((ch, _)) => format!("::core::option::Option::Some({ch:?})"),
            None => "::core::option::Option::None".to_owned(),
        };
        let dep_expr = opt_str(remap.deprecated.as_deref());
        writeln!(
            out,
            "        ::clic::__private::schema::RemapSpec {{ from: {from_expr}, to: {to_expr}, short: {short_expr}, exclusive: {}, hidden: {}, deprecated: {dep_expr} }},",
            remap.exclusive, remap.hidden
        )
        .unwrap();
    }
    writeln!(out, "    ];").unwrap();
}

fn remap_segments_expr(segs: &[RemapSegAttr]) -> String {
    let parts: Vec<String> = segs
        .iter()
        .map(|seg| match seg {
            RemapSegAttr::Literal(s) => {
                format!(
                    "::clic::__private::schema::RemapSegment::Literal({})",
                    rust_str(s)
                )
            }
            RemapSegAttr::Capture(n) => {
                format!("::clic::__private::schema::RemapSegment::Capture({n}u8)")
            }
        })
        .collect();
    format!("&[{}]", parts.join(", "))
}

fn emit_fields_const(
    out: &mut CodeBuf,
    scope_tag: &str,
    const_name: &str,
    fields: &[FieldDef],
    scope_defaults: (bool, bool, bool),
) {
    let (scope_no_cli, scope_no_config, scope_no_env) = scope_defaults;
    let has_flattened = fields.iter().any(|f| f.attrs.flatten);

    if !has_flattened {
        writeln!(
            out,
            "    const {const_name}: &'static [::clic::__private::schema::FieldSpec] = &["
        )
        .unwrap();
        for (idx, field) in fields.iter().enumerate() {
            if !field.attrs.subcommand {
                emit_field_spec(out, scope_tag, idx, field, scope_defaults, "        ", ",");
            }
        }
        writeln!(out, "    ];").unwrap();
        return;
    }

    let mut len_parts: Vec<String> = Vec::new();
    let mut regular_count = 0usize;
    for f in fields {
        if f.attrs.subcommand {
            continue;
        }
        if f.attrs.flatten {
            let ty_s = out.splice(&f.ty);
            let expr = out.span_wrap(
                f.span,
                &format!("<{ty_s} as ::clic::Flatten>::FIELDS.len()"),
            );
            len_parts.push(expr);
        } else {
            regular_count += 1;
        }
    }
    if regular_count > 0 || len_parts.is_empty() {
        len_parts.insert(0, format!("{regular_count}usize"));
    }
    let total_expr = len_parts.join(" + ");

    writeln!(
        out,
        "    const {const_name}_ARR: [::clic::__private::schema::FieldSpec; {total_expr}] = {{"
    )
    .unwrap();
    writeln!(
        out,
        "        let mut __arr = [::clic::__private::schema::FieldSpec::PLACEHOLDER; {total_expr}];"
    )
    .unwrap();
    writeln!(out, "        let mut __idx = 0usize;").unwrap();
    for (idx, field) in fields.iter().enumerate() {
        if field.attrs.subcommand {
            continue;
        }
        if field.attrs.flatten {
            out.with_span(field.span, |out| {
                let ty_s = out.splice(&field.ty);
                let flat_flags = field.attrs.resolved_source_flags();
                let flat_source_expr = source_rule_expr(flat_flags);
                let flat_has_rule = flat_flags != (true, true, true, true);
                let flat_allows_env = flat_flags.2;
                let flat_opt_cli = field.attrs.opt_in_cli();
                let flat_opt_config = field.attrs.opt_in_config();
                let flat_opt_env = field.attrs.opt_in_env();
                writeln!(
                    out,
                    "        let __flat = <{ty_s} as ::clic::Flatten>::FIELDS;"
                )
                .unwrap();
                writeln!(out, "        let mut __j = 0usize;").unwrap();
                writeln!(out, "        while __j < __flat.len() {{").unwrap();
                writeln!(out, "            let mut __f = __flat[__j];").unwrap();
                if flat_has_rule {
                    writeln!(
                        out,
                        "            __f.source = __f.source.intersect({flat_source_expr});"
                    )
                    .unwrap();
                }
                if !flat_allows_env {
                    writeln!(
                        out,
                        "            __f.env = ::clic::__private::schema::EnvBinding::Disabled;"
                    )
                    .unwrap();
                }
                if flat_opt_cli {
                    writeln!(
                        out,
                        "            if !__f.default_no_cli && __f.source.allows(::clic::tree::SourceKind::Cli) {{ __f.opt_in_cli = true; }}"
                    )
                    .unwrap();
                } else if scope_no_cli {
                    writeln!(
                        out,
                        "            if !__f.opt_in_cli {{ __f.default_no_cli = true; }}"
                    )
                    .unwrap();
                }
                if flat_opt_config {
                    writeln!(
                        out,
                        "            if !__f.default_no_config && __f.source.allows(::clic::tree::SourceKind::File) {{ __f.opt_in_config = true; }}"
                    )
                    .unwrap();
                } else if scope_no_config {
                    writeln!(
                        out,
                        "            if !__f.opt_in_config {{ __f.default_no_config = true; }}"
                    )
                    .unwrap();
                }
                if flat_opt_env {
                    writeln!(
                        out,
                        "            if !__f.default_no_env && __f.source.allows(::clic::tree::SourceKind::Env) {{ __f.opt_in_env = true; }}"
                    )
                    .unwrap();
                } else if scope_no_env {
                    writeln!(
                        out,
                        "            if !__f.opt_in_env {{ __f.default_no_env = true; }}"
                    )
                    .unwrap();
                }
                if field.attrs.allow_cli {
                    writeln!(out, "            __f.allow_cli = true;").unwrap();
                }
                if matches!(field.attrs.prompt, FieldPromptAttr::Never) {
                    writeln!(
                        out,
                        "            __f.prompt = ::clic::__private::schema::PromptMode::Never;"
                    )
                    .unwrap();
                }
                if let Some(dep) = &field.attrs.deprecated {
                    writeln!(
                        out,
                        "            if __f.deprecated.is_none() {{ __f.deprecated = ::core::option::Option::Some({}); }}",
                        rust_str(dep)
                    )
                    .unwrap();
                }
                writeln!(out, "            __arr[__idx] = __f;").unwrap();
                writeln!(out, "            __idx += 1;").unwrap();
                writeln!(out, "            __j += 1;").unwrap();
                writeln!(out, "        }}").unwrap();
            });
        } else {
            write!(out, "        __arr[__idx] = ").unwrap();
            emit_field_spec(out, scope_tag, idx, field, scope_defaults, "        ", ";");
            writeln!(out, "        __idx += 1;").unwrap();
        }
    }
    writeln!(out, "        let _ = __idx;").unwrap();
    writeln!(out, "        __arr").unwrap();
    writeln!(out, "    }};").unwrap();
    writeln!(
        out,
        "    const {const_name}: &'static [::clic::__private::schema::FieldSpec] = &{const_name}_ARR;"
    )
    .unwrap();
}

fn emit_field_spec(
    out: &mut CodeBuf,
    scope_tag: &str,
    field_idx: usize,
    field: &FieldDef,
    scope_defaults: (bool, bool, bool),
    indent: &str,
    suffix: &str,
) {
    let (scope_no_cli, scope_no_config, scope_no_env) = scope_defaults;
    out.with_span(field.span, |out| {
        let ty_s = out.splice(&field.ty);
        let val_ty = field_value_ty(out, scope_tag, field_idx, field);
        let is_adapter = field.attrs.leaf_parser.is_some();
        let long = field_long(field);
        let short_expr = match field.attrs.short {
            Some((ch, _)) => format!("::core::option::Option::Some({ch:?})"),
            None => "::core::option::Option::None".to_owned(),
        };
        let required_expr = match field.attrs.default {
            DefaultAttr::None if field.attrs.count => "false".to_owned(),
            DefaultAttr::None => format!("!<{val_ty} as ::clic::Value>::HAS_IMPLICIT_DEFAULT"),
            DefaultAttr::TraitDefault(_) | DefaultAttr::Expr { .. } => "false".to_owned(),
        };
        let default_display_expr = match &field.attrs.default {
            DefaultAttr::None if field.attrs.count => {
                "::core::option::Option::Some(\"0\")".to_owned()
            }
            DefaultAttr::None => format!("<{val_ty} as ::clic::Value>::IMPLICIT_DEFAULT_DISPLAY"),
            DefaultAttr::TraitDefault(_) => format!(
                "match <{val_ty} as ::clic::Value>::IMPLICIT_DEFAULT_DISPLAY {{ ::core::option::Option::Some(d) => ::core::option::Option::Some(d), ::core::option::Option::None => ::core::option::Option::Some(\"default\") }}"
            ),
            DefaultAttr::Expr { display, .. } => {
                format!("::core::option::Option::Some({})", rust_str(display))
            }
        };
        let custom_args = matches!(
            field.attrs.leaf_parser,
            Some(LeafParserAttr::ParseArgsFn(..))
        );
        let variadic_expr = if field.attrs.positional && !custom_args {
            format!("<{val_ty} as ::clic::Value>::TYPE_SPEC.is_list()")
        } else {
            "false".to_owned()
        };
        let env_expr = match &field.attrs.env {
            FieldEnvAttr::Default => "::clic::__private::schema::EnvBinding::Default".to_owned(),
            FieldEnvAttr::Custom(names) if names.len() == 1 => {
                format!(
                    "::clic::__private::schema::EnvBinding::Custom({})",
                    rust_str(&names[0])
                )
            }
            FieldEnvAttr::Custom(names) => {
                format!(
                    "::clic::__private::schema::EnvBinding::CustomList({})",
                    str_slice_expr(names)
                )
            }
            FieldEnvAttr::Disabled => "::clic::__private::schema::EnvBinding::Disabled".to_owned(),
        };
        let source_expr = source_rule_expr(field.attrs.resolved_source_flags());
        let prompt_expr = match &field.attrs.prompt {
            FieldPromptAttr::Inherit => "::clic::__private::schema::PromptMode::Inherit".to_owned(),
            FieldPromptAttr::Always(None) => {
                "::clic::__private::schema::PromptMode::Always(::core::option::Option::None)"
                    .to_owned()
            }
            FieldPromptAttr::Always(Some(label)) => format!(
                "::clic::__private::schema::PromptMode::Always(::core::option::Option::Some({}))",
                rust_str(label)
            ),
            FieldPromptAttr::Never => "::clic::__private::schema::PromptMode::Never".to_owned(),
        };
        let has_constraints = field_has_constraints(&field.attrs);
        let constraints_expr = constraints_slice_expr(field);
        let conflicts_expr = str_slice_expr(&field.attrs.conflicts_with);
        let requires_expr = str_slice_expr(&field.attrs.requires);
        let opt_in_cli = field.attrs.opt_in_cli();
        let opt_in_config = field.attrs.opt_in_config();
        let opt_in_env = field.attrs.opt_in_env();
        let default_no_cli = scope_no_cli && !opt_in_cli;
        let default_no_config = scope_no_config && !opt_in_config;
        let default_no_env = scope_no_env && !opt_in_env;

        let help_heading_expr = opt_str(field.attrs.help_heading.as_deref());
        let value_name_expr = opt_str(field.attrs.value_name.as_deref());
        let value_hint_expr = match field.attrs.value_hint {
            ValueHintAttr::None => "::clic::__private::schema::ValueHint::None",
            ValueHintAttr::Path => "::clic::__private::schema::ValueHint::Path",
            ValueHintAttr::Dir => "::clic::__private::schema::ValueHint::Dir",
            ValueHintAttr::Command => "::clic::__private::schema::ValueHint::Command",
            ValueHintAttr::Hostname => "::clic::__private::schema::ValueHint::Hostname",
        };
        let aliases_expr = str_slice_expr_pairs(&field.attrs.aliases);
        let hidden_aliases_expr = str_slice_expr_pairs(&field.attrs.hidden_aliases);
        let short_aliases_expr = char_slice_expr(&field.attrs.short_aliases);
        let negate_short_expr = match field.attrs.negate_short {
            Some((ch, _)) => format!("::core::option::Option::Some({ch:?})"),
            None => "::core::option::Option::None".to_owned(),
        };
        let negate_long_expr = opt_str(field.attrs.negate_long.as_ref().map(|(s, _)| s.as_str()));
        let num_args_val = field.attrs.num_args.map_or(1u8, |(n, _)| n);
        let trigger_expr = match &field.attrs.trigger {
            Some((span, path)) => {
                let path_s = out.splice(path);
                out.span_wrap(
                    *span,
                    &format!(
                        "::core::option::Option::Some(({path_s}) as ::clic::__private::schema::ArgTriggerFn)"
                    ),
                )
            }
            None => "::core::option::Option::None".to_owned(),
        };
        writeln!(out, "::clic::__private::schema::FieldSpec {{").unwrap();
        writeln!(out, "{indent}    name: {},", rust_str(&field.key)).unwrap();
        writeln!(out, "{indent}    long: {},", rust_str(&long)).unwrap();
        writeln!(out, "{indent}    aliases: {aliases_expr},").unwrap();
        writeln!(out, "{indent}    hidden_aliases: {hidden_aliases_expr},").unwrap();
        writeln!(out, "{indent}    short: {short_expr},").unwrap();
        writeln!(out, "{indent}    short_aliases: {short_aliases_expr},").unwrap();
        writeln!(out, "{indent}    negate_short: {negate_short_expr},").unwrap();
        writeln!(out, "{indent}    negate_long: {negate_long_expr},").unwrap();
        writeln!(out, "{indent}    local: {},", field.attrs.local).unwrap();
        writeln!(out, "{indent}    num_args: {num_args_val}u8,").unwrap();
        writeln!(out, "{indent}    doc: {},", rust_str(&field.doc)).unwrap();
        writeln!(out, "{indent}    help_heading: {help_heading_expr},").unwrap();
        writeln!(out, "{indent}    value_name: {value_name_expr},").unwrap();
        writeln!(out, "{indent}    value_hint: {value_hint_expr},").unwrap();
        writeln!(
            out,
            "{indent}    type_spec: <{val_ty} as ::clic::Value>::TYPE_SPEC,"
        )
        .unwrap();
        writeln!(out, "{indent}    required: {required_expr},").unwrap();
        writeln!(out, "{indent}    default_display: {default_display_expr},").unwrap();
        write!(out, "{indent}    default_value: ").unwrap();
        if is_adapter {
            write!(out, "::core::option::Option::None").unwrap();
        } else {
            emit_field_default_value_expr(out, &ty_s, field);
        }
        writeln!(out, ",").unwrap();
        let delim_expr = match field.attrs.delimiter {
            Some(ch) => format!("::core::option::Option::Some({ch:?})"),
            None => "::core::option::Option::None".to_owned(),
        };
        let missing_val_expr = opt_str(field.attrs.default_missing_value.as_deref());
        writeln!(out, "{indent}    default_json: ::core::option::Option::None,").unwrap();
        writeln!(out, "{indent}    positional: {},", field.attrs.positional).unwrap();
        writeln!(out, "{indent}    variadic: {variadic_expr},").unwrap();
        writeln!(out, "{indent}    trailing: {},", field.attrs.trailing).unwrap();
        writeln!(out, "{indent}    trigger: {trigger_expr},").unwrap();
        writeln!(out, "{indent}    custom_args: {custom_args},").unwrap();
        writeln!(out, "{indent}    last: {},", field.attrs.last).unwrap();
        writeln!(out, "{indent}    countable: {},", field.attrs.count).unwrap();
        writeln!(
            out,
            "{indent}    default_missing_value: {missing_val_expr},"
        )
        .unwrap();
        writeln!(out, "{indent}    delimiter: {delim_expr},").unwrap();
        writeln!(out, "{indent}    env: {env_expr},").unwrap();
        writeln!(out, "{indent}    source: {source_expr},").unwrap();
        writeln!(out, "{indent}    prompt: {prompt_expr},").unwrap();
        writeln!(
            out,
            "{indent}    prompt_confirm: {},",
            field.attrs.prompt_confirm
        )
        .unwrap();
        writeln!(
            out,
            "{indent}    secret: <{val_ty} as ::clic::Value>::IS_SECRET,"
        )
        .unwrap();
        writeln!(
            out,
            "{indent}    secret_file: {},",
            field.attrs.secret_file
        )
        .unwrap();
        writeln!(out, "{indent}    allow_cli: {},", field.attrs.allow_cli).unwrap();
        writeln!(out, "{indent}    hidden: {},", field.attrs.hidden).unwrap();
        writeln!(
            out,
            "{indent}    deprecated: {},",
            opt_str(field.attrs.deprecated.as_deref())
        )
        .unwrap();
        writeln!(out, "{indent}    no_negate: {},", field.attrs.no_negate).unwrap();
        writeln!(out, "{indent}    constraints: {constraints_expr},").unwrap();
        writeln!(out, "{indent}    conflicts_with: {conflicts_expr},").unwrap();
        writeln!(out, "{indent}    requires: {requires_expr},").unwrap();
        write!(out, "{indent}    validator: ").unwrap();
        emit_field_validator_expr(
            out,
            &val_ty,
            is_adapter,
            field,
            has_constraints,
            &constraints_expr,
        );
        writeln!(out, ",").unwrap();
        writeln!(out, "{indent}    opt_in_cli: {opt_in_cli},").unwrap();
        writeln!(out, "{indent}    opt_in_config: {opt_in_config},").unwrap();
        writeln!(out, "{indent}    opt_in_env: {opt_in_env},").unwrap();
        writeln!(out, "{indent}    default_no_cli: {default_no_cli},").unwrap();
        writeln!(out, "{indent}    default_no_config: {default_no_config},").unwrap();
        writeln!(out, "{indent}    default_no_env: {default_no_env},").unwrap();
        writeln!(out, "{indent}}}{suffix}").unwrap();
    });
}

fn emit_field_default_value_expr(out: &mut CodeBuf, ty_s: &str, field: &FieldDef) {
    match &field.attrs.default {
        DefaultAttr::Expr {
            span,
            tokens,
            is_string_lit,
            ..
        } => {
            out.with_span(*span, |out| {
                let expr_s = out.splice(tokens);
                let rhs = if *is_string_lit {
                    format!("::core::convert::Into::into({expr_s})")
                } else {
                    format!("({expr_s})")
                };
                write!(
                    out,
                    "if <{ty_s} as ::clic::Value>::IS_SECRET {{ ::core::option::Option::None }} else {{ ::core::option::Option::Some(|| {{ let __v: {ty_s} = {rhs}; <{ty_s} as ::clic::Value>::to_node(&__v) }}) }}"
                )
                .unwrap();
            });
        }
        DefaultAttr::TraitDefault(span) => {
            out.with_span(*span, |out| {
                write!(
                    out,
                    "if <{ty_s} as ::clic::Value>::IS_SECRET {{ ::core::option::Option::None }} else {{ ::core::option::Option::Some(|| {{ let __v: {ty_s} = ::core::default::Default::default(); <{ty_s} as ::clic::Value>::to_node(&__v) }}) }}"
                )
                .unwrap();
            });
        }
        DefaultAttr::None if field.attrs.count => {
            write!(
                out,
                "::core::option::Option::Some(|| ::core::option::Option::Some(::clic::tree::Node::Scalar(::clic::tree::Scalar::Uint(0))))"
            )
            .unwrap();
        }
        DefaultAttr::None => {
            write!(
                out,
                "if <{ty_s} as ::clic::Value>::IS_SECRET {{ ::core::option::Option::None }} else {{ ::core::option::Option::Some(|| <{ty_s} as ::clic::Value>::implicit_default().and_then(|__v| <{ty_s} as ::clic::Value>::to_node(&__v))) }}"
            )
            .unwrap();
        }
    }
}

fn emit_struct_to_node_body(out: &mut CodeBuf, fields: &[FieldDef], use_self: bool, indent: &str) {
    writeln!(out, "{indent}let mut __tbl = ::clic::tree::Table::new();").unwrap();
    writeln!(
        out,
        "{indent}let __origin = ::clic::tree::Origin::default_origin();"
    )
    .unwrap();
    for (i, f) in fields.iter().enumerate() {
        if f.attrs.subcommand || f.attrs.leaf_parser.is_some() {
            continue;
        }
        let r = if use_self {
            format!("&self.{}", f.ident)
        } else {
            format!("__f{i}")
        };
        if f.attrs.flatten {
            out.with_span(f.span, |out| {
                let ty_s = out.splice(&f.ty);
                writeln!(
                    out,
                    "{indent}if let ::core::option::Option::Some(::clic::tree::Node::Table(__inner)) = <{ty_s} as ::clic::Value>::to_node({r}) {{\n{indent}    __tbl.extend(__inner);\n{indent}}}"
                )
                .unwrap();
            });
            continue;
        }
        out.with_span(f.span, |out| {
            let ty_s = out.splice(&f.ty);
            writeln!(
                out,
                "{indent}if !<{ty_s} as ::clic::Value>::IS_SECRET {{\n{indent}    if let ::core::option::Option::Some(__n) = <{ty_s} as ::clic::Value>::to_node({r}) {{\n{indent}        __tbl.insert(::std::string::String::from({}), ::clic::tree::Entry::new(__n, ::std::rc::Rc::clone(&__origin), ::core::option::Option::None));\n{indent}    }}\n{indent}}}",
                rust_str(&f.key)
            )
            .unwrap();
        });
    }
    writeln!(out, "{indent}let _ = &__origin;").unwrap();
    writeln!(
        out,
        "{indent}::core::option::Option::Some(::clic::tree::Node::Table(__tbl))"
    )
    .unwrap();
}

fn emit_enum_to_node_body(out: &mut CodeBuf, variants: &[VariantDef]) {
    writeln!(out, "            match self {{").unwrap();
    for v in variants {
        let v_ident = &v.ident;
        let name_lit = rust_str(&v.cli_name);
        match &v.kind {
            VariantKind::Unit => {
                writeln!(
                    out,
                    "                Self::{v_ident} => ::core::option::Option::Some(::clic::tree::Node::Scalar(::clic::tree::Scalar::String(::std::string::String::from({name_lit})))),"
                )
                .unwrap();
            }
            VariantKind::Newtype(ty) => {
                out.with_span(v.span, |out| {
                    let ty_s = out.splice(ty);
                    writeln!(
                        out,
                        "                Self::{v_ident}(__p) => {{\n                    let __n = <{ty_s} as ::clic::Value>::to_node(__p)?;\n                    let mut __tbl = ::clic::tree::Table::new();\n                    __tbl.insert(::std::string::String::from({name_lit}), ::clic::tree::Entry::new(__n, ::clic::tree::Origin::default_origin(), ::core::option::Option::None));\n                    ::core::option::Option::Some(::clic::tree::Node::Table(__tbl))\n                }}"
                    )
                    .unwrap();
                });
            }
            VariantKind::Tuple(elems) => {
                out.with_span(v.span, |out| {
                    let bindings: Vec<String> =
                        (0..elems.len()).map(|i| format!("__e{i}")).collect();
                    writeln!(
                        out,
                        "                Self::{v_ident}({}) => {{",
                        bindings.join(", ")
                    )
                    .unwrap();
                    writeln!(
                        out,
                        "                    let __origin = ::clic::tree::Origin::default_origin();"
                    )
                    .unwrap();
                    writeln!(
                        out,
                        "                    let mut __items = ::std::vec::Vec::with_capacity({});",
                        elems.len()
                    )
                    .unwrap();
                    for (ei, ety) in elems.iter().enumerate() {
                        let ty_s = out.splice(ety);
                        writeln!(
                            out,
                            "                    __items.push(::clic::tree::Entry::new(<{ty_s} as ::clic::Value>::to_node(__e{ei})?, ::std::rc::Rc::clone(&__origin), ::core::option::Option::None));"
                        )
                        .unwrap();
                    }
                    writeln!(
                        out,
                        "                    let mut __tbl = ::clic::tree::Table::new();\n                    __tbl.insert(::std::string::String::from({name_lit}), ::clic::tree::Entry::new(::clic::tree::Node::List(__items), __origin, ::core::option::Option::None));\n                    ::core::option::Option::Some(::clic::tree::Node::Table(__tbl))\n                }}"
                    )
                    .unwrap();
                });
            }
            VariantKind::Struct(fields) => {
                if fields.is_empty() {
                    writeln!(
                        out,
                        "                Self::{v_ident} {{}} => {{\n                    let mut __tbl = ::clic::tree::Table::new();\n                    __tbl.insert(::std::string::String::from({name_lit}), ::clic::tree::Entry::new(::clic::tree::Node::Table(::clic::tree::Table::new()), ::clic::tree::Origin::default_origin(), ::core::option::Option::None));\n                    ::core::option::Option::Some(::clic::tree::Node::Table(__tbl))\n                }}"
                    )
                    .unwrap();
                } else {
                    let bindings: Vec<String> = fields
                        .iter()
                        .enumerate()
                        .map(|(i, f)| format!("{}: __f{i}", f.ident))
                        .collect();
                    writeln!(
                        out,
                        "                Self::{v_ident} {{ {} }} => {{",
                        bindings.join(", ")
                    )
                    .unwrap();
                    writeln!(out, "                    let __inner = {{").unwrap();
                    emit_struct_to_node_body(out, fields, false, "                        ");
                    writeln!(out, "                    }}?;").unwrap();
                    writeln!(
                        out,
                        "                    let mut __tbl = ::clic::tree::Table::new();\n                    __tbl.insert(::std::string::String::from({name_lit}), ::clic::tree::Entry::new(__inner, ::clic::tree::Origin::default_origin(), ::core::option::Option::None));\n                    ::core::option::Option::Some(::clic::tree::Node::Table(__tbl))\n                }}"
                    )
                    .unwrap();
                }
            }
        }
    }
    writeln!(out, "            }}").unwrap();
}

fn emit_field_validator_expr(
    out: &mut CodeBuf,
    val_ty: &str,
    is_adapter: bool,
    field: &FieldDef,
    has_constraints: bool,
    constraints_expr: &str,
) {
    writeln!(out, "{{").unwrap();
    writeln!(
        out,
        "                fn __validate(__entry: &::clic::tree::Entry) -> ::core::result::Result<(), ::std::string::String> {{"
    )
    .unwrap();
    writeln!(
        out,
        "                    let mut __ctx = ::clic::value::ReadCtx::new();"
    )
    .unwrap();
    let unwrap = if is_adapter { ".map(|__w| __w.0)" } else { "" };
    writeln!(
        out,
        "                    let __val = __ctx.with_secret(<{val_ty} as ::clic::Value>::IS_SECRET, |__c| <{val_ty} as ::clic::Value>::read(__entry, __c)){unwrap};"
    )
    .unwrap();
    if has_constraints || !field.attrs.validate.is_empty() {
        writeln!(
            out,
            "                    if let ::core::option::Option::Some(__v) = &__val {{"
        )
        .unwrap();
        if has_constraints {
            writeln!(
                out,
                "                        let _ = ::clic::CheckConstraints::check_constraints(__v, __entry, {constraints_expr}, &mut __ctx);"
            )
            .unwrap();
        }
        if field.attrs.unique {
            writeln!(
                out,
                "                        let _ = ::clic::CheckUnique::check_unique(__v, __entry, &mut __ctx);"
            )
            .unwrap();
        }
        for validate_path in &field.attrs.validate {
            out.with_span(validate_path[0].span(), |out| {
                let vpath = out.splice(validate_path);
                writeln!(
                    out,
                    "                        if let ::core::result::Result::Err(__msg) = ({vpath})(__v) {{\n                            __ctx.error(__entry, ::clic::ErrorKind::Validation, ::std::string::ToString::to_string(&__msg));\n                        }}"
                )
                .unwrap();
            });
        }
        writeln!(out, "                    }}").unwrap();
    }
    writeln!(
        out,
        "                    match __ctx.finish() {{\n                        ::core::result::Result::Ok(()) if __val.is_some() => ::core::result::Result::Ok(()),\n                        ::core::result::Result::Err(__err) => ::core::result::Result::Err(__err.issues().first().map_or_else(|| ::std::string::ToString::to_string(&__err), |__i| ::std::string::ToString::to_string(__i.message()))),\n                        ::core::result::Result::Ok(()) => ::core::result::Result::Err(::std::string::String::from(\"invalid value\")),\n                    }}"
    )
    .unwrap();
    writeln!(out, "                }}").unwrap();
    write!(
        out,
        "                ::core::option::Option::Some(__validate)\n            }}"
    )
    .unwrap();
}

fn emit_container_validator_check(
    out: &mut CodeBuf,
    validate_path: &[TokenTree],
    val_expr: &str,
    container_expr: &str,
    indent: &str,
) {
    out.with_span(validate_path[0].span(), |out| {
        let vpath = out.splice(validate_path);
        writeln!(
            out,
            "{indent}if let ::core::result::Result::Err(__msg) = ({vpath})({val_expr}) {{\n{indent}    let __text = ::std::string::ToString::to_string(&__msg);\n{indent}    match {container_expr} {{\n{indent}        ::core::option::Option::Some(__c_entry) => __ctx.error(__c_entry, ::clic::ErrorKind::Validation, __text),\n{indent}        ::core::option::Option::None => __ctx.push_issue(::clic::Issue::new(::clic::ErrorKind::Validation, __text).with_path(__ctx.path().to_vec())),\n{indent}    }}\n{indent}    __ok = false;\n{indent}}}"
        )
        .unwrap();
    });
}

fn emit_read_fields_body(
    out: &mut CodeBuf,
    scope_tag: &str,
    ctor: &str,
    fields_const: &str,
    fields: &[FieldDef],
    include_subcommand: bool,
    validators: &[Vec<TokenTree>],
) {
    if fields.is_empty() {
        writeln!(out, "            let _ = __table;").unwrap();
        if validators.is_empty() {
            writeln!(out, "            let _ = (__container, __ctx);").unwrap();
            writeln!(out, "            ::core::option::Option::Some({ctor} {{}})").unwrap();
        } else {
            writeln!(out, "            let __built = {ctor} {{}};").unwrap();
            writeln!(out, "            let mut __ok = true;").unwrap();
            for validate_path in validators {
                emit_container_validator_check(
                    out,
                    validate_path,
                    "&__built",
                    "__container",
                    "            ",
                );
            }
            writeln!(
                out,
                "            if __ok {{ ::core::option::Option::Some(__built) }} else {{ ::core::option::Option::None }}"
            )
            .unwrap();
        }
        return;
    }

    writeln!(out, "            let mut __ok = true;").unwrap();

    for f in fields {
        if !f.attrs.conflicts_with.is_empty() || !f.attrs.requires.is_empty() {
            writeln!(
                out,
                "            if !__ctx.check_relations_in_scope(__table, {fields_const}, {}, {}, {}) {{ __ok = false; }}",
                rust_str(&f.key),
                str_slice_expr(&f.attrs.conflicts_with),
                str_slice_expr(&f.attrs.requires)
            )
            .unwrap();
        }
    }

    for (i, f) in fields.iter().enumerate() {
        let var = format!("__f{i}");
        if f.attrs.flatten {
            out.with_span(f.span, |out| {
                let ty_s = out.splice(&f.ty);
                let mut call = format!(
                    "<{ty_s} as ::clic::Flatten>::read_flattened(__table, __container, __ctx)"
                );
                if f.attrs.allow_cli {
                    call = format!("__ctx.with_allow_cli_secret(true, |__ctx| {call})");
                }
                let flat_flags = f.attrs.resolved_source_flags();
                if flat_flags != (true, true, true, true) {
                    let rule_expr = source_rule_expr(flat_flags);
                    call = format!("__ctx.with_source_rule({rule_expr}, |__ctx| {call})");
                }
                if f.attrs.opt_in_config() {
                    call = format!("__ctx.with_scope_no_config(false, |__ctx| {call})");
                }
                writeln!(out, "            let {var} = {call};").unwrap();
                writeln!(out, "            if {var}.is_none() {{ __ok = false; }}").unwrap();
            });
            continue;
        }
        if f.attrs.subcommand {
            if include_subcommand {
                out.with_span(f.span, |out| {
                    let ty_s = out.splice(&f.ty);
                    writeln!(
                        out,
                        "            let {var} = <{ty_s} as ::clic::SubcommandField>::read_subcommand_field(__active_subcommands, __table, __container, __ctx);"
                    )
                    .unwrap();
                    writeln!(out, "            if {var}.is_none() {{ __ok = false; }}").unwrap();
                });
            }
            continue;
        }

        out.with_span(f.span, |out| {
            let ty_s = out.splice(&f.ty);
            let val_ty = field_value_ty(out, scope_tag, i, f);
            let is_adapter = f.attrs.leaf_parser.is_some();
            let unwrap = if is_adapter { ".map(|__w| __w.0)" } else { "" };
            let key_lit = rust_str(&f.key);
            let source_expr = source_rule_expr(f.attrs.resolved_source_flags());
            let has_constraints = field_has_constraints(&f.attrs);
            let constraints_expr = constraints_slice_expr(f);

            writeln!(out, "            __ctx.push({key_lit});").unwrap();
            writeln!(
                out,
                "            let {var}: ::core::option::Option<{ty_s}> = match __table.get({key_lit}) {{"
            )
            .unwrap();
            writeln!(
                out,
                "                ::core::option::Option::Some(__entry) => {{"
            )
            .unwrap();
            if f.attrs.opt_in_config() {
                writeln!(
                    out,
                    "                    __ctx.with_scope_no_config(false, |__ctx| {{"
                )
                .unwrap();
            }
            if f.attrs.opt_in_config() {
                writeln!(
                    out,
                    "                    let __src_ok = __ctx.check_source(__entry, {source_expr});"
                )
                .unwrap();
            } else {
                writeln!(
                    out,
                    "                    let __src_ok = if ::clic::__private::schema::type_has_config_opt_in(&<{val_ty} as ::clic::Value>::TYPE_SPEC) {{\n                        __ctx.check_source_allow_config_container(__entry, {source_expr})\n                    }} else {{\n                        __ctx.check_source(__entry, {source_expr})\n                    }};"
                )
                .unwrap();
            }
            let read_expr = if f.attrs.allow_cli {
                format!(
                    "__c.with_allow_cli_secret(true, |__c| <{val_ty} as ::clic::Value>::read(__entry, __c)){unwrap}"
                )
            } else {
                format!("<{val_ty} as ::clic::Value>::read(__entry, __c){unwrap}")
            };
            writeln!(
                out,
                "                    let __val = if __src_ok {{\n                        __ctx.with_source_rule({source_expr}, |__c| __c.with_secret(<{val_ty} as ::clic::Value>::IS_SECRET, |__c| {read_expr}))\n                    }} else {{\n                        ::core::option::Option::None\n                    }};"
            )
            .unwrap();
            writeln!(out, "                    match __val {{").unwrap();
            writeln!(
                out,
                "                        ::core::option::Option::Some(__v) => {{"
            )
            .unwrap();
            writeln!(
                out,
                "                            let mut __field_ok = __src_ok;"
            )
            .unwrap();
            if has_constraints {
                writeln!(
                    out,
                    "                            if !__ctx.with_secret(<{val_ty} as ::clic::Value>::IS_SECRET, |__c| ::clic::CheckConstraints::check_constraints(&__v, __entry, {constraints_expr}, __c)) {{ __field_ok = false; }}"
                )
                .unwrap();
            }
            if f.attrs.unique {
                writeln!(
                    out,
                    "                            if !__ctx.with_secret(<{val_ty} as ::clic::Value>::IS_SECRET, |__c| ::clic::CheckUnique::check_unique(&__v, __entry, __c)) {{ __field_ok = false; }}"
                )
                .unwrap();
            }
            for validate_path in &f.attrs.validate {
                out.with_span(validate_path[0].span(), |out| {
                    let vpath = out.splice(validate_path);
                    writeln!(
                        out,
                        "                            if let ::core::result::Result::Err(__msg) = ({vpath})(&__v) {{\n                                __ctx.with_secret(<{val_ty} as ::clic::Value>::IS_SECRET, |__c| __c.error(__entry, ::clic::ErrorKind::Validation, ::std::string::ToString::to_string(&__msg)));\n                                __field_ok = false;\n                            }}"
                    )
                    .unwrap();
                });
            }
            writeln!(
                out,
                "                            if __field_ok {{ ::core::option::Option::Some(__v) }} else {{ ::core::option::Option::None }}"
            )
            .unwrap();
            writeln!(out, "                        }}").unwrap();
            writeln!(
                out,
                "                        ::core::option::Option::None => ::core::option::Option::None,"
            )
            .unwrap();
            writeln!(out, "                    }}").unwrap();
            if f.attrs.opt_in_config() {
                writeln!(out, "                    }})").unwrap();
            }
            writeln!(out, "                }}").unwrap();
            writeln!(out, "                ::core::option::Option::None => {{").unwrap();
            match &f.attrs.default {
                DefaultAttr::Expr {
                    span,
                    tokens,
                    is_string_lit,
                    ..
                } => {
                    out.with_span(*span, |out| {
                        let expr_s = out.splice(tokens);
                        if *is_string_lit {
                            writeln!(
                                out,
                                "                    let __v: {ty_s} = ::core::convert::Into::into({expr_s});"
                            )
                            .unwrap();
                        } else {
                            writeln!(out, "                    let __v: {ty_s} = ({expr_s});")
                                .unwrap();
                        }
                    });
                    emit_default_validate(out, f, has_constraints, &constraints_expr);
                }
                DefaultAttr::TraitDefault(span) => {
                    out.with_span(*span, |out| {
                        writeln!(
                            out,
                            "                    let __v: {ty_s} = ::core::default::Default::default();"
                        )
                        .unwrap();
                    });
                    emit_default_validate(out, f, has_constraints, &constraints_expr);
                }
                DefaultAttr::None if f.attrs.count => {
                    writeln!(
                        out,
                        "                    let __v: {ty_s} = ::core::default::Default::default();"
                    )
                    .unwrap();
                    emit_default_validate(out, f, has_constraints, &constraints_expr);
                }
                DefaultAttr::None => {
                    writeln!(
                        out,
                        "                    match <{val_ty} as ::clic::Value>::implicit_default(){unwrap} {{"
                    )
                    .unwrap();
                    writeln!(
                        out,
                        "                        ::core::option::Option::Some(__v) => {{"
                    )
                    .unwrap();
                    emit_default_validate(out, f, has_constraints, &constraints_expr);
                    writeln!(out, "                        }}").unwrap();
                    let cli_only_pos = f.attrs.positional
                        && f.attrs.resolved_source_flags() == (true, false, false, false);
                    writeln!(
                        out,
                        "                        ::core::option::Option::None => {{"
                    )
                    .unwrap();
                    if cli_only_pos {
                        writeln!(
                            out,
                            "                            if !__ctx.is_printing_config() {{\n                                __ctx.missing(__container, {key_lit});\n                            }}"
                        )
                        .unwrap();
                    } else {
                        writeln!(
                            out,
                            "                            __ctx.missing(__container, {key_lit});"
                        )
                        .unwrap();
                    }
                    writeln!(
                        out,
                        "                            ::core::option::Option::None"
                    )
                    .unwrap();
                    writeln!(out, "                        }}").unwrap();
                    writeln!(out, "                    }}").unwrap();
                }
            }
            writeln!(out, "                }}").unwrap();
            writeln!(out, "            }};").unwrap();
            writeln!(out, "            __ctx.pop();").unwrap();
            writeln!(out, "            if {var}.is_none() {{ __ok = false; }}").unwrap();
        });
    }

    writeln!(
        out,
        "            if !__ok {{ return ::core::option::Option::None; }}"
    )
    .unwrap();
    writeln!(out, "            let __built = {ctor} {{").unwrap();
    for (i, f) in fields.iter().enumerate() {
        writeln!(out, "                {}: __f{i}?,", f.ident).unwrap();
    }
    writeln!(out, "            }};").unwrap();
    for validate_path in validators {
        emit_container_validator_check(
            out,
            validate_path,
            "&__built",
            "__container",
            "            ",
        );
    }
    writeln!(
        out,
        "            if __ok {{ ::core::option::Option::Some(__built) }} else {{ ::core::option::Option::None }}"
    )
    .unwrap();
}

fn emit_default_validate(
    out: &mut CodeBuf,
    f: &FieldDef,
    has_constraints: bool,
    constraints_expr: &str,
) {
    if !has_constraints && f.attrs.validate.is_empty() {
        writeln!(out, "                    ::core::option::Option::Some(__v)").unwrap();
        return;
    }
    writeln!(out, "                    let mut __def_ok = true;").unwrap();
    if has_constraints {
        writeln!(
            out,
            "                    if !__ctx.check_default_constraints(&__v, {constraints_expr}) {{ __def_ok = false; }}"
        )
        .unwrap();
    }
    if f.attrs.unique {
        writeln!(
            out,
            "                    if !__ctx.check_default_unique(&__v) {{ __def_ok = false; }}"
        )
        .unwrap();
    }
    for validate_path in &f.attrs.validate {
        out.with_span(validate_path[0].span(), |out| {
            let vpath = out.splice(validate_path);
            writeln!(
                out,
                "                    if let ::core::result::Result::Err(__msg) = ({vpath})(&__v) {{\n                        __ctx.push_issue(::clic::Issue::new(::clic::ErrorKind::Validation, ::std::string::ToString::to_string(&__msg)).with_path(__ctx.path().to_vec()));\n                        __def_ok = false;\n                    }}"
            )
            .unwrap();
        });
    }
    writeln!(
        out,
        "                    if __def_ok {{ ::core::option::Option::Some(__v) }} else {{ ::core::option::Option::None }}"
    )
    .unwrap();
}

fn emit_flattened_field_active(out: &mut CodeBuf, scope_tag: &str, fields: &[FieldDef]) {
    let regular: Vec<(usize, &FieldDef)> = fields
        .iter()
        .enumerate()
        .filter(|(_, f)| !f.attrs.flatten && !f.attrs.subcommand)
        .collect();
    let flattened: Vec<&FieldDef> = fields.iter().filter(|f| f.attrs.flatten).collect();

    writeln!(
        out,
        "        fn flattened_field_active(&self, __name: &str) -> ::core::option::Option<bool> {{"
    )
    .unwrap();
    if regular.is_empty() && flattened.is_empty() {
        writeln!(out, "            let _ = __name;").unwrap();
        writeln!(out, "            ::core::option::Option::None").unwrap();
        writeln!(out, "        }}").unwrap();
        return;
    }
    if !regular.is_empty() {
        writeln!(out, "            if let ::core::option::Option::Some((__head, __tail)) = __name.split_once('.') {{").unwrap();
        writeln!(out, "                match __head {{").unwrap();
        for &(_idx, f) in &regular {
            if f.attrs.leaf_parser.is_some() {
                continue;
            }
            out.with_span(f.span, |out| {
                let ty_s = out.splice(&f.ty);
                writeln!(
                    out,
                    "                    {} => return ::core::option::Option::Some(<{ty_s} as ::clic::Value>::field_active(&self.{}, __tail)),",
                    rust_str(&f.key),
                    f.ident
                )
                .unwrap();
            });
        }
        writeln!(out, "                    _ => {{}}").unwrap();
        writeln!(out, "                }}").unwrap();
        writeln!(out, "            }} else {{").unwrap();
        writeln!(out, "                match __name {{").unwrap();
        for &(idx, f) in &regular {
            out.with_span(f.span, |out| {
                let ty_s = out.splice(&f.ty);
                if f.attrs.count {
                    writeln!(
                        out,
                        "                    {} => return ::core::option::Option::Some(self.{} != ::core::default::Default::default()),",
                        rust_str(&f.key),
                        f.ident
                    )
                    .unwrap();
                } else if f.attrs.leaf_parser.is_some() {
                    let adapter = leaf_adapter_name(scope_tag, idx);
                    writeln!(
                        out,
                        "                    {} => return ::core::option::Option::Some({adapter}::__is_active(&self.{})),",
                        rust_str(&f.key),
                        f.ident
                    )
                    .unwrap();
                } else {
                    writeln!(
                        out,
                        "                    {} => return ::core::option::Option::Some(<{ty_s} as ::clic::Value>::is_active(&self.{})),",
                        rust_str(&f.key),
                        f.ident
                    )
                    .unwrap();
                }
            });
        }
        writeln!(out, "                    _ => {{}}").unwrap();
        writeln!(out, "                }}").unwrap();
        writeln!(out, "            }}").unwrap();
    }
    for f in &flattened {
        out.with_span(f.span, |out| {
            let ty_s = out.splice(&f.ty);
            writeln!(
                out,
                "            if let ::core::option::Option::Some(__active) = <{ty_s} as ::clic::Flatten>::flattened_field_active(&self.{}, __name) {{\n                return ::core::option::Option::Some(__active);\n            }}",
                f.ident
            )
            .unwrap();
        });
    }
    writeln!(out, "            ::core::option::Option::None").unwrap();
    writeln!(out, "        }}").unwrap();
}

fn emit_validate_fields_body(
    out: &mut CodeBuf,
    scope_tag: &str,
    fields_const: &str,
    fields: &[FieldDef],
    validators: &[Vec<TokenTree>],
    use_self: bool,
    indent: &str,
) {
    if fields.is_empty() && validators.is_empty() {
        writeln!(out, "{indent}let _ = __ctx;").unwrap();
        return;
    }

    let ref_expr = |i: usize, f: &FieldDef| -> String {
        if use_self {
            format!("&self.{}", f.ident)
        } else {
            format!("__f{i}")
        }
    };

    let has_relations = fields
        .iter()
        .any(|f| !f.attrs.conflicts_with.is_empty() || !f.attrs.requires.is_empty());
    if has_relations {
        let regular: Vec<(usize, &FieldDef)> = fields
            .iter()
            .enumerate()
            .filter(|(_, f)| !f.attrs.flatten && !f.attrs.subcommand)
            .collect();
        let flattened: Vec<(usize, &FieldDef)> = fields
            .iter()
            .enumerate()
            .filter(|(_, f)| f.attrs.flatten)
            .collect();

        writeln!(out, "{indent}let __is_active = |__name: &str| -> bool {{").unwrap();
        if !regular.is_empty() {
            writeln!(
                out,
                "{indent}    if let ::core::option::Option::Some((__head, __tail)) = __name.split_once('.') {{"
            )
            .unwrap();
            writeln!(out, "{indent}        match __head {{").unwrap();
            for &(i, f) in &regular {
                if f.attrs.leaf_parser.is_some() {
                    continue;
                }
                out.with_span(f.span, |out| {
                    let ty_s = out.splice(&f.ty);
                    let r = ref_expr(i, f);
                    writeln!(
                        out,
                        "{indent}            {} => return <{ty_s} as ::clic::Value>::field_active({r}, __tail),",
                        rust_str(&f.key)
                    )
                    .unwrap();
                });
            }
            writeln!(out, "{indent}            _ => {{}}").unwrap();
            writeln!(out, "{indent}        }}").unwrap();
            writeln!(out, "{indent}    }} else {{").unwrap();
            writeln!(out, "{indent}        match __name {{").unwrap();
            for &(i, f) in &regular {
                out.with_span(f.span, |out| {
                    let ty_s = out.splice(&f.ty);
                    let r = ref_expr(i, f);
                    if f.attrs.count {
                        writeln!(
                            out,
                            "{indent}            {} => return *{r} != ::core::default::Default::default(),",
                            rust_str(&f.key)
                        )
                        .unwrap();
                    } else if f.attrs.leaf_parser.is_some() {
                        let adapter = leaf_adapter_name(scope_tag, i);
                        writeln!(
                            out,
                            "{indent}            {} => return {adapter}::__is_active({r}),",
                            rust_str(&f.key)
                        )
                        .unwrap();
                    } else {
                        writeln!(
                            out,
                            "{indent}            {} => return <{ty_s} as ::clic::Value>::is_active({r}),",
                            rust_str(&f.key)
                        )
                        .unwrap();
                    }
                });
            }
            writeln!(out, "{indent}            _ => {{}}").unwrap();
            writeln!(out, "{indent}        }}").unwrap();
            writeln!(out, "{indent}    }}").unwrap();
        }
        for &(i, f) in &flattened {
            out.with_span(f.span, |out| {
                let ty_s = out.splice(&f.ty);
                let r = ref_expr(i, f);
                writeln!(
                    out,
                    "{indent}    if let ::core::option::Option::Some(__active) = <{ty_s} as ::clic::Flatten>::flattened_field_active({r}, __name) {{\n{indent}        return __active;\n{indent}    }}"
                )
                .unwrap();
            });
        }
        writeln!(out, "{indent}    false").unwrap();
        writeln!(out, "{indent}}};").unwrap();

        for f in fields {
            if !f.attrs.conflicts_with.is_empty() || !f.attrs.requires.is_empty() {
                writeln!(
                    out,
                    "{indent}__ctx.check_value_relations_in_scope({fields_const}, {}, {}, {}, __is_active);",
                    rust_str(&f.key),
                    str_slice_expr(&f.attrs.conflicts_with),
                    str_slice_expr(&f.attrs.requires),
                )
                .unwrap();
            }
        }
    }

    for (i, f) in fields.iter().enumerate() {
        let r = ref_expr(i, f);
        if f.attrs.flatten {
            out.with_span(f.span, |out| {
                let ty_s = out.splice(&f.ty);
                writeln!(
                    out,
                    "{indent}<{ty_s} as ::clic::Flatten>::validate_flattened({r}, __ctx);"
                )
                .unwrap();
            });
            continue;
        }
        if f.attrs.subcommand {
            out.with_span(f.span, |out| {
                let ty_s = out.splice(&f.ty);
                writeln!(
                    out,
                    "{indent}<{ty_s} as ::clic::SubcommandField>::validate_subcommand_field({r}, __ctx);"
                )
                .unwrap();
            });
            continue;
        }

        out.with_span(f.span, |out| {
            let val_ty = field_value_ty(out, scope_tag, i, f);
            let is_adapter = f.attrs.leaf_parser.is_some();
            let key_lit = rust_str(&f.key);
            let has_constraints = field_has_constraints(&f.attrs);
            let constraints_expr = constraints_slice_expr(f);

            writeln!(out, "{indent}__ctx.push({key_lit});").unwrap();
            writeln!(
                out,
                "{indent}__ctx.with_secret(<{val_ty} as ::clic::Value>::IS_SECRET, |__c| {{"
            )
            .unwrap();
            if has_constraints {
                writeln!(
                    out,
                    "{indent}    let _ = __c.check_value_constraints({r}, {constraints_expr});"
                )
                .unwrap();
            }
            if f.attrs.unique {
                writeln!(
                    out,
                    "{indent}    let _ = __c.check_value_unique({r});"
                )
                .unwrap();
            }
            for validate_path in &f.attrs.validate {
                out.with_span(validate_path[0].span(), |out| {
                    let vpath = out.splice(validate_path);
                    writeln!(
                        out,
                        "{indent}    if let ::core::result::Result::Err(__msg) = ({vpath})({r}) {{\n{indent}        __c.push_issue(::clic::Issue::new(::clic::ErrorKind::Validation, ::std::string::ToString::to_string(&__msg)).with_path(__c.path().to_vec()));\n{indent}    }}"
                    )
                    .unwrap();
                });
            }
            if is_adapter {
                writeln!(out, "{indent}    let _ = ({r}, __c);").unwrap();
            } else {
                writeln!(
                    out,
                    "{indent}    <{val_ty} as ::clic::Value>::validate_into({r}, __c);"
                )
                .unwrap();
            }
            writeln!(out, "{indent}}});").unwrap();
            writeln!(out, "{indent}__ctx.pop();").unwrap();
        });
    }

    for validate_path in validators {
        out.with_span(validate_path[0].span(), |out| {
            let vpath = out.splice(validate_path);
            writeln!(
                out,
                "{indent}if let ::core::result::Result::Err(__msg) = ({vpath})(self) {{\n{indent}    __ctx.push_issue(::clic::Issue::new(::clic::ErrorKind::Validation, ::std::string::ToString::to_string(&__msg)).with_path(__ctx.path().to_vec()));\n{indent}}}"
            )
            .unwrap();
        });
    }
}

fn emit_enum_validate_body(
    out: &mut CodeBuf,
    variants: &[VariantDef],
    enum_validators: &[Vec<TokenTree>],
    use_config_key: bool,
) {
    let has_variant_work = variants
        .iter()
        .any(|v| !matches!(v.kind, VariantKind::Unit) || !v.validators.is_empty());
    if !has_variant_work && enum_validators.is_empty() {
        writeln!(out, "            let _ = __ctx;").unwrap();
        return;
    }
    if has_variant_work {
        let has_skipped_unit = variants
            .iter()
            .any(|v| matches!(v.kind, VariantKind::Unit) && v.validators.is_empty());
        writeln!(out, "            match self {{").unwrap();
        for (vi, v) in variants.iter().enumerate() {
            let v_ident = &v.ident;
            let seg = rust_str(if use_config_key {
                &v.config_key
            } else {
                &v.cli_name
            });
            match &v.kind {
                VariantKind::Unit => {
                    if !v.validators.is_empty() {
                        writeln!(out, "                Self::{v_ident} => {{").unwrap();
                        if use_config_key {
                            writeln!(out, "                    __ctx.push({seg});").unwrap();
                        }
                        for validate_path in &v.validators {
                            out.with_span(validate_path[0].span(), |out| {
                                let vpath = out.splice(validate_path);
                                writeln!(
                                    out,
                                    "                    if let ::core::result::Result::Err(__msg) = ({vpath})(self) {{\n                        __ctx.push_issue(::clic::Issue::new(::clic::ErrorKind::Validation, ::std::string::ToString::to_string(&__msg)).with_path(__ctx.path().to_vec()));\n                    }}"
                                )
                                .unwrap();
                            });
                        }
                        if use_config_key {
                            writeln!(out, "                    __ctx.pop();").unwrap();
                        }
                        writeln!(out, "                }}").unwrap();
                    }
                }
                VariantKind::Newtype(ty) => {
                    out.with_span(v.span, |out| {
                        let ty_s = out.splice(ty);
                        writeln!(out, "                Self::{v_ident}(__p) => {{").unwrap();
                        writeln!(out, "                    __ctx.push({seg});").unwrap();
                        writeln!(
                            out,
                            "                    <{ty_s} as ::clic::Value>::validate_into(__p, __ctx);"
                        )
                        .unwrap();
                        for validate_path in &v.validators {
                            out.with_span(validate_path[0].span(), |out| {
                                let vpath = out.splice(validate_path);
                                writeln!(
                                    out,
                                    "                    if let ::core::result::Result::Err(__msg) = ({vpath})(self) {{\n                        __ctx.push_issue(::clic::Issue::new(::clic::ErrorKind::Validation, ::std::string::ToString::to_string(&__msg)).with_path(__ctx.path().to_vec()));\n                    }}"
                                )
                                .unwrap();
                            });
                        }
                        writeln!(out, "                    __ctx.pop();").unwrap();
                        writeln!(out, "                }}").unwrap();
                    });
                }
                VariantKind::Tuple(elems) => {
                    out.with_span(v.span, |out| {
                        let bindings: Vec<String> =
                            (0..elems.len()).map(|i| format!("__e{i}")).collect();
                        writeln!(
                            out,
                            "                Self::{v_ident}({}) => {{",
                            bindings.join(", ")
                        )
                        .unwrap();
                        writeln!(out, "                    __ctx.push({seg});").unwrap();
                        for (ei, ety) in elems.iter().enumerate() {
                            let ty_s = out.splice(ety);
                            writeln!(out, "                    __ctx.push(\"{ei}\");").unwrap();
                            writeln!(
                                out,
                                "                    <{ty_s} as ::clic::Value>::validate_into(__e{ei}, __ctx);"
                            )
                            .unwrap();
                            writeln!(out, "                    __ctx.pop();").unwrap();
                        }
                        for validate_path in &v.validators {
                            out.with_span(validate_path[0].span(), |out| {
                                let vpath = out.splice(validate_path);
                                writeln!(
                                    out,
                                    "                    if let ::core::result::Result::Err(__msg) = ({vpath})(self) {{\n                        __ctx.push_issue(::clic::Issue::new(::clic::ErrorKind::Validation, ::std::string::ToString::to_string(&__msg)).with_path(__ctx.path().to_vec()));\n                    }}"
                                )
                                .unwrap();
                            });
                        }
                        writeln!(out, "                    __ctx.pop();").unwrap();
                        writeln!(out, "                }}").unwrap();
                    });
                }
                VariantKind::Struct(fields) => {
                    if fields.is_empty() && v.validators.is_empty() {
                        writeln!(out, "                Self::{v_ident} {{}} => {{}}").unwrap();
                    } else {
                        let bindings: Vec<String> = fields
                            .iter()
                            .enumerate()
                            .map(|(i, f)| format!("{}: __f{i}", f.ident))
                            .collect();
                        writeln!(
                            out,
                            "                Self::{v_ident} {{ {} }} => {{",
                            bindings.join(", ")
                        )
                        .unwrap();
                        writeln!(out, "                    __ctx.push({seg});").unwrap();
                        emit_validate_fields_body(
                            out,
                            &format!("V{vi}"),
                            &format!("__V{vi}_FIELDS"),
                            fields,
                            &v.validators,
                            false,
                            "                    ",
                        );
                        writeln!(out, "                    __ctx.pop();").unwrap();
                        writeln!(out, "                }}").unwrap();
                    }
                }
            }
        }
        if has_skipped_unit {
            writeln!(out, "                _ => {{}}").unwrap();
        }
        writeln!(out, "            }}").unwrap();
    }
    for validate_path in enum_validators {
        out.with_span(validate_path[0].span(), |out| {
            let vpath = out.splice(validate_path);
            writeln!(
                out,
                "            if let ::core::result::Result::Err(__msg) = ({vpath})(self) {{\n                __ctx.push_issue(::clic::Issue::new(::clic::ErrorKind::Validation, ::std::string::ToString::to_string(&__msg)).with_path(__ctx.path().to_vec()));\n            }}"
            )
            .unwrap();
        });
    }
}

fn emit_meta_config_expr(meta: &MetaAttrs, root_interactive: bool) -> String {
    let prefixed = |base: &str| match &meta.prefix {
        Some(pfx) => format!("{pfx}-{base}"),
        None => base.to_owned(),
    };
    let resolve_opt = |attr: &MetaFlagAttr, default_name: String| -> String {
        match attr {
            MetaFlagAttr::Renamed(s) => format!("::core::option::Option::Some({})", rust_str(s)),
            MetaFlagAttr::Disabled => "::core::option::Option::None".to_owned(),
            MetaFlagAttr::Default => {
                format!("::core::option::Option::Some({})", rust_str(&default_name))
            }
        }
    };
    let resolve_gated = |attr: &MetaFlagAttr,
                         default_name: String,
                         gate: &str,
                         force_on: bool|
     -> String {
        match attr {
            MetaFlagAttr::Disabled => "::core::option::Option::None".to_owned(),
            MetaFlagAttr::Renamed(s) if force_on => {
                format!("::core::option::Option::Some({})", rust_str(s))
            }
            MetaFlagAttr::Renamed(s) => format!(
                "if ::clic::__private::schema::MetaConfig::DEFAULT.{gate}.is_some() {{ ::core::option::Option::Some({}) }} else {{ ::core::option::Option::None }}",
                rust_str(s)
            ),
            MetaFlagAttr::Default if force_on => {
                format!("::core::option::Option::Some({})", rust_str(&default_name))
            }
            MetaFlagAttr::Default => format!(
                "if ::clic::__private::schema::MetaConfig::DEFAULT.{gate}.is_some() {{ ::core::option::Option::Some({}) }} else {{ ::core::option::Option::None }}",
                rust_str(&default_name)
            ),
        }
    };

    let help = rust_str(meta.help.as_deref().unwrap_or("help"));
    let version = rust_str(meta.version.as_deref().unwrap_or("version"));
    let config = resolve_opt(&meta.config, "config".to_owned());
    let no_config = resolve_opt(&meta.no_config, prefixed("no-config"));
    let unset = resolve_opt(&meta.unset, prefixed("unset"));
    let interactive = resolve_gated(
        &meta.interactive,
        prefixed("interactive"),
        "interactive",
        root_interactive || matches!(meta.interactive, MetaFlagAttr::Renamed(_)),
    );
    let no_interactive = match &meta.no_interactive {
        MetaFlagAttr::Renamed(s) => format!("::core::option::Option::Some({})", rust_str(s)),
        MetaFlagAttr::Disabled => "::core::option::Option::None".to_owned(),
        MetaFlagAttr::Default => match &meta.interactive {
            MetaFlagAttr::Disabled => "::core::option::Option::None".to_owned(),
            MetaFlagAttr::Renamed(i) => format!(
                "::core::option::Option::Some({})",
                rust_str(&format!("no-{i}"))
            ),
            MetaFlagAttr::Default => resolve_gated(
                &MetaFlagAttr::Default,
                prefixed("no-interactive"),
                "no_interactive",
                root_interactive,
            ),
        },
    };
    let print_config = resolve_opt(&meta.print_config, prefixed("print-config"));
    let print_config_diff = match &meta.print_config_diff {
        MetaFlagAttr::Renamed(s) => format!("::core::option::Option::Some({})", rust_str(s)),
        MetaFlagAttr::Disabled => "::core::option::Option::None".to_owned(),
        MetaFlagAttr::Default => {
            if meta.print_config == MetaFlagAttr::Disabled {
                "::core::option::Option::None".to_owned()
            } else {
                format!(
                    "::core::option::Option::Some({})",
                    rust_str(&prefixed("print-config-diff"))
                )
            }
        }
    };
    let print_default_config = match &meta.print_default_config {
        MetaFlagAttr::Renamed(s) => format!("::core::option::Option::Some({})", rust_str(s)),
        MetaFlagAttr::Disabled => "::core::option::Option::None".to_owned(),
        MetaFlagAttr::Default => {
            if meta.print_config == MetaFlagAttr::Disabled {
                "::core::option::Option::None".to_owned()
            } else {
                format!(
                    "::core::option::Option::Some({})",
                    rust_str(&prefixed("print-default-config"))
                )
            }
        }
    };
    let print_schema = resolve_opt(&meta.print_schema, prefixed("print-schema"));
    let completions = resolve_gated(
        &meta.completions,
        prefixed("completions"),
        "completions",
        false,
    );
    let help_subcommand = resolve_opt(&meta.help_subcommand, "help".to_owned());

    format!(
        "::clic::__private::schema::MetaConfig {{\n                    help: {help},\n                    short_help: {},\n                    version: {version},\n                    short_version: {},\n                    config: {config},\n                    short_config: {},\n                    no_config: {no_config},\n                    unset: {unset},\n                    interactive: {interactive},\n                    no_interactive: {no_interactive},\n                    print_config: {print_config},\n                    print_config_diff: {print_config_diff},\n                    print_default_config: {print_default_config},\n                    print_schema: {print_schema},\n                    completions: {completions},\n                    help_subcommand: {help_subcommand},\n                }}",
        meta.short_help, meta.short_version, meta.short_config,
    )
}

fn validate_fields(
    fields: &[FieldDef],
    accepts_flags: bool,
    scope_no_cli: bool,
    scope_remaps: &[RemapAttr],
) -> Result<(), DeriveError> {
    let mut subcommand_count = 0usize;
    let mut seen_longs = BTreeSet::new();
    let mut seen_shorts = BTreeSet::new();

    for f in fields {
        if f.attrs.subcommand {
            subcommand_count += 1;
            if subcommand_count > 1 {
                return Err(DeriveError::new(
                    f.span,
                    "a struct or variant can have at most one `#[clic(subcommand)]` field",
                ));
            }
            if f.attrs.flatten
                || f.attrs.positional
                || f.attrs.trailing
                || f.attrs.trigger.is_some()
                || f.attrs.last
                || f.attrs.short.is_some()
                || !f.attrs.short_aliases.is_empty()
                || f.attrs.long.is_some()
                || !f.attrs.aliases.is_empty()
                || !f.attrs.hidden_aliases.is_empty()
                || f.attrs.negate_short.is_some()
                || f.attrs.negate_long.is_some()
                || f.attrs.local
                || f.attrs.num_args.is_some()
                || f.attrs.help_heading.is_some()
                || f.attrs.value_name.is_some()
                || f.attrs.value_hint != ValueHintAttr::None
                || !matches!(f.attrs.default, DefaultAttr::None)
                || f.attrs.has_any_source_modifier()
                || f.attrs.leaf_parser.is_some()
                || f.attrs.deprecated.is_some()
                || f.attrs.secret_file
                || f.attrs.prompt_confirm
            {
                return Err(DeriveError::new(
                    f.span,
                    "`#[clic(subcommand)]` cannot be combined with flag, positional, flatten, default, parser, deprecated, help, or source attributes (place `no_cli`/`no_config`/`no_env`/`deprecated`/`hidden` on the command or subcommand variants instead)",
                ));
            }
            continue;
        }
        if f.attrs.flatten {
            if f.attrs.positional
                || f.attrs.trailing
                || f.attrs.trigger.is_some()
                || f.attrs.last
                || f.attrs.short.is_some()
                || !f.attrs.short_aliases.is_empty()
                || f.attrs.long.is_some()
                || !f.attrs.aliases.is_empty()
                || !f.attrs.hidden_aliases.is_empty()
                || f.attrs.negate_short.is_some()
                || f.attrs.negate_long.is_some()
                || f.attrs.local
                || f.attrs.num_args.is_some()
                || f.attrs.help_heading.is_some()
                || f.attrs.value_name.is_some()
                || f.attrs.value_hint != ValueHintAttr::None
                || !matches!(f.attrs.default, DefaultAttr::None)
                || f.attrs.min.is_some()
                || f.attrs.max.is_some()
                || f.attrs.non_empty
                || !f.attrs.validate.is_empty()
                || f.attrs.leaf_parser.is_some()
                || matches!(f.attrs.env, FieldEnvAttr::Custom(_))
                || f.attrs.secret_file
                || f.attrs.prompt_confirm
            {
                return Err(DeriveError::new(
                    f.span,
                    "`#[clic(flatten)]` cannot be combined with flag, positional, default, parser, validation, help, or `env = \"...\"` attributes",
                ));
            }
            continue;
        }
        if f.attrs.count && f.attrs.leaf_parser.is_some() {
            return Err(DeriveError::new(
                f.span,
                "`#[clic(count)]` cannot be combined with `from_str`, `parse`, or `parse_args`",
            ));
        }
        if f.attrs.positional {
            if f.attrs.short.is_some()
                || !f.attrs.short_aliases.is_empty()
                || f.attrs.long.is_some()
                || !f.attrs.aliases.is_empty()
                || !f.attrs.hidden_aliases.is_empty()
                || f.attrs.negate_short.is_some()
                || f.attrs.negate_long.is_some()
                || f.attrs.local
                || f.attrs.num_args.is_some()
            {
                return Err(DeriveError::new(
                    f.span,
                    "`#[clic(positional)]` cannot be combined with flag option attributes (`short`, `long`, aliases, `negate_*`, `local`, `num_args`)",
                ));
            }
            continue;
        }
        if let Some((sp, _)) = &f.attrs.trigger {
            return Err(DeriveError::new(
                *sp,
                "`#[clic(trigger = ...)]` requires `#[clic(positional, trailing)]`",
            ));
        }
        if let Some(LeafParserAttr::ParseArgsFn(sp, _)) = &f.attrs.leaf_parser {
            return Err(DeriveError::new(
                *sp,
                "`#[clic(parse_args = ...)]` requires `#[clic(positional, trailing)]`",
            ));
        }

        let exposes_cli = f.attrs.allows_cli() && (!scope_no_cli || f.attrs.opt_in_cli());
        if !exposes_cli {
            continue;
        }

        let long = field_long(f);
        let excluded_by_remap = scope_remaps.iter().any(|r| {
            r.exclusive
                && r.from.len() == 1
                && match &r.from[0] {
                    RemapSegAttr::Literal(s) => s == &long || s.replace('-', "_") == f.key,
                    RemapSegAttr::Capture(_) => true,
                }
        });
        if excluded_by_remap {
            continue;
        }

        let long_span = f.attrs.long.as_ref().map_or(f.span, |(_, sp)| *sp);
        if !seen_longs.insert(long.clone()) {
            return Err(DeriveError::new(
                long_span,
                format!("duplicate CLI option `--{long}`"),
            ));
        }
        for (alias, sp) in f.attrs.aliases.iter().chain(f.attrs.hidden_aliases.iter()) {
            if !seen_longs.insert(alias.clone()) {
                return Err(DeriveError::new(
                    *sp,
                    format!("duplicate CLI option `--{alias}`"),
                ));
            }
        }
        if accepts_flags
            && let Some((neg, sp)) = &f.attrs.negate_long
            && !seen_longs.insert(neg.clone())
        {
            return Err(DeriveError::new(
                *sp,
                format!("duplicate CLI option `--{neg}`"),
            ));
        }
        if accepts_flags {
            if let Some((short, sp)) = f.attrs.short
                && !seen_shorts.insert(short)
            {
                return Err(DeriveError::new(
                    sp,
                    format!("duplicate short flag `-{short}`"),
                ));
            }
            for &(short, sp) in &f.attrs.short_aliases {
                if !seen_shorts.insert(short) {
                    return Err(DeriveError::new(
                        sp,
                        format!("duplicate short flag `-{short}`"),
                    ));
                }
            }
            if let Some((short, sp)) = f.attrs.negate_short
                && !seen_shorts.insert(short)
            {
                return Err(DeriveError::new(
                    sp,
                    format!("duplicate short flag `-{short}`"),
                ));
            }
        }
    }

    Ok(())
}

fn field_long(field: &FieldDef) -> String {
    if field.attrs.positional {
        String::new()
    } else if let Some((explicit, _)) = &field.attrs.long {
        explicit.clone()
    } else {
        field.key.replace('_', "-")
    }
}

fn source_rule_expr(flags: (bool, bool, bool, bool)) -> String {
    match flags {
        (true, true, true, true) => "::clic::__private::schema::SourceRule::Any".to_owned(),
        (true, false, false, false) => "::clic::__private::schema::SourceRule::CliOnly".to_owned(),
        (false, true, false, false) => {
            "::clic::__private::schema::SourceRule::ConfigOnly".to_owned()
        }
        (false, false, true, false) => "::clic::__private::schema::SourceRule::EnvOnly".to_owned(),
        (false, true, true, true) => "::clic::__private::schema::SourceRule::NoCli".to_owned(),
        (true, true, false, true) => "::clic::__private::schema::SourceRule::NoEnv".to_owned(),
        (true, false, true, true) => "::clic::__private::schema::SourceRule::NoConfig".to_owned(),
        (cli, config, env, prompt) => format!(
            "::clic::__private::schema::SourceRule::Custom {{ cli: {cli}, config: {config}, env: {env}, prompt: {prompt} }}"
        ),
    }
}

fn field_has_constraints(attrs: &FieldAttrs) -> bool {
    attrs.min.is_some()
        || attrs.max.is_some()
        || attrs.gt.is_some()
        || attrs.lt.is_some()
        || attrs.non_empty
        || attrs.min_len.is_some()
        || attrs.max_len.is_some()
        || attrs.unique
}

fn constraints_slice_expr(field: &FieldDef) -> String {
    let mut parts = Vec::new();
    if let Some(min) = &field.attrs.min {
        match min {
            BoundNum::Int(v) => parts.push(format!(
                "::clic::__private::schema::Constraint::MinI128({v}i128)"
            )),
            BoundNum::Uint(v) => parts.push(format!(
                "::clic::__private::schema::Constraint::MinU128({v}u128)"
            )),
            BoundNum::Float(v) => parts.push(format!(
                "::clic::__private::schema::Constraint::MinF64({v:?}f64)"
            )),
        }
    }
    if let Some(max) = &field.attrs.max {
        match max {
            BoundNum::Int(v) => parts.push(format!(
                "::clic::__private::schema::Constraint::MaxI128({v}i128)"
            )),
            BoundNum::Uint(v) => parts.push(format!(
                "::clic::__private::schema::Constraint::MaxU128({v}u128)"
            )),
            BoundNum::Float(v) => parts.push(format!(
                "::clic::__private::schema::Constraint::MaxF64({v:?}f64)"
            )),
        }
    }
    if let Some(gt) = &field.attrs.gt {
        match gt {
            BoundNum::Int(v) => parts.push(format!(
                "::clic::__private::schema::Constraint::GtI128({v}i128)"
            )),
            BoundNum::Uint(v) => parts.push(format!(
                "::clic::__private::schema::Constraint::GtU128({v}u128)"
            )),
            BoundNum::Float(v) => parts.push(format!(
                "::clic::__private::schema::Constraint::GtF64({v:?}f64)"
            )),
        }
    }
    if let Some(lt) = &field.attrs.lt {
        match lt {
            BoundNum::Int(v) => parts.push(format!(
                "::clic::__private::schema::Constraint::LtI128({v}i128)"
            )),
            BoundNum::Uint(v) => parts.push(format!(
                "::clic::__private::schema::Constraint::LtU128({v}u128)"
            )),
            BoundNum::Float(v) => parts.push(format!(
                "::clic::__private::schema::Constraint::LtF64({v:?}f64)"
            )),
        }
    }
    if field.attrs.non_empty {
        parts.push("::clic::__private::schema::Constraint::NonEmpty".to_owned());
    }
    if let Some(min_len) = field.attrs.min_len {
        parts.push(format!(
            "::clic::__private::schema::Constraint::MinLen({min_len}usize)"
        ));
    }
    if let Some(max_len) = field.attrs.max_len {
        parts.push(format!(
            "::clic::__private::schema::Constraint::MaxLen({max_len}usize)"
        ));
    }
    if field.attrs.unique {
        parts.push("::clic::__private::schema::Constraint::Unique".to_owned());
    }
    format!("&[{}]", parts.join(", "))
}

fn str_slice_expr(items: &[String]) -> String {
    let joined: Vec<String> = items.iter().map(|s| rust_str(s)).collect();
    format!("&[{}]", joined.join(", "))
}

fn str_slice_expr_pairs(items: &[(String, Span)]) -> String {
    let joined: Vec<String> = items.iter().map(|(s, _)| rust_str(s)).collect();
    format!("&[{}]", joined.join(", "))
}

fn char_slice_expr(items: &[(char, Span)]) -> String {
    let joined: Vec<String> = items.iter().map(|(ch, _)| format!("{ch:?}")).collect();
    format!("&[{}]", joined.join(", "))
}

fn opt_str(value: Option<&str>) -> String {
    match value {
        Some(s) => format!("::core::option::Option::Some({})", rust_str(s)),
        None => "::core::option::Option::None".to_owned(),
    }
}

fn rust_str(s: &str) -> String {
    format!("{s:?}")
}

fn leaf_adapter_name(scope_tag: &str, idx: usize) -> String {
    format!("__ClicLeaf_{scope_tag}_{idx}")
}

fn field_value_ty(out: &mut CodeBuf, scope_tag: &str, idx: usize, field: &FieldDef) -> String {
    if field.attrs.leaf_parser.is_some() {
        leaf_adapter_name(scope_tag, idx)
    } else {
        out.splice(&field.ty)
    }
}

enum LeafShape {
    Leaf(Vec<TokenTree>),
    Option(Box<LeafShape>),
    Secret(Box<LeafShape>),
    Box(Box<LeafShape>),
    Arc(Box<LeafShape>),
    Vec(Box<LeafShape>),
    BTreeSet(Box<LeafShape>),
    HashSet(Box<LeafShape>),
    Array(Box<LeafShape>),
    BTreeMap(Box<LeafShape>),
    HashMap(Box<LeafShape>),
}

impl LeafShape {
    fn has_implicit_default(&self) -> bool {
        match self {
            Self::Option(_) => true,
            Self::Box(inner) | Self::Arc(inner) => inner.has_implicit_default(),
            _ => false,
        }
    }

    fn is_secret(&self) -> bool {
        match self {
            Self::Secret(_) => true,
            Self::Option(inner) | Self::Box(inner) | Self::Arc(inner) => inner.is_secret(),
            _ => false,
        }
    }

    fn implicit_default_expr(&self) -> Option<String> {
        match self {
            Self::Option(_) => Some("::core::option::Option::None".to_owned()),
            Self::Box(inner) => inner
                .implicit_default_expr()
                .map(|e| format!("::std::boxed::Box::new({e})")),
            Self::Arc(inner) => inner
                .implicit_default_expr()
                .map(|e| format!("::std::sync::Arc::new({e})")),
            _ => None,
        }
    }

    fn type_spec_expr(&self, is_parse_args: bool) -> String {
        match self {
            Self::Leaf(_) if is_parse_args => {
                "::clic::__private::schema::TypeSpec::List(&::clic::__private::schema::TypeSpec::String)".to_owned()
            }
            Self::Leaf(tokens) => {
                let label = leaf_type_label(tokens);
                format!(
                    "::clic::__private::schema::TypeSpec::Custom({})",
                    rust_str(&label)
                )
            }
            Self::Option(inner) => format!(
                "::clic::__private::schema::TypeSpec::Optional(&{})",
                inner.type_spec_expr(is_parse_args)
            ),
            Self::Secret(inner) => format!(
                "::clic::__private::schema::TypeSpec::Secret(&{})",
                inner.type_spec_expr(is_parse_args)
            ),
            Self::Box(inner) | Self::Arc(inner) => inner.type_spec_expr(is_parse_args),
            Self::Vec(inner)
            | Self::BTreeSet(inner)
            | Self::HashSet(inner)
            | Self::Array(inner) => format!(
                "::clic::__private::schema::TypeSpec::List(&{})",
                inner.type_spec_expr(is_parse_args)
            ),
            Self::BTreeMap(inner) | Self::HashMap(inner) => format!(
                "::clic::__private::schema::TypeSpec::Map(&{})",
                inner.type_spec_expr(is_parse_args)
            ),
        }
    }

    fn read_expr(
        &self,
        out: &mut CodeBuf,
        parser: &LeafParserAttr,
        entry: &str,
        ctx: &str,
    ) -> String {
        match self {
            Self::Leaf(_) => match parser {
                LeafParserAttr::FromStr(span) => out.span_wrap(
                    *span,
                    &format!("::clic::value::read_from_str_leaf({entry}, {ctx})"),
                ),
                LeafParserAttr::ParseFn(span, path) => {
                    let path_s = out.splice(path);
                    out.span_wrap(
                        *span,
                        &format!("::clic::value::read_parsed_leaf({entry}, {ctx}, {path_s})"),
                    )
                }
                LeafParserAttr::ParseArgsFn(span, path) => {
                    let path_s = out.splice(path);
                    out.span_wrap(
                        *span,
                        &format!("::clic::value::read_parsed_args({entry}, {ctx}, {path_s})"),
                    )
                }
            },
            Self::Option(inner) => {
                let inner_e = inner.read_expr(out, parser, entry, ctx);
                format!(
                    "if ::core::matches!({entry}.node, ::clic::tree::Node::Scalar(::clic::tree::Scalar::Null)) {{ ::core::option::Option::Some(::core::option::Option::None) }} else {{ ({inner_e}).map(::core::option::Option::Some) }}"
                )
            }
            Self::Secret(inner) => {
                let inner_e = inner.read_expr(out, parser, entry, "__sc");
                format!(
                    "{ctx}.with_secret(true, |__sc| if !__sc.check_secret_entry({entry}) {{ ::core::option::Option::None }} else {{ ({inner_e}).map(::clic::Secret::new) }})"
                )
            }
            Self::Box(inner) => {
                let inner_e = inner.read_expr(out, parser, entry, ctx);
                format!("({inner_e}).map(::std::boxed::Box::new)")
            }
            Self::Arc(inner) => {
                let inner_e = inner.read_expr(out, parser, entry, ctx);
                format!("({inner_e}).map(::std::sync::Arc::new)")
            }
            Self::Vec(inner) => {
                let inner_e = inner.read_expr(out, parser, "__ie", "__ic");
                format!("::clic::value::read_list_with({entry}, {ctx}, |__ie, __ic| {inner_e})")
            }
            Self::BTreeSet(inner) | Self::HashSet(inner) => {
                let inner_e = inner.read_expr(out, parser, "__ie", "__ic");
                format!(
                    "::clic::value::read_list_with({entry}, {ctx}, |__ie, __ic| {inner_e}).map(|__items| __items.into_iter().collect())"
                )
            }
            Self::Array(inner) => {
                let inner_e = inner.read_expr(out, parser, "__ie", "__ic");
                format!("::clic::value::read_array_with({entry}, {ctx}, |__ie, __ic| {inner_e})")
            }
            Self::BTreeMap(inner) => {
                let spec_e = inner.type_spec_expr(false);
                let inner_e = inner.read_expr(out, parser, "__ie", "__ic");
                format!(
                    "::clic::value::read_btreemap_with({entry}, {ctx}, &({spec_e}), |__ie, __ic| {inner_e})"
                )
            }
            Self::HashMap(inner) => {
                let spec_e = inner.type_spec_expr(false);
                let inner_e = inner.read_expr(out, parser, "__ie", "__ic");
                format!(
                    "::clic::value::read_hashmap_with({entry}, {ctx}, &({spec_e}), |__ie, __ic| {inner_e})"
                )
            }
        }
    }

    fn is_active_expr(&self, val: &str) -> String {
        match self {
            Self::Option(inner) => {
                let sub = inner.is_active_expr("__inner");
                format!("{val}.as_ref().is_some_and(|__inner| {sub})")
            }
            Self::Secret(inner) => inner.is_active_expr(&format!("{val}.expose()")),
            Self::Box(inner) | Self::Arc(inner) => inner.is_active_expr(&format!("(&**{val})")),
            _ => "true".to_owned(),
        }
    }
}

fn leaf_type_label(tokens: &[TokenTree]) -> String {
    let mut last_ident: Option<String> = None;
    for tt in tokens {
        match tt {
            TokenTree::Ident(id) => last_ident = Some(id.to_string()),
            TokenTree::Punct(p) if p.as_char() == '<' => break,
            _ => {}
        }
    }
    match last_ident {
        Some(raw) => {
            let kebab = to_kebab_case(strip_raw_ident(&raw));
            if kebab.is_empty() || kebab == "value" {
                "custom".to_owned()
            } else {
                kebab
            }
        }
        None => "custom".to_owned(),
    }
}

fn parse_leaf_shape(tokens: &[TokenTree], unwrap_containers: bool) -> LeafShape {
    if unwrap_containers
        && let [TokenTree::Group(g)] = tokens
        && g.delimiter() == Delimiter::Bracket
    {
        let inner: Vec<TokenTree> = g.stream().into_iter().collect();
        let mut depth = 0usize;
        let mut semi_pos = None;
        for (idx, tt) in inner.iter().enumerate() {
            if let TokenTree::Punct(p) = tt {
                match p.as_char() {
                    '<' => depth += 1,
                    '>' => depth = depth.saturating_sub(1),
                    ';' if depth == 0 => {
                        semi_pos = Some(idx);
                        break;
                    }
                    _ => {}
                }
            }
        }
        if let Some(pos) = semi_pos
            && pos > 0
            && pos + 1 < inner.len()
        {
            return LeafShape::Array(Box::new(parse_leaf_shape(&inner[..pos], true)));
        }
    }

    let mut pos = 0usize;
    let mut last_ident: Option<String> = None;
    while pos < tokens.len() {
        match &tokens[pos] {
            TokenTree::Punct(p) if p.as_char() == ':' => pos += 1,
            TokenTree::Ident(id) => {
                last_ident = Some(id.to_string());
                pos += 1;
            }
            _ => break,
        }
    }
    if let Some(name) = last_ident
        && pos < tokens.len()
        && matches!(&tokens[pos], TokenTree::Punct(p) if p.as_char() == '<')
        && matches!(tokens.last(), Some(TokenTree::Punct(p)) if p.as_char() == '>')
    {
        let mut depth = 0usize;
        let mut closes_at_end = true;
        let mut args: Vec<Vec<TokenTree>> = vec![Vec::new()];
        for (i, tt) in tokens[pos + 1..tokens.len() - 1].iter().enumerate() {
            if let TokenTree::Punct(p) = tt {
                match p.as_char() {
                    '<' => {
                        depth += 1;
                        args.last_mut().unwrap().push(tt.clone());
                    }
                    '>' => {
                        if depth == 0 {
                            closes_at_end = false;
                            break;
                        }
                        depth -= 1;
                        args.last_mut().unwrap().push(tt.clone());
                    }
                    ',' if depth == 0 => {
                        args.push(Vec::new());
                    }
                    _ => args.last_mut().unwrap().push(tt.clone()),
                }
            } else {
                let _ = i;
                args.last_mut().unwrap().push(tt.clone());
            }
        }
        if closes_at_end && depth == 0 {
            if args.last().is_some_and(Vec::is_empty) {
                args.pop();
            }
            match (name.as_str(), args.len()) {
                ("Option", 1) => {
                    return LeafShape::Option(Box::new(parse_leaf_shape(
                        &args[0],
                        unwrap_containers,
                    )));
                }
                ("Secret", 1) => {
                    return LeafShape::Secret(Box::new(parse_leaf_shape(
                        &args[0],
                        unwrap_containers,
                    )));
                }
                ("Box", 1) => {
                    return LeafShape::Box(Box::new(parse_leaf_shape(&args[0], unwrap_containers)));
                }
                ("Arc", 1) => {
                    return LeafShape::Arc(Box::new(parse_leaf_shape(&args[0], unwrap_containers)));
                }
                ("Vec", 1) if unwrap_containers => {
                    return LeafShape::Vec(Box::new(parse_leaf_shape(&args[0], true)));
                }
                ("BTreeSet", 1) if unwrap_containers => {
                    return LeafShape::BTreeSet(Box::new(parse_leaf_shape(&args[0], true)));
                }
                ("HashSet", 1 | 2) if unwrap_containers => {
                    return LeafShape::HashSet(Box::new(parse_leaf_shape(&args[0], true)));
                }
                ("BTreeMap", 2) if unwrap_containers => {
                    return LeafShape::BTreeMap(Box::new(parse_leaf_shape(&args[1], true)));
                }
                ("HashMap", 2 | 3) if unwrap_containers => {
                    return LeafShape::HashMap(Box::new(parse_leaf_shape(&args[1], true)));
                }
                _ => {}
            }
        }
    }

    LeafShape::Leaf(tokens.to_vec())
}

fn emit_leaf_adapters(out: &mut CodeBuf, scope_tag: &str, fields: &[FieldDef]) {
    for (idx, field) in fields.iter().enumerate() {
        let Some(parser) = &field.attrs.leaf_parser else {
            continue;
        };
        let is_parse_args = matches!(parser, LeafParserAttr::ParseArgsFn(..));
        let adapter = leaf_adapter_name(scope_tag, idx);
        let shape = parse_leaf_shape(&field.ty, !is_parse_args);
        let ty_s = out.splice(&field.ty);
        let spec_expr = shape.type_spec_expr(is_parse_args);
        let has_imp = shape.has_implicit_default();
        let is_sec = shape.is_secret();
        let imp_body = match shape.implicit_default_expr() {
            Some(e) => format!("::core::option::Option::Some(Self({e}))"),
            None => "::core::option::Option::None".to_owned(),
        };
        let read_body = shape.read_expr(out, parser, "__entry", "__ctx");
        let active_body = shape.is_active_expr("__v");

        out.with_span(field.span, |out| {
            writeln!(out, "    #[allow(non_camel_case_types)]").unwrap();
            writeln!(out, "    struct {adapter}({ty_s});").unwrap();
            writeln!(out, "    impl {adapter} {{").unwrap();
            writeln!(out, "        #[allow(dead_code)]").unwrap();
            writeln!(out, "        fn __is_active(__v: &{ty_s}) -> bool {{").unwrap();
            writeln!(out, "            let _ = __v;").unwrap();
            writeln!(out, "            {active_body}").unwrap();
            writeln!(out, "        }}").unwrap();
            writeln!(out, "    }}").unwrap();
            writeln!(out, "    impl ::clic::Value for {adapter} {{").unwrap();
            writeln!(
                out,
                "        const TYPE_SPEC: ::clic::__private::schema::TypeSpec = {spec_expr};"
            )
            .unwrap();
            writeln!(out, "        const HAS_IMPLICIT_DEFAULT: bool = {has_imp};").unwrap();
            writeln!(out, "        const IS_SECRET: bool = {is_sec};").unwrap();
            writeln!(
                out,
                "        fn implicit_default() -> ::core::option::Option<Self> {{\n            {imp_body}\n        }}"
            )
            .unwrap();
            writeln!(
                out,
                "        fn read(__entry: &::clic::tree::Entry, __ctx: &mut ::clic::value::ReadCtx) -> ::core::option::Option<Self> {{\n            ({read_body}).map(Self)\n        }}"
            )
            .unwrap();
            writeln!(out, "        fn is_active(&self) -> bool {{").unwrap();
            writeln!(out, "            Self::__is_active(&self.0)").unwrap();
            writeln!(out, "        }}").unwrap();
            writeln!(out, "    }}").unwrap();
        });
    }
}
