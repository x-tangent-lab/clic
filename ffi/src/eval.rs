//! Schema-driven tree materialization and direct value validation for
//! `clic-ffi`, reusing `clic`'s own typed readers, constraint checks, option
//! packs, and multi-error `ReadCtx`.

use std::path::PathBuf;

use clic::error::{ErrorKind, Issue};
use clic::packs::{Color, Format, Verbosity};
use clic::schema::{Constraint, SourceRule};
use clic::tree::{Entry, Node, Origin, Scalar, SourceKind, Table};
use clic::value::{
    CheckConstraints, Flatten, Path, ReadCtx, Value, Written, check_unit_variant_payload,
    check_unknown_keys, expect_table, extract_enum_variant,
};

use crate::json_out::JsonVal;
use crate::schema::{FloatKind, IntKind, PackKind, ScopeItem, ScopePlan, TypePlan, node_to_json};

/// Materializes `table` + `active_subcommands` against `scope` into a
/// resolved [`JsonVal::Object`], recording all diagnostics into `ctx`.
pub fn materialize_scope(
    scope: &ScopePlan,
    table: &Table,
    active_subcommands: &[String],
    container: Option<&Entry>,
    ctx: &mut ReadCtx,
) -> Option<JsonVal> {
    check_unknown_keys(table, scope.fields_spec, scope.subcommands_spec, ctx);

    let mut ok = true;
    for item in &scope.items {
        if let ScopeItem::Field(f) = item
            && (!f.conflicts_with.is_empty() || !f.requires.is_empty())
            && !ctx.check_relations(table, f.name, f.conflicts_with, f.requires)
        {
            ok = false;
        }
    }

    let mut out = Vec::with_capacity(scope.items.len() + 1);

    for item in &scope.items {
        match item {
            ScopeItem::Pack { field_name, kind } => {
                let val = match kind {
                    PackKind::Verbosity => Verbosity::read_flattened(table, ctx)
                        .map(|v| JsonVal::String(v.level.as_str().to_owned())),
                    PackKind::Color => Color::read_flattened(table, container, ctx)
                        .map(|c| JsonVal::String(c.as_str().to_owned())),
                    PackKind::Format => Format::read_flattened(table, container, ctx)
                        .map(|f| JsonVal::String(f.as_str().to_owned())),
                };
                match val {
                    Some(v) => out.push((field_name.clone(), v)),
                    None => ok = false,
                }
            }
            ScopeItem::Field(f) => {
                ctx.push(f.name);
                let val = match table.get(f.name) {
                    Some(entry) => {
                        let src_ok = ctx.check_source(entry, f.source);
                        let parsed = if src_ok {
                            ctx.with_source_rule(f.source, |c| {
                                c.with_secret(f.secret, |c| {
                                    if f.allow_cli {
                                        c.with_allow_cli_secret(true, |c| {
                                            read_type(&f.ty, entry, c)
                                        })
                                    } else {
                                        read_type(&f.ty, entry, c)
                                    }
                                })
                            })
                        } else {
                            None
                        };
                        match parsed {
                            Some(v) => {
                                let mut field_ok = src_ok;
                                if !f.constraints.is_empty()
                                    && !ctx.with_secret(f.secret, |c| {
                                        check_json_constraints(&v, &f.ty, entry, f.constraints, c)
                                    })
                                {
                                    field_ok = false;
                                }
                                field_ok.then_some(v)
                            }
                            None => None,
                        }
                    }
                    None => {
                        let fallback = if f.has_default {
                            f.default_value.clone().or(Some(JsonVal::Null))
                        } else if f.countable {
                            Some(JsonVal::Uint(0))
                        } else {
                            implicit_default(&f.ty)
                        };
                        match fallback {
                            Some(v) => {
                                if !f.constraints.is_empty() {
                                    let def_entry = Entry::new(
                                        Node::Scalar(Scalar::Null),
                                        Origin::file("default", PathBuf::new(), String::new()),
                                        None,
                                    );
                                    if !ctx.with_secret(f.secret, |c| {
                                        check_json_constraints(
                                            &v,
                                            &f.ty,
                                            &def_entry,
                                            f.constraints,
                                            c,
                                        )
                                    }) {
                                        ctx.pop();
                                        ok = false;
                                        continue;
                                    }
                                }
                                Some(v)
                            }
                            None => {
                                ctx.missing(container, f.name);
                                None
                            }
                        }
                    }
                };
                ctx.pop();
                match val {
                    Some(v) => out.push((f.name.to_owned(), v)),
                    None => ok = false,
                }
            }
        }
    }

    if !scope.subcommands.is_empty() {
        if let Some((head, tail)) = active_subcommands.split_first() {
            if let Some(sub) = scope.subcommands.iter().find(|s| s.config_key == head) {
                let sub_entry = table.get(head);
                ctx.push(head.clone());
                let empty = Table::new();
                let sub_table = match sub_entry {
                    Some(e) => match expect_table(e, ctx) {
                        Some(t) => Some(t),
                        None => {
                            ok = false;
                            None
                        }
                    },
                    None => Some(&empty),
                };
                if let Some(t) = sub_table {
                    match materialize_scope(&sub.scope, t, tail, sub_entry, ctx) {
                        Some(v) => out.push((sub.config_key.to_owned(), v)),
                        None => ok = false,
                    }
                }
                ctx.pop();
            } else {
                ctx.push(head.clone());
                ctx.push_issue(
                    Issue::new(ErrorKind::Usage, format!("unknown subcommand `{head}`"))
                        .with_path(ctx.path().to_vec()),
                );
                ctx.pop();
                ok = false;
            }
        } else if scope.subcommand_required {
            let names: Vec<&str> = scope.subcommands.iter().map(|s| s.name).collect();
            let message = if names.is_empty() {
                "missing required subcommand".to_owned()
            } else {
                format!(
                    "missing required subcommand (expected one of: {})",
                    names.join(", ")
                )
            };
            match container {
                Some(entry) => ctx.error(entry, ErrorKind::Usage, message),
                None => ctx.push_issue(
                    Issue::new(ErrorKind::Usage, message).with_path(ctx.path().to_vec()),
                ),
            }
            ok = false;
        }
    }

    ok.then_some(JsonVal::Object(out))
}

