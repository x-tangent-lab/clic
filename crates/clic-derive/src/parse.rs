//! Zero-dependency `proc_macro` parser for `#[derive(Clic)]` structs, enums,
//! doc comments, and `#[clic(...)]` attributes.

use proc_macro::{Delimiter, Group, Literal, Punct, Spacing, Span, TokenStream, TokenTree};

/// Span-anchored derive error rendered as `compile_error!(...)`.
pub struct DeriveError {
    pub span: Span,
    pub message: String,
}

impl DeriveError {
    pub fn new(span: Span, message: impl Into<String>) -> Self {
        Self {
            span,
            message: message.into(),
        }
    }
}

pub enum Item {
    Struct(Box<StructItem>),
    Enum(EnumItem),
}

pub struct StructItem {
    pub ident: String,
    pub span: Span,
    pub doc: String,
    pub attrs: ContainerAttrs,
    pub body: StructBody,
}

pub enum StructBody {
    Named(Vec<FieldDef>),
    Newtype(Box<FieldDef>),
}

pub struct EnumItem {
    pub ident: String,
    pub validators: Vec<Vec<TokenTree>>,
    pub variants: Vec<VariantDef>,
}

pub struct VariantDef {
    pub ident: String,
    pub span: Span,
    pub cli_name: String,
    pub config_key: String,
    pub doc: String,
    pub before_help: Option<String>,
    pub after_help: Option<String>,
    pub hidden: bool,
    pub aliases: Vec<String>,
    pub hidden_aliases: Vec<String>,
    pub is_default: bool,
    pub is_external: bool,
    pub deprecated: Option<String>,
    pub validators: Vec<Vec<TokenTree>>,
    pub no_cli: bool,
    pub no_config: bool,
    pub no_env: bool,
    pub remaps: Vec<RemapAttr>,
    pub kind: VariantKind,
}

pub enum VariantKind {
    Unit,
    Newtype(Vec<TokenTree>),
    Tuple(Vec<Vec<TokenTree>>),
    Struct(Vec<FieldDef>),
}

pub struct FieldDef {
    pub ident: String,
    pub key: String,
    pub span: Span,
    pub ty: Vec<TokenTree>,
    pub doc: String,
    pub attrs: FieldAttrs,
}

#[derive(Default)]
pub struct DiscoverAttrs {
    pub system: bool,
    pub user: bool,
    pub walk_up: bool,
    pub local: bool,
    pub stop_at: Vec<String>,
}

pub enum VersionAttr {
    None,
    CargoPkg,
    Explicit(String),
}

