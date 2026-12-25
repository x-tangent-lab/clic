//! Compiles JSON command schemas into validated, cached [`CommandSpec`]
//! descriptors and dynamic evaluation plans shared across `clic-ffi` bindings.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, OnceLock};

use clic::__private::remap::{OwnedRemapSeg, parse_remap_pattern_owned};
use clic::__private::schema::{
    CommandSpec, Constraint, DEFAULT_REDACTED, Discover, EnvBinding, EnvPrefix, FieldSpec,
    MetaConfig, OverrideSyntax, PromptMode, RemapSegment, RemapSpec, SourceRule, SubcommandSpec,
    TypeSpec, ValueHint, VariantSpec, finalize_spec, is_valid_short_flag, type_has_config_opt_in,
    validate_command_spec,
};
use clic::error::{Error, ErrorKind, Issue};
use clic::packs::{Color, Format, LogLevel, Verbosity};
use clic::tree::{Entry, Node, Scalar, SourceKind, Table};

use crate::json_out::JsonVal;

/// Compiled command specification paired with its dynamic evaluation plan.
pub struct CompiledCommand {
    pub spec: CommandSpec,
    pub root: ScopePlan,
    // Must stay last: Rust drops fields in declaration order, so `spec` and
    // `root` drop before `_arena` frees their backing allocations.
    _arena: SchemaArena,
}

/// Owns all heap-allocated slices and strings referenced by a compiled
/// [`CommandSpec`] and [`ScopePlan`] via raw pointers so moving the arena never
/// invalidates shared references and dropping frees every allocation.
pub(crate) struct SchemaArena {
    drops: Vec<ArenaChunk>,
}

struct ArenaChunk {
    ptr: *mut (),
    len: usize,
    drop_fn: unsafe fn(*mut (), usize),
}

// SAFETY: Every allocation stored in `SchemaArena` is immutable once handed out
// and owns plain data (`str`, `FieldSpec`, `TypeSpec`, etc.) that is `Send + Sync`.
unsafe impl Send for SchemaArena {}
unsafe impl Sync for SchemaArena {}

impl SchemaArena {
    pub(crate) fn new() -> Self {
        Self { drops: Vec::new() }
    }

    pub(crate) fn alloc_str(&mut self, s: &str) -> &'static str {
        if s.is_empty() {
            return "";
        }
        let boxed: Box<str> = s.to_owned().into_boxed_str();
        let len = boxed.len();
        let raw = Box::into_raw(boxed) as *mut u8;
        unsafe fn drop_str(ptr: *mut (), len: usize) {
            let slice = std::ptr::slice_from_raw_parts_mut(ptr as *mut u8, len) as *mut str;
            // SAFETY: `ptr` and `len` came directly from `Box::<str>::into_raw`.
            drop(unsafe { Box::from_raw(slice) });
        }
        self.drops.push(ArenaChunk {
            ptr: raw as *mut (),
            len,
            drop_fn: drop_str,
        });
        // SAFETY: `raw..raw+len` remains valid and immutable until `SchemaArena::drop`.
        unsafe { std::str::from_utf8_unchecked(std::slice::from_raw_parts(raw, len)) }
    }

    pub(crate) fn alloc_box<T: Send + Sync + 'static>(&mut self, val: T) -> &'static T {
        let raw = Box::into_raw(Box::new(val));
        unsafe fn drop_box<T>(ptr: *mut (), _len: usize) {
            // SAFETY: `ptr` came directly from `Box::<T>::into_raw`.
            drop(unsafe { Box::from_raw(ptr as *mut T) });
        }
        self.drops.push(ArenaChunk {
            ptr: raw as *mut (),
            len: 0,
            drop_fn: drop_box::<T>,
        });
        // SAFETY: `raw` remains valid and immutable until `SchemaArena::drop`.
        unsafe { &*raw }
    }

    pub(crate) fn alloc_slice<T: Send + Sync + 'static>(&mut self, vals: Vec<T>) -> &'static [T] {
        if vals.is_empty() {
            return &[];
        }
        let boxed: Box<[T]> = vals.into_boxed_slice();
        let len = boxed.len();
        let raw = Box::into_raw(boxed) as *mut T;
        unsafe fn drop_slice<T>(ptr: *mut (), len: usize) {
            let slice = std::ptr::slice_from_raw_parts_mut(ptr as *mut T, len);
            // SAFETY: `ptr` and `len` came directly from `Box::<[T]>::into_raw`.
            drop(unsafe { Box::from_raw(slice) });
        }
        self.drops.push(ArenaChunk {
            ptr: raw as *mut (),
            len,
            drop_fn: drop_slice::<T>,
        });
        // SAFETY: `raw..raw+len` remains valid and immutable until `SchemaArena::drop`.
        unsafe { std::slice::from_raw_parts(raw, len) }
    }
}

impl Drop for SchemaArena {
    fn drop(&mut self) {
        for chunk in self.drops.drain(..).rev() {
            // SAFETY: Each chunk was produced by `Box::into_raw` with its matching `drop_fn`.
            unsafe { (chunk.drop_fn)(chunk.ptr, chunk.len) };
        }
    }
}

/// One container validator registered on a [`ScopePlan`].
pub struct ScopeValidator {
    pub id: &'static str,
    /// When `Some`, this validator was lifted from a flattened sub-struct and
    /// depends only on the listed materialized field names, so it still runs
    /// even if unrelated sibling fields in the enclosing scope failed.
    pub fields: Option<&'static [&'static str]>,
}

/// Evaluation plan for one struct or subcommand scope.
pub struct ScopePlan {
    pub items: Vec<ScopeItem>,
    pub fields_spec: &'static [FieldSpec],
    pub subcommands: Vec<SubcommandPlan>,
    pub subcommands_spec: &'static [SubcommandSpec],
    pub subcommand_required: bool,
    pub no_cli: bool,
    pub no_config: bool,
    pub no_env: bool,
    pub remaps_spec: &'static [RemapSpec],
    pub validators: Vec<ScopeValidator>,
}

impl ScopePlan {
    /// Whether every field in this scope has a default (so an omitted nested
    /// table can be materialized from defaults alone).
    pub fn all_defaulted(&self) -> bool {
        if self.subcommand_required {
            return false;
        }
        self.items.iter().all(|item| match item {
            ScopeItem::Pack { .. } => true,
            ScopeItem::Field(f) => f.has_default || f.countable || f.ty.has_implicit_default(),
        })
    }

    /// Resolves a dotted key path (such as `["serve", "port"]`) to its
    /// [`FieldPlan`] for interactive prompt validation.
    pub fn find_field(&self, path: &[String]) -> Option<&FieldPlan> {
        let (head, tail) = path.split_first()?;
        for item in &self.items {
            if let ScopeItem::Field(f) = item
                && f.name == head
            {
                if tail.is_empty() {
                    return Some(f);
                }
                return find_field_in_type(&f.ty, tail);
            }
        }
        for sub in &self.subcommands {
            if sub.config_key == head {
                return sub.scope.find_field(tail);
            }
        }
        None
    }
}

fn find_field_in_type<'a>(ty: &'a TypePlan, path: &[String]) -> Option<&'a FieldPlan> {
    match ty {
        TypePlan::Optional(inner) | TypePlan::Secret(inner) => find_field_in_type(inner, path),
        TypePlan::Struct(scope) => scope.find_field(path),
        TypePlan::Enum { variants, .. } => {
            let (vname, rest) = path.split_first()?;
            let variant = variants.iter().find(|v| v.name == vname)?;
            find_field_in_type(variant.payload.as_ref()?, rest)
        }
        _ => None,
    }
}

/// One entry in a scope: either a regular field or a flattened standard pack.
pub enum ScopeItem {
    Field(Box<FieldPlan>),
    Pack {
        field_name: String,
        kind: PackKind,
        source: SourceRule,
        opt_in_config: bool,
        default_no_config: bool,
        default_value: Option<String>,
    },
}

/// Standard option pack expanded via `flatten`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackKind {
    Verbosity,
    Color,
    Format,
}

/// Evaluation plan for one subcommand variant.
pub struct SubcommandPlan {
    pub name: &'static str,
    pub config_key: &'static str,
    pub scope: ScopePlan,
}

/// Evaluation plan for one field.
pub struct FieldPlan {
    pub name: &'static str,
    pub ty: TypePlan,
    pub has_default: bool,
    pub default_value: Option<JsonVal>,
    pub positional: bool,
    pub countable: bool,
    pub source: SourceRule,
    pub opt_in_config: bool,
    pub default_no_config: bool,
    pub has_config_descendant: bool,
    pub secret: bool,
    pub allow_cli: bool,
    pub constraints: &'static [Constraint],
    pub conflicts_with: &'static [&'static str],
    pub requires: &'static [&'static str],
    pub validator_ids: Vec<&'static str>,
}

/// Integer width tag for exact typed parsing and bounds checking.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntKind {
    I8,
    I16,
    I32,
    I64,
    I128,
    Isize,
    U8,
    U16,
    U32,
    U64,
    U128,
    Usize,
}

impl IntKind {
    pub const fn label(self) -> &'static str {
        match self {
            Self::I8 => "i8",
            Self::I16 => "i16",
            Self::I32 => "i32",
            Self::I64 => "i64",
            Self::I128 => "i128",
            Self::Isize => "isize",
            Self::U8 => "u8",
            Self::U16 => "u16",
            Self::U32 => "u32",
            Self::U64 => "u64",
            Self::U128 => "u128",
            Self::Usize => "usize",
        }
    }
}

/// Floating-point width tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FloatKind {
    F32,
    F64,
}

impl FloatKind {
    pub const fn label(self) -> &'static str {
        match self {
            Self::F32 => "f32",
            Self::F64 => "f64",
        }
    }
}

/// Evaluation plan for one value enum variant.
pub struct VariantPlan {
    pub name: &'static str,
    pub payload: Option<TypePlan>,
    pub has_config_descendant: bool,
    pub constraints: &'static [Constraint],
    pub validators: Vec<&'static str>,
}

/// Dynamic type tree mirroring [`TypeSpec`] with exact width and struct plans.
pub enum TypePlan {
    Bool,
    Int(IntKind),
    Float(FloatKind),
    Char,
    String,
    Path,
    PathBuf,
    Written,
    Verbosity,
    Color,
    Format,
    Custom {
        name: &'static str,
        parser_id: &'static str,
    },
    Optional(Box<TypePlan>),
    Secret(Box<TypePlan>),
    List(Box<TypePlan>),
    Map {
        inner: Box<TypePlan>,
        has_config_descendant: bool,
    },
    Tuple(Vec<TypePlan>),
    Enum {
        variants: Vec<VariantPlan>,
        spec: &'static [VariantSpec],
        validators: Vec<&'static str>,
    },
    Struct(ScopePlan),
}