fn read_type(ty: &TypePlan, entry: &Entry, ctx: &mut ReadCtx) -> Option<JsonVal> {
    match ty {
        TypePlan::Bool => bool::read(entry, ctx).map(JsonVal::Bool),
        TypePlan::Int(kind) => read_int(*kind, entry, ctx),
        TypePlan::Float(FloatKind::F32) => f32::read(entry, ctx).map(|v| JsonVal::Float(v.into())),
        TypePlan::Float(FloatKind::F64) => f64::read(entry, ctx).map(JsonVal::Float),
        TypePlan::Char => char::read(entry, ctx).map(|c| JsonVal::String(c.to_string())),
        TypePlan::String => String::read(entry, ctx).map(JsonVal::String),
        TypePlan::Path => Path::read(entry, ctx)
            .map(|p| JsonVal::String(p.into_inner().to_string_lossy().into_owned())),
        TypePlan::Written => Written::read(entry, ctx).map(|w| {
            JsonVal::Object(vec![
                ("text".to_owned(), JsonVal::String(w.text)),
                (
                    "folder".to_owned(),
                    match w.folder {
                        Some(f) => JsonVal::String(f.to_string_lossy().into_owned()),
                        None => JsonVal::Null,
                    },
                ),
            ])
        }),
        TypePlan::Verbosity => {
            Verbosity::read(entry, ctx).map(|v| JsonVal::String(v.level.as_str().to_owned()))
        }
        TypePlan::Color => Color::read(entry, ctx).map(|c| JsonVal::String(c.as_str().to_owned())),
        TypePlan::Format => {
            Format::read(entry, ctx).map(|f| JsonVal::String(f.as_str().to_owned()))
        }
        TypePlan::Optional(inner) => {
            if matches!(entry.node, Node::Scalar(Scalar::Null)) {
                Some(JsonVal::Null)
            } else {
                read_type(inner, entry, ctx)
            }
        }
        TypePlan::Secret(inner) => ctx.with_secret(true, |c| {
            if entry.from.kind == SourceKind::Cli && !c.allow_cli_secret() {
                c.error(
                    entry,
                    ErrorKind::Operation,
                    "secret value cannot be passed via CLI argument; set it via environment \
                     variable, config file, or interactive prompt",
                );
                return None;
            }
            read_type(inner, entry, c)
        }),
        TypePlan::List(inner) => match &entry.node {
            Node::List(items) => {
                let mut out = Vec::with_capacity(items.len());
                let mut ok = true;
                for item in items {
                    if !ctx.check_source(item, SourceRule::Any) {
                        ok = false;
                        continue;
                    }
                    match read_type(inner, item, ctx) {
                        Some(v) => out.push(v),
                        None => ok = false,
                    }
                }
                ok.then_some(JsonVal::Array(out))
            }
            Node::Typed {
                value,
                parse_error: Some(err),
            } if value.starts_with('[') => {
                ctx.error(entry, ErrorKind::Syntax, err.clone());
                None
            }
            other => {
                ctx.error(
                    entry,
                    ErrorKind::Deserialize,
                    format!("invalid type: {}, expected list", other.type_name()),
                );
                None
            }
        },
        TypePlan::Map(inner) => match &entry.node {
            Node::Table(table) => {
                let mut out = Vec::with_capacity(table.len());
                let mut ok = true;
                for (key, item) in table {
                    ctx.push(key.clone());
                    if !ctx.check_source(item, SourceRule::Any) {
                        ok = false;
                        ctx.pop();
                        continue;
                    }
                    match read_type(inner, item, ctx) {
                        Some(v) => out.push((key.clone(), v)),
                        None => ok = false,
                    }
                    ctx.pop();
                }
                ok.then_some(JsonVal::Object(out))
            }
            Node::Typed {
                value,
                parse_error: Some(err),
            } if value.starts_with('{') => {
                ctx.error(entry, ErrorKind::Syntax, err.clone());
                None
            }
            other => {
                ctx.error(
                    entry,
                    ErrorKind::Deserialize,
                    format!("invalid type: {}, expected table", other.type_name()),
                );
                None
            }
        },
        TypePlan::Tuple(elems) => match &entry.node {
            Node::List(items) if items.len() == elems.len() => {
                let mut out = Vec::with_capacity(elems.len());
                let mut ok = true;
                for (elem_ty, item) in elems.iter().zip(items.iter()) {
                    if !ctx.check_source(item, SourceRule::Any) {
                        ok = false;
                        continue;
                    }
                    match read_type(elem_ty, item, ctx) {
                        Some(v) => out.push(v),
                        None => ok = false,
                    }
                }
                ok.then_some(JsonVal::Array(out))
            }
            Node::List(items) => {
                ctx.error(
                    entry,
                    ErrorKind::Deserialize,
                    format!(
                        "expected tuple of length {}, found {}",
                        elems.len(),
                        items.len()
                    ),
                );
                None
            }
            Node::Typed {
                value,
                parse_error: Some(err),
            } if value.starts_with('[') => {
                ctx.error(entry, ErrorKind::Syntax, err.clone());
                None
            }
            other => {
                ctx.error(
                    entry,
                    ErrorKind::Deserialize,
                    format!(
                        "invalid type: {}, expected tuple of length {}",
                        other.type_name(),
                        elems.len()
                    ),
                );
                None
            }
        },
        TypePlan::Enum { variants, spec } => {
            let (variant_name, payload_entry) = extract_enum_variant(entry, "enum", spec, ctx)?;
            let plan = variants.iter().find(|v| v.name == variant_name)?;
            match &plan.payload {
                None => check_unit_variant_payload(entry, payload_entry, variant_name, ctx)
                    .then(|| JsonVal::String(variant_name.to_owned())),
                Some(payload_ty) => {
                    let Some(p) = payload_entry else {
                        ctx.error(
                            entry,
                            ErrorKind::Deserialize,
                            format!("variant `{variant_name}` requires a value"),
                        );
                        return None;
                    };
                    ctx.push(variant_name);
                    let val = read_type(payload_ty, p, ctx);
                    ctx.pop();
                    val.map(|v| {
                        JsonVal::Object(vec![
                            (
                                "variant".to_owned(),
                                JsonVal::String(variant_name.to_owned()),
                            ),
                            ("value".to_owned(), v),
                        ])
                    })
                }
            }
        }
        TypePlan::Struct(scope) => {
            let table = expect_table(entry, ctx)?;
            materialize_scope(scope, table, &[], Some(entry), ctx)
        }
    }
}