pub enum EnvPrefixAttr {
    Auto,
    Custom(String),
    Disabled,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum OverrideSyntaxAttr {
    #[default]
    Flag,
    Bare,
    Both,
}

#[derive(Default, PartialEq, Eq)]
pub enum MetaFlagAttr {
    #[default]
    Default,
    Disabled,
    Renamed(String),
}

pub struct MetaAttrs {
    pub prefix: Option<String>,
    pub help: Option<String>,
    pub version: Option<String>,
    pub short_help: bool,
    pub short_version: bool,
    pub short_config: bool,
    pub config: MetaFlagAttr,
    pub no_config: MetaFlagAttr,
    pub unset: MetaFlagAttr,
    pub interactive: MetaFlagAttr,
    pub no_interactive: MetaFlagAttr,
    pub print_config: MetaFlagAttr,
    pub print_config_diff: MetaFlagAttr,
    pub print_default_config: MetaFlagAttr,
    pub print_schema: MetaFlagAttr,
    pub completions: MetaFlagAttr,
    pub help_subcommand: MetaFlagAttr,
}

impl Default for MetaAttrs {
    fn default() -> Self {
        Self {
            prefix: None,
            help: None,
            version: None,
            short_help: true,
            short_version: true,
            short_config: true,
            config: MetaFlagAttr::Default,
            no_config: MetaFlagAttr::Default,
            unset: MetaFlagAttr::Default,
            interactive: MetaFlagAttr::Default,
            no_interactive: MetaFlagAttr::Default,
            print_config: MetaFlagAttr::Default,
            print_config_diff: MetaFlagAttr::Default,
            print_default_config: MetaFlagAttr::Default,
            print_schema: MetaFlagAttr::Default,
            completions: MetaFlagAttr::Default,
            help_subcommand: MetaFlagAttr::Default,
        }
    }
}

pub use crate::remap_pattern::OwnedRemapSeg as RemapSegAttr;

pub struct RemapAttr {
    pub from: Vec<RemapSegAttr>,
    pub to: Vec<RemapSegAttr>,
    pub short: Option<(char, Span)>,
    pub exclusive: bool,
    pub hidden: bool,
    pub deprecated: Option<String>,
}

pub struct ContainerAttrs {
    pub has_root_attr: bool,
    pub name: Option<String>,
    pub version: VersionAttr,
    pub about: Option<String>,
    pub before_help: Option<String>,
    pub after_help: Option<String>,
    pub env_prefix: EnvPrefixAttr,
    pub strict_env: bool,
    pub discover: DiscoverAttrs,
    pub config_names: Vec<String>,
    pub interactive: bool,
    pub overrides: OverrideSyntaxAttr,
    pub meta: MetaAttrs,
    pub redacted: Option<String>,
    pub no_cli: bool,
    pub no_config: bool,
    pub no_env: bool,
    pub remaps: Vec<RemapAttr>,
    pub validators: Vec<Vec<TokenTree>>,
}

impl Default for ContainerAttrs {
    fn default() -> Self {
        Self {
            has_root_attr: false,
            name: None,
            version: VersionAttr::None,
            about: None,
            before_help: None,
            after_help: None,
            env_prefix: EnvPrefixAttr::Auto,
            strict_env: false,
            discover: DiscoverAttrs::default(),
            config_names: Vec::new(),
            interactive: false,
            overrides: OverrideSyntaxAttr::Flag,
            meta: MetaAttrs::default(),
            redacted: None,
            no_cli: false,
            no_config: false,
            no_env: false,
            remaps: Vec::new(),
            validators: Vec::new(),
        }
    }
}

pub enum DefaultAttr {
    None,
    TraitDefault(Span),
    Expr {
        span: Span,
        tokens: Vec<TokenTree>,
        is_string_lit: bool,
        display: String,
    },
}

pub enum FieldEnvAttr {
    Default,
    Custom(Vec<String>),
    Disabled,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum OnlySourceAttr {
    Cli,
    Config,
    Env,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum LayerPolicy {
    #[default]
    Inherit,
    OptIn,
    Disable,
}

pub enum FieldPromptAttr {
    Inherit,
    Always(Option<String>),
    Never,
}

pub enum BoundNum {
    Int(i128),
    Uint(u128),
    Float(f64),
}

pub enum LeafParserAttr {
    FromStr(Span),
    ParseFn(Span, Vec<TokenTree>),
    ParseArgsFn(Span, Vec<TokenTree>),
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum ValueHintAttr {
    #[default]
    None,
    Path,
    Dir,
    Command,
    Hostname,
}

pub struct FieldAttrs {
    pub short: Option<(char, Span)>,
    pub short_aliases: Vec<(char, Span)>,
    pub long: Option<(String, Span)>,
    pub aliases: Vec<(String, Span)>,
    pub hidden_aliases: Vec<(String, Span)>,
    pub negate_short: Option<(char, Span)>,
    pub negate_long: Option<(String, Span)>,
    pub local: bool,
    pub num_args: Option<(u8, Span)>,
    pub help_heading: Option<String>,
    pub value_name: Option<String>,
    pub value_hint: ValueHintAttr,
    pub positional: bool,
    pub trailing: bool,
    pub trigger: Option<(Span, Vec<TokenTree>)>,
    pub last: bool,
    pub subcommand: bool,
    pub flatten: bool,
    pub count: bool,
    pub default: DefaultAttr,
    pub default_missing_value: Option<String>,
    pub delimiter: Option<char>,
    pub env: FieldEnvAttr,
    pub only_source: Option<OnlySourceAttr>,
    pub cli_policy: LayerPolicy,
    pub config_policy: LayerPolicy,
    pub env_policy: LayerPolicy,
    pub prompt: FieldPromptAttr,
    pub prompt_confirm: bool,
    pub allow_cli: bool,
    pub secret_file: bool,
    pub min: Option<BoundNum>,
    pub max: Option<BoundNum>,
    pub gt: Option<BoundNum>,
    pub lt: Option<BoundNum>,
    pub non_empty: bool,
    pub min_len: Option<usize>,
    pub max_len: Option<usize>,
    pub unique: bool,
    pub validate: Vec<Vec<TokenTree>>,
    pub leaf_parser: Option<LeafParserAttr>,
    pub conflicts_with: Vec<String>,
    pub requires: Vec<String>,
    pub hidden: bool,
    pub deprecated: Option<String>,
    pub no_negate: bool,
}

impl Default for FieldAttrs {
    fn default() -> Self {
        Self {
            short: None,
            short_aliases: Vec::new(),
            long: None,
            aliases: Vec::new(),
            hidden_aliases: Vec::new(),
            negate_short: None,
            negate_long: None,
            local: false,
            num_args: None,
            help_heading: None,
            value_name: None,
            value_hint: ValueHintAttr::None,
            positional: false,
            trailing: false,
            trigger: None,
            last: false,
            subcommand: false,
            flatten: false,
            count: false,
            default: DefaultAttr::None,
            default_missing_value: None,
            delimiter: None,
            env: FieldEnvAttr::Default,
            only_source: None,
            cli_policy: LayerPolicy::Inherit,
            config_policy: LayerPolicy::Inherit,
            env_policy: LayerPolicy::Inherit,
            prompt: FieldPromptAttr::Inherit,
            prompt_confirm: false,
            allow_cli: false,
            secret_file: false,
            min: None,
            max: None,
            gt: None,
            lt: None,
            non_empty: false,
            min_len: None,
            max_len: None,
            unique: false,
            validate: Vec::new(),
            leaf_parser: None,
            conflicts_with: Vec::new(),
            requires: Vec::new(),
            hidden: false,
            deprecated: None,
            no_negate: false,
        }
    }
}

impl FieldAttrs {
    pub fn resolved_source_flags(&self) -> (bool, bool, bool, bool) {
        let prompt_allowed = !matches!(self.prompt, FieldPromptAttr::Never);
        match self.only_source {
            Some(OnlySourceAttr::Cli) => (true, false, false, false),
            Some(OnlySourceAttr::Config) => (false, true, false, false),
            Some(OnlySourceAttr::Env) => (false, false, true, false),
            None => (
                self.cli_policy != LayerPolicy::Disable,
                self.config_policy != LayerPolicy::Disable,
                self.env_policy != LayerPolicy::Disable,
                prompt_allowed,
            ),
        }
    }

    pub fn allows_cli(&self) -> bool {
        self.resolved_source_flags().0
    }

    pub fn opt_in_cli(&self) -> bool {
        self.cli_policy == LayerPolicy::OptIn
            || self.only_source == Some(OnlySourceAttr::Cli)
            || (self.allow_cli && self.allows_cli())
    }

    pub fn opt_in_config(&self) -> bool {
        self.config_policy == LayerPolicy::OptIn || self.only_source == Some(OnlySourceAttr::Config)
    }

    pub fn opt_in_env(&self) -> bool {
        self.env_policy == LayerPolicy::OptIn || self.only_source == Some(OnlySourceAttr::Env)
    }

    pub fn has_any_source_modifier(&self) -> bool {
        self.only_source.is_some()
            || self.cli_policy != LayerPolicy::Inherit
            || self.config_policy != LayerPolicy::Inherit
            || self.env_policy != LayerPolicy::Inherit
            || !matches!(self.env, FieldEnvAttr::Default)
            || !matches!(self.prompt, FieldPromptAttr::Inherit)
            || self.allow_cli
    }
}

struct Cursor {
    tokens: Vec<TokenTree>,
    pos: usize,
}

impl Cursor {
    fn new(stream: TokenStream) -> Self {
        Self {
            tokens: stream.into_iter().collect(),
            pos: 0,
        }
    }

    fn peek(&self) -> Option<&TokenTree> {
        self.tokens.get(self.pos)
    }

    fn next(&mut self) -> Option<TokenTree> {
        let tok = self.tokens.get(self.pos).cloned()?;
        self.pos += 1;
        Some(tok)
    }

    fn is_eof(&self) -> bool {
        self.pos >= self.tokens.len()
    }

    fn last_span(&self) -> Span {
        self.tokens
            .get(self.pos)
            .or_else(|| self.tokens.last())
            .map_or_else(Span::call_site, TokenTree::span)
    }

    fn eat_punct(&mut self, ch: char) -> bool {
        if let Some(TokenTree::Punct(p)) = self.peek()
            && p.as_char() == ch
        {
            self.pos += 1;
            true
        } else {
            false
        }
    }
}

pub fn parse_item(input: TokenStream) -> Result<Item, DeriveError> {
    let mut cur = Cursor::new(input);
    let raw_attrs = parse_outer_attrs(&mut cur)?;
    let doc = extract_doc(&raw_attrs);

    skip_visibility(&mut cur);

    let Some(TokenTree::Ident(kw)) = cur.next() else {
        return Err(DeriveError::new(
            cur.last_span(),
            "#[derive(Clic)] only supports structs and enums",
        ));
    };
    let kw_str = kw.to_string();

    let Some(TokenTree::Ident(name_ident)) = cur.next() else {
        return Err(DeriveError::new(
            kw.span(),
            "expected type identifier after `struct` or `enum`",
        ));
    };
    let ident = name_ident.to_string();
    let span = name_ident.span();

    if let Some(TokenTree::Punct(p)) = cur.peek()
        && p.as_char() == '<'
    {
        return Err(DeriveError::new(
            p.span(),
            "#[derive(Clic)] does not support generic structs or enums",
        ));
    }
    if let Some(TokenTree::Ident(id)) = cur.peek()
        && id.to_string() == "where"
    {
        return Err(DeriveError::new(
            id.span(),
            "#[derive(Clic)] does not support `where` clauses on structs or enums",
        ));
    }

    match kw_str.as_str() {
        "struct" => {
            let mut attrs = ContainerAttrs::default();
            for group in clic_attr_groups(&raw_attrs)? {
                parse_container_attrs(group, &mut attrs)?;
            }
            let body = match cur.next() {
                Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Brace => {
                    StructBody::Named(parse_named_fields(g.stream())?)
                }
                Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Parenthesis => {
                    let field = parse_newtype_field(g)?;
                    cur.eat_punct(';');
                    StructBody::Newtype(Box::new(field))
                }
                Some(TokenTree::Punct(p)) if p.as_char() == ';' => StructBody::Named(Vec::new()),
                Some(other) => {
                    return Err(DeriveError::new(
                        other.span(),
                        "#[derive(Clic)] requires a named struct or single-field newtype struct",
                    ));
                }
                None => {
                    return Err(DeriveError::new(
                        span,
                        "unexpected end of struct definition",
                    ));
                }
            };
            Ok(Item::Struct(Box::new(StructItem {
                ident,
                span,
                doc,
                attrs,
                body,
            })))
        }
        "enum" => {
            let mut validators = Vec::new();
            for group in clic_attr_groups(&raw_attrs)? {
                parse_enum_container_attrs(group, &mut validators)?;
            }
            let Some(TokenTree::Group(body)) = cur.next() else {
                return Err(DeriveError::new(span, "expected enum body `{ ... }`"));
            };
            if body.delimiter() != Delimiter::Brace {
                return Err(DeriveError::new(
                    body.span(),
                    "expected enum body `{ ... }`",
                ));
            }
            let variants = parse_variants(body.stream())?;
            Ok(Item::Enum(EnumItem {
                ident,
                validators,
                variants,
            }))
        }
        _ => Err(DeriveError::new(
            kw.span(),
            "#[derive(Clic)] only supports structs and enums",
        )),
    }
}

struct RawAttr {
    name: String,
    span: Span,
    tokens: Vec<TokenTree>,
}

fn parse_outer_attrs(cur: &mut Cursor) -> Result<Vec<RawAttr>, DeriveError> {
    let mut attrs = Vec::new();
    while let Some(TokenTree::Punct(p)) = cur.peek() {
        if p.as_char() != '#' {
            break;
        }
        let hash_span = p.span();
        cur.next();
        let Some(TokenTree::Group(group)) = cur.next() else {
            return Err(DeriveError::new(hash_span, "expected `[...]` after `#`"));
        };
        if group.delimiter() != Delimiter::Bracket {
            return Err(DeriveError::new(group.span(), "expected `[...]` attribute"));
        }
        let mut inner = group.stream().into_iter();
        let Some(TokenTree::Ident(name)) = inner.next() else {
            continue;
        };
        attrs.push(RawAttr {
            name: name.to_string(),
            span: name.span(),
            tokens: inner.collect(),
        });
    }
    Ok(attrs)
}

fn extract_doc(attrs: &[RawAttr]) -> String {
    let mut lines = Vec::new();
    for attr in attrs {
        if attr.name != "doc" {
            continue;
        }
        if attr.tokens.len() == 2
            && let TokenTree::Punct(eq) = &attr.tokens[0]
            && eq.as_char() == '='
            && let TokenTree::Literal(lit) = &attr.tokens[1]
            && let Ok(text) = parse_string_lit(lit)
        {
            let trimmed = text.strip_prefix(' ').unwrap_or(&text);
            lines.push(trimmed.trim_end().to_owned());
        }
    }
    lines.join("\n").trim().to_owned()
}

fn clic_attr_groups(attrs: &[RawAttr]) -> Result<Vec<Group>, DeriveError> {
    let mut groups = Vec::new();
    for attr in attrs {
        if attr.name != "clic" {
            continue;
        }
        if attr.tokens.len() == 1
            && let TokenTree::Group(group) = &attr.tokens[0]
            && group.delimiter() == Delimiter::Parenthesis
        {
            groups.push(group.clone());
        } else {
            return Err(DeriveError::new(
                attr.span,
                "expected `#[clic(...)]` attribute arguments",
            ));
        }
    }
    Ok(groups)
}

fn skip_visibility(cur: &mut Cursor) {
    if let Some(TokenTree::Ident(id)) = cur.peek()
        && id.to_string() == "pub"
    {
        cur.next();
        if let Some(TokenTree::Group(g)) = cur.peek()
            && g.delimiter() == Delimiter::Parenthesis
        {
            cur.next();
        }
    }
}

fn parse_newtype_field(tuple: Group) -> Result<FieldDef, DeriveError> {
    let mut cur = Cursor::new(tuple.stream());
    let raw_attrs = parse_outer_attrs(&mut cur)?;
    if cur.is_eof() {
        return Err(DeriveError::new(
            tuple.span(),
            "#[derive(Clic)] tuple structs must have exactly one inner field (newtype pattern); use a named struct for multiple fields",
        ));
    }
    let doc = extract_doc(&raw_attrs);
    let mut attrs = FieldAttrs::default();
    for group in clic_attr_groups(&raw_attrs)? {
        parse_field_attrs(group, &mut attrs)?;
    }
    skip_visibility(&mut cur);
    let ty = collect_type_tokens(&mut cur);
    if ty.is_empty() {
        return Err(DeriveError::new(
            tuple.span(),
            "expected inner field type in newtype struct",
        ));
    }
    let field_span = ty[0].span();
    cur.eat_punct(',');
    if !cur.is_eof() {
        return Err(DeriveError::new(
            tuple.span(),
            "#[derive(Clic)] tuple structs must have exactly one inner field (newtype pattern); use a named struct for multiple fields",
        ));
    }
    Ok(FieldDef {
        ident: "0".to_owned(),
        key: "0".to_owned(),
        span: field_span,
        ty,
        doc,
        attrs,
    })
}

fn parse_enum_container_attrs(
    group: Group,
    validators: &mut Vec<Vec<TokenTree>>,
) -> Result<(), DeriveError> {
    let mut cur = Cursor::new(group.stream());
    while !cur.is_eof() {
        let Some(TokenTree::Ident(key)) = cur.next() else {
            return Err(DeriveError::new(
                cur.last_span(),
                "expected attribute name in `#[clic(...)]`",
            ));
        };
        match key.to_string().as_str() {
            "validate" => {
                if !cur.eat_punct('=') {
                    return Err(DeriveError::new(
                        key.span(),
                        "expected `validate = path::to::fn`",
                    ));
                }
                let path = collect_expr_tokens(&mut cur);
                if path.is_empty() {
                    return Err(DeriveError::new(
                        key.span(),
                        "expected validator function path after `validate =`",
                    ));
                }
                validators.push(path);
            }
            other => {
                return Err(DeriveError::new(
                    key.span(),
                    format!(
                        "unsupported enum container attribute `#[clic({other})]` (only `validate = ...` is supported on enums)"
                    ),
                ));
            }
        }
        cur.eat_punct(',');
    }
    Ok(())
}

fn parse_named_fields(stream: TokenStream) -> Result<Vec<FieldDef>, DeriveError> {
    let mut cur = Cursor::new(stream);
    let mut fields = Vec::new();
    while !cur.is_eof() {
        let raw_attrs = parse_outer_attrs(&mut cur)?;
        if cur.is_eof() {
            break;
        }
        let doc = extract_doc(&raw_attrs);
        let mut attrs = FieldAttrs::default();
        for group in clic_attr_groups(&raw_attrs)? {
            parse_field_attrs(group, &mut attrs)?;
        }
        skip_visibility(&mut cur);
        let Some(TokenTree::Ident(ident)) = cur.next() else {
            return Err(DeriveError::new(cur.last_span(), "expected field name"));
        };
        let ident_str = ident.to_string();
        let key = strip_raw_ident(&ident_str).to_owned();
        if !cur.eat_punct(':') {
            return Err(DeriveError::new(
                ident.span(),
                format!("expected `:` after field `{ident_str}`"),
            ));
        }
        let ty = collect_type_tokens(&mut cur);
        if ty.is_empty() {
            return Err(DeriveError::new(
                ident.span(),
                format!("expected type for field `{ident_str}`"),
            ));
        }
        cur.eat_punct(',');
        fields.push(FieldDef {
            ident: ident_str,
            key,
            span: ident.span(),
            ty,
            doc,
            attrs,
        });
    }
    Ok(fields)
}

fn parse_variants(stream: TokenStream) -> Result<Vec<VariantDef>, DeriveError> {
    let mut cur = Cursor::new(stream);
    let mut variants = Vec::new();
    while !cur.is_eof() {
        let raw_attrs = parse_outer_attrs(&mut cur)?;
        if cur.is_eof() {
            break;
        }
        let doc = extract_doc(&raw_attrs);
        let mut variant_attrs = VariantAttrs::default();
        for group in clic_attr_groups(&raw_attrs)? {
            parse_variant_attrs(group, &mut variant_attrs)?;
        }
        let Some(TokenTree::Ident(ident)) = cur.next() else {
            return Err(DeriveError::new(
                cur.last_span(),
                "expected enum variant name",
            ));
        };
        let ident_str = ident.to_string();
        let clean = strip_raw_ident(&ident_str);
        let cli_name = variant_attrs
            .explicit_name
            .unwrap_or_else(|| crate::kebab::to_kebab_case(clean));
        let config_key = cli_name.replace('-', "_");

        let kind = match cur.peek() {
            Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Brace => {
                let TokenTree::Group(body) = cur.next().unwrap() else {
                    unreachable!()
                };
                VariantKind::Struct(parse_named_fields(body.stream())?)
            }
            Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Parenthesis => {
                let TokenTree::Group(tuple) = cur.next().unwrap() else {
                    unreachable!()
                };
                let mut tcur = Cursor::new(tuple.stream());
                let mut elems = Vec::new();
                while !tcur.is_eof() {
                    let elem_attrs = parse_outer_attrs(&mut tcur)?;
                    if tcur.is_eof() {
                        break;
                    }
                    if let Some(bad) = clic_attr_groups(&elem_attrs)?.first() {
                        return Err(DeriveError::new(
                            bad.span(),
                            "`#[clic(...)]` attributes are not supported on individual tuple variant elements; place `validate` or `deprecated` on the variant instead",
                        ));
                    }
                    skip_visibility(&mut tcur);
                    let ty = collect_type_tokens(&mut tcur);
                    if ty.is_empty() {
                        return Err(DeriveError::new(
                            tuple.span(),
                            "expected payload type in tuple variant",
                        ));
                    }
                    elems.push(ty);
                    tcur.eat_punct(',');
                }
                match elems.len() {
                    0 => {
                        return Err(DeriveError::new(
                            tuple.span(),
                            "#[derive(Clic)] empty tuple variants are not supported; use a unit variant instead",
                        ));
                    }
                    1 => VariantKind::Newtype(elems.into_iter().next().unwrap()),
                    _ => VariantKind::Tuple(elems),
                }
            }
            _ => VariantKind::Unit,
        };
        if cur.eat_punct('=') {
            return Err(DeriveError::new(
                ident.span(),
                "#[derive(Clic)] does not support explicit enum discriminants",
            ));
        }
        if variant_attrs.is_external {
            if !matches!(kind, VariantKind::Newtype(_)) {
                return Err(DeriveError::new(
                    ident.span(),
                    "`#[clic(external)]` requires a single-field tuple variant wrapping a list (such as `External(Vec<OsString>)`)",
                ));
            }
            if variant_attrs.is_default {
                return Err(DeriveError::new(
                    ident.span(),
                    "`#[clic(external)]` cannot be combined with `#[clic(default)]`",
                ));
            }
            if !variant_attrs.aliases.is_empty()
                || !variant_attrs.hidden_aliases.is_empty()
                || !variant_attrs.remaps.is_empty()
            {
                return Err(DeriveError::new(
                    ident.span(),
                    "`#[clic(external)]` cannot be combined with `alias`, `hidden_alias`, or `remap`",
                ));
            }
        }
        cur.eat_punct(',');
        variants.push(VariantDef {
            ident: ident_str,
            span: ident.span(),
            cli_name,
            config_key,
            doc,
            before_help: variant_attrs.before_help,
            after_help: variant_attrs.after_help,
            hidden: variant_attrs.hidden,
            aliases: variant_attrs.aliases,
            hidden_aliases: variant_attrs.hidden_aliases,
            is_default: variant_attrs.is_default,
            is_external: variant_attrs.is_external,
            deprecated: variant_attrs.deprecated,
            validators: variant_attrs.validators,
            no_cli: variant_attrs.no_cli,
            no_config: variant_attrs.no_config,
            no_env: variant_attrs.no_env,
            remaps: variant_attrs.remaps,
            kind,
        });
    }
    if variants.is_empty() {
        return Err(DeriveError::new(
            Span::call_site(),
            "#[derive(Clic)] enums must have at least one variant",
        ));
    }
    Ok(variants)
}

#[derive(Default)]
struct VariantAttrs {
    explicit_name: Option<String>,
    before_help: Option<String>,
    after_help: Option<String>,
    hidden: bool,
    aliases: Vec<String>,
    hidden_aliases: Vec<String>,
    is_default: bool,
    is_external: bool,
    deprecated: Option<String>,
    validators: Vec<Vec<TokenTree>>,
    no_cli: bool,
    no_config: bool,
    no_env: bool,
    remaps: Vec<RemapAttr>,
}

fn parse_variant_attrs(group: Group, attrs: &mut VariantAttrs) -> Result<(), DeriveError> {
    let mut cur = Cursor::new(group.stream());
    while !cur.is_eof() {
        let Some(TokenTree::Ident(key)) = cur.next() else {
            return Err(DeriveError::new(
                cur.last_span(),
                "expected attribute name in `#[clic(...)]`",
            ));
        };
        match key.to_string().as_str() {
            "name" => {
                let val = expect_eq_string(&mut cur, key.span(), "name")?;
                if val.is_empty() {
                    return Err(DeriveError::new(key.span(), "`name` must not be empty"));
                }
                attrs.explicit_name = Some(val);
            }
            "before_help" => {
                attrs.before_help = Some(expect_eq_string(&mut cur, key.span(), "before_help")?);
            }
            "after_help" => {
                attrs.after_help = Some(expect_eq_string(&mut cur, key.span(), "after_help")?);
            }
            "hidden" => attrs.hidden = true,
            "alias" => {
                let val = expect_eq_string(&mut cur, key.span(), "alias")?;
                validate_flag_name(&val, key.span(), "alias")?;
                attrs.aliases.push(val);
            }
            "hidden_alias" => {
                let val = expect_eq_string(&mut cur, key.span(), "hidden_alias")?;
                validate_flag_name(&val, key.span(), "hidden_alias")?;
                attrs.hidden_aliases.push(val);
            }
            "default" => attrs.is_default = true,
            "external" => attrs.is_external = true,
            "deprecated" => {
                attrs.deprecated = Some(parse_deprecated_opt(&mut cur, key.span())?);
            }
            "validate" => {
                if !cur.eat_punct('=') {
                    return Err(DeriveError::new(
                        key.span(),
                        "expected `validate = path::to::fn`",
                    ));
                }
                let path = collect_expr_tokens(&mut cur);
                if path.is_empty() {
                    return Err(DeriveError::new(
                        key.span(),
                        "expected validator function path after `validate =`",
                    ));
                }
                attrs.validators.push(path);
            }
            "no_cli" => attrs.no_cli = true,
            "no_config" => attrs.no_config = true,
            "no_env" => attrs.no_env = true,
            "remap" => attrs.remaps.push(parse_remap_attr(&mut cur, key.span())?),
            other => {
                return Err(DeriveError::new(
                    key.span(),
                    format!("unknown variant attribute `#[clic({other})]`"),
                ));
            }
        }
        cur.eat_punct(',');
    }
    Ok(())
}

fn parse_container_attrs(group: Group, attrs: &mut ContainerAttrs) -> Result<(), DeriveError> {
    let mut cur = Cursor::new(group.stream());
    while !cur.is_eof() {
        let Some(TokenTree::Ident(key)) = cur.next() else {
            return Err(DeriveError::new(
                cur.last_span(),
                "expected attribute name in `#[clic(...)]`",
            ));
        };
        let key_str = key.to_string();
        if !matches!(
            key_str.as_str(),
            "about"
                | "before_help"
                | "after_help"
                | "no_cli"
                | "no_config"
                | "no_env"
                | "remap"
                | "validate"
        ) {
            attrs.has_root_attr = true;
        }
        match key_str.as_str() {
            "name" => {
                let val = expect_eq_string(&mut cur, key.span(), "name")?;
                if val.is_empty() {
                    return Err(DeriveError::new(key.span(), "`name` must not be empty"));
                }
                attrs.name = Some(val);
            }
            "version" => {
                if cur.eat_punct('=') {
                    let val = expect_string_lit(&mut cur, key.span(), "version")?;
                    attrs.version = VersionAttr::Explicit(val);
                } else {
                    attrs.version = VersionAttr::CargoPkg;
                }
            }
            "about" => {
                attrs.about = Some(expect_eq_string(&mut cur, key.span(), "about")?);
            }
            "before_help" => {
                attrs.before_help = Some(expect_eq_string(&mut cur, key.span(), "before_help")?);
            }
            "after_help" => {
                attrs.after_help = Some(expect_eq_string(&mut cur, key.span(), "after_help")?);
            }
            "env_prefix" => {
                let val = expect_eq_string(&mut cur, key.span(), "env_prefix")?;
                if val.is_empty() {
                    return Err(DeriveError::new(
                        key.span(),
                        "`env_prefix` must not be empty (use `no_env` to disable)",
                    ));
                }
                attrs.env_prefix = EnvPrefixAttr::Custom(val);
            }
            "no_env" => {
                attrs.no_env = true;
                if matches!(attrs.env_prefix, EnvPrefixAttr::Auto) {
                    attrs.env_prefix = EnvPrefixAttr::Disabled;
                }
            }
            "no_cli" => {
                attrs.no_cli = true;
            }
            "no_config" => {
                attrs.no_config = true;
            }
            "remap" => {
                attrs.remaps.push(parse_remap_attr(&mut cur, key.span())?);
            }
            "validate" => {
                if !cur.eat_punct('=') {
                    return Err(DeriveError::new(
                        key.span(),
                        "expected `validate = path::to::fn`",
                    ));
                }
                let path = collect_expr_tokens(&mut cur);
                if path.is_empty() {
                    return Err(DeriveError::new(
                        key.span(),
                        "expected validator function path after `validate =`",
                    ));
                }
                attrs.validators.push(path);
            }
            "strict_env" => {
                attrs.strict_env = true;
            }
            "discover" => {
                let Some(TokenTree::Group(inner)) = cur.next() else {
                    return Err(DeriveError::new(
                        key.span(),
                        "expected `discover(system, user, local, walk_up)`",
                    ));
                };
                if inner.delimiter() != Delimiter::Parenthesis {
                    return Err(DeriveError::new(
                        inner.span(),
                        "expected parenthesized list for `discover(...)`",
                    ));
                }
                let mut dcur = Cursor::new(inner.stream());
                if dcur.is_eof() {
                    return Err(DeriveError::new(
                        inner.span(),
                        "`discover(...)` requires at least one layer: `system`, `user`, `walk_up`, or `local`",
                    ));
                }
                while !dcur.is_eof() {
                    let Some(TokenTree::Ident(layer)) = dcur.next() else {
                        return Err(DeriveError::new(
                            dcur.last_span(),
                            "expected discovery layer name",
                        ));
                    };
                    match layer.to_string().as_str() {
                        "system" => attrs.discover.system = true,
                        "user" => attrs.discover.user = true,
                        "walk_up" => attrs.discover.walk_up = true,
                        "local" => attrs.discover.local = true,
                        "stop_at" => {
                            let markers =
                                expect_eq_string_or_list(&mut dcur, layer.span(), "stop_at")?;
                            for marker in markers {
                                if marker.is_empty()
                                    || marker == "."
                                    || marker == ".."
                                    || marker.contains('/')
                                    || marker.contains('\0')
                                {
                                    return Err(DeriveError::new(
                                        layer.span(),
                                        "`stop_at` marker must be a non-empty name without `/`, `.`, or `..`",
                                    ));
                                }
                                attrs.discover.stop_at.push(marker);
                            }
                        }
                        other => {
                            return Err(DeriveError::new(
                                layer.span(),
                                format!(
                                    "unknown discovery layer `{other}` (expected `system`, `user`, `walk_up`, `local`, or `stop_at`)"
                                ),
                            ));
                        }
                    }
                    dcur.eat_punct(',');
                }
            }
            "config_name" => {
                let vals = expect_eq_string_or_list(&mut cur, key.span(), "config_name")?;
                for val in vals {
                    if val.is_empty()
                        || val == "."
                        || val == ".."
                        || val.contains('/')
                        || val.contains('\0')
                    {
                        return Err(DeriveError::new(
                            key.span(),
                            "`config_name` stem must be non-empty without `/`, `.`, or `..`",
                        ));
                    }
                    attrs.config_names.push(val);
                }
            }
            "interactive" => {
                attrs.interactive = true;
            }
            "overrides" => {
                let val = expect_eq_string(&mut cur, key.span(), "overrides")?;
                attrs.overrides = match val.as_str() {
                    "flag" => OverrideSyntaxAttr::Flag,
                    "bare" => OverrideSyntaxAttr::Bare,
                    "both" => OverrideSyntaxAttr::Both,
                    other => {
                        return Err(DeriveError::new(
                            key.span(),
                            format!(
                                "unknown `overrides` value `{other}` (expected `\"flag\"`, `\"bare\"`, or `\"both\"`)"
                            ),
                        ));
                    }
                };
            }
            "meta" => {
                let Some(TokenTree::Group(inner)) = cur.next() else {
                    return Err(DeriveError::new(
                        key.span(),
                        "expected parenthesized list for `meta(...)`",
                    ));
                };
                if inner.delimiter() != Delimiter::Parenthesis {
                    return Err(DeriveError::new(
                        inner.span(),
                        "expected parenthesized list for `meta(...)`",
                    ));
                }
                parse_meta_attrs(inner, &mut attrs.meta)?;
            }
            "redacted" => {
                let val = expect_eq_string(&mut cur, key.span(), "redacted")?;
                if val.is_empty() {
                    return Err(DeriveError::new(
                        key.span(),
                        "`redacted` marker must not be empty",
                    ));
                }
                attrs.redacted = Some(val);
            }
            other => {
                return Err(DeriveError::new(
                    key.span(),
                    format!("unknown container attribute `#[clic({other})]`"),
                ));
            }
        }
        cur.eat_punct(',');
    }
    Ok(())
}

fn parse_meta_attrs(group: Group, meta: &mut MetaAttrs) -> Result<(), DeriveError> {
    let mut cur = Cursor::new(group.stream());
    if cur.is_eof() {
        return Err(DeriveError::new(
            group.span(),
            "`meta(...)` requires at least one setting (such as `prefix`, `unset = \"...\"`, or `short_help = false`)",
        ));
    }
    while !cur.is_eof() {
        let Some(TokenTree::Ident(key)) = cur.next() else {
            return Err(DeriveError::new(
                cur.last_span(),
                "expected setting name in `#[clic(meta(...))]`",
            ));
        };
        match key.to_string().as_str() {
            "prefix" => {
                if cur.eat_punct('=') {
                    let val = expect_string_lit(&mut cur, key.span(), "prefix")?;
                    let trimmed = val.trim_end_matches('-');
                    validate_flag_name(trimmed, key.span(), "prefix")?;
                    meta.prefix = Some(trimmed.to_owned());
                } else {
                    meta.prefix = Some("clic".to_owned());
                }
            }
            "help" => {
                if !cur.eat_punct('=') {
                    return Err(DeriveError::new(key.span(), "expected `help = \"...\"`"));
                }
                match cur.next() {
                    Some(TokenTree::Ident(id)) if id.to_string() == "false" => {
                        return Err(DeriveError::new(
                            id.span(),
                            "`help` cannot be disabled; rename it with `help = \"...\"` instead",
                        ));
                    }
                    Some(TokenTree::Literal(lit)) => {
                        let val = parse_string_lit(&lit)?;
                        validate_flag_name(&val, lit.span(), "help")?;
                        meta.help = Some(val);
                    }
                    _ => {
                        return Err(DeriveError::new(
                            key.span(),
                            "expected string literal for `help`",
                        ));
                    }
                }
            }
            "version" => {
                if !cur.eat_punct('=') {
                    return Err(DeriveError::new(key.span(), "expected `version = \"...\"`"));
                }
                match cur.next() {
                    Some(TokenTree::Ident(id)) if id.to_string() == "false" => {
                        return Err(DeriveError::new(
                            id.span(),
                            "`version` is enabled or disabled via container `#[clic(version)]`; rename it with `version = \"...\"` instead",
                        ));
                    }
                    Some(TokenTree::Literal(lit)) => {
                        let val = parse_string_lit(&lit)?;
                        validate_flag_name(&val, lit.span(), "version")?;
                        meta.version = Some(val);
                    }
                    _ => {
                        return Err(DeriveError::new(
                            key.span(),
                            "expected string literal for `version`",
                        ));
                    }
                }
            }
            "short_help" => meta.short_help = expect_eq_bool(&mut cur, key.span(), "short_help")?,
            "short_version" => {
                meta.short_version = expect_eq_bool(&mut cur, key.span(), "short_version")?;
            }
            "short_config" => {
                meta.short_config = expect_eq_bool(&mut cur, key.span(), "short_config")?;
            }
            "config" => meta.config = expect_eq_meta_flag(&mut cur, key.span(), "config")?,
            "no_config" => meta.no_config = expect_eq_meta_flag(&mut cur, key.span(), "no_config")?,
            "unset" => meta.unset = expect_eq_meta_flag(&mut cur, key.span(), "unset")?,
            "interactive" => {
                meta.interactive = expect_eq_meta_flag(&mut cur, key.span(), "interactive")?;
            }
            "no_interactive" => {
                meta.no_interactive = expect_eq_meta_flag(&mut cur, key.span(), "no_interactive")?;
            }
            "print_config" => {
                meta.print_config = expect_eq_meta_flag(&mut cur, key.span(), "print_config")?;
            }
            "print_config_diff" => {
                meta.print_config_diff =
                    expect_eq_meta_flag(&mut cur, key.span(), "print_config_diff")?;
            }
            "print_default_config" => {
                meta.print_default_config =
                    expect_eq_meta_flag(&mut cur, key.span(), "print_default_config")?;
            }
            "print_schema" => {
                meta.print_schema = expect_eq_meta_flag(&mut cur, key.span(), "print_schema")?;
            }
            "completions" => {
                meta.completions = expect_eq_meta_flag(&mut cur, key.span(), "completions")?;
            }
            "help_subcommand" => {
                meta.help_subcommand =
                    expect_eq_meta_flag(&mut cur, key.span(), "help_subcommand")?;
            }
            other => {
                return Err(DeriveError::new(
                    key.span(),
                    format!("unknown meta setting `{other}` in `#[clic(meta(...))]`"),
                ));
            }
        }
        cur.eat_punct(',');
    }
    Ok(())
}

fn parse_field_attrs(group: Group, attrs: &mut FieldAttrs) -> Result<(), DeriveError> {
    let mut cur = Cursor::new(group.stream());
    while !cur.is_eof() {
        let Some(TokenTree::Ident(key)) = cur.next() else {
            return Err(DeriveError::new(
                cur.last_span(),
                "expected attribute name in `#[clic(...)]`",
            ));
        };
        let key_str = key.to_string();
        match key_str.as_str() {
            "short" => {
                let ch = expect_eq_char(&mut cur, key.span(), "short")?;
                if !clic_syntax::is_valid_short_flag(ch) {
                    return Err(DeriveError::new(
                        key.span(),
                        "`short` flag must be a printable ASCII character other than `-` or `=`",
                    ));
                }
                attrs.short = Some((ch, key.span()));
            }
            "short_alias" => {
                let ch = expect_eq_char(&mut cur, key.span(), "short_alias")?;
                if !clic_syntax::is_valid_short_flag(ch) {
                    return Err(DeriveError::new(
                        key.span(),
                        "`short_alias` must be a printable ASCII character other than `-` or `=`",
                    ));
                }
                attrs.short_aliases.push((ch, key.span()));
            }
            "long" => {
                let val = expect_eq_string(&mut cur, key.span(), "long")?;
                validate_flag_name(&val, key.span(), "long")?;
                attrs.long = Some((val, key.span()));
            }
            "alias" => {
                let val = expect_eq_string(&mut cur, key.span(), "alias")?;
                validate_flag_name(&val, key.span(), "alias")?;
                attrs.aliases.push((val, key.span()));
            }
            "hidden_alias" => {
                let val = expect_eq_string(&mut cur, key.span(), "hidden_alias")?;
                validate_flag_name(&val, key.span(), "hidden_alias")?;
                attrs.hidden_aliases.push((val, key.span()));
            }
            "negate_short" => {
                let ch = expect_eq_char(&mut cur, key.span(), "negate_short")?;
                if !clic_syntax::is_valid_short_flag(ch) {
                    return Err(DeriveError::new(
                        key.span(),
                        "`negate_short` must be a printable ASCII character other than `-` or `=`",
                    ));
                }
                attrs.negate_short = Some((ch, key.span()));
            }
            "negate_long" => {
                let val = expect_eq_string(&mut cur, key.span(), "negate_long")?;
                validate_flag_name(&val, key.span(), "negate_long")?;
                attrs.negate_long = Some((val, key.span()));
            }
            "local" => attrs.local = true,
            "num_args" => {
                let n = expect_eq_usize(&mut cur, key.span(), "num_args")?;
                let Ok(n_u8) = u8::try_from(n) else {
                    return Err(DeriveError::new(
                        key.span(),
                        "`num_args` must be between 1 and 255",
                    ));
                };
                if n_u8 == 0 {
                    return Err(DeriveError::new(
                        key.span(),
                        "`num_args` must be at least 1",
                    ));
                }
                attrs.num_args = Some((n_u8, key.span()));
            }
            "help_heading" => {
                let val = expect_eq_string(&mut cur, key.span(), "help_heading")?;
                if val.is_empty() {
                    return Err(DeriveError::new(
                        key.span(),
                        "`help_heading` must not be empty",
                    ));
                }
                attrs.help_heading = Some(val);
            }
            "value_name" => {
                let val = expect_eq_string(&mut cur, key.span(), "value_name")?;
                if val.is_empty() {
                    return Err(DeriveError::new(
                        key.span(),
                        "`value_name` must not be empty",
                    ));
                }
                attrs.value_name = Some(val);
            }
            "value_hint" => {
                let val = expect_eq_string(&mut cur, key.span(), "value_hint")?;
                attrs.value_hint = match val.as_str() {
                    "path" => ValueHintAttr::Path,
                    "dir" => ValueHintAttr::Dir,
                    "command" => ValueHintAttr::Command,
                    "hostname" => ValueHintAttr::Hostname,
                    other => {
                        return Err(DeriveError::new(
                            key.span(),
                            format!(
                                "unknown `value_hint` value `{other}` (expected `\"path\"`, `\"dir\"`, `\"command\"`, or `\"hostname\"`)"
                            ),
                        ));
                    }
                };
            }
            "positional" => attrs.positional = true,
            "trailing" => attrs.trailing = true,
            "trigger" => {
                if !cur.eat_punct('=') {
                    return Err(DeriveError::new(
                        key.span(),
                        "expected `trigger = path::to::fn`",
                    ));
                }
                let path = collect_expr_tokens(&mut cur);
                if path.is_empty() {
                    return Err(DeriveError::new(
                        key.span(),
                        "expected predicate function path after `trigger =`",
                    ));
                }
                if attrs.trigger.is_some() {
                    return Err(DeriveError::new(
                        key.span(),
                        "duplicate `trigger` attribute on the same field",
                    ));
                }
                attrs.trigger = Some((key.span(), path));
            }
            "last" => attrs.last = true,
            "subcommand" => attrs.subcommand = true,
            "flatten" => attrs.flatten = true,
            "count" => attrs.count = true,
            "default_missing_value" => {
                let val = expect_eq_string(&mut cur, key.span(), "default_missing_value")?;
                attrs.default_missing_value = Some(val);
            }
            "delimiter" => {
                let ch = expect_eq_char(&mut cur, key.span(), "delimiter")?;
                attrs.delimiter = Some(ch);
            }
            "default" => {
                if cur.eat_punct('=') {
                    let expr = collect_expr_tokens(&mut cur);
                    if expr.is_empty() {
                        return Err(DeriveError::new(
                            key.span(),
                            "expected expression after `default =`",
                        ));
                    }
                    let (is_string_lit, display) = match expr.as_slice() {
                        [TokenTree::Literal(lit)] => match parse_string_lit(lit) {
                            Ok(s) => (true, s),
                            Err(_) => (false, lit.to_string()),
                        },
                        _ => (false, tokens_to_display(&expr)),
                    };
                    let span = expr[0].span();
                    attrs.default = DefaultAttr::Expr {
                        span,
                        tokens: expr,
                        is_string_lit,
                        display,
                    };
                } else {
                    attrs.default = DefaultAttr::TraitDefault(key.span());
                }
            }
            "env" => {
                if cur.eat_punct('=') {
                    if attrs.env_policy == LayerPolicy::Disable {
                        return Err(DeriveError::new(
                            key.span(),
                            "cannot combine `env = ...` with `no_env`",
                        ));
                    }
                    if matches!(
                        attrs.only_source,
                        Some(OnlySourceAttr::Cli | OnlySourceAttr::Config)
                    ) {
                        return Err(DeriveError::new(
                            key.span(),
                            "conflicting source restriction attributes: cannot combine `env = ...` with `cli_only` or `config_only`",
                        ));
                    }
                    let vals = expect_string_or_list(&mut cur, key.span(), "env")?;
                    for val in &vals {
                        if val.is_empty() || val.contains('=') || val.contains('\0') {
                            return Err(DeriveError::new(
                                key.span(),
                                "`env` variable name must be non-empty without `=` or NUL",
                            ));
                        }
                    }
                    attrs.env = FieldEnvAttr::Custom(vals);
                } else {
                    set_layer_opt_in(attrs, LayerKind::Env, key.span())?;
                }
            }
            "no_env" => {
                set_layer_disable(attrs, LayerKind::Env, key.span())?;
            }
            "cli" => {
                set_layer_opt_in(attrs, LayerKind::Cli, key.span())?;
            }
            "config" => {
                set_layer_opt_in(attrs, LayerKind::Config, key.span())?;
            }
            "prompt" => {
                if cur.eat_punct('=') {
                    let label = expect_string_lit(&mut cur, key.span(), "prompt")?;
                    attrs.prompt = FieldPromptAttr::Always(Some(label));
                } else if matches!(
                    cur.peek(),
                    Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Parenthesis
                ) {
                    let Some(TokenTree::Group(inner)) = cur.next() else {
                        unreachable!()
                    };
                    parse_prompt_parens(inner, attrs)?;
                } else {
                    attrs.prompt = FieldPromptAttr::Always(None);
                }
            }
            "no_prompt" => attrs.prompt = FieldPromptAttr::Never,
            "cli_only" => set_only_source(attrs, OnlySourceAttr::Cli, key.span())?,
            "config_only" => set_only_source(attrs, OnlySourceAttr::Config, key.span())?,
            "env_only" => set_only_source(attrs, OnlySourceAttr::Env, key.span())?,
            "no_cli" => set_layer_disable(attrs, LayerKind::Cli, key.span())?,
            "no_config" => set_layer_disable(attrs, LayerKind::Config, key.span())?,
            "allow_cli" => attrs.allow_cli = true,
            "secret_file" => attrs.secret_file = true,
            "min" => attrs.min = Some(expect_eq_number(&mut cur, key.span(), "min")?),
            "max" => attrs.max = Some(expect_eq_number(&mut cur, key.span(), "max")?),
            "gt" => attrs.gt = Some(expect_eq_number(&mut cur, key.span(), "gt")?),
            "lt" => attrs.lt = Some(expect_eq_number(&mut cur, key.span(), "lt")?),
            "non_empty" => attrs.non_empty = true,
            "min_len" => attrs.min_len = Some(expect_eq_usize(&mut cur, key.span(), "min_len")?),
            "max_len" => attrs.max_len = Some(expect_eq_usize(&mut cur, key.span(), "max_len")?),
            "unique" => attrs.unique = true,
            "validate" => {
                if !cur.eat_punct('=') {
                    return Err(DeriveError::new(
                        key.span(),
                        "expected `validate = path::to::fn`",
                    ));
                }
                let path = collect_expr_tokens(&mut cur);
                if path.is_empty() {
                    return Err(DeriveError::new(
                        key.span(),
                        "expected validator function path after `validate =`",
                    ));
                }
                attrs.validate.push(path);
            }
            "from_str" => {
                if attrs.leaf_parser.is_some() {
                    return Err(DeriveError::new(
                        key.span(),
                        "cannot combine `from_str`, `parse`, and `parse_args` on the same field",
                    ));
                }
                attrs.leaf_parser = Some(LeafParserAttr::FromStr(key.span()));
            }
            "parse" => {
                if !cur.eat_punct('=') {
                    return Err(DeriveError::new(
                        key.span(),
                        "expected `parse = path::to::fn`",
                    ));
                }
                let path = collect_expr_tokens(&mut cur);
                if path.is_empty() {
                    return Err(DeriveError::new(
                        key.span(),
                        "expected parser function path after `parse =`",
                    ));
                }
                if attrs.leaf_parser.is_some() {
                    return Err(DeriveError::new(
                        key.span(),
                        "cannot combine `from_str`, `parse`, and `parse_args` on the same field",
                    ));
                }
                attrs.leaf_parser = Some(LeafParserAttr::ParseFn(key.span(), path));
            }
            "parse_args" => {
                if !cur.eat_punct('=') {
                    return Err(DeriveError::new(
                        key.span(),
                        "expected `parse_args = path::to::fn`",
                    ));
                }
                let path = collect_expr_tokens(&mut cur);
                if path.is_empty() {
                    return Err(DeriveError::new(
                        key.span(),
                        "expected parser function path after `parse_args =`",
                    ));
                }
                if attrs.leaf_parser.is_some() {
                    return Err(DeriveError::new(
                        key.span(),
                        "cannot combine `from_str`, `parse`, and `parse_args` on the same field",
                    ));
                }
                attrs.leaf_parser = Some(LeafParserAttr::ParseArgsFn(key.span(), path));
            }
            "conflicts_with" => {
                let other = expect_eq_string(&mut cur, key.span(), "conflicts_with")?;
                attrs.conflicts_with.push(other);
            }
            "requires" => {
                let other = expect_eq_string(&mut cur, key.span(), "requires")?;
                attrs.requires.push(other);
            }
            "hidden" => attrs.hidden = true,
            "deprecated" => {
                attrs.deprecated = Some(parse_deprecated_opt(&mut cur, key.span())?);
            }
            "no_negate" => attrs.no_negate = true,
            other => {
                return Err(DeriveError::new(
                    key.span(),
                    format!("unknown field attribute `#[clic({other})]`"),
                ));
            }
        }
        cur.eat_punct(',');
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum LayerKind {
    Cli,
    Config,
    Env,
}

fn set_only_source(
    attrs: &mut FieldAttrs,
    only: OnlySourceAttr,
    span: Span,
) -> Result<(), DeriveError> {
    if let Some(prev) = attrs.only_source
        && prev != only
    {
        return Err(DeriveError::new(
            span,
            "conflicting source restriction attributes on the same field",
        ));
    }
    match only {
        OnlySourceAttr::Cli => {
            if attrs.cli_policy == LayerPolicy::Disable {
                return Err(DeriveError::new(
                    span,
                    "conflicting source restriction attributes: cannot combine `cli_only` with `no_cli`",
                ));
            }
            if attrs.config_policy == LayerPolicy::OptIn
                || attrs.env_policy == LayerPolicy::OptIn
                || matches!(attrs.env, FieldEnvAttr::Custom(_))
            {
                return Err(DeriveError::new(
                    span,
                    "conflicting source restriction attributes: `cli_only` cannot be combined with `config` or `env`",
                ));
            }
        }
        OnlySourceAttr::Config => {
            if attrs.config_policy == LayerPolicy::Disable {
                return Err(DeriveError::new(
                    span,
                    "conflicting source restriction attributes: cannot combine `config_only` with `no_config`",
                ));
            }
            if attrs.cli_policy == LayerPolicy::OptIn
                || attrs.env_policy == LayerPolicy::OptIn
                || matches!(attrs.env, FieldEnvAttr::Custom(_))
            {
                return Err(DeriveError::new(
                    span,
                    "conflicting source restriction attributes: `config_only` cannot be combined with `cli` or `env`",
                ));
            }
        }
        OnlySourceAttr::Env => {
            if attrs.env_policy == LayerPolicy::Disable {
                return Err(DeriveError::new(
                    span,
                    "conflicting source restriction attributes: cannot combine `env_only` with `no_env`",
                ));
            }
            if attrs.cli_policy == LayerPolicy::OptIn || attrs.config_policy == LayerPolicy::OptIn {
                return Err(DeriveError::new(
                    span,
                    "conflicting source restriction attributes: `env_only` cannot be combined with `cli` or `config`",
                ));
            }
        }
    }
    attrs.only_source = Some(only);
    Ok(())
}

fn set_layer_opt_in(
    attrs: &mut FieldAttrs,
    layer: LayerKind,
    span: Span,
) -> Result<(), DeriveError> {
    match layer {
        LayerKind::Cli => {
            if attrs.cli_policy == LayerPolicy::Disable
                || matches!(
                    attrs.only_source,
                    Some(OnlySourceAttr::Config | OnlySourceAttr::Env)
                )
            {
                return Err(DeriveError::new(
                    span,
                    "conflicting source attributes: cannot combine `cli` with `no_cli`, `config_only`, or `env_only`",
                ));
            }
            attrs.cli_policy = LayerPolicy::OptIn;
        }
        LayerKind::Config => {
            if attrs.config_policy == LayerPolicy::Disable
                || matches!(
                    attrs.only_source,
                    Some(OnlySourceAttr::Cli | OnlySourceAttr::Env)
                )
            {
                return Err(DeriveError::new(
                    span,
                    "conflicting source attributes: cannot combine `config` with `no_config`, `cli_only`, or `env_only`",
                ));
            }
            attrs.config_policy = LayerPolicy::OptIn;
        }
        LayerKind::Env => {
            if attrs.env_policy == LayerPolicy::Disable
                || matches!(
                    attrs.only_source,
                    Some(OnlySourceAttr::Cli | OnlySourceAttr::Config)
                )
            {
                return Err(DeriveError::new(
                    span,
                    "conflicting source attributes: cannot combine `env` with `no_env`, `cli_only`, or `config_only`",
                ));
            }
            attrs.env_policy = LayerPolicy::OptIn;
        }
    }
    Ok(())
}

fn set_layer_disable(
    attrs: &mut FieldAttrs,
    layer: LayerKind,
    span: Span,
) -> Result<(), DeriveError> {
    match layer {
        LayerKind::Cli => {
            if attrs.cli_policy == LayerPolicy::OptIn
                || attrs.only_source == Some(OnlySourceAttr::Cli)
            {
                return Err(DeriveError::new(
                    span,
                    "conflicting source attributes: cannot combine `no_cli` with `cli` or `cli_only`",
                ));
            }
            attrs.cli_policy = LayerPolicy::Disable;
        }
        LayerKind::Config => {
            if attrs.config_policy == LayerPolicy::OptIn
                || attrs.only_source == Some(OnlySourceAttr::Config)
            {
                return Err(DeriveError::new(
                    span,
                    "conflicting source attributes: cannot combine `no_config` with `config` or `config_only`",
                ));
            }
            attrs.config_policy = LayerPolicy::Disable;
        }
        LayerKind::Env => {
            if attrs.env_policy == LayerPolicy::OptIn
                || matches!(attrs.env, FieldEnvAttr::Custom(_))
                || attrs.only_source == Some(OnlySourceAttr::Env)
            {
                return Err(DeriveError::new(
                    span,
                    "conflicting source attributes: cannot combine `no_env` with `env`, `env = ...`, or `env_only`",
                ));
            }
            attrs.env_policy = LayerPolicy::Disable;
            attrs.env = FieldEnvAttr::Disabled;
        }
    }
    Ok(())
}

fn parse_remap_attr(cur: &mut Cursor, span: Span) -> Result<RemapAttr, DeriveError> {
    let Some(TokenTree::Group(inner)) = cur.next() else {
        return Err(DeriveError::new(
            span,
            "expected `remap(\"canonical.path\" => \"cli.alias\")`",
        ));
    };
    if inner.delimiter() != Delimiter::Parenthesis {
        return Err(DeriveError::new(
            inner.span(),
            "expected parenthesized arguments for `remap(...)`",
        ));
    }
    let mut rcur = Cursor::new(inner.stream());
    let from_raw = expect_string_lit(&mut rcur, inner.span(), "remap source path")?;
    if !(rcur.eat_punct('=') && rcur.eat_punct('>')) {
        return Err(DeriveError::new(
            rcur.last_span(),
            "expected `=>` after source path in `remap(\"from\" => \"to\")`",
        ));
    }
    let to_raw = expect_string_lit(&mut rcur, inner.span(), "remap target path")?;

    let mut short: Option<(char, Span)> = None;
    let mut exclusive = false;
    let mut hidden = false;
    let mut deprecated: Option<String> = None;
    while !rcur.is_eof() {
        if !rcur.eat_punct(',') {
            return Err(DeriveError::new(
                rcur.last_span(),
                "expected `,` between `remap(...)` options",
            ));
        }
        if rcur.is_eof() {
            break;
        }
        let Some(TokenTree::Ident(opt)) = rcur.next() else {
            return Err(DeriveError::new(
                rcur.last_span(),
                "expected `short = 'x'`, `exclusive`, `hidden`, or `deprecated` in `remap(...)`",
            ));
        };
        match opt.to_string().as_str() {
            "short" => {
                if short.is_some() {
                    return Err(DeriveError::new(
                        opt.span(),
                        "duplicate `short` option in `remap(...)`",
                    ));
                }
                let ch = expect_eq_char(&mut rcur, opt.span(), "short")?;
                if !clic_syntax::is_valid_short_flag(ch) {
                    return Err(DeriveError::new(
                        opt.span(),
                        "`short` flag must be a printable ASCII character other than `-` or `=`",
                    ));
                }
                short = Some((ch, opt.span()));
            }
            "exclusive" => {
                if rcur.eat_punct('=') {
                    match rcur.next() {
                        Some(TokenTree::Ident(id)) if id.to_string() == "true" => {
                            exclusive = true;
                        }
                        Some(TokenTree::Ident(id)) if id.to_string() == "false" => {
                            exclusive = false;
                        }
                        _ => {
                            return Err(DeriveError::new(
                                opt.span(),
                                "expected `true` or `false` after `exclusive =`",
                            ));
                        }
                    }
                } else {
                    exclusive = true;
                }
            }
            "hidden" => {
                if rcur.eat_punct('=') {
                    match rcur.next() {
                        Some(TokenTree::Ident(id)) if id.to_string() == "true" => {
                            hidden = true;
                        }
                        Some(TokenTree::Ident(id)) if id.to_string() == "false" => {
                            hidden = false;
                        }
                        _ => {
                            return Err(DeriveError::new(
                                opt.span(),
                                "expected `true` or `false` after `hidden =`",
                            ));
                        }
                    }
                } else {
                    hidden = true;
                }
            }
            "deprecated" => {
                deprecated = Some(parse_deprecated_opt(&mut rcur, opt.span())?);
            }
            other => {
                return Err(DeriveError::new(
                    opt.span(),
                    format!(
                        "unknown option `{other}` in `remap(...)` (expected `short`, `exclusive`, `hidden`, or `deprecated`)"
                    ),
                ));
            }
        }
    }

    let (from, _) = crate::remap_pattern::parse_remap_pattern(&from_raw, "from", false)
        .map_err(|msg| DeriveError::new(inner.span(), msg))?;
    let (to, _) = crate::remap_pattern::parse_remap_pattern(&to_raw, "to", true)
        .map_err(|msg| DeriveError::new(inner.span(), msg))?;

    crate::remap_pattern::validate_remap_pair(&from, &to, &from_raw, &to_raw)
        .map_err(|msg| DeriveError::new(inner.span(), msg))?;

    if let Some((_, sp)) = short
        && (to.len() != 1 || !matches!(to[0], RemapSegAttr::Literal(_)))
    {
        return Err(DeriveError::new(
            sp,
            "`short` on `remap(...)` is only allowed when the target alias is a single static segment",
        ));
    }

    Ok(RemapAttr {
        from,
        to,
        short,
        exclusive,
        hidden,
        deprecated,
    })
}

fn parse_prompt_parens(group: Group, attrs: &mut FieldAttrs) -> Result<(), DeriveError> {
    let mut pcur = Cursor::new(group.stream());
    if pcur.is_eof() {
        return Err(DeriveError::new(
            group.span(),
            "expected `confirm` or a label string inside `prompt(...)`",
        ));
    }
    let mut label: Option<String> = None;
    while !pcur.is_eof() {
        match pcur.peek() {
            Some(TokenTree::Literal(_)) => {
                let s = expect_string_lit(&mut pcur, group.span(), "prompt")?;
                if label.is_some() {
                    return Err(DeriveError::new(
                        group.span(),
                        "duplicate label in `prompt(...)`",
                    ));
                }
                label = Some(s);
            }
            Some(TokenTree::Ident(_)) => {
                let Some(TokenTree::Ident(opt)) = pcur.next() else {
                    unreachable!()
                };
                match opt.to_string().as_str() {
                    "confirm" => {
                        if pcur.eat_punct('=') {
                            match pcur.next() {
                                Some(TokenTree::Ident(id)) if id.to_string() == "true" => {
                                    attrs.prompt_confirm = true;
                                }
                                Some(TokenTree::Ident(id)) if id.to_string() == "false" => {
                                    attrs.prompt_confirm = false;
                                }
                                _ => {
                                    return Err(DeriveError::new(
                                        opt.span(),
                                        "expected `true` or `false` after `confirm =`",
                                    ));
                                }
                            }
                        } else {
                            attrs.prompt_confirm = true;
                        }
                    }
                    "label" => {
                        let s = expect_eq_string(&mut pcur, opt.span(), "label")?;
                        if label.is_some() {
                            return Err(DeriveError::new(
                                opt.span(),
                                "duplicate label in `prompt(...)`",
                            ));
                        }
                        label = Some(s);
                    }
                    other => {
                        return Err(DeriveError::new(
                            opt.span(),
                            format!(
                                "unknown option `{other}` in `prompt(...)` (expected `confirm` or `label = \"...\"`)"
                            ),
                        ));
                    }
                }
            }
            _ => {
                return Err(DeriveError::new(
                    pcur.last_span(),
                    "expected `confirm`, `label = \"...\"`, or a label string in `prompt(...)`",
                ));
            }
        }
        pcur.eat_punct(',');
    }
    attrs.prompt = FieldPromptAttr::Always(label);
    Ok(())
}

fn parse_deprecated_opt(cur: &mut Cursor, span: Span) -> Result<String, DeriveError> {
    if cur.eat_punct('=') {
        expect_string_lit(cur, span, "deprecated")
    } else {
        Ok(String::new())
    }
}

fn collect_type_tokens(cur: &mut Cursor) -> Vec<TokenTree> {
    let mut out = Vec::new();
    let mut angle_depth: usize = 0;
    while let Some(tok) = cur.peek() {
        match tok {
            TokenTree::Punct(p) if p.as_char() == ',' && angle_depth == 0 => break,
            TokenTree::Punct(p) if p.as_char() == '<' => {
                angle_depth += 1;
                out.push(cur.next().unwrap());
            }
            TokenTree::Punct(p) if p.as_char() == '>' => {
                angle_depth = angle_depth.saturating_sub(1);
                out.push(cur.next().unwrap());
            }
            _ => out.push(cur.next().unwrap()),
        }
    }
    out
}

fn collect_expr_tokens(cur: &mut Cursor) -> Vec<TokenTree> {
    let mut out = Vec::new();
    let mut turbofish_depth: usize = 0;
    let mut prev_colons: u8 = 0;
    while let Some(tok) = cur.peek() {
        match tok {
            TokenTree::Punct(p) if p.as_char() == ',' && turbofish_depth == 0 => break,
            TokenTree::Punct(p) if p.as_char() == ':' => {
                prev_colons = prev_colons.saturating_add(1);
                out.push(cur.next().unwrap());
            }
            TokenTree::Punct(p) if p.as_char() == '<' => {
                if prev_colons >= 2 || turbofish_depth > 0 {
                    turbofish_depth += 1;
                }
                prev_colons = 0;
                out.push(cur.next().unwrap());
            }
            TokenTree::Punct(p) if p.as_char() == '>' => {
                turbofish_depth = turbofish_depth.saturating_sub(1);
                prev_colons = 0;
                out.push(cur.next().unwrap());
            }
            _ => {
                prev_colons = 0;
                out.push(cur.next().unwrap());
            }
        }
    }
    out
}

fn expect_eq_string(cur: &mut Cursor, span: Span, name: &str) -> Result<String, DeriveError> {
    if !cur.eat_punct('=') {
        return Err(DeriveError::new(
            span,
            format!("expected `{name} = \"...\"`"),
        ));
    }
    expect_string_lit(cur, span, name)
}

fn expect_eq_string_or_list(
    cur: &mut Cursor,
    span: Span,
    name: &str,
) -> Result<Vec<String>, DeriveError> {
    if !cur.eat_punct('=') {
        return Err(DeriveError::new(
            span,
            format!("expected `{name} = \"...\"` or `{name} = [\"...\", ...]"),
        ));
    }
    expect_string_or_list(cur, span, name)
}

fn expect_string_or_list(
    cur: &mut Cursor,
    span: Span,
    name: &str,
) -> Result<Vec<String>, DeriveError> {
    match cur.next() {
        Some(TokenTree::Literal(lit)) => Ok(vec![parse_string_lit(&lit)?]),
        Some(TokenTree::Group(group)) if group.delimiter() == Delimiter::Bracket => {
            let mut inner = Cursor::new(group.stream());
            let mut out = Vec::new();
            while !inner.is_eof() {
                out.push(expect_string_lit(&mut inner, group.span(), name)?);
                if !inner.eat_punct(',') && !inner.is_eof() {
                    return Err(DeriveError::new(
                        inner.last_span(),
                        format!("expected `,` between `{name}` entries"),
                    ));
                }
            }
            if out.is_empty() {
                return Err(DeriveError::new(
                    group.span(),
                    format!("`{name}` list must not be empty"),
                ));
            }
            Ok(out)
        }
        _ => Err(DeriveError::new(
            span,
            format!("expected string literal or `[\"...\"]` list for `{name}`"),
        )),
    }
}

fn expect_string_lit(cur: &mut Cursor, span: Span, name: &str) -> Result<String, DeriveError> {
    match cur.next() {
        Some(TokenTree::Literal(lit)) => parse_string_lit(&lit),
        _ => Err(DeriveError::new(
            span,
            format!("expected string literal for `{name}`"),
        )),
    }
}

fn validate_flag_name(val: &str, span: Span, name: &str) -> Result<(), DeriveError> {
    if val.is_empty()
        || val.starts_with('-')
        || val.contains('=')
        || val.chars().any(char::is_whitespace)
    {
        return Err(DeriveError::new(
            span,
            format!(
                "`{name}` must be a non-empty flag name without leading `-`, `=`, or whitespace"
            ),
        ));
    }
    Ok(())
}

fn expect_eq_bool(cur: &mut Cursor, span: Span, name: &str) -> Result<bool, DeriveError> {
    if !cur.eat_punct('=') {
        return Err(DeriveError::new(
            span,
            format!("expected `{name} = true` or `{name} = false`"),
        ));
    }
    match cur.next() {
        Some(TokenTree::Ident(id)) if id.to_string() == "true" => Ok(true),
        Some(TokenTree::Ident(id)) if id.to_string() == "false" => Ok(false),
        _ => Err(DeriveError::new(
            span,
            format!("expected `true` or `false` for `{name}`"),
        )),
    }
}

fn expect_eq_meta_flag(
    cur: &mut Cursor,
    span: Span,
    name: &str,
) -> Result<MetaFlagAttr, DeriveError> {
    if !cur.eat_punct('=') {
        return Err(DeriveError::new(
            span,
            format!("expected `{name} = \"...\"` or `{name} = false`"),
        ));
    }
    match cur.next() {
        Some(TokenTree::Ident(id)) if id.to_string() == "false" => Ok(MetaFlagAttr::Disabled),
        Some(TokenTree::Ident(id)) if id.to_string() == "true" => Ok(MetaFlagAttr::Default),
        Some(TokenTree::Literal(lit)) => {
            let val = parse_string_lit(&lit)?;
            validate_flag_name(&val, lit.span(), name)?;
            Ok(MetaFlagAttr::Renamed(val))
        }
        _ => Err(DeriveError::new(
            span,
            format!("expected string literal or `false` for `{name}`"),
        )),
    }
}

fn expect_eq_char(cur: &mut Cursor, span: Span, name: &str) -> Result<char, DeriveError> {
    if !cur.eat_punct('=') {
        return Err(DeriveError::new(span, format!("expected `{name} = 'x'`")));
    }
    match cur.next() {
        Some(TokenTree::Literal(lit)) => parse_char_lit(&lit),
        _ => Err(DeriveError::new(
            span,
            format!("expected character literal for `{name}`"),
        )),
    }
}

fn expect_eq_number(cur: &mut Cursor, span: Span, name: &str) -> Result<BoundNum, DeriveError> {
    if !cur.eat_punct('=') {
        return Err(DeriveError::new(
            span,
            format!("expected `{name} = <number>`"),
        ));
    }
    let negative = cur.eat_punct('-');
    let Some(TokenTree::Literal(lit)) = cur.next() else {
        return Err(DeriveError::new(
            span,
            format!("expected numeric literal for `{name}`"),
        ));
    };
    let raw = lit.to_string().replace('_', "");
    let signed = if negative {
        format!("-{raw}")
    } else {
        raw.clone()
    };

    if let Some(digits) = raw.strip_suffix("f32") {
        let text = if negative {
            format!("-{digits}")
        } else {
            digits.to_owned()
        };
        let value = text
            .parse::<f32>()
            .map_err(|_| DeriveError::new(lit.span(), format!("invalid float bound `{signed}`")))?;
        if !value.is_finite() {
            return Err(DeriveError::new(
                lit.span(),
                format!("float bound `{signed}` must be finite"),
            ));
        }
        return Ok(BoundNum::Float(f64::from(value)));
    }
    if let Some(digits) = raw.strip_suffix("f64") {
        let text = if negative {
            format!("-{digits}")
        } else {
            digits.to_owned()
        };
        let value = text
            .parse::<f64>()
            .map_err(|_| DeriveError::new(lit.span(), format!("invalid float bound `{signed}`")))?;
        if !value.is_finite() {
            return Err(DeriveError::new(
                lit.span(),
                format!("float bound `{signed}` must be finite"),
            ));
        }
        return Ok(BoundNum::Float(value));
    }

    for suffix in ["u128", "usize", "u64", "u32", "u16", "u8"] {
        if let Some(digits) = raw.strip_suffix(suffix) {
            if negative {
                return Err(DeriveError::new(
                    lit.span(),
                    format!("invalid integer bound `{signed}`"),
                ));
            }
            let parsed: Option<u128> = match suffix {
                "u8" => digits.parse::<u8>().ok().map(u128::from),
                "u16" => digits.parse::<u16>().ok().map(u128::from),
                "u32" => digits.parse::<u32>().ok().map(u128::from),
                "u64" => digits.parse::<u64>().ok().map(u128::from),
                "usize" => digits.parse::<usize>().ok().map(|v| v as u128),
                "u128" => digits.parse::<u128>().ok(),
                _ => None,
            };
            let Some(v) = parsed else {
                return Err(DeriveError::new(
                    lit.span(),
                    format!("invalid integer bound `{signed}`"),
                ));
            };
            return match i128::try_from(v) {
                Ok(s) => Ok(BoundNum::Int(s)),
                Err(_) => Ok(BoundNum::Uint(v)),
            };
        }
    }

    for suffix in ["i128", "isize", "i64", "i32", "i16", "i8"] {
        if let Some(digits) = raw.strip_suffix(suffix) {
            let text = if negative {
                format!("-{digits}")
            } else {
                digits.to_owned()
            };
            let parsed: Option<i128> = match suffix {
                "i8" => text.parse::<i8>().ok().map(i128::from),
                "i16" => text.parse::<i16>().ok().map(i128::from),
                "i32" => text.parse::<i32>().ok().map(i128::from),
                "i64" => text.parse::<i64>().ok().map(i128::from),
                "isize" => text.parse::<isize>().ok().map(|v| v as i128),
                "i128" => text.parse::<i128>().ok(),
                _ => None,
            };
            return match parsed {
                Some(v) => Ok(BoundNum::Int(v)),
                None => Err(DeriveError::new(
                    lit.span(),
                    format!("invalid integer bound `{signed}`"),
                )),
            };
        }
    }

    if signed.contains('.') || signed.contains('e') || signed.contains('E') {
        let value = signed
            .parse::<f64>()
            .map_err(|_| DeriveError::new(lit.span(), format!("invalid float bound `{signed}`")))?;
        if !value.is_finite() {
            return Err(DeriveError::new(
                lit.span(),
                format!("float bound `{signed}` must be finite"),
            ));
        }
        Ok(BoundNum::Float(value))
    } else if let Ok(v) = signed.parse::<i128>() {
        Ok(BoundNum::Int(v))
    } else if !negative && let Ok(v) = signed.parse::<u128>() {
        Ok(BoundNum::Uint(v))
    } else {
        Err(DeriveError::new(
            lit.span(),
            format!("invalid integer bound `{signed}`"),
        ))
    }
}

fn expect_eq_usize(cur: &mut Cursor, span: Span, name: &str) -> Result<usize, DeriveError> {
    if !cur.eat_punct('=') {
        return Err(DeriveError::new(
            span,
            format!("expected `{name} = <non-negative integer>`"),
        ));
    }
    if cur.eat_punct('-') {
        return Err(DeriveError::new(
            span,
            format!("`{name}` must be a non-negative integer"),
        ));
    }
    let Some(TokenTree::Literal(lit)) = cur.next() else {
        return Err(DeriveError::new(
            span,
            format!("expected non-negative integer literal for `{name}`"),
        ));
    };
    let raw = lit.to_string().replace('_', "");
    let digits = raw.strip_suffix("usize").unwrap_or(&raw);
    digits.parse::<usize>().map_err(|_| {
        DeriveError::new(
            lit.span(),
            format!("invalid non-negative integer `{raw}` for `{name}`"),
        )
    })
}

pub fn parse_string_lit(lit: &Literal) -> Result<String, DeriveError> {
    let raw = lit.to_string();
    if let Some(rest) = raw.strip_prefix('r') {
        let hashes = rest.bytes().take_while(|&b| b == b'#').count();
        let after = &rest[hashes..];
        if let Some(body) = after.strip_prefix('"')
            && body.len() > hashes
            && body.ends_with(&format!("\"{}", "#".repeat(hashes)))
        {
            return Ok(body[..body.len() - 1 - hashes].to_owned());
        }
        return Err(DeriveError::new(lit.span(), "invalid raw string literal"));
    }
    let Some(inner) = raw.strip_prefix('"').and_then(|s| s.strip_suffix('"')) else {
        return Err(DeriveError::new(lit.span(), "expected string literal"));
    };
    unescape_rust_str(inner, lit.span())
}

fn parse_char_lit(lit: &Literal) -> Result<char, DeriveError> {
    let raw = lit.to_string();
    let Some(inner) = raw.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) else {
        return Err(DeriveError::new(lit.span(), "expected character literal"));
    };
    let unescaped = unescape_rust_str(inner, lit.span())?;
    let mut chars = unescaped.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) => Ok(c),
        _ => Err(DeriveError::new(lit.span(), "invalid character literal")),
    }
}

fn unescape_rust_str(s: &str, span: Span) -> Result<String, DeriveError> {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some('\\') => out.push('\\'),
            Some('"') => out.push('"'),
            Some('\'') => out.push('\''),
            Some('0') => out.push('\0'),
            Some('\n') => {
                while matches!(chars.peek(), Some(' ' | '\t' | '\r' | '\n')) {
                    chars.next();
                }
            }
            Some('\r') if chars.peek() == Some(&'\n') => {
                chars.next();
                while matches!(chars.peek(), Some(' ' | '\t' | '\r' | '\n')) {
                    chars.next();
                }
            }
            Some('x') => {
                let hi = chars
                    .next()
                    .ok_or_else(|| DeriveError::new(span, "incomplete \\x escape"))?;
                let lo = chars
                    .next()
                    .ok_or_else(|| DeriveError::new(span, "incomplete \\x escape"))?;
                let byte = u8::from_str_radix(&format!("{hi}{lo}"), 16)
                    .map_err(|_| DeriveError::new(span, "invalid \\x escape"))?;
                out.push(char::from(byte));
            }
            Some('u') => {
                if chars.next() != Some('{') {
                    return Err(DeriveError::new(span, "expected `{` in \\u escape"));
                }
                let mut hex = String::new();
                for c in chars.by_ref() {
                    if c == '}' {
                        break;
                    }
                    if c != '_' {
                        hex.push(c);
                    }
                }
                let code = u32::from_str_radix(&hex, 16)
                    .map_err(|_| DeriveError::new(span, "invalid \\u escape"))?;
                let ch = char::from_u32(code).ok_or_else(|| {
                    DeriveError::new(span, "invalid unicode scalar in \\u escape")
                })?;
                out.push(ch);
            }
            _ => return Err(DeriveError::new(span, "unsupported escape sequence")),
        }
    }
    Ok(out)
}

fn tokens_to_display(tokens: &[TokenTree]) -> String {
    let mut out = String::new();
    for (i, tok) in tokens.iter().enumerate() {
        if i > 0
            && !matches!(tok, TokenTree::Punct(p) if matches!(p.as_char(), ',' | '.' | ';' | ')' | ']' | ':'))
            && !matches!(&tokens[i - 1], TokenTree::Punct(p) if matches!(p.as_char(), '.' | ':' | '-'))
        {
            out.push(' ');
        }
        out.push_str(&tok.to_string());
    }
    out
}

pub fn strip_raw_ident(ident: &str) -> &str {
    ident.strip_prefix("r#").unwrap_or(ident)
}

/// Creates a spanned `compile_error!(...)` token stream.
pub fn compile_error_stream(err: DeriveError) -> TokenStream {
    let mut lit = Literal::string(&err.message);
    lit.set_span(err.span);
    let mut group = Group::new(
        Delimiter::Parenthesis,
        TokenStream::from(TokenTree::Literal(lit)),
    );
    group.set_span(err.span);

    let mut bang = Punct::new('!', Spacing::Alone);
    bang.set_span(err.span);
    let mut semi = Punct::new(';', Spacing::Alone);
    semi.set_span(err.span);

    let ident = proc_macro::Ident::new("compile_error", err.span);
    TokenStream::from_iter([
        TokenTree::Ident(ident),
        TokenTree::Punct(bang),
        TokenTree::Group(group),
        TokenTree::Punct(semi),
    ])
}