impl TypePlan {
    /// Whether omitting a field of this type yields an implicit default.
    pub fn has_implicit_default(&self) -> bool {
        match self {
            Self::Bool | Self::Optional(_) | Self::Verbosity | Self::Color | Self::Format => true,
            Self::Struct(scope) => scope.all_defaulted(),
            _ => false,
        }
    }

    /// Whether this outermost type is directly a `Secret`.
    pub fn is_secret(&self) -> bool {
        match self {
            Self::Secret(_) => true,
            Self::Optional(inner) => inner.is_secret(),
            _ => false,
        }
    }

    /// Whether this type is a `List` (possibly wrapped in `Optional`/`Secret`).
    pub fn is_list(&self) -> bool {
        match self {
            Self::List(_) => true,
            Self::Optional(inner) | Self::Secret(inner) => inner.is_list(),
            _ => false,
        }
    }
}

const MAX_CACHED_SCHEMAS: usize = 64;

struct BoundedSchemaCache {
    map: HashMap<String, Arc<CompiledCommand>>,
    order: VecDeque<String>,
}

impl BoundedSchemaCache {
    fn new() -> Self {
        Self {
            map: HashMap::new(),
            order: VecDeque::new(),
        }
    }

    fn get(&self, key: &str) -> Option<Arc<CompiledCommand>> {
        self.map.get(key).cloned()
    }

    fn insert(&mut self, key: String, compiled: Arc<CompiledCommand>) {
        if let Some(slot) = self.map.get_mut(&key) {
            *slot = compiled;
            return;
        }
        while self.map.len() >= MAX_CACHED_SCHEMAS {
            if let Some(oldest) = self.order.pop_front() {
                self.map.remove(&oldest);
            } else {
                break;
            }
        }
        self.order.push_back(key.clone());
        self.map.insert(key, compiled);
    }
}

/// Compiles and validates `schema_table` directly without using the global
/// cache (used by [`crate::clic_compile_schema`]).
pub fn compile_validated(schema_table: &Table) -> Result<CompiledCommand, Error> {
    let compiled = compile_command(schema_table)?;
    validate_command_spec(&compiled.spec)?;
    Ok(compiled)
}

/// Compiles `schema_table` into a validated [`CompiledCommand`] stored in a
/// bounded cache, freeing all arena allocations immediately on rejection or
/// cache eviction.
pub fn compile_cached(schema_table: &Table) -> Result<Arc<CompiledCommand>, Error> {
    let cache_key = node_to_json(&Node::Table(schema_table.clone())).to_json_string();
    let cache = SCHEMA_CACHE.get_or_init(|| Mutex::new(BoundedSchemaCache::new()));
    if let Ok(guard) = cache.lock()
        && let Some(compiled) = guard.get(&cache_key)
    {
        return Ok(compiled);
    }

    let compiled = compile_validated(schema_table)?;
    let shared = Arc::new(compiled);
    if let Ok(mut guard) = cache.lock() {
        guard.insert(cache_key, Arc::clone(&shared));
    }
    Ok(shared)
}

static SCHEMA_CACHE: OnceLock<Mutex<BoundedSchemaCache>> = OnceLock::new();

fn compile_command(table: &Table) -> Result<CompiledCommand, Error> {
    let mut arena = SchemaArena::new();
    let name = req_str(table, "name")?;
    if name.is_empty() {
        return Err(schema_err("command `name` must not be empty"));
    }
    let version = opt_str(table, "version")?.map(|s| arena.alloc_str(s));
    let about = arena.alloc_str(opt_str(table, "about")?.unwrap_or(""));
    let before_help = arena.alloc_str(opt_str(table, "before_help")?.unwrap_or(""));
    let after_help = arena.alloc_str(opt_str(table, "after_help")?.unwrap_or(""));
    let env_prefix = parse_env_prefix(table.get("env_prefix"), &mut arena)?;
    let strict_env = opt_bool(table, "strict_env")?.unwrap_or(false);
    let discover = parse_discover(table.get("discover"), &mut arena)?;
    let config_names = parse_config_names(table, &mut arena)?;
    let interactive = opt_bool(table, "interactive")?.unwrap_or(false);
    let overrides = parse_overrides(opt_str(table, "overrides")?)?;
    let meta = parse_meta(table.get("meta"), interactive, &mut arena)?;
    let redacted = opt_str(table, "redacted")?
        .map(|s| arena.alloc_str(s))
        .unwrap_or(DEFAULT_REDACTED);
    let root = parse_scope(table, matches!(env_prefix, EnvPrefix::Disabled), &mut arena)?;

    let raw_spec = CommandSpec {
        name: arena.alloc_str(name),
        version,
        about,
        before_help,
        after_help,
        env_prefix,
        strict_env,
        discover,
        config_names,
        interactive,
        overrides,
        meta,
        redacted,
        no_cli: root.no_cli,
        no_config: root.no_config,
        no_env: root.no_env,
        remaps: root.remaps_spec,
        fields: root.fields_spec,
        subcommands: root.subcommands_spec,
        subcommand_required: root.subcommand_required,
    };
    let spec = finalize_spec(raw_spec);

    Ok(CompiledCommand {
        spec,
        root,
        _arena: arena,
    })
}

fn parse_scope(
    table: &Table,
    implicit_no_env: bool,
    arena: &mut SchemaArena,
) -> Result<ScopePlan, Error> {
    let scope_no_cli = opt_bool(table, "no_cli")?.unwrap_or(false);
    let scope_no_config = opt_bool(table, "no_config")?.unwrap_or(false);
    let scope_no_env = opt_bool(table, "no_env")?.unwrap_or(false) || implicit_no_env;
    let remaps = parse_remaps(table.get("remaps"), arena)?;
    let remaps_spec = arena.alloc_slice(remaps);
    let validators = parse_scope_validators(table, arena)?;

    let mut items = Vec::new();
    let mut field_specs = Vec::new();

    if let Some(fields_entry) = table.get("fields") {
        let list = expect_list(fields_entry, "fields")?;
        for item_entry in list {
            let ftable = expect_object(item_entry, "field")?;
            if let Some(pack_name) = opt_str(ftable, "pack")? {
                let field_name = req_str(ftable, "name")?.to_owned();
                let source = parse_source_rule(ftable.get("source"))?;
                let opt_in_cli =
                    parse_opt_in(ftable, "cli", "opt_in_cli")? || source == SourceRule::CliOnly;
                let opt_in_config = parse_opt_in(ftable, "config", "opt_in_config")?
                    || source == SourceRule::ConfigOnly;
                let opt_in_env = parse_opt_in(ftable, "env_opt_in", "opt_in_env")?
                    || source == SourceRule::EnvOnly;
                let field_default_no_cli = opt_bool(ftable, "default_no_cli")?.unwrap_or(false);
                let field_default_no_config =
                    opt_bool(ftable, "default_no_config")?.unwrap_or(false);
                let field_default_no_env = opt_bool(ftable, "default_no_env")?.unwrap_or(false);
                let pack_deprecated = parse_deprecated(ftable.get("deprecated"), arena)?;
                let (base_fields, kind, primary_key) = match pack_name {
                    "verbosity" => (Verbosity::FIELDS, PackKind::Verbosity, "verbosity"),
                    "color" => (Color::FIELDS, PackKind::Color, "color"),
                    "format" => (Format::FIELDS, PackKind::Format, "format"),
                    other => {
                        return Err(schema_err(format!(
                            "unknown pack `{other}` (expected `verbosity`, `color`, or `format`)"
                        )));
                    }
                };
                let default_value = match ftable.get("default_value") {
                    None
                    | Some(Entry {
                        node: Node::Scalar(Scalar::Null),
                        ..
                    }) => None,
                    Some(entry) => {
                        let raw = node_to_json(&entry.node);
                        validate_pack_default(&field_name, kind, &raw)?;
                        match raw {
                            JsonVal::String(s) => Some(s),
                            _ => unreachable!(),
                        }
                    }
                };
                for &base in base_fields {
                    let mut f = base;
                    if f.name == primary_key
                        && let Some(ref def) = default_value
                    {
                        f.default_display = Some(arena.alloc_str(def));
                    }
                    f.source = f.source.intersect(source);
                    if !f.source.allows(SourceKind::Env) {
                        f.env = EnvBinding::Disabled;
                    }
                    if opt_in_cli && f.source.allows(SourceKind::Cli) {
                        f.opt_in_cli = true;
                    } else if (scope_no_cli || field_default_no_cli) && !f.opt_in_cli {
                        f.default_no_cli = true;
                    }
                    if opt_in_config && f.source.allows(SourceKind::File) {
                        f.opt_in_config = true;
                    } else if (scope_no_config || field_default_no_config) && !f.opt_in_config {
                        f.default_no_config = true;
                    }
                    if opt_in_env && f.source.allows(SourceKind::Env) {
                        f.opt_in_env = true;
                    } else if (scope_no_env || field_default_no_env) && !f.opt_in_env {
                        f.default_no_env = true;
                    }
                    if f.deprecated.is_none() {
                        f.deprecated = pack_deprecated;
                    }
                    field_specs.push(f);
                }
                items.push(ScopeItem::Pack {
                    field_name,
                    kind,
                    source,
                    opt_in_config,
                    default_no_config: (scope_no_config || field_default_no_config)
                        && !opt_in_config,
                    default_value,
                });
            } else {
                let (plan, spec) =
                    parse_field(ftable, (scope_no_cli, scope_no_config, scope_no_env), arena)?;
                field_specs.push(spec);
                items.push(ScopeItem::Field(Box::new(plan)));
            }
        }
    }

    let mut subcommands = Vec::new();
    let mut sub_specs = Vec::new();
    if let Some(subs_entry) = table.get("subcommands") {
        let list = expect_list(subs_entry, "subcommands")?;
        for sub_entry in list {
            let stable = expect_object(sub_entry, "subcommand")?;
            let is_external = opt_bool(stable, "external")?.unwrap_or(false);
            let is_default = opt_bool(stable, "default")?.unwrap_or(false);
            let raw_name = opt_str(stable, "name")?;
            let sub_name = if is_external {
                ""
            } else {
                arena.alloc_str(
                    raw_name.ok_or_else(|| schema_err("missing required string `name`"))?,
                )
            };
            let config_key = arena.alloc_str(
                opt_str(stable, "config_key")?
                    .map(str::to_owned)
                    .or_else(|| raw_name.map(|n| n.replace('-', "_")))
                    .ok_or_else(|| schema_err("subcommand missing `name` or `config_key`"))?
                    .as_str(),
            );
            let about = arena.alloc_str(opt_str(stable, "about")?.unwrap_or(""));
            let before_help = arena.alloc_str(opt_str(stable, "before_help")?.unwrap_or(""));
            let after_help = arena.alloc_str(opt_str(stable, "after_help")?.unwrap_or(""));
            let hidden = opt_bool(stable, "hidden")?.unwrap_or(false);
            let aliases_vec = parse_str_list(stable.get("aliases"), arena)?;
            let aliases = arena.alloc_slice(aliases_vec);
            let hidden_aliases_vec = parse_str_list(stable.get("hidden_aliases"), arena)?;
            let hidden_aliases = arena.alloc_slice(hidden_aliases_vec);
            let deprecated = parse_deprecated(stable.get("deprecated"), arena)?;
            let mut scope = parse_scope(stable, false, arena)?;
            if is_external {
                scope.no_config = true;
                scope.no_env = true;
                if scope.items.is_empty() {
                    let args_spec = FieldSpec {
                        name: "args",
                        type_spec: TypeSpec::List(&TypeSpec::String),
                        positional: true,
                        variadic: true,
                        env: EnvBinding::Disabled,
                        source: SourceRule::CliOnly,
                        prompt: PromptMode::Never,
                        ..FieldSpec::PLACEHOLDER
                    };
                    let args_plan = FieldPlan {
                        name: "args",
                        ty: TypePlan::List(Box::new(TypePlan::String)),
                        has_default: true,
                        default_value: Some(JsonVal::Array(Vec::new())),
                        positional: true,
                        countable: false,
                        source: SourceRule::CliOnly,
                        opt_in_config: false,
                        default_no_config: true,
                        has_config_descendant: false,
                        secret: false,
                        allow_cli: false,
                        constraints: &[],
                        conflicts_with: &[],
                        requires: &[],
                        validator_ids: Vec::new(),
                    };
                    scope.items.push(ScopeItem::Field(Box::new(args_plan)));
                    scope.fields_spec = arena.alloc_slice(vec![args_spec]);
                } else {
                    let patched: Vec<FieldSpec> = scope
                        .fields_spec
                        .iter()
                        .map(|f| FieldSpec {
                            long: "",
                            short: None,
                            positional: true,
                            variadic: f.type_spec.is_list(),
                            env: EnvBinding::Disabled,
                            source: SourceRule::CliOnly,
                            prompt: PromptMode::Never,
                            ..*f
                        })
                        .collect();
                    scope.fields_spec = arena.alloc_slice(patched);
                }
            }
            sub_specs.push(SubcommandSpec {
                name: sub_name,
                aliases,
                hidden_aliases,
                config_key,
                about,
                before_help,
                after_help,
                hidden,
                deprecated,
                is_default,
                is_external,
                no_cli: scope.no_cli,
                no_config: scope.no_config,
                no_env: scope.no_env,
                remaps: scope.remaps_spec,
                fields: scope.fields_spec,
                subcommands: scope.subcommands_spec,
                subcommand_required: scope.subcommand_required,
            });
            subcommands.push(SubcommandPlan {
                name: sub_name,
                config_key,
                scope,
            });
        }
    }

    let subcommand_required = opt_bool(table, "subcommand_required")?.unwrap_or(false);

    Ok(ScopePlan {
        items,
        fields_spec: arena.alloc_slice(field_specs),
        subcommands,
        subcommands_spec: arena.alloc_slice(sub_specs),
        subcommand_required,
        no_cli: scope_no_cli,
        no_config: scope_no_config,
        no_env: scope_no_env,
        remaps_spec,
        validators,
    })
}

