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
    pub doc: String,
    pub attrs: ContainerAttrs,
    pub fields: Vec<FieldDef>,
}

pub struct EnumItem {
    pub ident: String,
    pub variants: Vec<VariantDef>,
}

pub struct VariantDef {
    pub ident: String,
    pub span: Span,
    pub cli_name: String,
    pub config_key: String,
    pub doc: String,
    pub no_cli: bool,
    pub no_config: bool,
    pub no_env: bool,
    pub remaps: Vec<RemapAttr>,
    pub kind: VariantKind,
}

pub enum VariantKind {
    Unit,
    Newtype(Vec<TokenTree>),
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
    pub print_default_config: MetaFlagAttr,
    pub completions: MetaFlagAttr,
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
            print_default_config: MetaFlagAttr::Default,
            completions: MetaFlagAttr::Default,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RemapSegAttr {
    Literal(String),
    Capture(u8),
}

pub struct RemapAttr {
    pub from: Vec<RemapSegAttr>,
    pub to: Vec<RemapSegAttr>,
    pub short: Option<(char, Span)>,
    pub exclusive: bool,
}

pub struct ContainerAttrs {
    pub has_root_attr: bool,
    pub name: Option<String>,
    pub version: VersionAttr,
    pub about: Option<String>,
    pub env_prefix: EnvPrefixAttr,
    pub strict_env: bool,
    pub discover: DiscoverAttrs,
    pub config_name: Option<String>,
    pub interactive: bool,
    pub overrides: OverrideSyntaxAttr,
    pub meta: MetaAttrs,
    pub redacted: Option<String>,
    pub no_cli: bool,
    pub no_config: bool,
    pub no_env: bool,
    pub remaps: Vec<RemapAttr>,
}

impl Default for ContainerAttrs {
    fn default() -> Self {
        Self {
            has_root_attr: false,
            name: None,
            version: VersionAttr::None,
            about: None,
            env_prefix: EnvPrefixAttr::Auto,
            strict_env: false,
            discover: DiscoverAttrs::default(),
            config_name: None,
            interactive: false,
            overrides: OverrideSyntaxAttr::Flag,
            meta: MetaAttrs::default(),
            redacted: None,
            no_cli: false,
            no_config: false,
            no_env: false,
            remaps: Vec::new(),
        }
    }
}

pub enum DefaultAttr {
    None,
    TraitDefault,
    Expr {
        tokens: Vec<TokenTree>,
        is_string_lit: bool,
        display: String,
    },
}

pub enum FieldEnvAttr {
    Default,
    Custom(String),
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
    Float(f64),
}

pub struct FieldAttrs {
    pub short: Option<(char, Span)>,
    pub long: Option<(String, Span)>,
    pub positional: bool,
    pub subcommand: bool,
    pub flatten: bool,
    pub count: bool,
    pub default: DefaultAttr,
    pub env: FieldEnvAttr,
    pub only_source: Option<OnlySourceAttr>,
    pub cli_policy: LayerPolicy,
    pub config_policy: LayerPolicy,
    pub env_policy: LayerPolicy,
    pub prompt: FieldPromptAttr,
    pub allow_cli: bool,
    pub min: Option<BoundNum>,
    pub max: Option<BoundNum>,
    pub non_empty: bool,
    pub validate: Option<Vec<TokenTree>>,
    pub conflicts_with: Vec<String>,
    pub requires: Vec<String>,
    pub hidden: bool,
}

impl Default for FieldAttrs {
    fn default() -> Self {
        Self {
            short: None,
            long: None,
            positional: false,
            subcommand: false,
            flatten: false,
            count: false,
            default: DefaultAttr::None,
            env: FieldEnvAttr::Default,
            only_source: None,
            cli_policy: LayerPolicy::Inherit,
            config_policy: LayerPolicy::Inherit,
            env_policy: LayerPolicy::Inherit,
            prompt: FieldPromptAttr::Inherit,
            allow_cli: false,
            min: None,
            max: None,
            non_empty: false,
            validate: None,
            conflicts_with: Vec::new(),
            requires: Vec::new(),
            hidden: false,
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
            let fields = match cur.next() {
                Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Brace => {
                    parse_named_fields(g.stream())?
                }
                Some(TokenTree::Punct(p)) if p.as_char() == ';' => Vec::new(),
                Some(other) => {
                    return Err(DeriveError::new(
                        other.span(),
                        "#[derive(Clic)] requires a struct with named fields",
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
                doc,
                attrs,
                fields,
            })))
        }
        "enum" => {
            for group in clic_attr_groups(&raw_attrs)? {
                if !group.stream().is_empty() {
                    return Err(DeriveError::new(
                        group.span(),
                        "container-level `#[clic(...)]` attributes are only supported on structs",
                    ));
                }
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
            Ok(Item::Enum(EnumItem { ident, variants }))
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
            .unwrap_or_else(|| to_kebab_case(clean));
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
                let _inner_attrs = parse_outer_attrs(&mut tcur)?;
                skip_visibility(&mut tcur);
                let ty = collect_type_tokens(&mut tcur);
                tcur.eat_punct(',');
                if ty.is_empty() || !tcur.is_eof() {
                    return Err(DeriveError::new(
                        tuple.span(),
                        "#[derive(Clic)] tuple variants must have exactly one payload type",
                    ));
                }
                VariantKind::Newtype(ty)
            }
            _ => VariantKind::Unit,
        };
        if cur.eat_punct('=') {
            return Err(DeriveError::new(
                ident.span(),
                "#[derive(Clic)] does not support explicit enum discriminants",
            ));
        }
        cur.eat_punct(',');
        variants.push(VariantDef {
            ident: ident_str,
            span: ident.span(),
            cli_name,
            config_key,
            doc,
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
            "about" | "no_cli" | "no_config" | "no_env" | "remap"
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
                        other => {
                            return Err(DeriveError::new(
                                layer.span(),
                                format!(
                                    "unknown discovery layer `{other}` (expected `system`, `user`, `walk_up`, or `local`)"
                                ),
                            ));
                        }
                    }
                    dcur.eat_punct(',');
                }
            }
            "config_name" => {
                let val = expect_eq_string(&mut cur, key.span(), "config_name")?;
                if val.is_empty() {
                    return Err(DeriveError::new(
                        key.span(),
                        "`config_name` must not be empty",
                    ));
                }
                attrs.config_name = Some(val);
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
            "print_default_config" => {
                meta.print_default_config =
                    expect_eq_meta_flag(&mut cur, key.span(), "print_default_config")?;
            }
            "completions" => {
                meta.completions = expect_eq_meta_flag(&mut cur, key.span(), "completions")?;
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
                if !ch.is_ascii_alphanumeric() {
                    return Err(DeriveError::new(
                        key.span(),
                        "`short` flag must be an ASCII letter or digit",
                    ));
                }
                attrs.short = Some((ch, key.span()));
            }
            "long" => {
                let val = expect_eq_string(&mut cur, key.span(), "long")?;
                if val.is_empty() || val.starts_with('-') {
                    return Err(DeriveError::new(
                        key.span(),
                        "`long` flag must be non-empty and must not start with `-`",
                    ));
                }
                attrs.long = Some((val, key.span()));
            }
            "positional" => attrs.positional = true,
            "subcommand" => attrs.subcommand = true,
            "flatten" => attrs.flatten = true,
            "count" => attrs.count = true,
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
                    attrs.default = DefaultAttr::Expr {
                        tokens: expr,
                        is_string_lit,
                        display,
                    };
                } else {
                    attrs.default = DefaultAttr::TraitDefault;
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
                    let val = expect_string_lit(&mut cur, key.span(), "env")?;
                    if val.is_empty() {
                        return Err(DeriveError::new(
                            key.span(),
                            "`env` variable name must not be empty",
                        ));
                    }
                    attrs.env = FieldEnvAttr::Custom(val);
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
            "min" => attrs.min = Some(expect_eq_number(&mut cur, key.span(), "min")?),
            "max" => attrs.max = Some(expect_eq_number(&mut cur, key.span(), "max")?),
            "non_empty" => attrs.non_empty = true,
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
                attrs.validate = Some(path);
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

const MAX_REMAP_SEGS: usize = 16;
const MAX_REMAP_CAPTURES: usize = 8;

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
                "expected `short = 'x'` or `exclusive` in `remap(...)`",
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
                if !ch.is_ascii_alphanumeric() {
                    return Err(DeriveError::new(
                        opt.span(),
                        "`short` flag must be an ASCII letter or digit",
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
            other => {
                return Err(DeriveError::new(
                    opt.span(),
                    format!(
                        "unknown option `{other}` in `remap(...)` (expected `short` or `exclusive`)"
                    ),
                ));
            }
        }
    }

    let from = parse_remap_pattern(&from_raw, inner.span(), false)?;
    let to = parse_remap_pattern(&to_raw, inner.span(), true)?;

    // Verify 1..=k capture bijection between `from` and `to`.
    let mut from_caps = [0u8; MAX_REMAP_CAPTURES];
    let mut to_caps = [0u8; MAX_REMAP_CAPTURES];
    let mut max_cap = 0usize;
    for seg in &from {
        if let RemapSegAttr::Capture(n) = *seg {
            let idx = (n - 1) as usize;
            if from_caps[idx] > 0 {
                return Err(DeriveError::new(
                    inner.span(),
                    format!("duplicate capture `{{{n}}}` in remap source `{from_raw}`"),
                ));
            }
            from_caps[idx] = 1;
            if n as usize > max_cap {
                max_cap = n as usize;
            }
        }
    }
    for seg in &to {
        if let RemapSegAttr::Capture(n) = *seg {
            let idx = (n - 1) as usize;
            if to_caps[idx] > 0 {
                return Err(DeriveError::new(
                    inner.span(),
                    format!("duplicate capture `{{{n}}}` in remap target `{to_raw}`"),
                ));
            }
            to_caps[idx] = 1;
            if n as usize > max_cap {
                max_cap = n as usize;
            }
        }
    }
    for i in 0..max_cap {
        let num = i + 1;
        if from_caps[i] == 0 {
            return Err(DeriveError::new(
                inner.span(),
                format!("remap capture `{{{num}}}` is missing from source `{from_raw}`"),
            ));
        }
        if to_caps[i] == 0 {
            return Err(DeriveError::new(
                inner.span(),
                format!("remap capture `{{{num}}}` is missing from target `{to_raw}`"),
            ));
        }
    }

    if let Some((_, sp)) = short
        && (to.len() != 1 || !matches!(to[0], RemapSegAttr::Literal(_)))
    {
        return Err(DeriveError::new(
            sp,
            "`short` on `remap(...)` is only allowed when the target alias is a single static segment",
        ));
    }

    if from.len() == to.len()
        && from.iter().zip(to.iter()).all(|(a, b)| match (a, b) {
            (RemapSegAttr::Capture(x), RemapSegAttr::Capture(y)) => x == y,
            (RemapSegAttr::Literal(x), RemapSegAttr::Literal(y)) => {
                x.replace('_', "-") == y.replace('_', "-")
            }
            _ => false,
        })
    {
        return Err(DeriveError::new(
            inner.span(),
            format!("remap `{from_raw}` => `{to_raw}` maps a path onto itself"),
        ));
    }

    Ok(RemapAttr {
        from,
        to,
        short,
        exclusive,
    })
}

fn parse_remap_pattern(
    raw: &str,
    span: Span,
    is_target: bool,
) -> Result<Vec<RemapSegAttr>, DeriveError> {
    if raw.is_empty() {
        return Err(DeriveError::new(
            span,
            "remap path pattern must not be empty",
        ));
    }
    let mut segs = Vec::new();
    let mut used_star = false;
    let mut used_numbered = false;
    let mut next_star: u8 = 1;

    let bytes = raw.as_bytes();
    let mut pos = 0usize;
    loop {
        if pos >= bytes.len() {
            return Err(DeriveError::new(
                span,
                format!("remap pattern `{raw}` has an empty segment"),
            ));
        }
        let seg = if bytes[pos] == b'"' {
            pos += 1;
            let mut lit = String::new();
            let mut closed = false;
            while pos < bytes.len() {
                let b = bytes[pos];
                if b == b'\\' {
                    pos += 1;
                    if pos >= bytes.len() {
                        return Err(DeriveError::new(
                            span,
                            format!("unterminated escape in remap pattern `{raw}`"),
                        ));
                    }
                    let esc = bytes[pos] as char;
                    match esc {
                        '"' | '\\' => lit.push(esc),
                        other => {
                            return Err(DeriveError::new(
                                span,
                                format!("unsupported escape `\\{other}` in remap pattern `{raw}`"),
                            ));
                        }
                    }
                    pos += 1;
                } else if b == b'"' {
                    pos += 1;
                    closed = true;
                    break;
                } else {
                    let ch = raw[pos..].chars().next().unwrap();
                    lit.push(ch);
                    pos += ch.len_utf8();
                }
            }
            if !closed {
                return Err(DeriveError::new(
                    span,
                    format!("unterminated quoted segment in remap pattern `{raw}`"),
                ));
            }
            if lit.is_empty() {
                return Err(DeriveError::new(
                    span,
                    format!("remap pattern `{raw}` has an empty quoted segment"),
                ));
            }
            if pos < bytes.len() && bytes[pos] != b'.' {
                return Err(DeriveError::new(
                    span,
                    format!("expected `.` after quoted segment in remap pattern `{raw}`"),
                ));
            }
            RemapSegAttr::Literal(lit)
        } else {
            let start = pos;
            while pos < bytes.len() && bytes[pos] != b'.' {
                pos += 1;
            }
            let part = &raw[start..pos];
            if part.is_empty() {
                return Err(DeriveError::new(
                    span,
                    format!("remap pattern `{raw}` has an empty segment"),
                ));
            }
            if part == "*" {
                used_star = true;
                if next_star as usize > MAX_REMAP_CAPTURES {
                    return Err(DeriveError::new(
                        span,
                        format!(
                            "remap pattern `{raw}` exceeds maximum of {MAX_REMAP_CAPTURES} captures"
                        ),
                    ));
                }
                let id = next_star;
                next_star += 1;
                RemapSegAttr::Capture(id)
            } else if let Some(inner) = part.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
                used_numbered = true;
                let Ok(num) = inner.parse::<u8>() else {
                    return Err(DeriveError::new(
                        span,
                        format!(
                            "invalid capture placeholder `{part}` in remap pattern `{raw}` (expected `{{1}}`..=`{{{MAX_REMAP_CAPTURES}}}`)"
                        ),
                    ));
                };
                if num == 0 || num as usize > MAX_REMAP_CAPTURES {
                    return Err(DeriveError::new(
                        span,
                        format!(
                            "capture placeholder `{part}` out of range (expected `{{1}}`..=`{{{MAX_REMAP_CAPTURES}}}`)"
                        ),
                    ));
                }
                RemapSegAttr::Capture(num)
            } else {
                if part.contains('*') || part.contains('{') || part.contains('}') {
                    return Err(DeriveError::new(
                        span,
                        format!(
                            "wildcards `*` and `{{N}}` must occupy a full segment in remap pattern `{raw}`"
                        ),
                    ));
                }
                if part.contains('=') || part.chars().any(char::is_whitespace) {
                    return Err(DeriveError::new(
                        span,
                        format!(
                            "unquoted segment `{part}` in remap pattern `{raw}` must not contain `=` or whitespace"
                        ),
                    ));
                }
                RemapSegAttr::Literal(part.to_owned())
            }
        };

        if is_target
            && segs.is_empty()
            && let RemapSegAttr::Literal(ref lit) = seg
            && (lit.starts_with('-') || lit.contains('=') || lit.chars().any(char::is_whitespace))
        {
            return Err(DeriveError::new(
                span,
                format!(
                    "remap alias root `{lit}` must not start with `-` or contain `=` or whitespace"
                ),
            ));
        }

        segs.push(seg);
        if segs.len() > MAX_REMAP_SEGS {
            return Err(DeriveError::new(
                span,
                format!("remap pattern `{raw}` exceeds maximum of {MAX_REMAP_SEGS} segments"),
            ));
        }

        if pos == bytes.len() {
            break;
        }
        // Consume `.` separator.
        pos += 1;
    }

    if used_star && used_numbered {
        return Err(DeriveError::new(
            span,
            format!("remap pattern `{raw}` cannot mix `*` and numbered `{{N}}` captures"),
        ));
    }

    Ok(segs)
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
    let signed = if negative { format!("-{raw}") } else { raw };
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
    } else {
        signed
            .parse::<i128>()
            .map(BoundNum::Int)
            .map_err(|_| DeriveError::new(lit.span(), format!("invalid integer bound `{signed}`")))
    }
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

pub fn to_kebab_case(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let chars: Vec<char> = input.chars().collect();
    for (i, &ch) in chars.iter().enumerate() {
        if ch == '_' {
            out.push('-');
        } else if ch.is_ascii_uppercase() {
            if i > 0 {
                let prev = chars[i - 1];
                let next_lower = chars.get(i + 1).is_some_and(|c| c.is_ascii_lowercase());
                if prev.is_ascii_lowercase()
                    || prev.is_ascii_digit()
                    || (prev.is_ascii_uppercase() && next_lower)
                {
                    out.push('-');
                }
            }
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}

/// Converts a `TokenTree` slice back into Rust source text with exact tokens.
pub fn tokens_to_string(tokens: &[TokenTree]) -> String {
    let mut out = String::new();
    for tok in tokens {
        match tok {
            TokenTree::Punct(p) if p.spacing() == Spacing::Joint => {
                out.push(p.as_char());
            }
            TokenTree::Punct(p) => {
                out.push(p.as_char());
                out.push(' ');
            }
            other => {
                out.push_str(&other.to_string());
                out.push(' ');
            }
        }
    }
    out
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
