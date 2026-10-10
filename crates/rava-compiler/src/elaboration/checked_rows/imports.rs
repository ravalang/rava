//! Canonical checked types regain only the receiving row's admitted identities.
use super::*;
use crate::metadata::admission as allocation;
use rava_source::identity::{InlineType, ModuleIdentity, SymbolKey, SymbolKind};
use std::cell::RefCell;
mod core_facts;
pub(super) use core_facts::{
    query as core_facts_with_work, workspace_bytes as core_facts_workspace_bytes,
};

#[derive(Clone, Copy)]
pub(super) struct Nominal<'a> {
    pub(super) key: &'a SymbolKey,
    pub(super) name: &'a str,
    pub(super) arity: usize,
    pub(super) opaque: bool,
}
#[derive(Clone, Copy)]
pub(super) struct Rule<'a> {
    pub(super) key: &'a SymbolKey,
    pub(super) name: &'a str,
    pub(super) fingerprint: &'a str,
}
#[derive(Clone, Debug)]
pub(super) struct ReceivingRigid {
    pub(super) id: usize,
    pub(super) name: Arc<str>,
    pub(super) span: Span,
}
enum RigidAuthority<'a, 'm> {
    #[cfg(test)]
    Checker(CheckedRowView<'a, 'm>),
    Imported {
        values: &'a [ReceivingRigid],
        _module: std::marker::PhantomData<&'m ()>,
    },
}
pub(in crate::elaboration) struct TypeRebinding<'a, 'm> {
    rigids: RigidAuthority<'a, 'm>,
    nominals: Vec<Nominal<'a>>,
    rules: Vec<Rule<'a>>,
    metadata_bytes: usize,
    peak_metadata_bytes: usize,
}
pub(in crate::elaboration) struct ReboundRowType {
    value: Ty,
    metadata_bytes: usize,
    peak_metadata_bytes: usize,
}
fn invalid(span: Span, detail: &str) -> Diagnostic {
    interface_concepts::reference_failure("imported checked type", detail, span)
}
impl<'a, 'm> TypeRebinding<'a, 'm> {
    #[cfg(test)]
    pub(in crate::elaboration) fn new(
        target: CheckedRowView<'a, 'm>,
        retained: usize,
        span: Span,
    ) -> Result<Self, Diagnostic> {
        let checker = target.checker();
        let calls = &checker.standard_intrinsics;
        let owners = calls.source_ownership()?.ok_or_else(|| {
            invalid(
                span,
                "Receiving types need their admitted original source owners.",
            )
        })?;
        let mut budget = Budget::package(MAXIMUM, span, "type rebinding metadata bytes");
        budget.reserve(retained)?;
        budget.reserve(size_of::<Self>())?;
        let count = calls
            .declarations
            .iter()
            .filter(|(name, origin)| {
                matches!(origin.key.kind, SymbolKind::Record | SymbolKind::Variant)
                    || crate::standard_intrinsics::carrier_of(name).is_some()
            })
            .count();
        let mut nominals = budget.vector::<Nominal<'_>>(count)?;
        for (name, origin) in &calls.declarations {
            if let Some(carrier) = crate::standard_intrinsics::carrier_of(name) {
                let alias = calls
                    .declarations
                    .iter()
                    .find(|(_, value)| {
                        value.key.module == origin.key.module
                            && value.key.kind == SymbolKind::Alias
                            && value.key.name == [carrier.alias]
                    })
                    .ok_or_else(|| {
                        invalid(span, "A bundled carrier needs its admitted Standard alias.")
                    })?;
                let (alias_name, alias) = alias;
                if !matches!(&origin.key.module, ModuleIdentity::Standard { bundle_digest, domain }
                    if bundle_digest == rava_stdlib::BUNDLE_DIGEST && domain == carrier.domain)
                    || owners.declaration(&alias.key).is_none()
                {
                    return Err(invalid(
                        span,
                        "A bundled carrier needs its exact Standard source identity.",
                    ));
                }
                if let Some(imported) = checker.imported_headers.alias(alias_name) {
                    if imported.original.key != alias.key
                        || imported.original._public != alias.public
                        || !imported.parameters.is_empty()
                        || !matches!(&imported.target, Ty::Named(target, arguments)
                            if target == name && arguments.is_empty())
                        || owners.declaration(&alias.key).is_none_or(|original| {
                            original.declaration_span() != imported.original.declaration_span
                        })
                    {
                        return Err(invalid(
                            span,
                            "A bundled carrier keeps its completed imported alias and exact original target.",
                        ));
                    }
                } else if !checker.aliases.contains_key(alias_name) {
                    return Err(invalid(
                        span,
                        "A bundled carrier needs its completed local or imported alias contract.",
                    ));
                }
                nominals.push(Nominal {
                    key: &alias.key,
                    name,
                    arity: 0,
                    opaque: true,
                });
                continue;
            }
            if !matches!(origin.key.kind, SymbolKind::Record | SymbolKind::Variant) {
                // Ordinary aliases are expanded by source type resolution.
                continue;
            }
            let (kind, declaration_span, arity) =
                if let Some(concept) = checker.checked_concept(name) {
                    if concept.declaration != origin.key {
                        return Err(invalid(
                            span,
                            "A receiving nominal keeps its exact checked canonical identity.",
                        ));
                    }
                    let kind = match &concept.members {
                        concepts::CheckedMembers::Record(_) => SymbolKind::Record,
                        concepts::CheckedMembers::Variant(_) => SymbolKind::Variant,
                    };
                    (kind, concept.declaration_span, concept.parameters.len())
                } else {
                    let declaration = checker.declarations.get(name).ok_or_else(|| {
                        invalid(
                            span,
                            "A receiving nominal identity needs its complete checked concept.",
                        )
                    })?;
                    let kind = match declaration {
                        Declaration::Record(_) => SymbolKind::Record,
                        Declaration::Variant(_) => SymbolKind::Variant,
                    };
                    (kind, declaration.span(), declaration.generics().len())
                };
            let original = owners.declaration(&origin.key).ok_or_else(|| {
                invalid(
                    span,
                    "A receiving nominal needs its exact original declaration.",
                )
            })?;
            if original.declaration_span() != declaration_span
                || original.kind() != kind
                || origin.key.kind != kind
            {
                return Err(invalid(
                    span,
                    "The receiving nominal differs from its original identity.",
                ));
            }
            nominals.push(Nominal {
                key: &origin.key,
                name,
                arity,
                opaque: !origin.public
                    && matches!(origin.key.module, ModuleIdentity::Standard { .. }),
            });
        }
        nominals.sort_unstable_by(|a, b| a.key.cmp(b.key));
        if nominals.windows(2).any(|rows| rows[0].key == rows[1].key) {
            return Err(invalid(
                span,
                "A canonical nominal needs one receiving identity.",
            ));
        }
        let mut rules = budget.vector::<Rule<'_>>(
            checker
                .rules
                .len()
                .saturating_add(checker.imported_headers.rules.len()),
        )?;
        let local = checker.rules.iter().map(|(name, rule)| {
            (
                name.as_str(),
                rule.fingerprint.as_str(),
                rule.declaration.span,
                None,
            )
        });
        let imported = checker.imported_headers.rules.iter().map(|rule| {
            (
                rule.original.name.as_str(),
                rule.fingerprint.as_str(),
                rule.original.declaration_span,
                Some(&rule.original),
            )
        });
        for (name, fingerprint, declaration_span, imported) in local.chain(imported) {
            let origin = calls
                .symbols
                .iter()
                .find_map(|((kind, local), value)| {
                    (*kind == SymbolKind::Rule && local == name).then_some(value)
                })
                .ok_or_else(|| {
                    invalid(
                        span,
                        "A receiving rule needs its admitted declaration identity.",
                    )
                })?;
            if origin.key.kind != SymbolKind::Rule
                || imported.is_some_and(|original| {
                    original.key != origin.key || original._public != origin.public
                })
                || owners.declaration(&origin.key).is_none_or(|original| {
                    original.kind() != SymbolKind::Rule
                        || original.declaration_span() != declaration_span
                })
                || !rava_source::identity::valid_digest(fingerprint)
            {
                return Err(invalid(
                    span,
                    "A receiving rule needs its checked original and fingerprint.",
                ));
            }
            rules.push(Rule {
                key: &origin.key,
                name,
                fingerprint,
            });
        }
        rules.sort_unstable_by(|a, b| a.key.cmp(b.key));
        if rules.windows(2).any(|rows| rows[0].key == rows[1].key) {
            return Err(invalid(
                span,
                "A canonical rule needs one receiving identity.",
            ));
        }
        Ok(Self {
            rigids: RigidAuthority::Checker(target),
            nominals,
            rules,
            metadata_bytes: budget.used() - retained,
            peak_metadata_bytes: budget.peak() - retained,
        })
    }
    /// The receiving installer supplies its predeclared, original-validated
    /// identities. Borrowed inputs and rigid names remain in its live baseline.
    pub(super) fn from_inventory(
        nominals: &[Nominal<'a>],
        rules: &[Rule<'a>],
        rigids: &'a [ReceivingRigid],
        retained: usize,
        span: Span,
        work: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<Self, Diagnostic> {
        let mut budget = Budget::package(MAXIMUM, span, "type rebinding metadata bytes");
        budget.reserve(retained)?;
        budget.reserve(size_of::<Self>())?;
        let workspace = size_of::<Budget>() + 2 * size_of::<Vec<usize>>() + size_of::<[usize; 8]>();
        budget.reserve(workspace)?;
        let mut owned_nominals = budget.vector(nominals.len())?;
        for (i, value) in nominals.iter().enumerate() {
            work(
                key_work(value.key)
                    .saturating_add(value.name.len())
                    .saturating_add(1),
            )?;
            let carrier =
                crate::standard_intrinsics::carrier_of(value.name).is_some_and(|carrier| {
                    matches!(&value.key.module,
                    ModuleIdentity::Standard { bundle_digest, domain }
                    if bundle_digest == rava_stdlib::BUNDLE_DIGEST && domain == carrier.domain)
                        && value.key.kind == SymbolKind::Alias
                        && value.key.name == [carrier.alias]
                }) && value.arity == 0
                    && value.opaque;
            if value.name.is_empty()
                || (!matches!(value.key.kind, SymbolKind::Record | SymbolKind::Variant) && !carrier)
                || matches!(value.key.module, ModuleIdentity::Core { .. })
            {
                return Err(invalid(
                    span,
                    "The imported nominal needs its checked declaration identity.",
                ));
            }
            if let Some(previous) = i.checked_sub(1).map(|i| &nominals[i]) {
                work(key_work(value.key).saturating_mul(2))?;
                if previous.key >= value.key {
                    return Err(invalid(
                        span,
                        "Imported nominal identities must be canonical and unique.",
                    ));
                }
            }
            owned_nominals.push(*value);
        }
        let mut owned_rules = budget.vector(rules.len())?;
        for (i, value) in rules.iter().enumerate() {
            work(
                key_work(value.key)
                    .saturating_add(value.name.len())
                    .saturating_add(value.fingerprint.len())
                    .saturating_add(1),
            )?;
            if value.name.is_empty()
                || value.key.kind != SymbolKind::Rule
                || matches!(value.key.module, ModuleIdentity::Core { .. })
                || !rava_source::identity::valid_digest(value.fingerprint)
            {
                return Err(invalid(
                    span,
                    "The imported rule needs its checked original fingerprint.",
                ));
            }
            if let Some(previous) = i.checked_sub(1).map(|i| &rules[i]) {
                work(key_work(value.key).saturating_mul(2))?;
                if previous.key >= value.key {
                    return Err(invalid(
                        span,
                        "Imported rule identities must be canonical and unique.",
                    ));
                }
            }
            owned_rules.push(*value);
        }
        for (i, value) in rigids.iter().enumerate() {
            work(1 + value.name.len())?;
            if value.name.is_empty() || (i > 0 && rigids[i - 1].id >= value.id) {
                return Err(invalid(
                    span,
                    "Receiving generic rigids must be distinct and ordered.",
                ));
            }
        }
        budget.release(workspace);
        Ok(Self {
            rigids: RigidAuthority::Imported {
                values: rigids,
                _module: std::marker::PhantomData,
            },
            nominals: owned_nominals,
            rules: owned_rules,
            metadata_bytes: budget.used() - retained,
            peak_metadata_bytes: budget.peak() - retained,
        })
    }
    pub(in crate::elaboration) fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    pub(in crate::elaboration) fn peak_metadata_bytes(&self) -> usize {
        self.peak_metadata_bytes
    }
    #[cfg(test)]
    pub(in crate::elaboration) fn rebind(
        &self,
        form: &super::index::AdmittedRowType,
        owner: &SymbolKey,
        parameters: &[Ty],
        span: Span,
        retained_metadata: usize,
    ) -> Result<ReboundRowType, Diagnostic> {
        self.rebind_value(form.value(), owner, parameters, span, retained_metadata)
    }
    #[cfg(test)]
    fn rebind_value(
        &self,
        form: &InlineType,
        owner: &SymbolKey,
        parameters: &[Ty],
        span: Span,
        retained: usize,
    ) -> Result<ReboundRowType, Diagnostic> {
        self.convert_value(
            RebindingForm::Raw(form),
            owner,
            parameters,
            span,
            retained,
            None,
        )
    }
    #[cfg(test)]
    pub(super) fn rebind_with_work(
        &self,
        form: &InlineType,
        owner: &SymbolKey,
        parameters: &[Ty],
        span: Span,
        retained: usize,
        work: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<ReboundRowType, Diagnostic> {
        self.convert_value(
            RebindingForm::Raw(form),
            owner,
            parameters,
            span,
            retained,
            Some(work),
        )
    }
    pub(super) fn rebind_admitted_with_work(
        &self,
        form: super::headers::AdmittedHeaderType<'_>,
        owner: &SymbolKey,
        parameters: &[Ty],
        span: Span,
        retained: usize,
        work: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<ReboundRowType, Diagnostic> {
        self.convert_value(
            RebindingForm::Admitted(form),
            owner,
            parameters,
            span,
            retained,
            Some(work),
        )
    }
    fn convert_value(
        &self,
        form: RebindingForm<'_>,
        owner: &SymbolKey,
        parameters: &[Ty],
        span: Span,
        retained: usize,
        mut work: Option<&mut dyn FnMut(usize) -> Result<(), Diagnostic>>,
    ) -> Result<ReboundRowType, Diagnostic> {
        #[cfg(test)]
        let canonical_admitted = matches!(form, RebindingForm::Admitted(_));
        #[cfg(test)]
        let form = match &form {
            RebindingForm::Raw(value) => *value,
            RebindingForm::Admitted(value) => value.value(),
        };
        #[cfg(not(test))]
        let form = {
            let RebindingForm::Admitted(value) = &form;
            value.value()
        };
        let workspace = if work.is_some() {
            size_of::<Budget>()
                + size_of::<RebindingForm<'_>>()
                + size_of::<RefCell<&mut Budget>>()
                + size_of::<Convert<'_, '_, '_, '_>>()
                + core_facts_workspace_bytes()
                + MAX_TYPE_DEPTH
                    * (size_of::<Ty>()
                        + size_of::<String>()
                        + 2 * size_of::<Vec<Ty>>()
                        + size_of::<[usize; 8]>())
        } else {
            0
        };
        let mut budget = Budget::package(MAXIMUM, span, "rebound type metadata bytes");
        if let Some(_work) = &mut work {
            budget.reserve(retained)?;
            budget.reserve(size_of::<ReboundRowType>())?;
            budget.reserve(workspace)?;
            #[cfg(test)]
            if !canonical_admitted {
                canonical_work(form, *_work, span)?;
            }
        }
        #[cfg(test)]
        if !canonical_admitted {
            form.encoded_len(65_536).map_err(|error| match error {
                rava_source::identity::IdentityError::Limit => crate::package::diagnostics::limit(
                    "imported canonical type bytes",
                    65_536,
                    65_537,
                    Some(span),
                ),
                _ => invalid(
                    span,
                    "The imported type must retain its bounded canonical form.",
                ),
            })?;
        }
        if work.is_none() {
            budget.reserve(retained)?;
            budget.reserve(size_of::<ReboundRowType>())?;
        }
        let value = {
            let allocations = RefCell::new(&mut budget);
            let mut convert = Convert {
                context: self,
                owner,
                parameters,
                span,
                budget: Some(&allocations),
                nodes: 0,
                work,
            };
            convert.form(form, 0)?
        };
        budget.release(workspace);
        Ok(ReboundRowType {
            value,
            metadata_bytes: budget.used() - retained,
            peak_metadata_bytes: budget.peak() - retained,
        })
    }
}
enum RebindingForm<'a> {
    #[cfg(test)]
    Raw(&'a InlineType),
    Admitted(super::headers::AdmittedHeaderType<'a>),
}
/// Admit a bounded borrowed walk before canonical validation or counting can
/// inspect a form. Charges cover validation/string encoding as well as this walk.
fn canonical_work(
    form: &InlineType,
    work: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    span: Span,
) -> Result<(), Diagnostic> {
    fn text(
        value: &str,
        work: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<(), Diagnostic> {
        work(value.len().saturating_mul(16).saturating_add(32))
    }
    fn key(
        value: &SymbolKey,
        work: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<(), Diagnostic> {
        work(64)?;
        match &value.module {
            ModuleIdentity::Standalone { domain } => {
                if let Some(domain) = domain {
                    text(domain, work)?;
                }
            }
            ModuleIdentity::Project { domain } => text(domain, work)?,
            ModuleIdentity::Local { instance, domain }
            | ModuleIdentity::Published { instance, domain } => {
                text(instance, work)?;
                text(domain, work)?;
            }
            ModuleIdentity::Standard {
                bundle_digest,
                domain,
            } => {
                text(bundle_digest, work)?;
                text(domain, work)?;
            }
            ModuleIdentity::Core { catalog_digest } => text(catalog_digest, work)?,
        }
        // Canonical admission rejects this count before examining name pieces.
        if value.name.len() > 256 {
            return Ok(());
        }
        for part in &value.name {
            text(part, work)?;
        }
        Ok(())
    }
    fn visit(
        value: &InlineType,
        depth: usize,
        nodes: &mut usize,
        work: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
        span: Span,
    ) -> Result<(), Diagnostic> {
        work(64)?;
        *nodes += 1;
        if depth >= MAX_TYPE_DEPTH || *nodes > MAX_MATERIALIZED_TYPE_NODES {
            return Err(crate::package::diagnostics::limit(
                "imported type work",
                if depth >= MAX_TYPE_DEPTH {
                    MAX_TYPE_DEPTH as u64
                } else {
                    MAX_MATERIALIZED_TYPE_NODES as u64
                },
                if depth >= MAX_TYPE_DEPTH {
                    (depth + 1) as u64
                } else {
                    *nodes as u64
                },
                Some(span),
            ));
        }
        match value {
            InlineType::Parameter { owner, .. } => key(owner, work),
            InlineType::Named {
                declaration,
                arguments,
                ..
            } => {
                key(declaration, work)?;
                for argument in arguments {
                    visit(argument, depth + 1, nodes, work, span)?;
                }
                Ok(())
            }
            InlineType::Validated {
                value,
                rule,
                fingerprint,
            } => {
                visit(value, depth + 1, nodes, work, span)?;
                key(rule, work)?;
                text(fingerprint, work)
            }
            InlineType::Function {
                parameters,
                result,
                effects,
            } => {
                if parameters.len() > 256 || effects.len() > 8 {
                    return Ok(());
                }
                for parameter in parameters {
                    text(&parameter.label, work)?;
                    visit(&parameter.ty, depth + 1, nodes, work, span)?;
                }
                visit(result, depth + 1, nodes, work, span)?;
                for effect in effects {
                    text(effect, work)?;
                }
                Ok(())
            }
            InlineType::Opaque { .. } => Ok(()),
        }
    }
    visit(form, 0, &mut 0, work, span)
}
fn key_work(key: &SymbolKey) -> usize {
    let owner = match &key.module {
        ModuleIdentity::Standalone { domain } => domain.as_ref().map_or(0, String::len),
        ModuleIdentity::Project { domain } => domain.len(),
        ModuleIdentity::Local { instance, domain }
        | ModuleIdentity::Published { instance, domain } => instance.len() + domain.len(),
        ModuleIdentity::Standard {
            bundle_digest,
            domain,
        } => bundle_digest.len() + domain.len(),
        ModuleIdentity::Core { catalog_digest } => catalog_digest.len(),
    };
    key.name
        .iter()
        .fold(2 + owner, |n, part| n.saturating_add(1 + part.len()))
}
fn lookup_work(count: usize, bytes: usize) -> usize {
    if count == 0 {
        0
    } else {
        (count.ilog2() as usize + 2).saturating_mul(2 + 2 * bytes)
    }
}
struct Convert<'a, 'b, 'm, 'w> {
    context: &'a TypeRebinding<'b, 'm>,
    owner: &'a SymbolKey,
    parameters: &'a [Ty],
    span: Span,
    budget: allocation::Alloc<'a>,
    nodes: usize,
    work: Option<&'w mut dyn FnMut(usize) -> Result<(), Diagnostic>>,
}
impl Convert<'_, '_, '_, '_> {
    fn tick(&mut self, count: usize) -> Result<(), Diagnostic> {
        if let Some(work) = &mut self.work {
            work(count)?;
        }
        Ok(())
    }
    fn node(&mut self, depth: usize) -> Result<(), Diagnostic> {
        self.tick(1)?;
        self.nodes += 1;
        if depth >= MAX_TYPE_DEPTH || self.nodes > MAX_MATERIALIZED_TYPE_NODES {
            return Err(crate::package::diagnostics::limit(
                if depth >= MAX_TYPE_DEPTH {
                    "rebound type depth"
                } else {
                    "rebound type nodes"
                },
                (if depth >= MAX_TYPE_DEPTH {
                    MAX_TYPE_DEPTH - 1
                } else {
                    MAX_MATERIALIZED_TYPE_NODES
                }) as u64,
                (if depth >= MAX_TYPE_DEPTH {
                    depth
                } else {
                    self.nodes
                }) as u64,
                Some(self.span),
            ));
        }
        Ok(())
    }
    fn text(&mut self, value: &str) -> Result<String, Diagnostic> {
        self.tick(1 + value.len())?;
        allocation::text(self.budget, value)
    }
    fn form(&mut self, form: &InlineType, depth: usize) -> Result<Ty, Diagnostic> {
        self.node(depth)?;
        match form {
            InlineType::Parameter { owner, ordinal } => {
                self.tick(key_work(owner).saturating_mul(2))?;
                if owner != self.owner {
                    return Err(invalid(
                        self.span,
                        "The generic type belongs to another declaration.",
                    ));
                }
                let parameter = self.parameters.get(*ordinal).ok_or_else(|| invalid(self.span,
                    "The generic type needs its original parameter ordinal in the receiving row."))?;
                self.copy(parameter, depth)
            }
            InlineType::Named {
                declaration,
                arguments,
                opaque,
            } => {
                self.tick(key_work(declaration))?;
                let (name, arity, expected_opaque, scalar) =
                    if let ModuleIdentity::Core { catalog_digest } = &declaration.module {
                        if catalog_digest != rava_stdlib::CORE_CATALOG_DIGEST
                            || declaration.name.len() != 1
                        {
                            return Err(invalid(
                                self.span,
                                "The imported Core type needs its current catalog identity.",
                            ));
                        }
                        let name = declaration.name[0].as_str();
                        let scalar = match name {
                            "Int" => Some(Ty::Int),
                            "Number" => Some(Ty::Number),
                            "String" => Some(Ty::String),
                            "Bool" => Some(Ty::Bool),
                            "Unit" => Some(Ty::Unit),
                            "Never" => Some(Ty::Never),
                            _ => None,
                        };
                        let (arity, kind, hidden) = if scalar.is_some() {
                            // The six scalar Ty variants have fixed canonical
                            // Core identities, zero arguments and no opacity.
                            self.tick(3)?;
                            (0, SymbolKind::Builtin, false)
                        } else {
                            let facts = core_facts_with_work(name, &mut |count| self.tick(count))?
                                .ok_or_else(|| {
                                    invalid(
                                        self.span,
                                        "The imported type has no registered Core declaration.",
                                    )
                                })?;
                            (facts.arity, facts.kind, facts.opaque)
                        };
                        if declaration.kind != kind || name.starts_with("$Validated:") {
                            return Err(invalid(
                                self.span,
                                "The imported Core type has a different declaration kind.",
                            ));
                        }
                        (name, arity, hidden, scalar)
                    } else {
                        self.tick(lookup_work(
                            self.context.nominals.len(),
                            key_work(declaration),
                        ))?;
                        let index = self
                            .context
                            .nominals
                            .binary_search_by(|item| item.key.cmp(declaration))
                            .map_err(|_| {
                                invalid(
                                    self.span,
                                    "The receiving row needs this exact nominal declaration.",
                                )
                            })?;
                        let target = self.context.nominals[index];
                        (target.name, target.arity, target.opaque, None)
                    };
                if arity != arguments.len() || expected_opaque != *opaque {
                    return Err(invalid(
                        self.span,
                        "The imported nominal differs in arity or representation visibility.",
                    ));
                }
                if let Some(value) = scalar {
                    return Ok(value);
                }
                let name = self.text(name)?;
                let mut values = allocation::vector(self.budget, arguments.len())?;
                for argument in arguments {
                    values.push(self.form(argument, depth + 1)?);
                }
                Ok(Ty::Named(name, values))
            }
            InlineType::Validated {
                value,
                rule,
                fingerprint,
            } => {
                self.tick(lookup_work(self.context.rules.len(), key_work(rule)))?;
                let index = self
                    .context
                    .rules
                    .binary_search_by(|item| item.key.cmp(rule))
                    .map_err(|_| {
                        invalid(
                            self.span,
                            "The receiving row needs this exact checked rule.",
                        )
                    })?;
                let target = self.context.rules[index];
                self.tick(2 * fingerprint.len() + 1)?;
                if fingerprint != target.fingerprint {
                    return Err(invalid(
                        self.span,
                        "The imported validation belongs to a different checked rule definition.",
                    ));
                }
                let length = "$Validated:".len() + target.name.len();
                self.tick(length.saturating_add(1))?;
                allocation::reserve(self.budget, length)?;
                let mut full = String::new();
                full.try_reserve_exact(length)
                    .map_err(|_| self.budget.unwrap().failure())?;
                allocation::reserve(self.budget, full.capacity().saturating_sub(length))?;
                full.push_str("$Validated:");
                full.push_str(target.name);
                let mut values = allocation::vector(self.budget, 1)?;
                values.push(self.form(value, depth + 1)?);
                Ok(Ty::Named(full, values))
            }
            InlineType::Function {
                parameters,
                result,
                effects,
            } => {
                let mut flags = 0u16;
                let mut previous = None;
                for effect in effects {
                    self.tick(1 + 10 * effect.len())?;
                    if previous.is_some_and(|value: &String| value >= effect) {
                        return Err(invalid(
                            self.span,
                            "Imported function effects must be sorted and unique.",
                        ));
                    }
                    let ordinal = rava_core::EFFECT_NAMES
                        .iter()
                        .position(|name| *name == effect)
                        .ok_or_else(|| {
                            invalid(
                                self.span,
                                "The imported function needs a registered effect.",
                            )
                        })?;
                    flags |= 1 << ordinal;
                    previous = Some(effect);
                }
                let mut arguments = allocation::vector(self.budget, parameters.len())?;
                for parameter in parameters {
                    arguments.push((
                        self.text(&parameter.label)?,
                        self.form(&parameter.ty, depth + 1)?,
                    ));
                }
                let result = self.form(result, depth + 1)?;
                Ok(Ty::Function(
                    arguments,
                    allocation::boxed(self.budget, result)?,
                    flags,
                ))
            }
            InlineType::Opaque { .. } => Err(invalid(
                self.span,
                "A placeholder cannot supply a checked imported type.",
            )),
        }
    }
    fn copy(&mut self, ty: &Ty, depth: usize) -> Result<Ty, Diagnostic> {
        self.node(depth)?;
        Ok(match ty {
            Ty::Int => Ty::Int,
            Ty::Number => Ty::Number,
            Ty::String => Ty::String,
            Ty::Bool => Ty::Bool,
            Ty::Unit => Ty::Unit,
            Ty::Never => Ty::Never,
            Ty::Var(_) => {
                return Err(invalid(
                    self.span,
                    "An imported generic argument must be resolved in the receiving row.",
                ));
            }
            Ty::Rigid { id, name } => {
                let context = self.context;
                let expected = match &context.rigids {
                    #[cfg(test)]
                    RigidAuthority::Checker(target) => {
                        self.tick(lookup_work(
                            target.checker().rigid_names.len(),
                            size_of::<usize>(),
                        ))?;
                        target.checker().rigid_names.get(id)
                    }
                    RigidAuthority::Imported { values, .. } => {
                        self.tick(lookup_work(values.len(), size_of::<usize>()))?;
                        values
                            .binary_search_by_key(id, |value| value.id)
                            .ok()
                            .map(|i| &values[i].name)
                    }
                };
                self.tick(2 * name.len() + 1)?;
                if expected.is_none_or(|expected| expected != name) {
                    return Err(invalid(
                        self.span,
                        "The generic rigid needs its receiving declaration identity.",
                    ));
                }
                allocation::reserve(self.budget, 2 * size_of::<usize>() + name.len())?;
                Ty::Rigid {
                    id: *id,
                    name: Arc::from(name.as_ref()),
                }
            }
            Ty::Named(name, args) => {
                self.tick(
                    (self.context.nominals.len() + self.context.rules.len())
                        .saturating_mul(1 + 2 * name.len()),
                )?;
                let arity = if let Some(rule) = name.strip_prefix("$Validated:") {
                    self.context
                        .rules
                        .iter()
                        .any(|item| item.name == rule)
                        .then_some(1)
                } else {
                    self.context
                        .nominals
                        .iter()
                        .find(|item| item.name == name)
                        .map(|item| item.arity)
                };
                let arity = if arity.is_none() && !name.starts_with("$Validated:") {
                    core_facts_with_work(name, &mut |count| self.tick(count))?
                        .map(|facts| facts.arity)
                } else {
                    arity
                };
                if arity != Some(args.len()) {
                    return Err(invalid(
                        self.span,
                        "A generic argument needs its receiving nominal and arity.",
                    ));
                }

                let name = self.text(name)?;
                let mut values = allocation::vector(self.budget, args.len())?;
                for value in args {
                    values.push(self.copy(value, depth + 1)?);
                }
                Ty::Named(name, values)
            }
            Ty::Function(parameters, result, effects) => {
                if *effects & !((1u16 << rava_core::EFFECT_NAMES.len()) - 1) != 0 {
                    return Err(invalid(
                        self.span,
                        "The receiving function argument needs registered effects.",
                    ));
                }
                let mut values = allocation::vector(self.budget, parameters.len())?;
                for (label, value) in parameters {
                    values.push((self.text(label)?, self.copy(value, depth + 1)?));
                }
                let result = self.copy(result, depth + 1)?;
                Ty::Function(values, allocation::boxed(self.budget, result)?, *effects)
            }
        })
    }
}
impl ReboundRowType {
    #[cfg(test)]
    pub(in crate::elaboration) fn value(&self) -> &Ty {
        &self.value
    }
    pub(in crate::elaboration) fn into_parts(self) -> (Ty, usize, usize) {
        (self.value, self.metadata_bytes, self.peak_metadata_bytes)
    }
    pub(in crate::elaboration) fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    pub(in crate::elaboration) fn peak_metadata_bytes(&self) -> usize {
        self.peak_metadata_bytes
    }
}

#[cfg(test)]
mod tests;

mod projection;
pub(in crate::elaboration::checked_rows) use projection::{ReceivingProjection, ReceivingRowType};