fn parse_field(
    table: &Table,
    scope_defaults: (bool, bool, bool),
    arena: &mut SchemaArena,
) -> Result<(FieldPlan, FieldSpec), Error> {
    let (scope_no_cli, scope_no_config, scope_no_env) = scope_defaults;
    let name = arena.alloc_str(req_str(table, "name")?);
    let positional = opt_bool(table, "positional")?.unwrap_or(false);
    let long = if positional {
        ""
    } else {
        match opt_str(table, "long")? {
            Some(explicit) => {
                validate_flag_name(explicit, "long")?;
                arena.alloc_str(explicit)
            }
            None => arena.alloc_str(&name.replace('_', "-")),
        }
    };
    let aliases_vec = parse_str_list(table.get("aliases"), arena)?;
    let aliases = arena.alloc_slice(aliases_vec);
    let hidden_aliases_vec = parse_str_list(table.get("hidden_aliases"), arena)?;
    let hidden_aliases = arena.alloc_slice(hidden_aliases_vec);
    let short = match opt_str(table, "short")? {
        Some(s) => {
            let mut chars = s.chars();
            match (chars.next(), chars.next()) {
                (Some(ch), None) if is_valid_short_flag(ch) => Some(ch),
                _ => {
                    return Err(schema_err(format!(
                        "invalid `short` flag `{s}` on `{name}` (expected a printable ASCII character other than `-` or `=`)"
                    )));
                }
            }
        }
        None => None,
    };
    let short_aliases_raw = parse_str_list(table.get("short_aliases"), arena)?;
    let mut short_aliases_vec = Vec::with_capacity(short_aliases_raw.len());
    for s in short_aliases_raw {
        let mut chars = s.chars();
        match (chars.next(), chars.next()) {
            (Some(ch), None) if is_valid_short_flag(ch) => short_aliases_vec.push(ch),
            _ => {
                return Err(schema_err(format!(
                    "invalid `short_aliases` entry `{s}` on `{name}` (expected a printable ASCII character other than `-` or `=`)"
                )));
            }
        }
    }
    let short_aliases = arena.alloc_slice(short_aliases_vec);
    let negate_short = match opt_str(table, "negate_short")? {
        Some(s) => {
            let mut chars = s.chars();
            match (chars.next(), chars.next()) {
                (Some(ch), None) if is_valid_short_flag(ch) => Some(ch),
                _ => {
                    return Err(schema_err(format!(
                        "invalid `negate_short` flag `{s}` on `{name}` (expected a printable ASCII character other than `-` or `=`)"
                    )));
                }
            }
        }
        None => None,
    };
    let negate_long = opt_str(table, "negate_long")?.map(|s| arena.alloc_str(s));
    let local = opt_bool(table, "local")?.unwrap_or(false);
    let num_args = match table.get("num_args") {
        None
        | Some(Entry {
            node: Node::Scalar(Scalar::Null),
            ..
        }) => 1u8,
        Some(_) => {
            let n = req_usize(table, "num_args")?;
            let Ok(n_u8) = u8::try_from(n) else {
                return Err(schema_err(format!(
                    "`num_args` on `{name}` must be between 1 and 255"
                )));
            };
            n_u8
        }
    };
    let doc = arena.alloc_str(opt_str(table, "doc")?.unwrap_or(""));
    let help_heading = opt_str(table, "help_heading")?.map(|s| arena.alloc_str(s));
    let value_name = opt_str(table, "value_name")?.map(|s| arena.alloc_str(s));
    let value_hint = match opt_str(table, "value_hint")? {
        None | Some("") | Some("none") => ValueHint::None,
        Some("path") => ValueHint::Path,
        Some("dir") => ValueHint::Dir,
        Some("command") => ValueHint::Command,
        Some("hostname") => ValueHint::Hostname,
        Some(other) => {
            return Err(schema_err(format!(
                "unknown `value_hint` `{other}` on `{name}` (expected `path`, `dir`, `command`, or `hostname`)"
            )));
        }
    };

    let ty_entry = table
        .get("type")
        .ok_or_else(|| schema_err(format!("field `{name}` missing `type`")))?;
    let (ty, type_spec) = parse_type(ty_entry, arena)?;

    let countable = opt_bool(table, "countable")?.unwrap_or(false);
    let has_default = opt_bool(table, "has_default")?.unwrap_or(false);
    let default_value = if has_default {
        let val = table
            .get("default_value")
            .map(|e| node_to_json(&e.node))
            .unwrap_or(JsonVal::Null);
        validate_json_default(name, &ty, &val)?;
        Some(val)
    } else {
        None
    };

    let secret = opt_bool(table, "secret")?.unwrap_or(false) || ty.is_secret();
    let contains_secret = secret || type_spec.contains_secret();

    let default_display = match opt_str(table, "default_display")? {
        Some(d) => Some(if contains_secret {
            DEFAULT_REDACTED
        } else {
            arena.alloc_str(d)
        }),
        None if countable => Some("0"),
        None if matches!(ty, TypePlan::Struct(_)) => None,
        None if has_default => default_value.as_ref().and_then(|val| {
            if contains_secret {
                match val {
                    JsonVal::Null => None,
                    JsonVal::Array(a) if a.is_empty() => Some("[]"),
                    JsonVal::Object(o) if o.is_empty() => Some("{}"),
                    _ => Some(DEFAULT_REDACTED),
                }
            } else {
                format_json_default_display(val).map(|s| arena.alloc_str(&s))
            }
        }),
        None => match &ty {
            TypePlan::Bool => Some("false"),
            TypePlan::Verbosity => Some("warn"),
            TypePlan::Color => Some("auto"),
            TypePlan::Format => Some("text"),
            _ => None,
        },
    };

    let required = opt_bool(table, "required")?
        .unwrap_or(!(has_default || countable || ty.has_implicit_default()));
    let variadic = opt_bool(table, "variadic")?.unwrap_or(positional && ty.is_list());
    let env = parse_field_env(table.get("env"), arena)?;
    let source = parse_source_rule(table.get("source"))?;
    let (prompt, prompt_obj_confirm) = parse_prompt_mode(table.get("prompt"), arena)?;
    let prompt_confirm = opt_bool(table, "prompt_confirm")?.unwrap_or(false) || prompt_obj_confirm;
    let secret_file = opt_bool(table, "secret_file")?.unwrap_or(false);
    let allow_cli = opt_bool(table, "allow_cli")?.unwrap_or(false);
    let hidden = opt_bool(table, "hidden")?.unwrap_or(false);
    let deprecated = parse_deprecated(table.get("deprecated"), arena)?;
    let no_negate = opt_bool(table, "no_negate")?.unwrap_or(false);
    let constraints = arena.alloc_slice(parse_constraints(table.get("constraints"))?);
    let conflicts = parse_str_list(table.get("conflicts_with"), arena)?;
    let conflicts_with = arena.alloc_slice(conflicts);
    let reqs = parse_str_list(table.get("requires"), arena)?;
    let requires = arena.alloc_slice(reqs);
    let validator_ids = parse_validators(table, arena)?;

    let opt_in_cli = parse_opt_in(table, "cli", "opt_in_cli")?
        || source == SourceRule::CliOnly
        || (allow_cli && source.allows(SourceKind::Cli));
    let opt_in_config =
        parse_opt_in(table, "config", "opt_in_config")? || source == SourceRule::ConfigOnly;
    let opt_in_env =
        parse_opt_in(table, "env_opt_in", "opt_in_env")? || source == SourceRule::EnvOnly;
    let field_default_no_cli = opt_bool(table, "default_no_cli")?.unwrap_or(false);
    let field_default_no_config = opt_bool(table, "default_no_config")?.unwrap_or(false);
    let field_default_no_env = opt_bool(table, "default_no_env")?.unwrap_or(false);
    let default_no_cli = (scope_no_cli || field_default_no_cli) && !opt_in_cli;
    let default_no_config = (scope_no_config || field_default_no_config) && !opt_in_config;
    let default_no_env = (scope_no_env || field_default_no_env) && !opt_in_env;
    let has_config_descendant = type_has_config_opt_in(&type_spec);

    let default_json = if has_default && !contains_secret {
        default_value
            .as_ref()
            .filter(|v| !matches!(v, JsonVal::Null))
            .and_then(|val| default_val_for_tree(&ty, val))
            .map(|norm| arena.alloc_str(&norm.to_json_string()))
    } else {
        None
    };

    let trailing = opt_bool(table, "trailing")?.unwrap_or(false);
    let last = opt_bool(table, "last")?.unwrap_or(false);
    let default_missing_value =
        opt_str(table, "default_missing_value")?.map(|s| arena.alloc_str(s));
    let delimiter = match opt_str(table, "delimiter")? {
        Some(s) => {
            let mut chars = s.chars();
            match (chars.next(), chars.next()) {
                (Some(ch), None) => Some(ch),
                _ => {
                    return Err(schema_err("`delimiter` must be a single character string"));
                }
            }
        }
        None => None,
    };

    let spec = FieldSpec {
        name,
        long,
        aliases,
        hidden_aliases,
        short,
        short_aliases,
        negate_short,
        negate_long,
        local,
        num_args,
        doc,
        help_heading,
        value_name,
        value_hint,
        type_spec,
        required,
        default_display,
        default_value: None,
        default_json,
        positional,
        variadic,
        trailing,
        trigger: None,
        custom_args: false,
        last,
        countable,
        default_missing_value,
        delimiter,
        env,
        source,
        prompt,
        prompt_confirm,
        secret,
        secret_file,
        allow_cli,
        hidden,
        deprecated,
        no_negate,
        constraints,
        conflicts_with,
        requires,
        validator: None,
        opt_in_cli,
        opt_in_config,
        opt_in_env,
        default_no_cli,
        default_no_config,
        default_no_env,
    };

    let plan = FieldPlan {
        name,
        ty,
        has_default,
        default_value,
        positional,
        countable,
        source,
        opt_in_config,
        default_no_config,
        has_config_descendant,
        secret,
        allow_cli,
        constraints,
        conflicts_with,
        requires,
        validator_ids,
    };

    Ok((plan, spec))
}

