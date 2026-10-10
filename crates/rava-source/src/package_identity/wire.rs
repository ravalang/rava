//! Profile-aware public identity encoding over canonical semantic owners.
use super::{
    CheckedInstanceGraph, InputError, Instance, ModuleOwner,
    document::{Document, Value},
    encoding::{self, Record, Writer},
    graph::{Budget, domain},
};
use crate::{
    canonical::Error,
    identity::{
        IdentityError, InlineParameter, InlineType, ModuleIdentity, SymbolKey, SymbolKind,
        valid_digest,
    },
};
use std::mem::size_of;

#[derive(Clone, Copy, Debug)]
pub struct IdentityWireContext<'a> {
    resolved: bool,
    graph: Option<&'a CheckedInstanceGraph>,
}
impl<'a> IdentityWireContext<'a> {
    pub fn project_v1() -> Self {
        Self {
            resolved: false,
            graph: None,
        }
    }
    pub fn resolved_v2(graph: Option<&'a CheckedInstanceGraph>) -> Result<Self, IdentityError> {
        Ok(Self {
            resolved: true,
            graph,
        })
    }
    pub fn profile(&self) -> &'static str {
        if self.resolved {
            "resolved-v2"
        } else {
            "project-v1"
        }
    }
    pub fn graph(&self) -> Option<&'a CheckedInstanceGraph> {
        self.graph
    }
    pub fn check_module(&self, module: &ModuleIdentity) -> Result<(), IdentityError> {
        match module {
            ModuleIdentity::Project { domain } if !self.resolved => valid_name(domain),
            ModuleIdentity::Local { instance, domain }
            | ModuleIdentity::Published { instance, domain }
                if self.resolved =>
            {
                if !valid_digest(instance) || !self::domain(domain) {
                    return Err(IdentityError::Name);
                }
                let graph = self.graph.ok_or(IdentityError::Encoding)?;
                let published = matches!(module, ModuleIdentity::Published { .. });
                match graph.instance(instance) {
                    Some(Instance::Local { .. }) if !published => {}
                    Some(Instance::Published { .. }) if published => {}
                    _ => return Err(IdentityError::Encoding),
                }
                // Compare borrowed components; membership never allocates a provisional key.
                graph
                    .modules()
                    .iter()
                    .any(|row| {
                        row.domain == *domain
                            && match &row.owner {
                                ModuleOwner::Local { instance: owner } => {
                                    !published && owner.as_str() == instance
                                }
                                ModuleOwner::Published { instance: owner } => {
                                    published && owner.as_str() == instance
                                }
                                ModuleOwner::Standard { .. } => false,
                            }
                    })
                    .then_some(())
                    .ok_or(IdentityError::Encoding)
            }
            ModuleIdentity::Standalone { domain } if self.graph.is_none() => {
                domain.as_deref().map_or(Ok(()), valid_name)
            }
            ModuleIdentity::Core { catalog_digest } => valid_digest(catalog_digest)
                .then_some(())
                .ok_or(IdentityError::Digest),
            ModuleIdentity::Standard {
                bundle_digest,
                domain,
            } => {
                if !valid_digest(bundle_digest) {
                    return Err(IdentityError::Digest);
                }
                valid_name(domain)?;
                if !domain.starts_with("Rava.") {
                    return Err(IdentityError::Name);
                }
                if let Some(graph) = self.graph
                    && graph
                        .semantic_context()
                        .standard_bundle_digest
                        .as_ref()
                        .map(|value| value.as_str())
                        != Some(bundle_digest.as_str())
                {
                    return Err(IdentityError::Encoding);
                }
                Ok(())
            }
            _ => Err(IdentityError::Encoding),
        }
    }
    pub fn check_key(&self, key: &SymbolKey, maximum: usize) -> Result<(), IdentityError> {
        key.field_bytes(maximum)?;
        self.check_module(&key.module)
    }
    pub fn check_type(&self, ty: &InlineType, maximum: usize) -> Result<(), IdentityError> {
        ty.field_bytes(maximum)?;
        fn owners(context: &IdentityWireContext<'_>, ty: &InlineType) -> Result<(), IdentityError> {
            match ty {
                InlineType::Named {
                    declaration,
                    arguments,
                    ..
                } => {
                    context.check_module(&declaration.module)?;
                    for argument in arguments {
                        owners(context, argument)?;
                    }
                }
                InlineType::Parameter { owner, .. } => context.check_module(&owner.module)?,
                InlineType::Function {
                    parameters, result, ..
                } => {
                    for parameter in parameters {
                        owners(context, &parameter.ty)?;
                    }
                    owners(context, result)?;
                }
                InlineType::Validated { value, rule, .. } => {
                    owners(context, value)?;
                    context.check_module(&rule.module)?;
                }
                InlineType::Opaque { .. } => {}
            }
            Ok(())
        }
        owners(self, ty)
    }
    pub fn module_len(
        &self,
        module: &ModuleIdentity,
        maximum: usize,
    ) -> Result<usize, IdentityError> {
        self.check_module(module)?;
        encoding::measured_len(
            &WireModule {
                context: self,
                module,
            },
            maximum,
        )
        .map_err(map_error)
    }
    pub fn encode_module(
        &self,
        module: &ModuleIdentity,
        maximum: usize,
    ) -> Result<Vec<u8>, IdentityError> {
        self.check_module(module)?;
        encoding::bytes(
            &WireModule {
                context: self,
                module,
            },
            maximum,
        )
        .map_err(map_error)
    }
    /// Hash the canonical `{module, path}` source identity, including its final
    /// LF, without allocating. The returned bytes are lowercase ASCII hex.
    pub fn source_key(
        &self,
        module: &ModuleIdentity,
        path: Option<&str>,
        maximum_encoded_bytes: usize,
    ) -> Result<[u8; 64], IdentityError> {
        self.check_module(module)?;
        if path.is_some_and(|path| {
            path.is_empty()
                || path.contains(['\\', '\0'])
                || path.split('/').any(|part| matches!(part, "" | "." | ".."))
        }) || matches!(module, ModuleIdentity::Standalone { .. }) && path.is_some()
        {
            return Err(IdentityError::Name);
        }
        encoding::record_hash(
            &WireSource {
                module: WireModule {
                    context: self,
                    module,
                },
                path,
            },
            maximum_encoded_bytes,
        )
        .map_err(map_error)
    }
    pub fn key_len(&self, key: &SymbolKey, maximum: usize) -> Result<usize, IdentityError> {
        self.check_key(key, maximum)?;
        encoding::measured_len(&WireKey { context: self, key }, maximum).map_err(map_error)
    }
    pub fn encode_key(&self, key: &SymbolKey, maximum: usize) -> Result<Vec<u8>, IdentityError> {
        self.check_key(key, maximum)?;
        encoding::bytes(&WireKey { context: self, key }, maximum).map_err(map_error)
    }
    pub fn type_len(&self, ty: &InlineType, maximum: usize) -> Result<usize, IdentityError> {
        self.check_type(ty, maximum)?;
        encoding::measured_len(&WireType { context: self, ty }, maximum).map_err(map_error)
    }
    pub fn encode_type(&self, ty: &InlineType, maximum: usize) -> Result<Vec<u8>, IdentityError> {
        self.check_type(ty, maximum)?;
        encoding::bytes(&WireType { context: self, ty }, maximum).map_err(map_error)
    }
    /// Decode allowance covers the borrowed JSON index and new owned identity.
    pub fn decode_module(
        &self,
        bytes: &[u8],
        maximum: usize,
    ) -> Result<ModuleIdentity, IdentityError> {
        let mut budget = input_budget(bytes, maximum, size_of::<ModuleIdentity>())?;
        let document = Document::parse(bytes, &mut budget).map_err(map_error)?;
        self.read_module(document.root(), &mut budget)
            .map_err(map_error)
    }
    pub fn decode_key(&self, bytes: &[u8], maximum: usize) -> Result<SymbolKey, IdentityError> {
        let mut budget = input_budget(bytes, maximum, size_of::<SymbolKey>())?;
        let document = Document::parse(bytes, &mut budget).map_err(map_error)?;
        let result = self
            .read_key(document.root(), &mut budget)
            .map_err(map_error)?;
        self.check_key(&result, maximum)?;
        Ok(result)
    }
    pub fn decode_type(&self, bytes: &[u8], maximum: usize) -> Result<InlineType, IdentityError> {
        let mut budget = input_budget(bytes, maximum, size_of::<InlineType>())?;
        let document =
            Document::parse_with_depth_limit(bytes, &mut budget, 512).map_err(map_error)?;
        let result = self
            .read_type(document.root(), &mut budget, 0, &mut 0)
            .map_err(map_error)?;
        self.check_type(&result, maximum)?;
        Ok(result)
    }
}
fn valid_name(value: &str) -> Result<(), IdentityError> {
    (!value.is_empty() && !value.chars().any(char::is_control))
        .then_some(())
        .ok_or(IdentityError::Name)
}
fn map_error(error: InputError) -> IdentityError {
    if error.is_limit() {
        IdentityError::Limit
    } else {
        IdentityError::Encoding
    }
}
fn input_budget(bytes: &[u8], maximum: usize, header: usize) -> Result<Budget, IdentityError> {
    if bytes.len() > maximum {
        return Err(IdentityError::Limit);
    }
    Budget::with_limit(header, maximum).map_err(map_error)
}
struct WireModule<'a, 'b> {
    context: &'a IdentityWireContext<'b>,
    module: &'a ModuleIdentity,
}
struct WireSource<'a, 'b> {
    module: WireModule<'a, 'b>,
    path: Option<&'a str>,
}
impl Record for WireSource<'_, '_> {
    fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
        writer.object(&[("module", &self.module), ("path", &self.path)])
    }
}
struct WireKey<'a, 'b> {
    context: &'a IdentityWireContext<'b>,
    key: &'a SymbolKey,
}
struct WireType<'a, 'b> {
    context: &'a IdentityWireContext<'b>,
    ty: &'a InlineType,
}
struct WireTypes<'a, 'b> {
    context: &'a IdentityWireContext<'b>,
    types: &'a [InlineType],
}
struct WireParameters<'a, 'b> {
    context: &'a IdentityWireContext<'b>,
    parameters: &'a [InlineParameter],
}
struct WireParameter<'a, 'b> {
    context: &'a IdentityWireContext<'b>,
    parameter: &'a InlineParameter,
}
impl Record for WireModule<'_, '_> {
    fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
        match self.module {
            ModuleIdentity::Project { domain } => {
                writer.object(&[("domain", domain), ("origin", &"project")])
            }
            ModuleIdentity::Local { instance, domain }
            | ModuleIdentity::Published { instance, domain } => {
                let origin = if matches!(self.module, ModuleIdentity::Published { .. }) {
                    "published"
                } else if self
                    .context
                    .graph
                    .is_some_and(|graph| graph.root().as_str() == instance)
                {
                    "project"
                } else {
                    "local"
                };
                writer.object(&[
                    ("domain", domain),
                    ("instance", instance),
                    ("origin", &origin),
                ])
            }
            ModuleIdentity::Standalone { domain } => {
                writer.object(&[("domain", domain), ("origin", &"standalone")])
            }
            ModuleIdentity::Core { catalog_digest } => {
                writer.object(&[("catalog_digest", catalog_digest), ("origin", &"core")])
            }
            ModuleIdentity::Standard {
                bundle_digest,
                domain,
            } => writer.object(&[
                ("bundle_digest", bundle_digest),
                ("domain", domain),
                ("origin", &"standard"),
            ]),
        }
    }
}
impl Record for WireKey<'_, '_> {
    fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
        writer.object(&[
            ("kind", &kind(self.key.kind)),
            (
                "module",
                &WireModule {
                    context: self.context,
                    module: &self.key.module,
                },
            ),
            ("name", &self.key.name),
        ])
    }
}
impl Record for WireTypes<'_, '_> {
    fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
        writer.array(self.types.iter().map(|ty| WireType {
            context: self.context,
            ty,
        }))
    }
}
impl Record for WireParameters<'_, '_> {
    fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
        writer.array(self.parameters.iter().map(|parameter| WireParameter {
            context: self.context,
            parameter,
        }))
    }
}
impl Record for WireParameter<'_, '_> {
    fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
        writer.object(&[
            ("label", &self.parameter.label),
            (
                "type",
                &WireType {
                    context: self.context,
                    ty: &self.parameter.ty,
                },
            ),
        ])
    }
}
impl Record for WireType<'_, '_> {
    fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
        let context = self.context;
        match self.ty {
            InlineType::Named {
                declaration,
                arguments,
                opaque,
            } => writer.object(&[
                (
                    "arguments",
                    &WireTypes {
                        context,
                        types: arguments,
                    },
                ),
                (
                    "declaration",
                    &WireKey {
                        context,
                        key: declaration,
                    },
                ),
                ("kind", &"named"),
                ("opaque", opaque),
            ]),
            InlineType::Parameter { owner, ordinal } => writer.object(&[
                ("kind", &"parameter"),
                ("ordinal", &(*ordinal as u64)),
                (
                    "owner",
                    &WireKey {
                        context,
                        key: owner,
                    },
                ),
            ]),
            InlineType::Function {
                parameters,
                result,
                effects,
            } => writer.object(&[
                ("effects", effects),
                ("kind", &"function"),
                (
                    "parameters",
                    &WireParameters {
                        context,
                        parameters,
                    },
                ),
                (
                    "result",
                    &WireType {
                        context,
                        ty: result,
                    },
                ),
            ]),
            InlineType::Validated {
                value,
                rule,
                fingerprint,
            } => writer.object(&[
                ("fingerprint", fingerprint),
                ("kind", &"validated"),
                ("rule", &WireKey { context, key: rule }),
                ("value", &WireType { context, ty: value }),
            ]),
            InlineType::Opaque { token } => {
                writer.object(&[("kind", &"opaque"), ("token", &(*token as u64))])
            }
        }
    }
}
fn kind(kind: SymbolKind) -> &'static str {
    match kind {
        SymbolKind::Function => "function",
        SymbolKind::Record => "record",
        SymbolKind::Variant => "variant",
        SymbolKind::Alias => "alias",
        SymbolKind::Noun => "noun",
        SymbolKind::Members => "members",
        SymbolKind::Rule => "rule",
        SymbolKind::Constant => "constant",
        SymbolKind::Field => "field",
        SymbolKind::Case => "case",
        SymbolKind::Builtin => "builtin",
    }
}
fn read_kind(value: &str) -> Result<SymbolKind, InputError> {
    Ok(match value {
        "function" => SymbolKind::Function,
        "record" => SymbolKind::Record,
        "variant" => SymbolKind::Variant,
        "alias" => SymbolKind::Alias,
        "noun" => SymbolKind::Noun,
        "members" => SymbolKind::Members,
        "rule" => SymbolKind::Rule,
        "constant" => SymbolKind::Constant,
        "field" => SymbolKind::Field,
        "case" => SymbolKind::Case,
        "builtin" => SymbolKind::Builtin,
        _ => return Err(InputError("unknown symbol kind")),
    })
}

