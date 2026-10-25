//! Canonical header types projected in their originating checked context.
use super::{inventory::SharedHeaderInventory, *};
use crate::elaboration::checked_rows::{Budget, MAXIMUM, size_of};
use rava_core::source_ownership::SourceDerivation;
use rava_source::identity::{InlineType, SymbolKey, SymbolKind};

#[cfg_attr(test, derive(Debug))]
pub(in crate::elaboration) struct AdmittedHeader<'s> {
    key: &'s SymbolKey,
    public: bool,
    declaration_span: Span,
    name_span: Span,
    kind: HeaderKind<'s>,
    metadata_bytes: usize,
    peak_metadata_bytes: usize,
}
/// An exact root borrowed from a header whose complete canonical form was
/// admitted by the originating projector. Equal, separately owned forms carry
/// no such authority.
pub(in crate::elaboration::checked_rows) struct AdmittedHeaderType<'a> {
    value: &'a InlineType,
}
impl AdmittedHeaderType<'_> {
    pub(in crate::elaboration::checked_rows) fn value(&self) -> &InlineType {
        self.value
    }
}
#[cfg_attr(test, derive(Debug))]
pub(in crate::elaboration) enum HeaderKind<'s> {
    Nominal(HeaderNominal<'s>),
    Alias(InlineType),
    Function(HeaderSignature<'s>),
    Constant(InlineType),
    Rule(HeaderRule<'s>),
    Noun(InlineType),
    FieldMembers {
        subject: InlineType,
        field: &'s str,
        collection: InlineType,
    },
    Members {
        subject: InlineType,
        selector: &'s SymbolKey,
        signature: HeaderSignature<'s>,
    },
}
#[cfg_attr(test, derive(Debug))]
pub(in crate::elaboration) struct HeaderSignature<'s> {
    pub(in crate::elaboration) parameters: Vec<HeaderParameter<'s>>,
    pub(in crate::elaboration) result: InlineType,
    pub(in crate::elaboration) effects: u16,
    pub(in crate::elaboration) generics: &'s [String],
    pub(in crate::elaboration) constraints: Vec<(InlineType, Requirement)>,
    pub(in crate::elaboration) origins: &'s SignatureOrigins,
}
#[cfg_attr(test, derive(Debug))]
pub(in crate::elaboration) struct HeaderParameter<'s> {
    pub(in crate::elaboration) label: &'s str,
    pub(in crate::elaboration) ty: InlineType,
}
#[cfg_attr(test, derive(Debug))]
pub(in crate::elaboration) struct HeaderNominal<'s> {
    pub(in crate::elaboration) generics: &'s [ast::TypeParameter],
    pub(in crate::elaboration) representation: concepts::Representation,
    pub(in crate::elaboration) construction: concepts::Construction,
    pub(in crate::elaboration) members: HeaderMembers<'s>,
    pub(in crate::elaboration) comparison: HeaderComparison<'s>,
    pub(in crate::elaboration) comparison_safe: &'s concepts::DerivedPrerequisites,
}
#[cfg_attr(test, derive(Debug))]
pub(in crate::elaboration) enum HeaderMembers<'s> {
    Record(Vec<HeaderField<'s>>),
    Variant(Vec<HeaderCase<'s>>),
}
#[cfg_attr(test, derive(Debug))]
pub(in crate::elaboration) struct HeaderField<'s> {
    pub(in crate::elaboration) name: &'s str,
    pub(in crate::elaboration) ty: InlineType,
    pub(in crate::elaboration) access: concepts::MemberAccess,
    pub(in crate::elaboration) source: Span,
    pub(in crate::elaboration) modifier: Option<Span>,
}
#[cfg_attr(test, derive(Debug))]
pub(in crate::elaboration) struct HeaderCase<'s> {
    pub(in crate::elaboration) name: &'s str,
    pub(in crate::elaboration) payload: Option<InlineType>,
    pub(in crate::elaboration) source: Span,
}
#[allow(clippy::large_enum_variant)] // Complete canonical forms stay inline under the admitted projection workspace.
#[cfg_attr(test, derive(Debug))]
pub(in crate::elaboration) enum HeaderComparison<'s> {
    Structural,
    None,
    Selected {
        capability: ast::ComparisonCapability,
        function: &'s SymbolKey,
        generic_to_owner: &'s [usize],
        result: InlineType,
        requirements: Vec<(InlineType, Requirement)>,
        target_span: Span,
        key_span: Span,
        clause_span: Span,
    },
}
#[cfg_attr(test, derive(Debug))]
pub(in crate::elaboration) struct HeaderRule<'s> {
    pub(in crate::elaboration) subject: InlineType,
    pub(in crate::elaboration) fingerprint: &'s str,
    pub(in crate::elaboration) dependencies: &'s [String],
    pub(in crate::elaboration) selector: Option<&'s str>,
    pub(in crate::elaboration) policy: Option<&'s str>,
    pub(in crate::elaboration) threshold: Option<&'s str>,
}
fn invalid(detail: &str, at: Span) -> Diagnostic {
    interface_concepts::reference_failure("projected checked header", detail, at)
}
impl AdmittedHeader<'_> {
    pub(in crate::elaboration::checked_rows) const fn type_query_workspace_bytes() -> usize {
        size_of::<AdmittedHeaderType<'static>>()
            + size_of::<Result<AdmittedHeaderType<'static>, Diagnostic>>()
            + 5 * size_of::<usize>()
            + 3 * size_of::<&InlineType>()
    }
    pub(in crate::elaboration::checked_rows) fn admitted_type<'a>(
        &'a self,
        form: &'a InlineType,
        at: Span,
        charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<AdmittedHeaderType<'a>, Diagnostic> {
        let mut found = false;
        charge(1)?;
        let mut visit = |candidate: Option<&InlineType>| {
            charge(1)?;
            found |= candidate.is_some_and(|candidate| std::ptr::eq(candidate, form));
            Ok(())
        };
        fn signature(
            value: &HeaderSignature<'_>,
            visit: &mut dyn FnMut(Option<&InlineType>) -> Result<(), Diagnostic>,
        ) -> Result<(), Diagnostic> {
            for parameter in &value.parameters {
                visit(Some(&parameter.ty))?;
            }
            visit(Some(&value.result))?;
            for (value, _) in &value.constraints {
                visit(Some(value))?;
            }
            Ok(())
        }
        match &self.kind {
            HeaderKind::Nominal(value) => {
                match &value.members {
                    HeaderMembers::Record(fields) => {
                        for field in fields {
                            visit(Some(&field.ty))?;
                        }
                    }
                    HeaderMembers::Variant(cases) => {
                        for case in cases {
                            visit(None)?;
                            if let Some(value) = &case.payload {
                                visit(Some(value))?;
                            }
                        }
                    }
                }
                if let HeaderComparison::Selected {
                    result,
                    requirements,
                    ..
                } = &value.comparison
                {
                    visit(Some(result))?;
                    for (value, _) in requirements {
                        visit(Some(value))?;
                    }
                }
            }
            HeaderKind::Alias(value) | HeaderKind::Constant(value) | HeaderKind::Noun(value) => {
                visit(Some(value))?
            }
            HeaderKind::FieldMembers {
                subject,
                collection,
                ..
            } => {
                visit(Some(subject))?;
                visit(Some(collection))?;
            }
            HeaderKind::Function(value) => signature(value, &mut visit)?,
            HeaderKind::Rule(value) => visit(Some(&value.subject))?,
            HeaderKind::Members {
                subject,
                signature: value,
                ..
            } => {
                visit(Some(subject))?;
                signature(value, &mut visit)?;
            }
        }
        if found {
            Ok(AdmittedHeaderType { value: form })
        } else {
            Err(invalid(
                "Type rebinding needs its exact admitted header root.",
                at,
            ))
        }
    }
    pub(in crate::elaboration) fn key(&self) -> &SymbolKey {
        self.key
    }
    pub(in crate::elaboration) fn public(&self) -> bool {
        self.public
    }
    pub(in crate::elaboration) fn declaration_span(&self) -> Span {
        self.declaration_span
    }
    pub(in crate::elaboration) fn name_span(&self) -> Span {
        self.name_span
    }
    pub(in crate::elaboration) fn kind(&self) -> &HeaderKind<'_> {
        &self.kind
    }
    pub(in crate::elaboration) fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    pub(in crate::elaboration) fn peak_metadata_bytes(&self) -> usize {
        self.peak_metadata_bytes
    }
}
impl<'s> SharedHeaderInventory<'s> {
    /// `retained_metadata` includes this index, its store and every caller owner.
    #[cfg(test)]
    pub(in crate::elaboration) fn project(
        &self,
        key: &SymbolKey,
        at: Span,
        retained_metadata: usize,
    ) -> Result<AdmittedHeader<'s>, Diagnostic> {
        let entry = self.get(key).ok_or_else(|| {
            invalid(
                "The projected declaration must belong to this completed dependency.",
                at,
            )
        })?;
        self.project_entry(entry, retained_metadata)
    }
    pub(in crate::elaboration) fn project_with_work(
        &self,
        key: &SymbolKey,
        at: Span,
        retained_metadata: usize,
        charge: &mut impl FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<AdmittedHeader<'s>, Diagnostic> {
        let entry = self.get_with_work(key, charge)?.ok_or_else(|| {
            invalid(
                "The projected declaration must belong to this completed dependency.",
                at,
            )
        })?;
        self.project_entry(entry, retained_metadata)
    }
    fn project_entry(
        &self,
        entry: &CommonHeaderRef<'s>,
        retained_metadata: usize,
    ) -> Result<AdmittedHeader<'s>, Diagnostic> {
        let key = entry.key();
        let at = entry.declaration_span();
        let checker = self._view.checker();
        let name = entry.internal_name;
        let mut budget = Budget::package(MAXIMUM, at, "projected header metadata bytes");
        budget.reserve(retained_metadata)?;
        budget.reserve(size_of::<AdmittedHeader<'_>>())?;
        let empty = || {
            invalid(
                "The header needs its exact successful checked component.",
                at,
            )
        };
        let kind = match key.kind {
            SymbolKind::Record | SymbolKind::Variant => {
                let declaration = checker.declarations.get(name).ok_or_else(empty)?;
                let concept = checker.concepts.get(name).ok_or_else(empty)?;
                if &concept.declaration != key
                    || concept.declaration_span != at
                    || declaration.span() != at
                    || declaration.kind() != key.kind
                    || declaration.generics().len() != concept.parameters.len()
                {
                    return Err(empty());
                }
                HeaderKind::Nominal(nominal(checker, declaration, concept, &mut budget)?)
            }
            SymbolKind::Alias => HeaderKind::Alias(form(
                checker,
                checker
                    .checked_headers
                    .aliases
                    .get(name)
                    .ok_or_else(empty)?,
                key,
                &[],
                at,
                &mut budget,
            )?),
            SymbolKind::Function => {
                let index = checker.names.get(name).copied().ok_or_else(empty)?;
                let function = body(checker, index, key, &SourceDerivation::Body, at)?;
                HeaderKind::Function(signature(checker, function, &mut budget)?)
            }
            SymbolKind::Constant => {
                let function = body(
                    checker,
                    entry.initializer.ok_or_else(empty)?,
                    key,
                    &SourceDerivation::SourceLowering { ordinal: 0 },
                    at,
                )?;
                let binding = checker.globals.get(name).ok_or_else(empty)?;
                if binding.span.file() != at.file()
                    || binding.span.revision() != at.revision()
                    || !function.signature.parameters.is_empty()
                {
                    return Err(empty());
                }
                HeaderKind::Constant(form(checker, &binding.ty, key, &[], at, &mut budget)?)
            }
            SymbolKind::Rule => {
                let rule = checker.rules.get(name).ok_or_else(empty)?;
                body(checker, rule.function, key, &SourceDerivation::Body, at)?;
                if rule.declaration.span != at
                    || !rava_source::identity::valid_digest(&rule.fingerprint)
                {
                    return Err(empty());
                }
                HeaderKind::Rule(HeaderRule {
                    subject: form(checker, &rule.subject, key, &[], at, &mut budget)?,
                    fingerprint: &rule.fingerprint,
                    dependencies: &rule.dependencies,
                    selector: rule.selector.as_deref(),
                    policy: rule.policy.as_deref(),
                    threshold: rule.threshold.as_deref(),
                })
            }
            SymbolKind::Noun => {
                let noun = entry.noun.ok_or_else(empty)?;
                if noun.declaration_span != at {
                    return Err(empty());
                }
                HeaderKind::Noun(form(checker, &noun.subject, key, &[], at, &mut budget)?)
            }
            SymbolKind::Members => {
                let members = entry.members.ok_or_else(empty)?;
                if members.declaration_span != at {
                    return Err(empty());
                }
                match &members.selector {
                    CheckedMembersSelector::Function {
                        function,
                        signature,
                    } => {
                        let (selector, _) = roots::checked_function(checker, *function, at)?;
                        HeaderKind::Members {
                            subject: form(checker, &members.subject, key, &[], at, &mut budget)?,
                            selector,
                            signature: signature_value(
                                checker,
                                signature,
                                selector,
                                &signature.rigids,
                                at,
                                &mut budget,
                            )?,
                        }
                    }
                    CheckedMembersSelector::Field { name, collection } => {
                        HeaderKind::FieldMembers {
                            subject: form(checker, &members.subject, key, &[], at, &mut budget)?,
                            field: name,
                            collection: form(checker, collection, key, &[], at, &mut budget)?,
                        }
                    }
                }
            }
            _ => return Err(empty()),
        };
        Ok(AdmittedHeader {
            key,
            public: entry.public(),
            declaration_span: at,
            name_span: entry.name_span(),
            kind,
            metadata_bytes: budget.used() - retained_metadata,
            peak_metadata_bytes: budget.peak() - retained_metadata,
        })
    }
}
fn form(
    checker: &Checker<'_>,
    ty: &Ty,
    key: &SymbolKey,
    parameters: &[usize],
    at: Span,
    budget: &mut Budget,
) -> Result<InlineType, Diagnostic> {
    export::concept_result_admitted(checker, ty, key, parameters, at, budget)
}
fn body<'s>(
    checker: &'s Checker<'_>,
    index: usize,
    key: &SymbolKey,
    derivation: &SourceDerivation,
    at: Span,
) -> Result<&'s Function, Diagnostic> {
    let error = || {
        invalid(
            "The header must retain its exact original checked body.",
            at,
        )
    };
    let function = checker
        .functions
        .get(index)
        .and_then(Option::as_ref)
        .ok_or_else(error)?;
    let origin = function.source_origin.as_ref().ok_or_else(error)?;
    let declaration = checker
        .standard_intrinsics
        .source_ownership()?
        .and_then(|table| table.declaration(key))
        .ok_or_else(error)?;
    if &origin.declaration != key
        || &origin.derivation != derivation
        || origin.declaration_span != at
        || declaration.declaration_span() != at
        || origin.source.file != declaration.snapshot().file()
        || origin.source.revision != declaration.snapshot().revision()
        || origin.source.content_digest != declaration.content_digest()
        || (key.kind != SymbolKind::Rule && checker.names.get(&function.name) != Some(&index))
        || origin.rigids != function.signature.rigids
    {
        return Err(error());
    }
    Ok(function)
}
fn signature<'s>(
    checker: &'s Checker<'_>,
    function: &'s Function,
    budget: &mut Budget,
) -> Result<HeaderSignature<'s>, Diagnostic> {
    let origin = function.source_origin.as_ref().ok_or_else(|| {
        invalid(
            "The signature needs its original generic owner.",
            function.span,
        )
    })?;
    let signature = &function.signature;
    if origin.rigids != signature.rigids || signature.generic_names.len() != signature.rigids.len()
    {
        return Err(invalid(
            "The signature needs its complete original generic order.",
            function.span,
        ));
    }
    signature_value(
        checker,
        signature,
        &origin.declaration,
        &origin.rigids,
        function.span,
        budget,
    )
}
fn signature_value<'s>(
    checker: &'s Checker<'_>,
    signature: &'s Signature,
    key: &SymbolKey,
    rigids: &[usize],
    at: Span,
    budget: &mut Budget,
) -> Result<HeaderSignature<'s>, Diagnostic> {
    if signature.generic_names.len() != rigids.len() {
        return Err(invalid(
            "The checked signature needs its original generic order.",
            at,
        ));
    }
    let project = |ty, budget: &mut Budget| form(checker, ty, key, rigids, at, budget);
    let mut parameters = budget.vector(signature.parameters.len())?;
    for (label, ty) in &signature.parameters {
        parameters.push(HeaderParameter {
            label,
            ty: project(ty, budget)?,
        });
    }
    let result = project(&signature.result, budget)?;
    let mut constraints = budget.vector(signature.constraints.len())?;
    for (ty, requirement) in &signature.constraints {
        constraints.push((project(ty, budget)?, *requirement));
    }
    Ok(HeaderSignature {
        parameters,
        result,
        effects: signature.effects,
        generics: &signature.generic_names,
        constraints,
        origins: &signature.origins,
    })
}
fn nominal<'s>(
    checker: &'s Checker<'_>,
    declaration: &'s Declaration,
    concept: &'s concepts::CheckedConcept,
    budget: &mut Budget,
) -> Result<HeaderNominal<'s>, Diagnostic> {
    let project = |ty, at, budget: &mut Budget| {
        form(
            checker,
            ty,
            &concept.declaration,
            &concept.parameters,
            at,
            budget,
        )
    };
    let members = match &concept.members {
        concepts::CheckedMembers::Record(fields) => {
            let mut result = budget.vector(fields.len())?;
            for field in fields {
                result.push(HeaderField {
                    name: &field.name,
                    ty: project(&field.ty, field.source, budget)?,
                    access: field.access,
                    source: field.source,
                    modifier: field.modifier,
                });
            }
            HeaderMembers::Record(result)
        }
        concepts::CheckedMembers::Variant(cases) => {
            let mut result = budget.vector(cases.len())?;
            for (name, ty, source) in cases {
                result.push(HeaderCase {
                    name,
                    payload: ty
                        .as_ref()
                        .map(|ty| project(ty, *source, budget))
                        .transpose()?,
                    source: *source,
                });
            }
            HeaderMembers::Variant(result)
        }
    };
    let comparison = match &concept.comparison {
        concepts::CheckedComparison::Structural => HeaderComparison::Structural,
        concepts::CheckedComparison::None => HeaderComparison::None,
        concepts::CheckedComparison::Selected(selected) => {
            let (key, function) =
                roots::checked_function(checker, selected.function_index, selected.key_span)?;
            if key != &selected.function
                || selected.generic_to_owner.len() != concept.parameters.len()
                || function.signature.rigids.len() != concept.parameters.len()
                || selected
                    .generic_to_owner
                    .iter()
                    .any(|i| *i >= concept.parameters.len())
                || selected
                    .generic_to_owner
                    .iter()
                    .enumerate()
                    .any(|(i, value)| selected.generic_to_owner[..i].contains(value))
            {
                return Err(invalid(
                    "The comparison key needs its exact checked generic mapping.",
                    selected.key_span,
                ));
            }
            let result = project(&selected.result, selected.key_span, budget)?;
            let mut requirements = budget.vector(selected.requirements.len())?;
            for (ty, requirement) in &selected.requirements {
                requirements.push((project(ty, selected.key_span, budget)?, *requirement));
            }
            HeaderComparison::Selected {
                capability: selected.capability,
                function: key,
                generic_to_owner: &selected.generic_to_owner,
                result,
                requirements,
                target_span: selected.target_span,
                key_span: selected.key_span,
                clause_span: selected.clause_span,
            }
        }
    };
    Ok(HeaderNominal {
        generics: declaration.generics(),
        representation: concept.representation,
        construction: concept.construction,
        members,
        comparison,
        comparison_safe: &concept.comparison_safe,
    })
}

#[cfg(test)]
mod tests;