fn parse_type(entry: &Entry, arena: &mut SchemaArena) -> Result<(TypePlan, TypeSpec), Error> {
    let table = expect_object(entry, "type")?;
    let kind = req_str(table, "kind")?;
    match kind {
        "bool" => Ok((TypePlan::Bool, TypeSpec::Bool)),
        "int" => {
            let bits = match opt_str(table, "bits")?.unwrap_or("i64") {
                "i8" => IntKind::I8,
                "i16" => IntKind::I16,
                "i32" => IntKind::I32,
                "i64" | "int" => IntKind::I64,
                "i128" => IntKind::I128,
                "isize" => IntKind::Isize,
                "u8" => IntKind::U8,
                "u16" => IntKind::U16,
                "u32" => IntKind::U32,
                "u64" => IntKind::U64,
                "u128" => IntKind::U128,
                "usize" => IntKind::Usize,
                other => return Err(schema_err(format!("unknown int width `{other}`"))),
            };
            Ok((TypePlan::Int(bits), TypeSpec::Integer(bits.label())))
        }
        "float" => {
            let bits = match opt_str(table, "bits")?.unwrap_or("f64") {
                "f32" => FloatKind::F32,
                "f64" | "float" => FloatKind::F64,
                other => return Err(schema_err(format!("unknown float width `{other}`"))),
            };
            Ok((TypePlan::Float(bits), TypeSpec::Float(bits.label())))
        }
        "char" => Ok((TypePlan::Char, TypeSpec::Char)),
        "string" => Ok((TypePlan::String, TypeSpec::String)),
        "path" => {
            if opt_bool(table, "resolve")?.unwrap_or(true) {
                Ok((TypePlan::Path, TypeSpec::Path))
            } else {
                Ok((TypePlan::PathBuf, TypeSpec::Path))
            }
        }
        "written" => Ok((TypePlan::Written, TypeSpec::Written)),
        "verbosity" => Ok((TypePlan::Verbosity, TypeSpec::Enum(LogLevel::VARIANTS))),
        "color" => Ok((TypePlan::Color, TypeSpec::Enum(Color::VARIANTS))),
        "format" => Ok((TypePlan::Format, TypeSpec::Enum(Format::VARIANTS))),
        "custom" => {
            let raw_name = opt_str(table, "name")?.unwrap_or("custom");
            let name = if raw_name.is_empty() || raw_name == "value" {
                "custom"
            } else {
                arena.alloc_str(raw_name)
            };
            let parser_id = arena.alloc_str(req_str(table, "parser")?);
            if parser_id.is_empty() {
                return Err(schema_err("`custom` type requires a non-empty `parser` id"));
            }
            Ok((TypePlan::Custom { name, parser_id }, TypeSpec::Custom(name)))
        }
        "optional" => {
            let inner = table
                .get("inner")
                .ok_or_else(|| schema_err("`optional` type requires `inner`"))?;
            let (plan, spec) = parse_type(inner, arena)?;
            Ok((
                TypePlan::Optional(Box::new(plan)),
                TypeSpec::Optional(arena.alloc_box(spec)),
            ))
        }
        "secret" => {
            let inner = table
                .get("inner")
                .ok_or_else(|| schema_err("`secret` type requires `inner`"))?;
            let (plan, spec) = parse_type(inner, arena)?;
            Ok((
                TypePlan::Secret(Box::new(plan)),
                TypeSpec::Secret(arena.alloc_box(spec)),
            ))
        }
        "list" => {
            let inner = table
                .get("inner")
                .ok_or_else(|| schema_err("`list` type requires `inner`"))?;
            let (plan, spec) = parse_type(inner, arena)?;
            Ok((
                TypePlan::List(Box::new(plan)),
                TypeSpec::List(arena.alloc_box(spec)),
            ))
        }
        "map" => {
            let inner = table
                .get("inner")
                .ok_or_else(|| schema_err("`map` type requires `inner`"))?;
            let (plan, spec) = parse_type(inner, arena)?;
            let has_config_descendant = type_has_config_opt_in(&spec);
            Ok((
                TypePlan::Map {
                    inner: Box::new(plan),
                    has_config_descendant,
                },
                TypeSpec::Map(arena.alloc_box(spec)),
            ))
        }
        "tuple" => {
            let elems_entry = table
                .get("elems")
                .ok_or_else(|| schema_err("`tuple` type requires `elems`"))?;
            let list = expect_list(elems_entry, "elems")?;
            let mut plans = Vec::with_capacity(list.len());
            let mut specs = Vec::with_capacity(list.len());
            for elem in list {
                let (p, s) = parse_type(elem, arena)?;
                plans.push(p);
                specs.push(s);
            }
            Ok((
                TypePlan::Tuple(plans),
                TypeSpec::Tuple(arena.alloc_slice(specs)),
            ))
        }
        "enum" => {
            let vars_entry = table
                .get("variants")
                .ok_or_else(|| schema_err("`enum` type requires `variants`"))?;
            let list = expect_list(vars_entry, "variants")?;
            let enum_validators = parse_validators(table, arena)?;
            let mut plans = Vec::with_capacity(list.len());
            let mut specs = Vec::with_capacity(list.len());
            for v in list {
                let vtable = expect_object(v, "variant")?;
                let vname = arena.alloc_str(req_str(vtable, "name")?);
                let vdoc = arena.alloc_str(opt_str(vtable, "doc")?.unwrap_or(""));
                let vdeprecated = parse_deprecated(vtable.get("deprecated"), arena)?;
                let vvalidators = parse_validators(vtable, arena)?;
                let vconstraints = arena.alloc_slice(parse_constraints(vtable.get("constraints"))?);
                let (payload_plan, payload_spec) = match vtable.get("payload") {
                    None
                    | Some(Entry {
                        node: Node::Scalar(Scalar::Null),
                        ..
                    }) => (None, None),
                    Some(p) => {
                        let (pp, ps) = parse_type(p, arena)?;
                        (Some(pp), Some(arena.alloc_box(ps)))
                    }
                };
                if !vconstraints.is_empty() {
                    let Some(ps) = payload_spec else {
                        return Err(schema_err(format!(
                            "unit enum variant `{vname}` cannot declare `constraints`"
                        )));
                    };
                    let probe_field = FieldSpec {
                        name: vname,
                        long: "variant-payload",
                        type_spec: *ps,
                        constraints: vconstraints,
                        ..FieldSpec::PLACEHOLDER
                    };
                    let mut probe_arena = SchemaArena::new();
                    let probe_fields = probe_arena.alloc_slice(vec![probe_field]);
                    let probe = CommandSpec {
                        name: "variant",
                        version: None,
                        about: "",
                        before_help: "",
                        after_help: "",
                        env_prefix: EnvPrefix::Disabled,
                        strict_env: false,
                        discover: Discover::NONE,
                        config_names: &[],
                        interactive: false,
                        overrides: OverrideSyntax::Flag,
                        meta: MetaConfig::DEFAULT,
                        redacted: DEFAULT_REDACTED,
                        no_cli: true,
                        no_config: false,
                        no_env: true,
                        remaps: &[],
                        fields: probe_fields,
                        subcommands: &[],
                        subcommand_required: false,
                    };
                    validate_command_spec(&probe)?;
                }
                let has_config_descendant = payload_spec.is_some_and(type_has_config_opt_in);
                plans.push(VariantPlan {
                    name: vname,
                    payload: payload_plan,
                    has_config_descendant,
                    constraints: vconstraints,
                    validators: vvalidators,
                });
                specs.push(VariantSpec {
                    name: vname,
                    doc: vdoc,
                    payload: payload_spec,
                    deprecated: vdeprecated,
                });
            }
            let allocated = arena.alloc_slice(specs);
            Ok((
                TypePlan::Enum {
                    variants: plans,
                    spec: allocated,
                    validators: enum_validators,
                },
                TypeSpec::Enum(allocated),
            ))
        }
        "struct" => {
            let scope = parse_scope(table, false, arena)?;
            if !scope.remaps_spec.is_empty() {
                return Err(schema_err(
                    "`remaps` are only supported on root commands and subcommands, \
                     not on nested structs; declare the remap on the enclosing command \
                     or subcommand instead",
                ));
            }
            let fields_spec = scope.fields_spec;
            Ok((TypePlan::Struct(scope), TypeSpec::Struct(fields_spec)))
        }
        other => Err(schema_err(format!("unknown type kind `{other}`"))),
    }
}