impl IdentityWireContext<'_> {
    fn read_module(
        &self,
        value: Value<'_>,
        budget: &mut Budget,
    ) -> Result<ModuleIdentity, InputError> {
        let origin = value.field("origin")?.ascii()?;
        let module = match origin {
            "project" if !self.resolved => {
                value.fields(&["domain", "origin"])?;
                ModuleIdentity::Project {
                    domain: value.field("domain")?.text(budget)?,
                }
            }
            "project" | "local" | "published" if self.resolved => {
                value.fields(&["domain", "instance", "origin"])?;
                let instance = value.field("instance")?.ascii()?;
                let graph = self
                    .graph
                    .ok_or(InputError("resolved module needs its package graph"))?;
                if (origin == "project") != (graph.root().as_str() == instance) {
                    return Err(InputError("module origin disagrees with selected root"));
                }
                let instance = budget.text(instance)?;
                let domain = value.field("domain")?.text(budget)?;
                if origin == "published" {
                    ModuleIdentity::Published { instance, domain }
                } else {
                    ModuleIdentity::Local { instance, domain }
                }
            }
            "standalone" => {
                value.fields(&["domain", "origin"])?;
                let domain = value.field("domain")?;
                ModuleIdentity::Standalone {
                    domain: if domain.null() {
                        None
                    } else {
                        Some(domain.text(budget)?)
                    },
                }
            }
            "core" => {
                value.fields(&["catalog_digest", "origin"])?;
                ModuleIdentity::Core {
                    catalog_digest: value.field("catalog_digest")?.text(budget)?,
                }
            }
            "standard" => {
                value.fields(&["bundle_digest", "domain", "origin"])?;
                ModuleIdentity::Standard {
                    bundle_digest: value.field("bundle_digest")?.text(budget)?,
                    domain: value.field("domain")?.text(budget)?,
                }
            }
            _ => return Err(InputError("module origin differs from identity profile")),
        };
        self.check_module(&module)
            .map_err(|_| InputError("module is outside the admitted identity context"))?;
        Ok(module)
    }
    fn read_key(&self, value: Value<'_>, budget: &mut Budget) -> Result<SymbolKey, InputError> {
        value.fields(&["kind", "module", "name"])?;
        let kind = read_kind(value.field("kind")?.ascii()?)?;
        let module = self.read_module(value.field("module")?, budget)?;
        let name = value.field("name")?;
        if name.count() == 0 || name.count() > 256 {
            return Err(InputError("symbol name exceeds its admitted bound"));
        }
        let mut words = budget.vector(name.count())?;
        for part in name.array()? {
            words.push(part.text(budget)?);
        }
        let key = SymbolKey {
            kind,
            module,
            name: words,
        };
        key.validate()
            .map_err(|_| InputError("invalid symbol identity"))?;
        Ok(key)
    }
    fn read_type(
        &self,
        value: Value<'_>,
        budget: &mut Budget,
        depth: usize,
        nodes: &mut usize,
    ) -> Result<InlineType, InputError> {
        *nodes += 1;
        if depth > 128 || *nodes > 65_536 {
            return Err(InputError("inline type exceeds its admitted bound"));
        }
        Ok(match value.field("kind")?.ascii()? {
            "named" => {
                value.fields(&["arguments", "declaration", "kind", "opaque"])?;
                let declaration = self.read_key(value.field("declaration")?, budget)?;
                let entries = value.field("arguments")?;
                let mut arguments = budget.vector(entries.count())?;
                for argument in entries.array()? {
                    arguments.push(self.read_type(argument, budget, depth + 1, nodes)?);
                }
                InlineType::Named {
                    declaration,
                    arguments,
                    opaque: value.field("opaque")?.boolean()?,
                }
            }
            "parameter" => {
                value.fields(&["kind", "ordinal", "owner"])?;
                InlineType::Parameter {
                    owner: self.read_key(value.field("owner")?, budget)?,
                    ordinal: quantity(value.field("ordinal")?)?,
                }
            }
            "function" => {
                value.fields(&["effects", "kind", "parameters", "result"])?;
                let entries = value.field("parameters")?;
                if entries.count() > 256 {
                    return Err(InputError("function exceeds 256 parameters"));
                }
                let mut parameters = budget.vector(entries.count())?;
                for parameter in entries.array()? {
                    parameter.fields(&["label", "type"])?;
                    parameters.push(InlineParameter {
                        label: parameter.field("label")?.text(budget)?,
                        ty: self.read_type(parameter.field("type")?, budget, depth + 1, nodes)?,
                    });
                }
                budget.reserve(size_of::<InlineType>())?;
                let result =
                    Box::new(self.read_type(value.field("result")?, budget, depth + 1, nodes)?);
                let entries = value.field("effects")?;
                if entries.count() > 8 {
                    return Err(InputError("function exceeds supported effect count"));
                }
                let mut effects = budget.vector(entries.count())?;
                for effect in entries.array()? {
                    effects.push(effect.text(budget)?);
                }
                InlineType::Function {
                    parameters,
                    result,
                    effects,
                }
            }
            "validated" => {
                value.fields(&["fingerprint", "kind", "rule", "value"])?;
                let fingerprint = value.field("fingerprint")?.text(budget)?;
                let rule = self.read_key(value.field("rule")?, budget)?;
                budget.reserve(size_of::<InlineType>())?;
                let value =
                    Box::new(self.read_type(value.field("value")?, budget, depth + 1, nodes)?);
                InlineType::Validated {
                    value,
                    rule,
                    fingerprint,
                }
            }
            "opaque" => {
                value.fields(&["kind", "token"])?;
                InlineType::Opaque {
                    token: quantity(value.field("token")?)?,
                }
            }
            _ => return Err(InputError("unknown inline type kind")),
        })
    }
}
fn quantity(value: Value<'_>) -> Result<usize, InputError> {
    usize::try_from(value.number()?).map_err(|_| InputError("identity quantity exceeds usize"))
}