fn read_int(kind: IntKind, entry: &Entry, ctx: &mut ReadCtx) -> Option<JsonVal> {
    match kind {
        IntKind::I8 => i8::read(entry, ctx).map(|v| JsonVal::Int(i128::from(v))),
        IntKind::I16 => i16::read(entry, ctx).map(|v| JsonVal::Int(i128::from(v))),
        IntKind::I32 => i32::read(entry, ctx).map(|v| JsonVal::Int(i128::from(v))),
        IntKind::I64 => i64::read(entry, ctx).map(|v| JsonVal::Int(i128::from(v))),
        IntKind::I128 => i128::read(entry, ctx).map(JsonVal::Int),
        IntKind::Isize => isize::read(entry, ctx).map(|v| JsonVal::Int(v as i128)),
        IntKind::U8 => u8::read(entry, ctx).map(|v| JsonVal::Uint(u128::from(v))),
        IntKind::U16 => u16::read(entry, ctx).map(|v| JsonVal::Uint(u128::from(v))),
        IntKind::U32 => u32::read(entry, ctx).map(|v| JsonVal::Uint(u128::from(v))),
        IntKind::U64 => u64::read(entry, ctx).map(|v| JsonVal::Uint(u128::from(v))),
        IntKind::U128 => u128::read(entry, ctx).map(JsonVal::Uint),
        IntKind::Usize => usize::read(entry, ctx).map(|v| JsonVal::Uint(v as u128)),
    }
}