fn parse_env_prefix(entry: Option<&Entry>, arena: &mut SchemaArena) -> Result<EnvPrefix, Error> {
    let Some(entry) = entry else {
        return Ok(EnvPrefix::Auto);
    };
    if matches!(entry.node, Node::Scalar(Scalar::Null)) {
        return Ok(EnvPrefix::Auto);
    }
    let table = expect_object(entry, "env_prefix")?;
    match req_str(table, "mode")? {
        "auto" => Ok(EnvPrefix::Auto),
        "disabled" => Ok(EnvPrefix::Disabled),
        "custom" => {
            let val = req_str(table, "value")?;
            if val.is_empty() {
                return Err(schema_err("`env_prefix` custom value must not be empty"));
            }
            Ok(EnvPrefix::Custom(arena.alloc_str(val)))
        }
        other => Err(schema_err(format!("unknown `env_prefix` mode `{other}`"))),
    }
}

fn parse_discover(entry: Option<&Entry>, arena: &mut SchemaArena) -> Result<Discover, Error> {
    let Some(entry) = entry else {
        return Ok(Discover::NONE);
    };
    if matches!(entry.node, Node::Scalar(Scalar::Null)) {
        return Ok(Discover::NONE);
    }
    let table = expect_object(entry, "discover")?;
    let stop_at_vec = parse_str_list(table.get("stop_at"), arena)?;
    let stop_at = arena.alloc_slice(stop_at_vec);
    Ok(Discover {
        system: opt_bool(table, "system")?.unwrap_or(false),
        user: opt_bool(table, "user")?.unwrap_or(false),
        walk_up: opt_bool(table, "walk_up")?.unwrap_or(false),
        local: opt_bool(table, "local")?.unwrap_or(false),
        stop_at,
    })
}

fn parse_config_names(
    table: &Table,
    arena: &mut SchemaArena,
) -> Result<&'static [&'static str], Error> {
    let has_single = table
        .get("config_name")
        .is_some_and(|e| !matches!(e.node, Node::Scalar(Scalar::Null)));
    let has_multi = table
        .get("config_names")
        .is_some_and(|e| !matches!(e.node, Node::Scalar(Scalar::Null)));
    if has_single && has_multi {
        return Err(schema_err(
            "cannot specify both `config_name` and `config_names`",
        ));
    }
    if let Some(entry) = table.get("config_names")
        && !matches!(entry.node, Node::Scalar(Scalar::Null))
    {
        let names = parse_str_list(Some(entry), arena)?;
        return Ok(arena.alloc_slice(names));
    }
    if let Some(entry) = table.get("config_name")
        && !matches!(entry.node, Node::Scalar(Scalar::Null))
    {
        match &entry.node {
            Node::Scalar(Scalar::String(s)) => {
                let s = arena.alloc_str(s);
                return Ok(arena.alloc_slice(vec![s]));
            }
            Node::List(_) => {
                let names = parse_str_list(Some(entry), arena)?;
                return Ok(arena.alloc_slice(names));
            }
            _ => {
                return Err(schema_err(
                    "`config_name` must be a string or array of strings",
                ));
            }
        }
    }
    Ok(&[])
}

fn parse_overrides(raw: Option<&str>) -> Result<OverrideSyntax, Error> {
    match raw {
        None | Some("flag") => Ok(OverrideSyntax::Flag),
        Some("bare") => Ok(OverrideSyntax::Bare),
        Some("both") => Ok(OverrideSyntax::Both),
        Some(other) => Err(schema_err(format!(
            "unknown `overrides` value `{other}` (expected `flag`, `bare`, or `both`)"
        ))),
    }
}

enum MetaFlagSpec {
    Default,
    Disabled,
    Renamed(String),
}

fn parse_meta_flag(table: &Table, key: &str) -> Result<MetaFlagSpec, Error> {
    let Some(entry) = table.get(key) else {
        return Ok(MetaFlagSpec::Default);
    };
    match &entry.node {
        Node::Scalar(Scalar::Null) | Node::Scalar(Scalar::Bool(true)) => Ok(MetaFlagSpec::Default),
        Node::Scalar(Scalar::Bool(false)) => Ok(MetaFlagSpec::Disabled),
        Node::Scalar(Scalar::String(s)) => {
            validate_flag_name(s, key)?;
            Ok(MetaFlagSpec::Renamed(s.clone()))
        }
        _ => Err(schema_err(format!(
            "`meta.{key}` must be a string, `false`, or `true`"
        ))),
    }
}

fn parse_meta(
    entry: Option<&Entry>,
    root_interactive: bool,
    arena: &mut SchemaArena,
) -> Result<MetaConfig, Error> {
    let empty = Table::new();
    let table = match entry {
        None
        | Some(Entry {
            node: Node::Scalar(Scalar::Null),
            ..
        }) => &empty,
        Some(e) => expect_object(e, "meta")?,
    };

    let prefix: Option<String> = match table.get("prefix") {
        None
        | Some(Entry {
            node: Node::Scalar(Scalar::Null),
            ..
        }) => None,
        Some(Entry {
            node: Node::Scalar(Scalar::Bool(true)),
            ..
        }) => Some("clic".to_owned()),
        Some(Entry {
            node: Node::Scalar(Scalar::Bool(false)),
            ..
        }) => None,
        Some(Entry {
            node: Node::Scalar(Scalar::String(s)),
            ..
        }) => {
            let trimmed = s.trim_end_matches('-');
            validate_flag_name(trimmed, "meta.prefix")?;
            Some(trimmed.to_owned())
        }
        _ => return Err(schema_err("`meta.prefix` must be a string or boolean")),
    };

    let prefixed = |base: &'static str, arena: &mut SchemaArena| -> &'static str {
        match &prefix {
            Some(p) => arena.alloc_str(&format!("{p}-{base}")),
            None => base,
        }
    };

    let help = match table.get("help") {
        None
        | Some(Entry {
            node: Node::Scalar(Scalar::Null),
            ..
        }) => "help",
        Some(Entry {
            node: Node::Scalar(Scalar::Bool(false)),
            ..
        }) => {
            return Err(schema_err(
                "`meta.help` cannot be disabled; rename it instead",
            ));
        }
        Some(Entry {
            node: Node::Scalar(Scalar::String(s)),
            ..
        }) => {
            validate_flag_name(s, "meta.help")?;
            arena.alloc_str(s)
        }
        _ => return Err(schema_err("`meta.help` must be a flag name string")),
    };
    let version = match table.get("version") {
        None
        | Some(Entry {
            node: Node::Scalar(Scalar::Null),
            ..
        }) => "version",
        Some(Entry {
            node: Node::Scalar(Scalar::Bool(false)),
            ..
        }) => {
            return Err(schema_err(
                "`meta.version` is controlled by command `version`; rename it instead",
            ));
        }
        Some(Entry {
            node: Node::Scalar(Scalar::String(s)),
            ..
        }) => {
            validate_flag_name(s, "meta.version")?;
            arena.alloc_str(s)
        }
        _ => return Err(schema_err("`meta.version` must be a flag name string")),
    };

    let short_help = opt_bool(table, "short_help")?.unwrap_or(true);
    let short_version = opt_bool(table, "short_version")?.unwrap_or(true);
    let short_config = opt_bool(table, "short_config")?.unwrap_or(true);

    let config = match parse_meta_flag(table, "config")? {
        MetaFlagSpec::Default => Some("config"),
        MetaFlagSpec::Disabled => None,
        MetaFlagSpec::Renamed(s) => Some(arena.alloc_str(&s)),
    };
    let no_config = match parse_meta_flag(table, "no_config")? {
        MetaFlagSpec::Default => Some(prefixed("no-config", arena)),
        MetaFlagSpec::Disabled => None,
        MetaFlagSpec::Renamed(s) => Some(arena.alloc_str(&s)),
    };
    let unset = match parse_meta_flag(table, "unset")? {
        MetaFlagSpec::Default => Some(prefixed("unset", arena)),
        MetaFlagSpec::Disabled => None,
        MetaFlagSpec::Renamed(s) => Some(arena.alloc_str(&s)),
    };

    let interactive_spec = parse_meta_flag(table, "interactive")?;
    let no_interactive_spec = parse_meta_flag(table, "no_interactive")?;
    let interactive = match &interactive_spec {
        MetaFlagSpec::Disabled => None,
        MetaFlagSpec::Renamed(s) => Some(arena.alloc_str(s)),
        MetaFlagSpec::Default => {
            if root_interactive || MetaConfig::DEFAULT.interactive.is_some() {
                Some(prefixed("interactive", arena))
            } else {
                None
            }
        }
    };
    let no_interactive = match &no_interactive_spec {
        MetaFlagSpec::Disabled => None,
        MetaFlagSpec::Renamed(s) => Some(arena.alloc_str(s)),
        MetaFlagSpec::Default => match &interactive_spec {
            MetaFlagSpec::Disabled => None,
            MetaFlagSpec::Renamed(i) => Some(arena.alloc_str(&format!("no-{i}"))),
            MetaFlagSpec::Default => {
                if root_interactive || MetaConfig::DEFAULT.no_interactive.is_some() {
                    Some(prefixed("no-interactive", arena))
                } else {
                    None
                }
            }
        },
    };

    let print_config_spec = parse_meta_flag(table, "print_config")?;
    let print_config_diff_spec = parse_meta_flag(table, "print_config_diff")?;
    let print_default_spec = parse_meta_flag(table, "print_default_config")?;
    let print_schema_spec = parse_meta_flag(table, "print_schema")?;
    let help_sub_spec = parse_meta_flag(table, "help_subcommand")?;
    let print_config = match &print_config_spec {
        MetaFlagSpec::Disabled => None,
        MetaFlagSpec::Renamed(s) => Some(arena.alloc_str(s)),
        MetaFlagSpec::Default => Some(prefixed("print-config", arena)),
    };
    let print_config_diff = match &print_config_diff_spec {
        MetaFlagSpec::Disabled => None,
        MetaFlagSpec::Renamed(s) => Some(arena.alloc_str(s)),
        MetaFlagSpec::Default => match &print_config_spec {
            MetaFlagSpec::Disabled => None,
            _ => Some(prefixed("print-config-diff", arena)),
        },
    };
    let print_default_config = match &print_default_spec {
        MetaFlagSpec::Disabled => None,
        MetaFlagSpec::Renamed(s) => Some(arena.alloc_str(s)),
        MetaFlagSpec::Default => match &print_config_spec {
            MetaFlagSpec::Disabled => None,
            _ => Some(prefixed("print-default-config", arena)),
        },
    };
    let print_schema = match &print_schema_spec {
        MetaFlagSpec::Disabled => None,
        MetaFlagSpec::Renamed(s) => Some(arena.alloc_str(s)),
        MetaFlagSpec::Default => Some(prefixed("print-schema", arena)),
    };
    let help_subcommand = match &help_sub_spec {
        MetaFlagSpec::Disabled => None,
        MetaFlagSpec::Renamed(s) => Some(arena.alloc_str(s)),
        MetaFlagSpec::Default => Some("help"),
    };

    let completions = match parse_meta_flag(table, "completions")? {
        MetaFlagSpec::Disabled => None,
        MetaFlagSpec::Renamed(s) => MetaConfig::DEFAULT.completions.map(|_| arena.alloc_str(&s)),
        MetaFlagSpec::Default => MetaConfig::DEFAULT
            .completions
            .map(|_| prefixed("completions", arena)),
    };

    Ok(MetaConfig {
        help,
        short_help,
        version,
        short_version,
        config,
        short_config,
        no_config,
        unset,
        interactive,
        no_interactive,
        print_config,
        print_config_diff,
        print_default_config,
        print_schema,
        completions,
        help_subcommand,
    })
}

