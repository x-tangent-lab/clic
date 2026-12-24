//! Schema-driven tree materialization and direct value validation for
//! `clic-ffi`, reusing `clic`'s own typed readers, constraint checks, option
//! packs, and multi-error `ReadCtx`.

use std::path::PathBuf;

use clic::__private::schema::{Constraint, SourceRule};
use clic::error::{ErrorKind, Issue};
use clic::packs::{Color, Format, Verbosity};
use clic::tree::{Entry, Node, Origin, Scalar, Table};
use clic::value::{
    CheckConstraints, Flatten, Path, ReadCtx, Value, Written, check_slice_unique,
    check_unit_variant_payload, check_unknown_keys, expect_table, extract_enum_variant,
};

use crate::json_out::JsonVal;
use crate::schema::{
    FloatKind, IntKind, PackKind, ScopeItem, ScopePlan, TypePlan, int_fits_kind, node_to_json,
};

/// Callback invoked for custom host-language field validators (`"validator": "<id>"`).
pub type ValidatorFn<'a> = dyn FnMut(&str, &JsonVal) -> Result<(), String> + 'a;

/// Error returned by a custom host-language leaf parser callback.
pub enum ParseHookError {
    /// Host hook or callback was missing or returned malformed JSON (not user input).
    HookUnavailable(String),
    /// Host parser rejected the raw user string (redacted when inside a secret).
    InvalidValue(String),
}

/// Callback invoked for custom host-language leaf parsers (`"kind": "custom"`).
pub type ParserFn<'a> = dyn FnMut(&str, &str) -> Result<JsonVal, ParseHookError> + 'a;

/// Validates an interactively prompted entry against its [`FieldPlan`] (type,
/// declarative constraints, and custom host validator) so invalid answers
/// trigger immediate re-prompting.
pub fn validate_prompted_field(
    root: &ScopePlan,
    redacted: &'static str,
    path: &[String],
    entry: &Entry,
    validator: &mut ValidatorFn<'_>,
    parser: &mut ParserFn<'_>,
) -> Result<(), String> {
    let Some(field) = root.find_field(path) else {
        return Ok(());
    };
    let mut ctx = ReadCtx::new().with_redacted_marker(redacted);
    let parsed = ctx.with_secret(field.secret, |c| {
        read_type(&field.ty, entry, c, validator, parser)
    });
    if let Some(val) = parsed {
        let _ = ctx.with_secret(field.secret, |c| {
            check_json_constraints(&val, &field.ty, entry, field.constraints, c)
        });
        if let Err(err) = ctx.finish() {
            return Err(err.to_string());
        }
        for &vid in &field.validator_ids {
            validator(vid, &val)?;
        }
        return Ok(());
    }
    match ctx.finish() {
        Ok(()) => Ok(()),
        Err(err) => Err(err.to_string()),
    }
}

/// Materializes `table` + `active_subcommands` against `scope` into a
/// resolved [`JsonVal::Object`], recording all diagnostics into `ctx`.
pub fn materialize_scope(
    scope: &ScopePlan,
    table: &Table,
    active_subcommands: &[String],
    container: Option<&Entry>,
    ctx: &mut ReadCtx,
    validator: &mut ValidatorFn<'_>,
    parser: &mut ParserFn<'_>,
) -> Option<JsonVal> {
    check_unknown_keys(table, scope.fields_spec, scope.subcommands_spec, ctx);
    let next_no_config = ctx.scope_no_config() || scope.no_config;
    ctx.with_scope_no_config(next_no_config, |ctx| {
        materialize_scope_inner(
            scope,
            table,
            active_subcommands,
            container,
            ctx,
            validator,
            parser,
        )
    })
}