fn implicit_default(ty: &TypePlan) -> Option<JsonVal> {
    match ty {
        TypePlan::Bool => Some(JsonVal::Bool(false)),
        TypePlan::Optional(_) => Some(JsonVal::Null),
        TypePlan::Verbosity => Some(JsonVal::String("warn".to_owned())),
        TypePlan::Color => Some(JsonVal::String("auto".to_owned())),
        TypePlan::Format => Some(JsonVal::String("text".to_owned())),
        TypePlan::Struct(scope) if scope.all_defaulted() => {
            let empty = Table::new();
            let mut ctx = ReadCtx::new();
            let out = materialize_scope(scope, &empty, &[], None, &mut ctx);
            if ctx.finish().is_ok() { out } else { None }
        }
        _ => None,
    }
}

fn check_json_constraints(
    val: &JsonVal,
    ty: &TypePlan,
    entry: &Entry,
    constraints: &[Constraint],
    ctx: &mut ReadCtx,
) -> bool {
    if constraints.is_empty() {
        return true;
    }
    match val {
        JsonVal::Null => true,
        JsonVal::Int(v) => ctx.check_int_constraints(entry, *v, constraints),
        JsonVal::Uint(v) => v.check_constraints(entry, constraints, ctx),
        JsonVal::Float(v) => ctx.check_float_constraints(entry, *v, constraints),
        JsonVal::String(s) => ctx.check_non_empty(entry, s.is_empty(), constraints),
        JsonVal::Array(items) => ctx.check_non_empty(entry, items.is_empty(), constraints),
        JsonVal::Object(entries) => {
            if matches!(unwrap_type(ty), TypePlan::Written) {
                let empty = entries
                    .iter()
                    .find(|(k, _)| k == "text")
                    .is_none_or(|(_, v)| matches!(v, JsonVal::String(s) if s.is_empty()));
                ctx.check_non_empty(entry, empty, constraints)
            } else {
                ctx.check_non_empty(entry, entries.is_empty(), constraints)
            }
        }
        JsonVal::Bool(_) => true,
    }
}

fn unwrap_type(mut ty: &TypePlan) -> &TypePlan {
    loop {
        match ty {
            TypePlan::Optional(inner) | TypePlan::Secret(inner) => ty = inner,
            _ => return ty,
        }
    }
}