fn parse_field_env(entry: Option<&Entry>, arena: &mut SchemaArena) -> Result<EnvBinding, Error> {
    let Some(entry) = entry else {
        return Ok(EnvBinding::Default);
    };
    if matches!(entry.node, Node::Scalar(Scalar::Null)) {
        return Ok(EnvBinding::Default);
    }
    let table = expect_object(entry, "env")?;
    match req_str(table, "mode")? {
        "default" => Ok(EnvBinding::Default),
        "disabled" => Ok(EnvBinding::Disabled),
        "custom" => {
            let val_entry = table
                .get("value")
                .ok_or_else(|| schema_err("`env` custom mode requires `value`"))?;
            match &val_entry.node {
                Node::Scalar(Scalar::String(val)) => {
                    if val.is_empty() {
                        return Err(schema_err("`env` custom name must not be empty"));
                    }
                    Ok(EnvBinding::Custom(arena.alloc_str(val)))
                }
                Node::List(_) => {
                    let names = parse_str_list(Some(val_entry), arena)?;
                    if names.is_empty() {
                        return Err(schema_err("`env` custom list must not be empty"));
                    }
                    if names.len() == 1 {
                        Ok(EnvBinding::Custom(names[0]))
                    } else {
                        Ok(EnvBinding::CustomList(arena.alloc_slice(names)))
                    }
                }
                _ => Err(schema_err(
                    "`env` custom `value` must be a string or array of strings",
                )),
            }
        }
        other => Err(schema_err(format!("unknown `env` mode `{other}`"))),
    }
}

fn parse_opt_in(table: &Table, primary: &str, alias: &str) -> Result<bool, Error> {
    Ok(opt_bool(table, primary)?.unwrap_or(false) || opt_bool(table, alias)?.unwrap_or(false))
}

fn parse_remaps(entry: Option<&Entry>, arena: &mut SchemaArena) -> Result<Vec<RemapSpec>, Error> {
    let Some(entry) = entry else {
        return Ok(Vec::new());
    };
    if matches!(entry.node, Node::Scalar(Scalar::Null)) {
        return Ok(Vec::new());
    }
    let list = expect_list(entry, "remaps")?;
    let mut out = Vec::with_capacity(list.len());
    for item in list {
        let rtable = expect_object(item, "remap")?;
        let from_raw = req_str(rtable, "from")?;
        let to_raw = req_str(rtable, "to")?;
        let (from_owned, _) =
            parse_remap_pattern_owned(from_raw, "remap `from`").map_err(schema_err)?;
        let (to_owned, _) = parse_remap_pattern_owned(to_raw, "remap `to`").map_err(schema_err)?;
        let short = match opt_str(rtable, "short")? {
            Some(s) => {
                let mut chars = s.chars();
                match (chars.next(), chars.next()) {
                    (Some(ch), None) if is_valid_short_flag(ch) => Some(ch),
                    _ => {
                        return Err(schema_err(format!(
                            "invalid `short` flag `{s}` on remap `{from_raw}` => `{to_raw}` (expected a printable ASCII character other than `-` or `=`)"
                        )));
                    }
                }
            }
            None => None,
        };
        let exclusive = opt_bool(rtable, "exclusive")?.unwrap_or(false);
        let hidden = opt_bool(rtable, "hidden")?.unwrap_or(false);
        let deprecated = parse_deprecated(rtable.get("deprecated"), arena)?;
        let from_segs: Vec<RemapSegment> = from_owned
            .into_iter()
            .map(|seg| match seg {
                OwnedRemapSeg::Literal(s) => RemapSegment::Literal(arena.alloc_str(&s)),
                OwnedRemapSeg::Capture(n) => RemapSegment::Capture(n),
            })
            .collect();
        let to_segs: Vec<RemapSegment> = to_owned
            .into_iter()
            .map(|seg| match seg {
                OwnedRemapSeg::Literal(s) => RemapSegment::Literal(arena.alloc_str(&s)),
                OwnedRemapSeg::Capture(n) => RemapSegment::Capture(n),
            })
            .collect();
        out.push(RemapSpec {
            from: arena.alloc_slice(from_segs),
            to: arena.alloc_slice(to_segs),
            short,
            exclusive,
            hidden,
            deprecated,
        });
    }
    Ok(out)
}

fn parse_source_rule(entry: Option<&Entry>) -> Result<SourceRule, Error> {
    let Some(entry) = entry else {
        return Ok(SourceRule::Any);
    };
    match &entry.node {
        Node::Scalar(Scalar::Null) => Ok(SourceRule::Any),
        Node::Scalar(Scalar::String(raw)) => match raw.as_str() {
            "any" => Ok(SourceRule::Any),
            "cli_only" => Ok(SourceRule::CliOnly),
            "config_only" => Ok(SourceRule::ConfigOnly),
            "env_only" => Ok(SourceRule::EnvOnly),
            "no_cli" => Ok(SourceRule::NoCli),
            "no_env" => Ok(SourceRule::NoEnv),
            "no_config" => Ok(SourceRule::NoConfig),
            other => Err(schema_err(format!("unknown `source` rule `{other}`"))),
        },
        Node::Table(table) => {
            let cli = opt_bool(table, "cli")?.unwrap_or(true);
            let config = opt_bool(table, "config")?.unwrap_or(true);
            let env = opt_bool(table, "env")?.unwrap_or(true);
            let prompt = opt_bool(table, "prompt")?.unwrap_or(true);
            Ok(SourceRule::from_flags(cli, config, env, prompt))
        }
        other => Err(schema_err(format!(
            "expected string or object for `source`, found {}",
            other.type_name()
        ))),
    }
}

fn parse_prompt_mode(
    entry: Option<&Entry>,
    arena: &mut SchemaArena,
) -> Result<(PromptMode, bool), Error> {
    let Some(entry) = entry else {
        return Ok((PromptMode::Inherit, false));
    };
    if matches!(entry.node, Node::Scalar(Scalar::Null)) {
        return Ok((PromptMode::Inherit, false));
    }
    let table = expect_object(entry, "prompt")?;
    let confirm = opt_bool(table, "confirm")?.unwrap_or(false);
    let mode = match req_str(table, "mode")? {
        "inherit" => PromptMode::Inherit,
        "never" => PromptMode::Never,
        "always" => PromptMode::Always(opt_str(table, "label")?.map(|s| arena.alloc_str(s))),
        other => return Err(schema_err(format!("unknown `prompt` mode `{other}`"))),
    };
    Ok((mode, confirm))
}

fn parse_constraints(entry: Option<&Entry>) -> Result<Vec<Constraint>, Error> {
    let Some(entry) = entry else {
        return Ok(Vec::new());
    };
    if matches!(entry.node, Node::Scalar(Scalar::Null)) {
        return Ok(Vec::new());
    }
    let list = expect_list(entry, "constraints")?;
    let mut out = Vec::with_capacity(list.len());
    for item in list {
        let ctable = expect_object(item, "constraint")?;
        match req_str(ctable, "kind")? {
            "min_int" => match req_int_or_uint(ctable, "value")? {
                IntOrUint::Signed(v) => out.push(Constraint::MinI128(v)),
                IntOrUint::Unsigned(v) => out.push(Constraint::MinU128(v)),
            },
            "max_int" => match req_int_or_uint(ctable, "value")? {
                IntOrUint::Signed(v) => out.push(Constraint::MaxI128(v)),
                IntOrUint::Unsigned(v) => out.push(Constraint::MaxU128(v)),
            },
            "min_uint" => out.push(Constraint::MinU128(req_u128(ctable, "value")?)),
            "max_uint" => out.push(Constraint::MaxU128(req_u128(ctable, "value")?)),
            "gt_int" => match req_int_or_uint(ctable, "value")? {
                IntOrUint::Signed(v) => out.push(Constraint::GtI128(v)),
                IntOrUint::Unsigned(v) => out.push(Constraint::GtU128(v)),
            },
            "lt_int" => match req_int_or_uint(ctable, "value")? {
                IntOrUint::Signed(v) => out.push(Constraint::LtI128(v)),
                IntOrUint::Unsigned(v) => out.push(Constraint::LtU128(v)),
            },
            "gt_uint" => out.push(Constraint::GtU128(req_u128(ctable, "value")?)),
            "lt_uint" => out.push(Constraint::LtU128(req_u128(ctable, "value")?)),
            "min_float" => out.push(Constraint::MinF64(req_f64(ctable, "value")?)),
            "max_float" => out.push(Constraint::MaxF64(req_f64(ctable, "value")?)),
            "gt_float" => out.push(Constraint::GtF64(req_f64(ctable, "value")?)),
            "lt_float" => out.push(Constraint::LtF64(req_f64(ctable, "value")?)),
            "non_empty" => out.push(Constraint::NonEmpty),
            "min_len" => out.push(Constraint::MinLen(req_usize(ctable, "value")?)),
            "max_len" => out.push(Constraint::MaxLen(req_usize(ctable, "value")?)),
            "unique" => out.push(Constraint::Unique),
            other => return Err(schema_err(format!("unknown constraint kind `{other}`"))),
        }
    }
    Ok(out)
}

fn parse_deprecated(
    entry: Option<&Entry>,
    arena: &mut SchemaArena,
) -> Result<Option<&'static str>, Error> {
    let Some(entry) = entry else {
        return Ok(None);
    };
    match &entry.node {
        Node::Scalar(Scalar::Null) | Node::Scalar(Scalar::Bool(false)) => Ok(None),
        Node::Scalar(Scalar::Bool(true)) => Ok(Some("")),
        Node::Scalar(Scalar::String(s)) => Ok(Some(arena.alloc_str(s))),
        other => Err(schema_err(format!(
            "expected boolean or string for `deprecated`, found {}",
            other.type_name()
        ))),
    }
}