fn materialize_scope_inner(
    scope: &ScopePlan,
    table: &Table,
    active_subcommands: &[String],
    container: Option<&Entry>,
    ctx: &mut ReadCtx,
    validator: &mut ValidatorFn<'_>,
    parser: &mut ParserFn<'_>,
) -> Option<JsonVal> {
    let mut ok = true;
    for item in &scope.items {
        if let ScopeItem::Field(f) = item
            && (!f.conflicts_with.is_empty() || !f.requires.is_empty())
            && !ctx.check_relations_in_scope(
                table,
                scope.fields_spec,
                f.name,
                f.conflicts_with,
                f.requires,
            )
        {
            ok = false;
        }
    }

    let mut out = Vec::with_capacity(scope.items.len() + 1);

    for item in &scope.items {
        match item {
            ScopeItem::Pack {
                field_name,
                kind,
                source,
                opt_in_config,
                default_no_config,
                default_value,
            } => {
                let pack_absent = match kind {
                    PackKind::Verbosity => {
                        !table.contains_key("verbose")
                            && !table.contains_key("quiet")
                            && !table.contains_key("verbosity")
                    }
                    PackKind::Color => !table.contains_key("color"),
                    PackKind::Format => !table.contains_key("format"),
                };
                if pack_absent && let Some(custom_def) = default_value {
                    out.push((field_name.clone(), JsonVal::String(custom_def.clone())));
                    continue;
                }
                let read_pack = |ctx: &mut ReadCtx| match kind {
                    PackKind::Verbosity => Verbosity::read_flattened(table, ctx)
                        .map(|v| JsonVal::String(v.level.as_str().to_owned())),
                    PackKind::Color => Color::read_flattened(table, container, ctx)
                        .map(|c| JsonVal::String(c.as_str().to_owned())),
                    PackKind::Format => Format::read_flattened(table, container, ctx)
                        .map(|f| JsonVal::String(f.as_str().to_owned())),
                };
                let val = if *opt_in_config {
                    ctx.with_scope_no_config(false, |ctx| {
                        ctx.with_source_rule(*source, |ctx| read_pack(ctx))
                    })
                } else if *default_no_config {
                    ctx.with_scope_no_config(true, |ctx| {
                        ctx.with_source_rule(*source, |ctx| read_pack(ctx))
                    })
                } else {
                    ctx.with_source_rule(*source, |ctx| read_pack(ctx))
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
                        let mut read_present = |ctx: &mut ReadCtx| {
                            let src_ok = if !f.opt_in_config && f.has_config_descendant {
                                ctx.check_source_allow_config_container(entry, f.source)
                            } else {
                                ctx.check_source(entry, f.source)
                            };
                            let parsed = if src_ok {
                                ctx.with_source_rule(f.source, |c| {
                                    c.with_secret(f.secret, |c| {
                                        let mut read_field = |c: &mut ReadCtx| {
                                            if f.secret
                                                && !f.ty.is_secret()
                                                && !c.check_secret_entry(entry)
                                            {
                                                None
                                            } else {
                                                read_type(&f.ty, entry, c, validator, parser)
                                            }
                                        };
                                        if f.allow_cli {
                                            c.with_allow_cli_secret(true, read_field)
                                        } else {
                                            read_field(c)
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
                                            check_json_constraints(
                                                &v,
                                                &f.ty,
                                                entry,
                                                f.constraints,
                                                c,
                                            )
                                        })
                                    {
                                        field_ok = false;
                                    }
                                    for &vid in &f.validator_ids {
                                        if let Err(msg) = validator(vid, &v) {
                                            ctx.with_secret(f.secret, |c| {
                                                c.error(entry, ErrorKind::Validation, msg);
                                            });
                                            field_ok = false;
                                        }
                                    }
                                    field_ok.then_some(v)
                                }
                                None => None,
                            }
                        };
                        if f.opt_in_config {
                            ctx.with_scope_no_config(false, read_present)
                        } else if f.default_no_config {
                            ctx.with_scope_no_config(true, read_present)
                        } else {
                            read_present(ctx)
                        }
                    }
                    None => {
                        if !f.has_default
                            && !f.countable
                            && let TypePlan::Struct(sub_scope) = &f.ty
                            && sub_scope.all_defaulted()
                        {
                            let empty = Table::new();
                            let built = materialize_scope(
                                sub_scope,
                                &empty,
                                &[],
                                None,
                                ctx,
                                validator,
                                parser,
                            );
                            match built {
                                Some(v) => {
                                    let def_entry = Entry::new(
                                        Node::Scalar(Scalar::Null),
                                        Origin::file("default", PathBuf::new(), String::new()),
                                        None,
                                    );
                                    let mut field_ok = true;
                                    for &vid in &f.validator_ids {
                                        if let Err(msg) = validator(vid, &v) {
                                            ctx.with_secret(f.secret, |c| {
                                                c.error(&def_entry, ErrorKind::Validation, msg);
                                            });
                                            field_ok = false;
                                        }
                                    }
                                    field_ok.then_some(v)
                                }
                                None => None,
                            }
                        } else {
                            let fallback = if f.has_default {
                                f.default_value.clone().or(Some(JsonVal::Null))
                            } else if f.countable {
                                Some(JsonVal::Uint(0))
                            } else {
                                implicit_default(&f.ty)
                            };
                            match fallback {
                                Some(v) => {
                                    let def_entry = Entry::new(
                                        Node::Scalar(Scalar::Null),
                                        Origin::file("default", PathBuf::new(), String::new()),
                                        None,
                                    );
                                    let mut field_ok = true;
                                    if !f.constraints.is_empty()
                                        && !ctx.with_secret(f.secret, |c| {
                                            check_json_constraints(
                                                &v,
                                                &f.ty,
                                                &def_entry,
                                                f.constraints,
                                                c,
                                            )
                                        })
                                    {
                                        field_ok = false;
                                    }
                                    for &vid in &f.validator_ids {
                                        if let Err(msg) = validator(vid, &v) {
                                            ctx.with_secret(f.secret, |c| {
                                                c.error(&def_entry, ErrorKind::Validation, msg);
                                            });
                                            field_ok = false;
                                        }
                                    }
                                    if !field_ok {
                                        ctx.pop();
                                        ok = false;
                                        continue;
                                    }
                                    Some(v)
                                }
                                None => {
                                    if !(ctx.is_printing_config()
                                        && f.positional
                                        && f.source == SourceRule::CliOnly)
                                    {
                                        ctx.missing(container, f.name);
                                    }
                                    None
                                }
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
                    match materialize_scope(&sub.scope, t, tail, sub_entry, ctx, validator, parser)
                    {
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

    for sv in &scope.validators {
        let Some(req_fields) = sv.fields else {
            continue;
        };
        if req_fields
            .iter()
            .all(|name| out.iter().any(|(k, _)| k == name))
        {
            let subset = JsonVal::Object(
                out.iter()
                    .filter(|(k, _)| req_fields.iter().any(|name| name == k))
                    .cloned()
                    .collect(),
            );
            if let Err(msg) = validator(sv.id, &subset) {
                match container {
                    Some(entry) => ctx.error(entry, ErrorKind::Validation, msg),
                    None => ctx.push_issue(
                        Issue::new(ErrorKind::Validation, msg).with_path(ctx.path().to_vec()),
                    ),
                }
                ok = false;
            }
        }
    }

    if !ok {
        return None;
    }
    let obj = JsonVal::Object(out);
    for sv in &scope.validators {
        if sv.fields.is_some() {
            continue;
        }
        if let Err(msg) = validator(sv.id, &obj) {
            match container {
                Some(entry) => ctx.error(entry, ErrorKind::Validation, msg),
                None => ctx.push_issue(
                    Issue::new(ErrorKind::Validation, msg).with_path(ctx.path().to_vec()),
                ),
            }
            ok = false;
        }
    }
    ok.then_some(obj)
}

fn read_type(
    ty: &TypePlan,
    entry: &Entry,
    ctx: &mut ReadCtx,
    validator: &mut ValidatorFn<'_>,
    parser: &mut ParserFn<'_>,
) -> Option<JsonVal> {
    match ty {
        TypePlan::Bool => bool::read(entry, ctx).map(JsonVal::Bool),
        TypePlan::Int(kind) => read_int(*kind, entry, ctx),
        TypePlan::Float(FloatKind::F32) => f32::read(entry, ctx).map(|v| JsonVal::Float(v.into())),
        TypePlan::Float(FloatKind::F64) => f64::read(entry, ctx).map(JsonVal::Float),
        TypePlan::Char => char::read(entry, ctx).map(|c| JsonVal::String(c.to_string())),
        TypePlan::String => String::read(entry, ctx).map(JsonVal::String),
        TypePlan::Path => Path::read(entry, ctx)
            .map(|p| JsonVal::String(p.into_inner().to_string_lossy().into_owned())),
        TypePlan::PathBuf => {
            PathBuf::read(entry, ctx).map(|p| JsonVal::String(p.to_string_lossy().into_owned()))
        }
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
        TypePlan::Custom { name, parser_id } => {
            let raw = match &entry.node {
                Node::Scalar(Scalar::String(text)) | Node::Typed { value: text, .. } => {
                    text.as_str()
                }
                other => {
                    ctx.error(
                        entry,
                        ErrorKind::Deserialize,
                        format!("invalid type: {}, expected {name}", other.type_name()),
                    );
                    return None;
                }
            };
            match parser(parser_id, raw) {
                Ok(val) => Some(val),
                Err(ParseHookError::HookUnavailable(msg)) => {
                    ctx.error(entry, ErrorKind::Deserialize, msg);
                    None
                }
                Err(ParseHookError::InvalidValue(err)) => {
                    let msg = if ctx.in_secret() {
                        format!("invalid {name}")
                    } else {
                        format!("invalid {name} {raw:?}: {err}")
                    };
                    ctx.error(entry, ErrorKind::Deserialize, msg);
                    None
                }
            }
        }
        TypePlan::Optional(inner) => {
            if matches!(entry.node, Node::Scalar(Scalar::Null)) {
                Some(JsonVal::Null)
            } else {
                read_type(inner, entry, ctx, validator, parser)
            }
        }
        TypePlan::Secret(inner) => ctx.with_secret(true, |c| {
            if !c.check_secret_entry(entry) {
                return None;
            }
            read_type(inner, entry, c, validator, parser)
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
                    match read_type(inner, item, ctx, validator, parser) {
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
        TypePlan::Map {
            inner,
            has_config_descendant,
        } => match &entry.node {
            Node::Table(table) => {
                let mut out = Vec::with_capacity(table.len());
                let mut ok = true;
                for (key, item) in table {
                    ctx.push(key.clone());
                    let src_ok = if *has_config_descendant {
                        ctx.check_source_allow_config_container(item, SourceRule::Any)
                    } else {
                        ctx.check_source(item, SourceRule::Any)
                    };
                    if !src_ok {
                        ok = false;
                        ctx.pop();
                        continue;
                    }
                    match read_type(inner, item, ctx, validator, parser) {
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
                    match read_type(elem_ty, item, ctx, validator, parser) {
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
        TypePlan::Enum {
            variants,
            spec,
            validators,
        } => {
            let (variant_name, payload_entry) = extract_enum_variant(entry, "enum", spec, ctx)?;
            let plan = variants.iter().find(|v| v.name == variant_name)?;
            let built = match &plan.payload {
                None => {
                    if ctx.check_source(entry, SourceRule::Any)
                        && check_unit_variant_payload(entry, payload_entry, variant_name, ctx)
                    {
                        let val = JsonVal::String(variant_name.to_owned());
                        let mut v_ok = true;
                        for &vid in &plan.validators {
                            if let Err(msg) = validator(vid, &val) {
                                ctx.error(entry, ErrorKind::Validation, msg);
                                v_ok = false;
                            }
                        }
                        v_ok.then_some(val)
                    } else {
                        None
                    }
                }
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
                    let src_ok = if plan.has_config_descendant {
                        ctx.check_source_allow_config_container(p, SourceRule::Any)
                    } else {
                        ctx.check_source(p, SourceRule::Any)
                    };
                    let val = if src_ok {
                        read_type(payload_ty, p, ctx, validator, parser)
                    } else {
                        None
                    };
                    let out = val.and_then(|v| {
                        let mut v_ok = true;
                        if !plan.constraints.is_empty()
                            && !check_json_constraints(&v, payload_ty, p, plan.constraints, ctx)
                        {
                            v_ok = false;
                        }
                        let wrapped = JsonVal::Object(vec![
                            (
                                "variant".to_owned(),
                                JsonVal::String(variant_name.to_owned()),
                            ),
                            ("value".to_owned(), v),
                        ]);
                        for &vid in &plan.validators {
                            if let Err(msg) = validator(vid, &wrapped) {
                                ctx.error(p, ErrorKind::Validation, msg);
                                v_ok = false;
                            }
                        }
                        v_ok.then_some(wrapped)
                    });
                    ctx.pop();
                    out
                }
            }?;
            let mut enum_ok = true;
            for &vid in validators {
                if let Err(msg) = validator(vid, &built) {
                    ctx.error(entry, ErrorKind::Validation, msg);
                    enum_ok = false;
                }
            }
            enum_ok.then_some(built)
        }
        TypePlan::Struct(scope) => {
            let table = expect_table(entry, ctx)?;
            materialize_scope(scope, table, &[], Some(entry), ctx, validator, parser)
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
        JsonVal::Int(v) if matches!(unwrap_type(ty), TypePlan::Float(_)) => {
            ctx.check_float_constraints(entry, *v as f64, constraints)
        }
        JsonVal::Uint(v) if matches!(unwrap_type(ty), TypePlan::Float(_)) => {
            ctx.check_float_constraints(entry, *v as f64, constraints)
        }
        JsonVal::Int(v) => ctx.check_int_constraints(entry, *v, constraints),
        JsonVal::Uint(v) => v.check_constraints(entry, constraints, ctx),
        JsonVal::Float(v) => ctx.check_float_constraints(entry, *v, constraints),
        JsonVal::String(s) if matches!(unwrap_type(ty), TypePlan::Float(_)) => {
            if let Some(v) = crate::schema::parse_non_finite_float_str(s) {
                ctx.check_float_constraints(entry, v, constraints)
            } else {
                true
            }
        }
        JsonVal::String(s) => {
            let len = if matches!(unwrap_type(ty), TypePlan::Path | TypePlan::PathBuf) {
                s.len()
            } else {
                s.chars().count()
            };
            ctx.check_len_constraints(entry, len, constraints)
        }
        JsonVal::Array(items) => {
            let len_ok = ctx.check_len_constraints(entry, items.len(), constraints);
            let uniq_ok = if constraints.contains(&Constraint::Unique) {
                check_slice_unique(items, entry, ctx)
            } else {
                true
            };
            len_ok && uniq_ok
        }
        JsonVal::Object(entries) => {
            if matches!(unwrap_type(ty), TypePlan::Written) {
                let len = entries
                    .iter()
                    .find(|(k, _)| k == "text")
                    .map_or(0, |(_, v)| match v {
                        JsonVal::String(s) => s.chars().count(),
                        _ => 0,
                    });
                ctx.check_len_constraints(entry, len, constraints)
            } else {
                ctx.check_len_constraints(entry, entries.len(), constraints)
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

fn lookup_values_path<'a>(mut table: &'a Table, path: &str) -> Option<&'a Entry> {
    let mut iter = path.split('.');
    let first = iter.next()?;
    let mut entry = table.get(first)?;
    for seg in iter {
        match &entry.node {
            Node::Table(next) => {
                table = next;
                entry = table.get(seg)?;
            }
            _ => return None,
        }
    }
    Some(entry)
}

/// Validates a directly instantiated value table (from Python/Mojo
/// `cli.validate()`) against `scope`, collecting all `ErrorKind::Validation`
/// issues without attributing them to an external source.
pub fn validate_scope(
    scope: &ScopePlan,
    values: &Table,
    active_subcommands: &[String],
    ctx: &mut ReadCtx,
    validator: &mut ValidatorFn<'_>,
) {
    let untracked = Entry::new(
        Node::Scalar(Scalar::Null),
        Origin::file("", PathBuf::new(), String::new()),
        None,
    );

    let is_active = |name: &str| -> bool {
        if let Some(entry) = lookup_values_path(values, name) {
            return value_entry_is_active(entry);
        }
        for item in &scope.items {
            if let ScopeItem::Pack {
                field_name, kind, ..
            } = item
            {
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
            ctx.check_value_relations_in_scope(
                scope.fields_spec,
                f.name,
                f.conflicts_with,
                f.requires,
                is_active,
            );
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
            for &vid in &f.validator_ids {
                if let Err(msg) = validator(vid, &jv) {
                    c.error(&untracked, ErrorKind::Validation, msg);
                }
            }
            validate_type(&f.ty, entry, c, validator);
        });
        ctx.pop();
    }

    if let Some((head, tail)) = active_subcommands.split_first() {
        if let Some(sub) = scope.subcommands.iter().find(|s| s.config_key == head) {
            if let Some(sub_entry) = values.get(sub.config_key)
                && let Node::Table(sub_table) = &sub_entry.node
            {
                ctx.push(sub.config_key);
                validate_scope(&sub.scope, sub_table, tail, ctx, validator);
                ctx.pop();
            } else {
                ctx.error(
                    &untracked,
                    ErrorKind::Validation,
                    format!("missing subcommand values for `{head}`"),
                );
            }
        } else {
            ctx.error(
                &untracked,
                ErrorKind::Validation,
                format!("unknown subcommand `{head}`"),
            );
        }
    } else if scope.subcommand_required {
        ctx.error(
            &untracked,
            ErrorKind::Validation,
            "missing required subcommand",
        );
    }

    if !scope.validators.is_empty() {
        let obj = JsonVal::Object(
            values
                .iter()
                .map(|(k, e)| (k.clone(), node_to_json(&e.node)))
                .collect(),
        );
        for sv in &scope.validators {
            if let Err(msg) = validator(sv.id, &obj) {
                ctx.error(&untracked, ErrorKind::Validation, msg);
            }
        }
    }
}

fn validate_type(ty: &TypePlan, entry: &Entry, ctx: &mut ReadCtx, validator: &mut ValidatorFn<'_>) {
    match ty {
        TypePlan::Int(kind) => {
            let jv = node_to_json(&entry.node);
            if !int_fits_kind(*kind, &jv) {
                let msg = if ctx.in_secret() {
                    format!("integer is out of range for {}", kind.label())
                } else {
                    match jv {
                        JsonVal::Int(v) => {
                            format!("integer {v} is out of range for {}", kind.label())
                        }
                        JsonVal::Uint(v) => {
                            format!("integer {v} is out of range for {}", kind.label())
                        }
                        _ => format!("expected {}", kind.label()),
                    }
                };
                ctx.error(entry, ErrorKind::Validation, msg);
            }
        }
        TypePlan::Float(FloatKind::F32) => {
            let fval = match &entry.node {
                Node::Scalar(Scalar::Float(v)) => Some(*v),
                Node::Scalar(Scalar::Int(v)) => Some(*v as f64),
                Node::Scalar(Scalar::Uint(v)) => Some(*v as f64),
                _ => None,
            };
            if let Some(v) = fval
                && v.is_finite()
                && !(f64::from(f32::MIN)..=f64::from(f32::MAX)).contains(&v)
            {
                let msg = if ctx.in_secret() {
                    "float is out of range for f32".to_owned()
                } else {
                    format!("float {v} is out of range for f32")
                };
                ctx.error(entry, ErrorKind::Validation, msg);
            }
        }
        TypePlan::Optional(inner) => {
            if !matches!(entry.node, Node::Scalar(Scalar::Null)) {
                validate_type(inner, entry, ctx, validator);
            }
        }
        TypePlan::Secret(inner) => {
            ctx.with_secret(true, |c| validate_type(inner, entry, c, validator));
        }
        TypePlan::List(inner) => {
            if let Node::List(items) = &entry.node {
                for (i, item) in items.iter().enumerate() {
                    ctx.push(i.to_string());
                    validate_type(inner, item, ctx, validator);
                    ctx.pop();
                }
            }
        }
        TypePlan::Map { inner, .. } => {
            if let Node::Table(map) = &entry.node {
                for (k, v) in map {
                    ctx.push(k.clone());
                    validate_type(inner, v, ctx, validator);
                    ctx.pop();
                }
            }
        }
        TypePlan::Tuple(elems) => {
            if let Node::List(items) = &entry.node {
                for (i, (elem_ty, item)) in elems.iter().zip(items.iter()).enumerate() {
                    ctx.push(i.to_string());
                    validate_type(elem_ty, item, ctx, validator);
                    ctx.pop();
                }
            }
        }
        TypePlan::Struct(scope) => {
            if let Node::Table(table) = &entry.node {
                validate_scope(scope, table, &[], ctx, validator);
            }
        }
        TypePlan::Enum {
            variants,
            spec,
            validators,
        } => {
            let jv = node_to_json(&entry.node);
            let mut valid_variant = false;
            match &entry.node {
                Node::Scalar(Scalar::String(_)) => {
                    if let Some((vname, payload)) = extract_enum_variant(entry, "enum", spec, ctx)
                        && check_unit_variant_payload(entry, payload, vname, ctx)
                    {
                        valid_variant = true;
                        if let Some(plan) = variants.iter().find(|v| v.name == vname) {
                            for &vid in &plan.validators {
                                if let Err(msg) = validator(vid, &jv) {
                                    ctx.error(entry, ErrorKind::Validation, msg);
                                }
                            }
                        }
                    }
                }
                Node::Table(table) => {
                    if let Some(Entry {
                        node: Node::Scalar(Scalar::String(vname)),
                        ..
                    }) = table.get("variant")
                    {
                        if let Some(plan) = variants.iter().find(|v| v.name == vname) {
                            valid_variant = true;
                            ctx.push(vname.clone());
                            if let Some(payload_ty) = &plan.payload
                                && let Some(val_entry) = table.get("value")
                            {
                                if !plan.constraints.is_empty() {
                                    let pjv = node_to_json(&val_entry.node);
                                    let _ = check_json_constraints(
                                        &pjv,
                                        payload_ty,
                                        entry,
                                        plan.constraints,
                                        ctx,
                                    );
                                }
                                validate_type(payload_ty, val_entry, ctx, validator);
                            }
                            for &vid in &plan.validators {
                                if let Err(msg) = validator(vid, &jv) {
                                    ctx.error(entry, ErrorKind::Validation, msg);
                                }
                            }
                            ctx.pop();
                        } else {
                            let names: Vec<&str> = spec.iter().map(|v| v.name).collect();
                            let mut msg = format!(
                                "unknown enum `{vname}` (expected one of: {})",
                                names.join(", ")
                            );
                            if let Some(hint) = clic::suggest(vname, names) {
                                msg.push_str(&format!("; did you mean `{hint}`?"));
                            }
                            ctx.error(entry, ErrorKind::Validation, msg);
                        }
                    }
                }
                _ => {}
            }
            if valid_variant {
                for &vid in validators {
                    if let Err(msg) = validator(vid, &jv) {
                        ctx.error(entry, ErrorKind::Validation, msg);
                    }
                }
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
