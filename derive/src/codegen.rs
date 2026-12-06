//! Compile-time checks and Rust code generation for `#[derive(Clic)]` structs
//! and enums.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use crate::parse::{
    BoundNum, ContainerAttrs, DefaultAttr, DeriveError, EnumItem, EnvPrefixAttr, FieldDef,
    FieldEnvAttr, FieldPromptAttr, FieldSourceAttr, StructItem, VariantDef, VariantKind,
    strip_raw_ident, to_kebab_case, tokens_to_string,
};

pub fn expand_struct(item: &StructItem) -> Result<String, DeriveError> {
    validate_fields(
        &item.fields,
        item.attrs.has_root_attr.then_some(&item.attrs),
    )?;

    let regular: Vec<&FieldDef> = item
        .fields
        .iter()
        .filter(|f| !f.attrs.flatten && !f.attrs.subcommand)
        .collect();
    let flattened: Vec<&FieldDef> = item.fields.iter().filter(|f| f.attrs.flatten).collect();
    let subcommand = item.fields.iter().find(|f| f.attrs.subcommand);

    let ident = &item.ident;
    let mut out = String::new();
    writeln!(out, "const _: () = {{").unwrap();

    emit_fields_const(&mut out, "__FIELDS", &regular, &flattened);

    // Subcommand metadata constants.
    if let Some(sub) = subcommand {
        let sub_ty = tokens_to_string(&sub.ty);
        writeln!(
            out,
            "    const __SUBS: &'static [::clic::schema::SubcommandSpec] = <{sub_ty} as ::clic::SubcommandField>::SUBCOMMANDS;"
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
    } else {
        writeln!(
            out,
            "    const __SUBS: &'static [::clic::schema::SubcommandSpec] = &[];"
        )
        .unwrap();
        writeln!(out, "    const __SUB_REQ: bool = false;").unwrap();
        writeln!(out, "    const __SUB_VALID: bool = true;").unwrap();
    }

    // `impl Flatten` for structs without a subcommand field.
    if subcommand.is_none() {
        writeln!(out, "    impl ::clic::Flatten for {ident} {{").unwrap();
        writeln!(
            out,
            "        const FIELDS: &'static [::clic::schema::FieldSpec] = __FIELDS;"
        )
        .unwrap();
        writeln!(
            out,
            "        fn read_flattened(\n            __table: &::clic::tree::Table,\n            __container: ::core::option::Option<&::clic::tree::Entry>,\n            __ctx: &mut ::clic::value::ReadCtx,\n        ) -> ::core::option::Option<Self> {{"
        )
        .unwrap();
        emit_read_fields_body(&mut out, "Self", &item.fields, false);
        writeln!(out, "        }}").unwrap();
        writeln!(out, "    }}").unwrap();
    }

    // `impl Value` for every struct (both nested tables and subcommand scopes).
    writeln!(out, "    impl ::clic::Value for {ident} {{").unwrap();
    writeln!(
        out,
        "        const TYPE_SPEC: ::clic::schema::TypeSpec = ::clic::schema::TypeSpec::Struct(__FIELDS);"
    )
    .unwrap();
    writeln!(out, "        const IS_SCOPE: bool = true;").unwrap();
    writeln!(
        out,
        "        const SCOPE_FIELDS: &'static [::clic::schema::FieldSpec] = __FIELDS;"
    )
    .unwrap();
    writeln!(
        out,
        "        const SCOPE_SUBCOMMANDS: &'static [::clic::schema::SubcommandSpec] = __SUBS;"
    )
    .unwrap();
    writeln!(
        out,
        "        const SCOPE_SUBCOMMAND_REQUIRED: bool = __SUB_REQ;"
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
    emit_read_fields_body(&mut out, "Self", &item.fields, subcommand.is_some());
    writeln!(out, "        }}").unwrap();
    writeln!(out, "    }}").unwrap();

    // `impl Clic` for every struct (compile-time `assert_valid_spec` fires when
    // `<Self as Clic>::SPEC` is referenced by `parse`, `parse_from`, etc.).
    let fallback_name = to_kebab_case(strip_raw_ident(ident));
    let name_expr = match &item.attrs.name {
        Some(explicit) => rust_str(explicit),
        None => format!(
            "match ::core::option_env!(\"CARGO_PKG_NAME\") {{ ::core::option::Option::Some(n) if !n.is_empty() => n, _ => {} }}",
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
        EnvPrefixAttr::Auto => "::clic::schema::EnvPrefix::Auto".to_owned(),
        EnvPrefixAttr::Custom(p) => {
            format!("::clic::schema::EnvPrefix::Custom({})", rust_str(p))
        }
        EnvPrefixAttr::Disabled => "::clic::schema::EnvPrefix::Disabled".to_owned(),
    };
    let config_name_expr = opt_str(item.attrs.config_name.as_deref());
    let meta_prefix_expr = opt_str(item.attrs.meta_prefix.as_deref());
    let config_flag_expr = if item.attrs.no_config_flag {
        "::core::option::Option::None".to_owned()
    } else {
        opt_str(item.attrs.config_flag.as_deref())
    };

    writeln!(out, "    impl ::clic::Clic for {ident} {{").unwrap();
    writeln!(out, "        const SPEC: ::clic::schema::CommandSpec = {{").unwrap();
    writeln!(
        out,
        "            const __RAW: ::clic::schema::CommandSpec = ::clic::schema::CommandSpec {{"
    )
    .unwrap();
    writeln!(out, "                name: {name_expr},").unwrap();
    writeln!(out, "                version: {version_expr},").unwrap();
    writeln!(out, "                about: {},", rust_str(about_str)).unwrap();
    writeln!(out, "                env_prefix: {env_prefix_expr},").unwrap();
    writeln!(
        out,
        "                strict_env: {},",
        item.attrs.strict_env
    )
    .unwrap();
    writeln!(
        out,
        "                discover: ::clic::schema::Discover {{ system: {}, user: {}, walk_up: {}, local: {} }},",
        item.attrs.discover.system,
        item.attrs.discover.user,
        item.attrs.discover.walk_up,
        item.attrs.discover.local
    )
    .unwrap();
    writeln!(out, "                config_name: {config_name_expr},").unwrap();
    writeln!(
        out,
        "                interactive: {},",
        item.attrs.interactive
    )
    .unwrap();
    writeln!(
        out,
        "                meta: ::clic::schema::MetaConfig {{\n                    prefix: {meta_prefix_expr},\n                    config_flag: {config_flag_expr},\n                    short_config: {},\n                    short_version: {},\n                    print_config: {},\n                    completions: {},\n                    interactive: {},\n                }},",
        item.attrs.short_config,
        item.attrs.short_version,
        item.attrs.print_config,
        item.attrs.completions,
        item.attrs.meta_interactive
    )
    .unwrap();
    writeln!(out, "                fields: __FIELDS,").unwrap();
    writeln!(out, "                subcommands: __SUBS,").unwrap();
    writeln!(out, "                subcommand_required: __SUB_REQ,").unwrap();
    writeln!(out, "            }};").unwrap();
    writeln!(
        out,
        "            if !__SUB_VALID {{\n                ::core::panic!(\"clic: subcommand newtype variant must wrap a #[derive(Clic)] struct\");\n            }}"
    )
    .unwrap();
    writeln!(
        out,
        "            ::clic::schema::assert_valid_spec(&__RAW);"
    )
    .unwrap();
    writeln!(out, "            __RAW").unwrap();
    writeln!(out, "        }};").unwrap();
    writeln!(
        out,
        "        fn from_merged(\n            __table: &::clic::tree::Table,\n            __active_subcommands: &[::std::string::String],\n            __ctx: &mut ::clic::value::ReadCtx,\n        ) -> ::core::option::Option<Self> {{\n            <Self as ::clic::Value>::read_scope(__table, __active_subcommands, ::core::option::Option::None, __ctx)\n        }}"
    )
    .unwrap();
    writeln!(out, "    }}").unwrap();
    writeln!(out, "}};").unwrap();

    Ok(out)
}

pub fn expand_enum(item: &EnumItem) -> Result<String, DeriveError> {
    // Check duplicate CLI / config variant names and validate struct-variant fields.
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
            validate_fields(fields, None)?;
        }
    }

    let ident = &item.ident;
    let enum_label = to_kebab_case(strip_raw_ident(ident));
    let mut out = String::new();
    writeln!(out, "const _: () = {{").unwrap();

    // Per-variant field / subcommand metadata constants for struct variants.
    for (i, v) in item.variants.iter().enumerate() {
        if let VariantKind::Struct(fields) = &v.kind {
            let regular: Vec<&FieldDef> = fields
                .iter()
                .filter(|f| !f.attrs.flatten && !f.attrs.subcommand)
                .collect();
            let flattened: Vec<&FieldDef> = fields.iter().filter(|f| f.attrs.flatten).collect();
            emit_fields_const(&mut out, &format!("__V{i}_FIELDS"), &regular, &flattened);
            writeln!(
                out,
                "    const __V{i}_STRUCT_SPEC: ::clic::schema::TypeSpec = ::clic::schema::TypeSpec::Struct(__V{i}_FIELDS);"
            )
            .unwrap();
            if let Some(sub) = fields.iter().find(|f| f.attrs.subcommand) {
                let sub_ty = tokens_to_string(&sub.ty);
                writeln!(
                    out,
                    "    const __V{i}_SUBS: &'static [::clic::schema::SubcommandSpec] = <{sub_ty} as ::clic::SubcommandField>::SUBCOMMANDS;"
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
            } else {
                writeln!(
                    out,
                    "    const __V{i}_SUBS: &'static [::clic::schema::SubcommandSpec] = &[];"
                )
                .unwrap();
                writeln!(out, "    const __V{i}_SUB_REQ: bool = false;").unwrap();
                writeln!(out, "    const __V{i}_SUB_VALID: bool = true;").unwrap();
            }
        }
    }

    // `VariantSpec` slice for value-enum usage.
    writeln!(
        out,
        "    const __VARIANTS: &'static [::clic::schema::VariantSpec] = &["
    )
    .unwrap();
    for (i, v) in item.variants.iter().enumerate() {
        let payload_expr = match &v.kind {
            VariantKind::Unit => "::core::option::Option::None".to_owned(),
            VariantKind::Newtype(ty) => {
                let ty_s = tokens_to_string(ty);
                format!("::core::option::Option::Some(&<{ty_s} as ::clic::Value>::TYPE_SPEC)")
            }
            VariantKind::Struct(_) => format!("::core::option::Option::Some(&__V{i}_STRUCT_SPEC)"),
        };
        writeln!(
            out,
            "        ::clic::schema::VariantSpec {{ name: {}, doc: {}, payload: {payload_expr} }},",
            rust_str(&v.cli_name),
            rust_str(&v.doc)
        )
        .unwrap();
    }
    writeln!(out, "    ];").unwrap();

    // `SubcommandSpec` slice for subcommand usage.
    writeln!(
        out,
        "    const __SUBCOMMANDS: &'static [::clic::schema::SubcommandSpec] = &["
    )
    .unwrap();
    for (i, v) in item.variants.iter().enumerate() {
        let (fields_expr, subs_expr, req_expr) = match &v.kind {
            VariantKind::Unit => ("&[]".to_owned(), "&[]".to_owned(), "false".to_owned()),
            VariantKind::Newtype(ty) => {
                let ty_s = tokens_to_string(ty);
                (
                    format!("<{ty_s} as ::clic::Value>::SCOPE_FIELDS"),
                    format!("<{ty_s} as ::clic::Value>::SCOPE_SUBCOMMANDS"),
                    format!("<{ty_s} as ::clic::Value>::SCOPE_SUBCOMMAND_REQUIRED"),
                )
            }
            VariantKind::Struct(_) => (
                format!("__V{i}_FIELDS"),
                format!("__V{i}_SUBS"),
                format!("__V{i}_SUB_REQ"),
            ),
        };
        writeln!(
            out,
            "        ::clic::schema::SubcommandSpec {{\n            name: {},\n            config_key: {},\n            about: {},\n            fields: {fields_expr},\n            subcommands: {subs_expr},\n            subcommand_required: {req_expr},\n        }},",
            rust_str(&v.cli_name),
            rust_str(&v.config_key),
            rust_str(&v.doc)
        )
        .unwrap();
    }
    writeln!(out, "    ];").unwrap();

    // Compile-time check that every newtype variant wraps a `#[derive(Clic)]` struct
    // when this enum is used as a `Subcommand`.
    let mut scope_checks = vec!["true".to_owned()];
    for (i, v) in item.variants.iter().enumerate() {
        match &v.kind {
            VariantKind::Unit => {}
            VariantKind::Newtype(ty) => {
                let ty_s = tokens_to_string(ty);
                scope_checks.push(format!("<{ty_s} as ::clic::Value>::IS_SCOPE"));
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

    // `impl Value` for the enum.
    writeln!(out, "    impl ::clic::Value for {ident} {{").unwrap();
    writeln!(
        out,
        "        const TYPE_SPEC: ::clic::schema::TypeSpec = ::clic::schema::TypeSpec::Enum(__VARIANTS);"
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
    writeln!(out, "            match __variant {{").unwrap();
    for (i, v) in item.variants.iter().enumerate() {
        emit_value_variant_arm(&mut out, i, v);
    }
    writeln!(out, "                _ => ::core::option::Option::None,").unwrap();
    writeln!(out, "            }}").unwrap();
    writeln!(out, "        }}").unwrap();
    writeln!(out, "    }}").unwrap();

    // `impl Subcommand` for the enum.
    writeln!(out, "    impl ::clic::Subcommand for {ident} {{").unwrap();
    writeln!(
        out,
        "        const SUBCOMMANDS: &'static [::clic::schema::SubcommandSpec] = __SUBCOMMANDS;"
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
    writeln!(out, "                _ => ::core::option::Option::None,").unwrap();
    writeln!(out, "            }};").unwrap();
    writeln!(out, "            __ctx.pop();").unwrap();
    writeln!(out, "            __res").unwrap();
    writeln!(out, "        }}").unwrap();
    writeln!(out, "    }}").unwrap();

    writeln!(out, "}};").unwrap();
    Ok(out)
}

fn emit_value_variant_arm(out: &mut String, idx: usize, v: &VariantDef) {
    let v_ident = &v.ident;
    let name_lit = rust_str(&v.cli_name);
    match &v.kind {
        VariantKind::Unit => {
            writeln!(
                out,
                "                {name_lit} => {{\n                    if ::clic::value::check_unit_variant_payload(__entry, __payload, {name_lit}, __ctx) {{\n                        ::core::option::Option::Some(Self::{v_ident})\n                    }} else {{\n                        ::core::option::Option::None\n                    }}\n                }}"
            )
            .unwrap();
        }
        VariantKind::Newtype(ty) => {
            let ty_s = tokens_to_string(ty);
            writeln!(
                out,
                "                {name_lit} => {{\n                    let ::core::option::Option::Some(__p) = __payload else {{\n                        __ctx.error(__entry, ::clic::ErrorKind::Deserialize, ::std::format!(\"variant `{{}}` requires a value\", {name_lit}));\n                        return ::core::option::Option::None;\n                    }};\n                    __ctx.push({name_lit});\n                    let __val = <{ty_s} as ::clic::Value>::read(__p, __ctx);\n                    __ctx.pop();\n                    __val.map(Self::{v_ident})\n                }}"
            )
            .unwrap();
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
                "                    let __out = match ::clic::value::expect_table(__p, __ctx) {{"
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
            emit_read_fields_body(out, &format!("Self::{v_ident}"), fields, has_sub);
            writeln!(out, "                        }}").unwrap();
            writeln!(
                out,
                "                        ::core::option::Option::None => ::core::option::Option::None,"
            )
            .unwrap();
            writeln!(out, "                    }};").unwrap();
            writeln!(out, "                    __ctx.pop();").unwrap();
            writeln!(out, "                    __out").unwrap();
            writeln!(out, "                }}").unwrap();
        }
    }
}

fn emit_subcommand_variant_arm(out: &mut String, idx: usize, v: &VariantDef) {
    let v_ident = &v.ident;
    let key_lit = rust_str(&v.config_key);
    match &v.kind {
        VariantKind::Unit => {
            writeln!(
                out,
                "                {key_lit} => {{\n                    ::clic::value::check_unknown_keys(__table, &[], &[], __ctx);\n                    ::core::option::Option::Some(Self::{v_ident})\n                }}"
            )
            .unwrap();
        }
        VariantKind::Newtype(ty) => {
            let ty_s = tokens_to_string(ty);
            writeln!(
                out,
                "                {key_lit} => <{ty_s} as ::clic::Value>::read_scope(__table, __tail, __sub_entry, __ctx).map(Self::{v_ident}),"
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
            emit_read_fields_body(out, &format!("Self::{v_ident}"), fields, has_sub);
            writeln!(out, "                }}").unwrap();
        }
    }
}

fn emit_fields_const(
    out: &mut String,
    const_name: &str,
    regular: &[&FieldDef],
    flattened: &[&FieldDef],
) {
    writeln!(
        out,
        "    const {const_name}_OWN: &'static [::clic::schema::FieldSpec] = &["
    )
    .unwrap();
    for field in regular {
        emit_field_spec(out, field);
    }
    writeln!(out, "    ];").unwrap();

    if flattened.is_empty() {
        writeln!(
            out,
            "    const {const_name}: &'static [::clic::schema::FieldSpec] = {const_name}_OWN;"
        )
        .unwrap();
        return;
    }

    let mut len_parts = vec![format!("{const_name}_OWN.len()")];
    for f in flattened {
        let ty_s = tokens_to_string(&f.ty);
        len_parts.push(format!("<{ty_s} as ::clic::Flatten>::FIELDS.len()"));
    }
    let total_expr = len_parts.join(" + ");
    writeln!(
        out,
        "    const {const_name}_ARR: [::clic::schema::FieldSpec; {total_expr}] = {{"
    )
    .unwrap();
    writeln!(
        out,
        "        let mut __arr = [::clic::schema::FieldSpec::PLACEHOLDER; {total_expr}];"
    )
    .unwrap();
    writeln!(out, "        let mut __idx = 0usize;").unwrap();
    writeln!(out, "        let mut __i = 0usize;").unwrap();
    writeln!(out, "        while __i < {const_name}_OWN.len() {{").unwrap();
    writeln!(out, "            __arr[__idx] = {const_name}_OWN[__i];").unwrap();
    writeln!(out, "            __idx += 1;").unwrap();
    writeln!(out, "            __i += 1;").unwrap();
    writeln!(out, "        }}").unwrap();
    for f in flattened {
        let ty_s = tokens_to_string(&f.ty);
        writeln!(
            out,
            "        let __flat = <{ty_s} as ::clic::Flatten>::FIELDS;"
        )
        .unwrap();
        writeln!(out, "        let mut __j = 0usize;").unwrap();
        writeln!(out, "        while __j < __flat.len() {{").unwrap();
        writeln!(out, "            __arr[__idx] = __flat[__j];").unwrap();
        writeln!(out, "            __idx += 1;").unwrap();
        writeln!(out, "            __j += 1;").unwrap();
        writeln!(out, "        }}").unwrap();
    }
    writeln!(out, "        __arr").unwrap();
    writeln!(out, "    }};").unwrap();
    writeln!(
        out,
        "    const {const_name}: &'static [::clic::schema::FieldSpec] = &{const_name}_ARR;"
    )
    .unwrap();
}

fn emit_field_spec(out: &mut String, field: &FieldDef) {
    let ty_s = tokens_to_string(&field.ty);
    let long = field_long(field);
    let short_expr = match field.attrs.short {
        Some((ch, _)) => format!("::core::option::Option::Some({ch:?})"),
        None => "::core::option::Option::None".to_owned(),
    };
    let required_expr = match field.attrs.default {
        DefaultAttr::None => format!("!<{ty_s} as ::clic::Value>::HAS_IMPLICIT_DEFAULT"),
        DefaultAttr::TraitDefault | DefaultAttr::Expr { .. } => "false".to_owned(),
    };
    let default_display_expr = match &field.attrs.default {
        DefaultAttr::None => format!("<{ty_s} as ::clic::Value>::IMPLICIT_DEFAULT_DISPLAY"),
        DefaultAttr::TraitDefault => format!(
            "match <{ty_s} as ::clic::Value>::IMPLICIT_DEFAULT_DISPLAY {{ ::core::option::Option::Some(d) => ::core::option::Option::Some(d), ::core::option::Option::None => ::core::option::Option::Some(\"default\") }}"
        ),
        DefaultAttr::Expr { display, .. } => {
            format!("::core::option::Option::Some({})", rust_str(display))
        }
    };
    let variadic = field.attrs.positional && field.is_vec;
    let env_expr = match &field.attrs.env {
        FieldEnvAttr::Default => "::clic::schema::EnvBinding::Default".to_owned(),
        FieldEnvAttr::Custom(name) => {
            format!("::clic::schema::EnvBinding::Custom({})", rust_str(name))
        }
        FieldEnvAttr::Disabled => "::clic::schema::EnvBinding::Disabled".to_owned(),
    };
    let source_expr = source_rule_expr(field.attrs.source);
    let prompt_expr = match &field.attrs.prompt {
        FieldPromptAttr::Inherit => "::clic::schema::PromptMode::Inherit".to_owned(),
        FieldPromptAttr::Always(None) => {
            "::clic::schema::PromptMode::Always(::core::option::Option::None)".to_owned()
        }
        FieldPromptAttr::Always(Some(label)) => format!(
            "::clic::schema::PromptMode::Always(::core::option::Option::Some({}))",
            rust_str(label)
        ),
        FieldPromptAttr::Never => "::clic::schema::PromptMode::Never".to_owned(),
    };
    let constraints_expr = constraints_slice_expr(field);
    let conflicts_expr = str_slice_expr(&field.attrs.conflicts_with);
    let requires_expr = str_slice_expr(&field.attrs.requires);

    writeln!(out, "        ::clic::schema::FieldSpec {{").unwrap();
    writeln!(out, "            name: {},", rust_str(&field.key)).unwrap();
    writeln!(out, "            long: {},", rust_str(&long)).unwrap();
    writeln!(out, "            short: {short_expr},").unwrap();
    writeln!(out, "            doc: {},", rust_str(&field.doc)).unwrap();
    writeln!(
        out,
        "            type_spec: <{ty_s} as ::clic::Value>::TYPE_SPEC,"
    )
    .unwrap();
    writeln!(out, "            required: {required_expr},").unwrap();
    writeln!(out, "            default_display: {default_display_expr},").unwrap();
    writeln!(out, "            positional: {},", field.attrs.positional).unwrap();
    writeln!(out, "            variadic: {variadic},").unwrap();
    writeln!(out, "            countable: {},", field.attrs.count).unwrap();
    writeln!(out, "            env: {env_expr},").unwrap();
    writeln!(out, "            source: {source_expr},").unwrap();
    writeln!(out, "            prompt: {prompt_expr},").unwrap();
    writeln!(
        out,
        "            secret: <{ty_s} as ::clic::Value>::IS_SECRET,"
    )
    .unwrap();
    writeln!(out, "            allow_cli: {},", field.attrs.allow_cli).unwrap();
    writeln!(out, "            hidden: {},", field.attrs.hidden).unwrap();
    writeln!(out, "            constraints: {constraints_expr},").unwrap();
    writeln!(out, "            conflicts_with: {conflicts_expr},").unwrap();
    writeln!(out, "            requires: {requires_expr},").unwrap();
    writeln!(out, "        }},").unwrap();
}

fn emit_read_fields_body(
    out: &mut String,
    ctor: &str,
    fields: &[FieldDef],
    include_subcommand: bool,
) {
    if fields.is_empty() {
        writeln!(out, "            let _ = (__table, __container, __ctx);").unwrap();
        writeln!(out, "            ::core::option::Option::Some({ctor} {{}})").unwrap();
        return;
    }

    writeln!(out, "            let mut __ok = true;").unwrap();

    // Cross-field relations (`conflicts_with`, `requires`).
    for f in fields {
        if !f.attrs.conflicts_with.is_empty() || !f.attrs.requires.is_empty() {
            writeln!(
                out,
                "            __ctx.check_relations(__table, {}, {}, {});",
                rust_str(&f.key),
                str_slice_expr(&f.attrs.conflicts_with),
                str_slice_expr(&f.attrs.requires)
            )
            .unwrap();
        }
    }

    for (i, f) in fields.iter().enumerate() {
        let var = format!("__f{i}");
        let ty_s = tokens_to_string(&f.ty);
        if f.attrs.flatten {
            writeln!(
                out,
                "            let {var} = <{ty_s} as ::clic::Flatten>::read_flattened(__table, __container, __ctx);"
            )
            .unwrap();
            writeln!(out, "            if {var}.is_none() {{ __ok = false; }}").unwrap();
            continue;
        }
        if f.attrs.subcommand {
            if include_subcommand {
                writeln!(
                    out,
                    "            let {var} = <{ty_s} as ::clic::SubcommandField>::read_subcommand_field(__active_subcommands, __table, __container, __ctx);"
                )
                .unwrap();
                writeln!(out, "            if {var}.is_none() {{ __ok = false; }}").unwrap();
            }
            continue;
        }

        let key_lit = rust_str(&f.key);
        let source_expr = source_rule_expr(f.attrs.source);
        let has_constraints = f.attrs.min.is_some() || f.attrs.max.is_some() || f.attrs.non_empty;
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
        writeln!(
            out,
            "                    let __src_ok = __ctx.check_source(__entry, {source_expr});"
        )
        .unwrap();
        if f.attrs.allow_cli {
            writeln!(
                out,
                "                    let __val = __ctx.with_allow_cli_secret(true, |__c| <{ty_s} as ::clic::Value>::read(__entry, __c));"
            )
            .unwrap();
        } else {
            writeln!(
                out,
                "                    let __val = <{ty_s} as ::clic::Value>::read(__entry, __ctx);"
            )
            .unwrap();
        }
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
                "                            if !::clic::CheckConstraints::check_constraints(&__v, __entry, {constraints_expr}, __ctx) {{ __field_ok = false; }}"
            )
            .unwrap();
        }
        if let Some(validate_path) = &f.attrs.validate {
            let vpath = tokens_to_string(validate_path);
            writeln!(
                out,
                "                            if let ::core::result::Result::Err(__msg) = ({vpath})(&__v) {{\n                                __ctx.error(__entry, ::clic::ErrorKind::Validation, ::std::string::ToString::to_string(&__msg));\n                                __field_ok = false;\n                            }}"
            )
            .unwrap();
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
        writeln!(out, "                }}").unwrap();
        writeln!(out, "                ::core::option::Option::None => {{").unwrap();
        match &f.attrs.default {
            DefaultAttr::Expr {
                tokens,
                is_string_lit,
                ..
            } => {
                let expr_s = tokens_to_string(tokens);
                if *is_string_lit {
                    writeln!(
                        out,
                        "                    let __v: {ty_s} = ::core::convert::Into::into({expr_s});"
                    )
                    .unwrap();
                } else {
                    writeln!(out, "                    let __v: {ty_s} = ({expr_s});").unwrap();
                }
                emit_default_validate(out, f);
            }
            DefaultAttr::TraitDefault => {
                writeln!(
                    out,
                    "                    let __v: {ty_s} = ::core::default::Default::default();"
                )
                .unwrap();
                emit_default_validate(out, f);
            }
            DefaultAttr::None => {
                writeln!(
                    out,
                    "                    match <{ty_s} as ::clic::Value>::implicit_default() {{"
                )
                .unwrap();
                writeln!(
                    out,
                    "                        ::core::option::Option::Some(__v) => {{"
                )
                .unwrap();
                emit_default_validate(out, f);
                writeln!(out, "                        }}").unwrap();
                writeln!(
                    out,
                    "                        ::core::option::Option::None => {{"
                )
                .unwrap();
                writeln!(
                    out,
                    "                            __ctx.missing(__container, {key_lit});"
                )
                .unwrap();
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
    }

    writeln!(
        out,
        "            if !__ok {{ return ::core::option::Option::None; }}"
    )
    .unwrap();
    writeln!(out, "            ::core::option::Option::Some({ctor} {{").unwrap();
    for (i, f) in fields.iter().enumerate() {
        writeln!(out, "                {}: __f{i}?,", f.ident).unwrap();
    }
    writeln!(out, "            }})").unwrap();
}

fn emit_default_validate(out: &mut String, f: &FieldDef) {
    if let Some(validate_path) = &f.attrs.validate {
        let vpath = tokens_to_string(validate_path);
        writeln!(
            out,
            "                    if let ::core::result::Result::Err(__msg) = ({vpath})(&__v) {{\n                        __ctx.push_issue(::clic::Issue::new(::clic::ErrorKind::Validation, ::std::string::ToString::to_string(&__msg)).with_path(__ctx.path().to_vec()));\n                        ::core::option::Option::None\n                    }} else {{\n                        ::core::option::Option::Some(__v)\n                    }}"
        )
        .unwrap();
    } else {
        writeln!(out, "                    ::core::option::Option::Some(__v)").unwrap();
    }
}

fn validate_fields(
    fields: &[FieldDef],
    root_attrs: Option<&ContainerAttrs>,
) -> Result<(), DeriveError> {
    let mut subcommand_count = 0usize;
    let mut variadic_seen = false;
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
                || f.attrs.short.is_some()
                || f.attrs.long.is_some()
                || !matches!(f.attrs.default, DefaultAttr::None)
            {
                return Err(DeriveError::new(
                    f.span,
                    "`#[clic(subcommand)]` cannot be combined with flag, positional, flatten, or default attributes",
                ));
            }
            continue;
        }
        if f.attrs.flatten {
            if f.attrs.positional
                || f.attrs.short.is_some()
                || f.attrs.long.is_some()
                || !matches!(f.attrs.default, DefaultAttr::None)
                || f.attrs.min.is_some()
                || f.attrs.max.is_some()
                || f.attrs.non_empty
                || f.attrs.validate.is_some()
            {
                return Err(DeriveError::new(
                    f.span,
                    "`#[clic(flatten)]` cannot be combined with flag, positional, default, or validation attributes",
                ));
            }
            continue;
        }
        if f.attrs.positional {
            if f.attrs.short.is_some() || f.attrs.long.is_some() {
                return Err(DeriveError::new(
                    f.span,
                    "`#[clic(positional)]` cannot be combined with `short` or `long`",
                ));
            }
            if variadic_seen {
                return Err(DeriveError::new(
                    f.span,
                    "positional argument cannot follow a variadic `Vec<T>` positional",
                ));
            }
            if f.is_vec {
                variadic_seen = true;
            }
            continue;
        }

        let exposes_cli = !matches!(
            f.attrs.source,
            FieldSourceAttr::ConfigOnly | FieldSourceAttr::EnvOnly | FieldSourceAttr::NoCli
        );
        if !exposes_cli {
            continue;
        }

        let long = field_long(f);
        let long_span = f.attrs.long.as_ref().map_or(f.span, |(_, sp)| *sp);
        if !seen_longs.insert(long.clone()) {
            return Err(DeriveError::new(
                long_span,
                format!("duplicate CLI option `--{long}`"),
            ));
        }
        if let Some((short, sp)) = f.attrs.short
            && !seen_shorts.insert(short)
        {
            return Err(DeriveError::new(
                sp,
                format!("duplicate short flag `-{short}`"),
            ));
        }

        // Immediate span-accurate built-in collision diagnostics when root
        // command attributes are declared on this struct.
        if let Some(root) = root_attrs {
            check_root_builtin_collision(f, &long, long_span, root)?;
        }
    }

    Ok(())
}

fn check_root_builtin_collision(
    field: &FieldDef,
    long: &str,
    long_span: proc_macro::Span,
    root: &ContainerAttrs,
) -> Result<(), DeriveError> {
    let has_version = !matches!(root.version, crate::parse::VersionAttr::None);
    let prefix = root.meta_prefix.as_deref();
    let meta_flag = |base: &str| match prefix {
        Some(p) => format!("{p}-{base}"),
        None => base.to_owned(),
    };

    let mut builtins = vec![
        "help".to_owned(),
        meta_flag("no-config"),
        meta_flag("unset"),
    ];
    if has_version {
        builtins.push("version".to_owned());
    }
    if !root.no_config_flag
        && let Some(cfg) = &root.config_flag
    {
        builtins.push(cfg.clone());
    }
    if root.meta_interactive {
        builtins.push(meta_flag("interactive"));
        builtins.push(meta_flag("no-interactive"));
    }
    if root.print_config {
        builtins.push(meta_flag("print-config"));
        builtins.push(meta_flag("print-default-config"));
    }
    if root.completions {
        builtins.push(meta_flag("completions"));
    }

    if builtins.iter().any(|b| b == long) {
        return Err(DeriveError::new(
            long_span,
            format!(
                "field `{}` (`--{long}`) collides with built-in `--{long}`; resolve by enabling \
                 `#[clic(meta_prefix)]`, renaming with `#[clic(long = \"...\")]`, marking \
                 `#[clic(config_only)]`, or disabling that built-in",
                field.key
            ),
        ));
    }

    if let Some((short, sp)) = field.attrs.short {
        let collides = short == 'h'
            || (short == 'V' && has_version && root.short_version)
            || (short == 'c'
                && !root.no_config_flag
                && root.config_flag.is_some()
                && root.short_config);
        if collides {
            return Err(DeriveError::new(
                sp,
                format!(
                    "short flag `-{short}` on `{}` collides with built-in `-{short}`",
                    field.key
                ),
            ));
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

fn source_rule_expr(rule: FieldSourceAttr) -> &'static str {
    match rule {
        FieldSourceAttr::Any => "::clic::schema::SourceRule::Any",
        FieldSourceAttr::CliOnly => "::clic::schema::SourceRule::CliOnly",
        FieldSourceAttr::ConfigOnly => "::clic::schema::SourceRule::ConfigOnly",
        FieldSourceAttr::EnvOnly => "::clic::schema::SourceRule::EnvOnly",
        FieldSourceAttr::NoCli => "::clic::schema::SourceRule::NoCli",
        FieldSourceAttr::NoEnv => "::clic::schema::SourceRule::NoEnv",
        FieldSourceAttr::NoConfig => "::clic::schema::SourceRule::NoConfig",
    }
}

fn constraints_slice_expr(field: &FieldDef) -> String {
    let mut parts = Vec::new();
    if let Some(min) = &field.attrs.min {
        match min {
            BoundNum::Int(v) => parts.push(format!("::clic::schema::Constraint::MinI128({v}i128)")),
            BoundNum::Float(v) => {
                parts.push(format!("::clic::schema::Constraint::MinF64({v:?}f64)"))
            }
        }
    }
    if let Some(max) = &field.attrs.max {
        match max {
            BoundNum::Int(v) => parts.push(format!("::clic::schema::Constraint::MaxI128({v}i128)")),
            BoundNum::Float(v) => {
                parts.push(format!("::clic::schema::Constraint::MaxF64({v:?}f64)"))
            }
        }
    }
    if field.attrs.non_empty {
        parts.push("::clic::schema::Constraint::NonEmpty".to_owned());
    }
    format!("&[{}]", parts.join(", "))
}

fn str_slice_expr(items: &[String]) -> String {
    let joined: Vec<String> = items.iter().map(|s| rust_str(s)).collect();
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