fn parse_validators(table: &Table, arena: &mut SchemaArena) -> Result<Vec<&'static str>, Error> {
    let mut ids = Vec::new();
    if let Some(single) = opt_str(table, "validator")? {
        if single.is_empty() {
            return Err(schema_err("`validator` id must not be empty"));
        }
        ids.push(arena.alloc_str(single));
    }
    for id in parse_str_list(table.get("validators"), arena)? {
        if id.is_empty() {
            return Err(schema_err("`validators` entries must not be empty"));
        }
        ids.push(id);
    }
    Ok(ids)
}

fn parse_scope_validators(
    table: &Table,
    arena: &mut SchemaArena,
) -> Result<Vec<ScopeValidator>, Error> {
    let mut out = Vec::new();
    if let Some(single) = opt_str(table, "validator")? {
        if single.is_empty() {
            return Err(schema_err("`validator` id must not be empty"));
        }
        out.push(ScopeValidator {
            id: arena.alloc_str(single),
            fields: None,
        });
    }
    let Some(entry) = table.get("validators") else {
        return Ok(out);
    };
    if matches!(entry.node, Node::Scalar(Scalar::Null)) {
        return Ok(out);
    }
    let list = expect_list(entry, "validators")?;
    for item in list {
        match &item.node {
            Node::Scalar(Scalar::String(s)) => {
                if s.is_empty() {
                    return Err(schema_err("`validators` entries must not be empty"));
                }
                out.push(ScopeValidator {
                    id: arena.alloc_str(s),
                    fields: None,
                });
            }
            Node::Table(vtable) => {
                let id = req_str(vtable, "id")?;
                if id.is_empty() {
                    return Err(schema_err("`validators` entry `id` must not be empty"));
                }
                let fields = match vtable.get("fields") {
                    None
                    | Some(Entry {
                        node: Node::Scalar(Scalar::Null),
                        ..
                    }) => None,
                    Some(fentry) => {
                        let list = parse_str_list(Some(fentry), arena)?;
                        Some(arena.alloc_slice(list))
                    }
                };
                out.push(ScopeValidator {
                    id: arena.alloc_str(id),
                    fields,
                });
            }
            other => {
                return Err(schema_err(format!(
                    "expected string or object inside `validators`, found {}",
                    other.type_name()
                )));
            }
        }
    }
    Ok(out)
}

fn parse_str_list(
    entry: Option<&Entry>,
    arena: &mut SchemaArena,
) -> Result<Vec<&'static str>, Error> {
    let Some(entry) = entry else {
        return Ok(Vec::new());
    };
    if matches!(entry.node, Node::Scalar(Scalar::Null)) {
        return Ok(Vec::new());
    }
    let list = expect_list(entry, "string list")?;
    let mut out = Vec::with_capacity(list.len());
    for item in list {
        match &item.node {
            Node::Scalar(Scalar::String(s)) => out.push(arena.alloc_str(s)),
            _ => return Err(schema_err("expected string inside string list")),
        }
    }
    Ok(out)
}

fn validate_flag_name(val: &str, name: &str) -> Result<(), Error> {
    if val.is_empty()
        || val.starts_with('-')
        || val.contains('=')
        || val.chars().any(char::is_whitespace)
    {
        return Err(schema_err(format!(
            "`{name}` must be a non-empty flag name without leading `-`, `=`, or whitespace"
        )));
    }
    Ok(())
}

fn format_json_default_display(val: &JsonVal) -> Option<String> {
    match val {
        JsonVal::Null => None,
        JsonVal::Bool(b) => Some(b.to_string()),
        JsonVal::Int(v) => Some(v.to_string()),
        JsonVal::Uint(v) => Some(v.to_string()),
        JsonVal::Float(v) => Some(v.to_string()),
        JsonVal::String(s) => Some(s.clone()),
        JsonVal::Array(a) if a.is_empty() => Some("[]".to_owned()),
        JsonVal::Object(o) if o.is_empty() => Some("{}".to_owned()),
        other => Some(other.to_json_string()),
    }
}

/// Converts a parsed JSON [`Node`] directly into an owned [`JsonVal`].
pub fn node_to_json(node: &Node) -> JsonVal {
    match node {
        Node::Scalar(Scalar::Null) => JsonVal::Null,
        Node::Scalar(Scalar::Bool(b)) => JsonVal::Bool(*b),
        Node::Scalar(Scalar::Int(v)) => JsonVal::Int(*v),
        Node::Scalar(Scalar::Uint(v)) => JsonVal::Uint(*v),
        Node::Scalar(Scalar::Float(v)) => JsonVal::Float(*v),
        Node::Scalar(Scalar::String(s)) => JsonVal::String(s.clone()),
        Node::Scalar(Scalar::OsString(s)) => JsonVal::String(s.to_string_lossy().into_owned()),
        Node::Typed { value, .. } => JsonVal::String(value.clone()),
        Node::List(items) => JsonVal::Array(items.iter().map(|e| node_to_json(&e.node)).collect()),
        Node::Table(map) => JsonVal::Object(
            map.iter()
                .map(|(k, e)| (k.clone(), node_to_json(&e.node)))
                .collect(),
        ),
        _ => JsonVal::Null,
    }
}

pub fn expect_object<'a>(entry: &'a Entry, label: &str) -> Result<&'a Table, Error> {
    match &entry.node {
        Node::Table(t) => Ok(t),
        other => Err(schema_err(format!(
            "expected JSON object for `{label}`, found {}",
            other.type_name()
        ))),
    }
}

pub fn expect_list<'a>(entry: &'a Entry, label: &str) -> Result<&'a [Entry], Error> {
    match &entry.node {
        Node::List(l) => Ok(l.as_slice()),
        other => Err(schema_err(format!(
            "expected JSON array for `{label}`, found {}",
            other.type_name()
        ))),
    }
}

pub fn req_str<'a>(table: &'a Table, key: &str) -> Result<&'a str, Error> {
    opt_str(table, key)?.ok_or_else(|| schema_err(format!("missing required string key `{key}`")))
}

pub fn opt_str<'a>(table: &'a Table, key: &str) -> Result<Option<&'a str>, Error> {
    let Some(entry) = table.get(key) else {
        return Ok(None);
    };
    match &entry.node {
        Node::Scalar(Scalar::Null) => Ok(None),
        Node::Scalar(Scalar::String(s)) => Ok(Some(s.as_str())),
        other => Err(schema_err(format!(
            "expected string for `{key}`, found {}",
            other.type_name()
        ))),
    }
}

pub fn opt_bool(table: &Table, key: &str) -> Result<Option<bool>, Error> {
    let Some(entry) = table.get(key) else {
        return Ok(None);
    };
    match &entry.node {
        Node::Scalar(Scalar::Null) => Ok(None),
        Node::Scalar(Scalar::Bool(b)) => Ok(Some(*b)),
        other => Err(schema_err(format!(
            "expected bool for `{key}`, found {}",
            other.type_name()
        ))),
    }
}

enum IntOrUint {
    Signed(i128),
    Unsigned(u128),
}

fn req_int_or_uint(table: &Table, key: &str) -> Result<IntOrUint, Error> {
    let entry = table
        .get(key)
        .ok_or_else(|| schema_err(format!("missing integer key `{key}`")))?;
    match &entry.node {
        Node::Scalar(Scalar::Int(v)) => Ok(IntOrUint::Signed(*v)),
        Node::Scalar(Scalar::Uint(v)) => match i128::try_from(*v) {
            Ok(signed) => Ok(IntOrUint::Signed(signed)),
            Err(_) => Ok(IntOrUint::Unsigned(*v)),
        },
        other => Err(schema_err(format!(
            "expected integer for `{key}`, found {}",
            other.type_name()
        ))),
    }
}

fn req_u128(table: &Table, key: &str) -> Result<u128, Error> {
    let entry = table
        .get(key)
        .ok_or_else(|| schema_err(format!("missing unsigned integer key `{key}`")))?;
    match &entry.node {
        Node::Scalar(Scalar::Uint(v)) => Ok(*v),
        Node::Scalar(Scalar::Int(v)) => u128::try_from(*v)
            .map_err(|_| schema_err(format!("integer `{key}` must be non-negative"))),
        other => Err(schema_err(format!(
            "expected unsigned integer for `{key}`, found {}",
            other.type_name()
        ))),
    }
}

pub fn opt_usize(table: &Table, key: &str) -> Result<Option<usize>, Error> {
    let Some(entry) = table.get(key) else {
        return Ok(None);
    };
    if matches!(entry.node, Node::Scalar(Scalar::Null)) {
        return Ok(None);
    }
    req_usize(table, key).map(Some)
}

fn req_usize(table: &Table, key: &str) -> Result<usize, Error> {
    let val = req_u128(table, key)?;
    usize::try_from(val).map_err(|_| schema_err(format!("length bound `{key}` out of usize range")))
}

fn req_f64(table: &Table, key: &str) -> Result<f64, Error> {
    let entry = table
        .get(key)
        .ok_or_else(|| schema_err(format!("missing float key `{key}`")))?;
    match &entry.node {
        Node::Scalar(Scalar::Float(v)) if v.is_finite() => Ok(*v),
        Node::Scalar(Scalar::Int(v)) => Ok(*v as f64),
        Node::Scalar(Scalar::Uint(v)) => Ok(*v as f64),
        other => Err(schema_err(format!(
            "expected finite number for `{key}`, found {}",
            other.type_name()
        ))),
    }
}

fn validate_pack_default(field_name: &str, kind: PackKind, val: &JsonVal) -> Result<(), Error> {
    let variants = match kind {
        PackKind::Verbosity => LogLevel::VARIANTS,
        PackKind::Color => Color::VARIANTS,
        PackKind::Format => Format::VARIANTS,
    };
    match val {
        JsonVal::String(s) if variants.iter().any(|v| v.name == s) => Ok(()),
        _ => Err(schema_err(format!(
            "invalid default value for pack field `{field_name}`"
        ))),
    }
}

pub fn int_fits_kind(kind: IntKind, val: &JsonVal) -> bool {
    match val {
        JsonVal::Int(v) => match kind {
            IntKind::I8 => i8::try_from(*v).is_ok(),
            IntKind::I16 => i16::try_from(*v).is_ok(),
            IntKind::I32 => i32::try_from(*v).is_ok(),
            IntKind::I64 => i64::try_from(*v).is_ok(),
            IntKind::I128 => true,
            IntKind::Isize => isize::try_from(*v).is_ok(),
            IntKind::U8 => u8::try_from(*v).is_ok(),
            IntKind::U16 => u16::try_from(*v).is_ok(),
            IntKind::U32 => u32::try_from(*v).is_ok(),
            IntKind::U64 => u64::try_from(*v).is_ok(),
            IntKind::U128 => u128::try_from(*v).is_ok(),
            IntKind::Usize => usize::try_from(*v).is_ok(),
        },
        JsonVal::Uint(v) => match kind {
            IntKind::I8 => i8::try_from(*v).is_ok(),
            IntKind::I16 => i16::try_from(*v).is_ok(),
            IntKind::I32 => i32::try_from(*v).is_ok(),
            IntKind::I64 => i64::try_from(*v).is_ok(),
            IntKind::I128 => i128::try_from(*v).is_ok(),
            IntKind::Isize => isize::try_from(*v).is_ok(),
            IntKind::U8 => u8::try_from(*v).is_ok(),
            IntKind::U16 => u16::try_from(*v).is_ok(),
            IntKind::U32 => u32::try_from(*v).is_ok(),
            IntKind::U64 => u64::try_from(*v).is_ok(),
            IntKind::U128 => true,
            IntKind::Usize => usize::try_from(*v).is_ok(),
        },
        _ => false,
    }
}