/// Validates a directly instantiated value table (from Python/Mojo
/// `cli.validate()`) against `scope`, collecting all `ErrorKind::Validation`
/// issues without attributing them to an external source.
pub fn validate_scope(
    scope: &ScopePlan,
    values: &Table,
    active_subcommands: &[String],
    ctx: &mut ReadCtx,
) {
    let untracked = Entry::new(
        Node::Scalar(Scalar::Null),
        Origin::file("", PathBuf::new(), String::new()),
        None,
    );

    let is_active = |name: &str| -> bool {
        if let Some(entry) = values.get(name) {
            return value_entry_is_active(entry);
        }
        for item in &scope.items {
            if let ScopeItem::Pack { field_name, kind } = item {
                match (kind, name) {
                    (PackKind::Verbosity, "quiet") => {
                        return matches!(
                            values.get(field_name).map(|e| &e.node),
                            Some(Node::Scalar(Scalar::String(s))) if s.eq_ignore_ascii_case("quiet")
                        );
                    }
                    (PackKind::Verbosity, "verbose") => {
                        return matches!(
                            values.get(field_name).map(|e| &e.node),
                            Some(Node::Scalar(Scalar::String(s)))
                                if matches!(
                                    s.to_ascii_lowercase().as_str(),
                                    "info" | "debug" | "trace"
                                )
                        );
                    }
                    (PackKind::Verbosity, "verbosity")
                    | (PackKind::Color, "color")
                    | (PackKind::Format, "format") => {
                        return values.contains_key(field_name);
                    }
                    _ => {}
                }
            }
        }
        false
    };

    for item in &scope.items {
        if let ScopeItem::Field(f) = item
            && (!f.conflicts_with.is_empty() || !f.requires.is_empty())
        {
            ctx.check_value_relations(f.name, f.conflicts_with, f.requires, is_active);
        }
    }

    for item in &scope.items {
        let ScopeItem::Field(f) = item else {
            continue;
        };
        let Some(entry) = values.get(f.name) else {
            continue;
        };
        ctx.push(f.name);
        ctx.with_secret(f.secret, |c| {
            let jv = node_to_json(&entry.node);
            let _ = check_json_constraints(&jv, &f.ty, &untracked, f.constraints, c);
            validate_type(&f.ty, entry, c);
        });
        ctx.pop();
    }

    if let Some((head, tail)) = active_subcommands.split_first()
        && let Some(sub) = scope.subcommands.iter().find(|s| s.config_key == head)
        && let Some(sub_entry) = values.get(sub.config_key)
        && let Node::Table(sub_table) = &sub_entry.node
    {
        ctx.push(sub.config_key);
        validate_scope(&sub.scope, sub_table, tail, ctx);
        ctx.pop();
    }
}

fn validate_type(ty: &TypePlan, entry: &Entry, ctx: &mut ReadCtx) {
    match ty {
        TypePlan::Optional(inner) => {
            if !matches!(entry.node, Node::Scalar(Scalar::Null)) {
                validate_type(inner, entry, ctx);
            }
        }
        TypePlan::Secret(inner) => {
            ctx.with_secret(true, |c| validate_type(inner, entry, c));
        }
        TypePlan::List(inner) => {
            if let Node::List(items) = &entry.node {
                for (i, item) in items.iter().enumerate() {
                    ctx.push(i.to_string());
                    validate_type(inner, item, ctx);
                    ctx.pop();
                }
            }
        }
        TypePlan::Map(inner) => {
            if let Node::Table(map) = &entry.node {
                for (k, v) in map {
                    ctx.push(k.clone());
                    validate_type(inner, v, ctx);
                    ctx.pop();
                }
            }
        }
        TypePlan::Tuple(elems) => {
            if let Node::List(items) = &entry.node {
                for (i, (elem_ty, item)) in elems.iter().zip(items.iter()).enumerate() {
                    ctx.push(i.to_string());
                    validate_type(elem_ty, item, ctx);
                    ctx.pop();
                }
            }
        }
        TypePlan::Struct(scope) => {
            if let Node::Table(table) = &entry.node {
                validate_scope(scope, table, &[], ctx);
            }
        }
        TypePlan::Enum { variants, .. } => {
            if let Node::Table(table) = &entry.node
                && let Some(Entry {
                    node: Node::Scalar(Scalar::String(vname)),
                    ..
                }) = table.get("variant")
                && let Some(val_entry) = table.get("value")
                && let Some(plan) = variants.iter().find(|v| v.name == vname)
                && let Some(payload_ty) = &plan.payload
            {
                ctx.push(vname.clone());
                validate_type(payload_ty, val_entry, ctx);
                ctx.pop();
            }
        }
        _ => {}
    }
}

fn value_entry_is_active(entry: &Entry) -> bool {
    !matches!(
        entry.node,
        Node::Scalar(Scalar::Null) | Node::Scalar(Scalar::Bool(false))
    )
}