fn validate_int_default(field_name: &str, kind: IntKind, val: &JsonVal) -> Result<(), Error> {
    if int_fits_kind(kind, val) {
        Ok(())
    } else {
        Err(schema_err(format!(
            "invalid default value for `{field_name}`: expected {}",
            kind.label()
        )))
    }
}

fn validate_json_default(field_name: &str, ty: &TypePlan, val: &JsonVal) -> Result<(), Error> {
    match ty {
        TypePlan::Optional(inner) => {
            if matches!(val, JsonVal::Null) {
                Ok(())
            } else {
                validate_json_default(field_name, inner, val)
            }
        }
        TypePlan::Secret(inner) => validate_json_default(field_name, inner, val),
        TypePlan::Bool => match val {
            JsonVal::Bool(_) => Ok(()),
            _ => Err(schema_err(format!(
                "invalid default value for `{field_name}`: expected bool"
            ))),
        },
        TypePlan::Int(kind) => validate_int_default(field_name, *kind, val),
        TypePlan::Float(_) => match val {
            JsonVal::Float(v) if v.is_finite() => Ok(()),
            JsonVal::Int(_) | JsonVal::Uint(_) => Ok(()),
            JsonVal::String(s) if parse_non_finite_float_str(s).is_some() => Ok(()),
            _ => Err(schema_err(format!(
                "invalid default value for `{field_name}`: expected number or NaN/Infinity/-Infinity"
            ))),
        },
        TypePlan::Char => match val {
            JsonVal::String(s) if s.chars().count() == 1 => Ok(()),
            _ => Err(schema_err(format!(
                "invalid default value for `{field_name}`: expected single-character string"
            ))),
        },
        TypePlan::String | TypePlan::Path | TypePlan::PathBuf => match val {
            JsonVal::String(_) => Ok(()),
            _ => Err(schema_err(format!(
                "invalid default value for `{field_name}`: expected string"
            ))),
        },
        TypePlan::Written => match val {
            JsonVal::String(_) => Ok(()),
            JsonVal::Object(entries) => {
                let has_text = entries
                    .iter()
                    .any(|(k, v)| k == "text" && matches!(v, JsonVal::String(_)));
                let valid_folder = entries
                    .iter()
                    .all(|(k, v)| k != "folder" || matches!(v, JsonVal::Null | JsonVal::String(_)));
                if has_text && valid_folder {
                    Ok(())
                } else {
                    Err(schema_err(format!(
                        "invalid default value for `{field_name}`: expected written string or {{text, folder}}"
                    )))
                }
            }
            _ => Err(schema_err(format!(
                "invalid default value for `{field_name}`: expected written value"
            ))),
        },
        TypePlan::Verbosity => validate_pack_default(field_name, PackKind::Verbosity, val),
        TypePlan::Color => validate_pack_default(field_name, PackKind::Color, val),
        TypePlan::Format => validate_pack_default(field_name, PackKind::Format, val),
        TypePlan::Custom { .. } => Ok(()),
        TypePlan::List(inner) => match val {
            JsonVal::Array(items) => {
                for item in items {
                    validate_json_default(field_name, inner, item)?;
                }
                Ok(())
            }
            _ => Err(schema_err(format!(
                "invalid default value for `{field_name}`: expected array"
            ))),
        },
        TypePlan::Map { inner, .. } => match val {
            JsonVal::Object(entries) => {
                for (_, item) in entries {
                    validate_json_default(field_name, inner, item)?;
                }
                Ok(())
            }
            _ => Err(schema_err(format!(
                "invalid default value for `{field_name}`: expected object"
            ))),
        },
        TypePlan::Tuple(elems) => match val {
            JsonVal::Array(items) if items.len() == elems.len() => {
                for (elem_ty, item) in elems.iter().zip(items.iter()) {
                    validate_json_default(field_name, elem_ty, item)?;
                }
                Ok(())
            }
            _ => Err(schema_err(format!(
                "invalid default value for `{field_name}`: expected tuple of length {}",
                elems.len()
            ))),
        },
        TypePlan::Enum { variants, .. } => match val {
            JsonVal::String(s) => {
                if variants.iter().any(|v| v.name == s && v.payload.is_none()) {
                    Ok(())
                } else {
                    Err(schema_err(format!(
                        "invalid default value `{s}` for enum field `{field_name}`"
                    )))
                }
            }
            JsonVal::Object(entries) => {
                let vname = entries.iter().find_map(|(k, v)| match (k.as_str(), v) {
                    ("variant", JsonVal::String(s)) => Some(s.as_str()),
                    _ => None,
                });
                let vval = entries
                    .iter()
                    .find_map(|(k, v)| (k == "value").then_some(v));
                if let (Some(name), Some(payload_val)) = (vname, vval)
                    && let Some(variant) = variants.iter().find(|v| v.name == name)
                    && let Some(ref payload_ty) = variant.payload
                {
                    return validate_json_default(field_name, payload_ty, payload_val);
                }
                Err(schema_err(format!(
                    "invalid default value for enum field `{field_name}`"
                )))
            }
            _ => Err(schema_err(format!(
                "invalid default value for enum field `{field_name}`"
            ))),
        },
        TypePlan::Struct(scope) => match val {
            JsonVal::Object(entries) => {
                for (k, v) in entries {
                    for item in &scope.items {
                        match item {
                            ScopeItem::Field(f) if f.name == k => {
                                validate_json_default(k, &f.ty, v)?;
                            }
                            ScopeItem::Pack {
                                field_name: pname,
                                kind,
                                ..
                            } if pname == k => {
                                validate_pack_default(pname, *kind, v)?;
                            }
                            _ => {}
                        }
                    }
                }
                Ok(())
            }
            _ => Err(schema_err(format!(
                "invalid default value for struct field `{field_name}`: expected object"
            ))),
        },
    }
}

/// Parses the RFC-8259-safe string encoding for non-finite IEEE 754 floats
/// exchanged across `clic-ffi` (`"NaN"`, `"Infinity"`, `"-Infinity"`).
pub fn parse_non_finite_float_str(raw: &str) -> Option<f64> {
    match raw {
        "NaN" => Some(f64::NAN),
        "Infinity" => Some(f64::INFINITY),
        "-Infinity" => Some(f64::NEG_INFINITY),
        _ => None,
    }
}

/// Normalizes an FFI JSON default value into `clic`'s canonical tree shape
/// (converting `{"variant": k, "value": v}` enums into `{k: v}` and `Written`
/// objects into their raw text), returning `None` if the value contains
/// secrets, non-finite floats, or `null` at the root.
fn default_val_for_tree(ty: &TypePlan, val: &JsonVal) -> Option<JsonVal> {
    match ty {
        TypePlan::Optional(inner) => {
            if matches!(val, JsonVal::Null) {
                None
            } else {
                default_val_for_tree(inner, val)
            }
        }
        TypePlan::Secret(_) => None,
        TypePlan::Custom { .. } => match val {
            JsonVal::String(s) => Some(JsonVal::String(s.clone())),
            _ => None,
        },
        TypePlan::Float(_) => match val {
            JsonVal::Float(v) if v.is_finite() => Some(JsonVal::Float(*v)),
            JsonVal::Int(v) => Some(JsonVal::Int(*v)),
            JsonVal::Uint(v) => Some(JsonVal::Uint(*v)),
            _ => None,
        },
        TypePlan::Written => match val {
            JsonVal::String(s) => Some(JsonVal::String(s.clone())),
            JsonVal::Object(entries) => entries.iter().find_map(|(k, v)| match (k.as_str(), v) {
                ("text", JsonVal::String(s)) => Some(JsonVal::String(s.clone())),
                _ => None,
            }),
            _ => None,
        },
        TypePlan::List(inner) => match val {
            JsonVal::Array(items) => {
                let mut out = Vec::with_capacity(items.len());
                for item in items {
                    out.push(default_val_for_tree(inner, item)?);
                }
                Some(JsonVal::Array(out))
            }
            _ => None,
        },
        TypePlan::Map { inner, .. } => match val {
            JsonVal::Object(entries) => {
                let mut out = Vec::with_capacity(entries.len());
                for (k, v) in entries {
                    out.push((k.clone(), default_val_for_tree(inner, v)?));
                }
                Some(JsonVal::Object(out))
            }
            _ => None,
        },
        TypePlan::Tuple(elems) => match val {
            JsonVal::Array(items) if items.len() == elems.len() => {
                let mut out = Vec::with_capacity(items.len());
                for (elem_ty, item) in elems.iter().zip(items.iter()) {
                    out.push(default_val_for_tree(elem_ty, item)?);
                }
                Some(JsonVal::Array(out))
            }
            _ => None,
        },
        TypePlan::Enum { variants, .. } => match val {
            JsonVal::String(s) => Some(JsonVal::String(s.clone())),
            JsonVal::Object(entries) => {
                let vname = entries.iter().find_map(|(k, v)| match (k.as_str(), v) {
                    ("variant", JsonVal::String(s)) => Some(s.as_str()),
                    _ => None,
                })?;
                let vval = entries
                    .iter()
                    .find_map(|(k, v)| (k == "value").then_some(v))?;
                let variant = variants.iter().find(|v| v.name == vname)?;
                let payload_ty = variant.payload.as_ref()?;
                let normalized = default_val_for_tree(payload_ty, vval)?;
                Some(JsonVal::Object(vec![(vname.to_owned(), normalized)]))
            }
            _ => None,
        },
        TypePlan::Struct(scope) => match val {
            JsonVal::Object(entries) => {
                let mut out = Vec::with_capacity(entries.len());
                for (k, v) in entries {
                    for item in &scope.items {
                        match item {
                            ScopeItem::Field(f) if f.name == k => {
                                if let Some(norm) = default_val_for_tree(&f.ty, v) {
                                    out.push((k.clone(), norm));
                                }
                            }
                            ScopeItem::Pack { field_name, .. } if field_name == k => {
                                out.push((k.clone(), v.clone()));
                            }
                            _ => {}
                        }
                    }
                }
                Some(JsonVal::Object(out))
            }
            _ => None,
        },
        _ => Some(val.clone()),
    }
}

pub fn schema_err(message: impl Into<String>) -> Error {
    Error::from_issue(Issue::new(ErrorKind::Usage, message))
}
