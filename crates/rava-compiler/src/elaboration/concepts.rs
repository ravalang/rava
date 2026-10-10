//! Canonical source concepts shared by access checks and comparison obligations.
use super::*;
use rava_source::diagnostic::{Explanation, FactValue, Reason};
use rava_source::identity::{SymbolKey, SymbolKind};

mod access;
mod comparison;
pub(super) use access::SourceAccess;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Representation {
    Ordinary,
    Closed,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Construction {
    Public,
    Owner,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MemberAccess {
    Public,
    Owner,
}

// These complete checked records also form the normalizer/metadata handoff.
#[allow(dead_code)]
#[derive(Clone, Debug)]
pub(super) struct CheckedField {
    pub name: String,
    pub ty: Ty,
    pub access: MemberAccess,
    pub source: Span,
    pub modifier: Option<Span>,
}
#[derive(Clone, Debug)]
pub(super) enum CheckedMembers {
    Record(Vec<CheckedField>),
    Variant(Vec<(String, Option<Ty>, Span)>),
}
#[allow(dead_code)]
#[derive(Clone, Debug)]
pub(super) struct CheckedConcept {
    pub declaration: SymbolKey,
    pub declaration_span: Span,
    pub representation: Representation,
    pub parameters: Vec<usize>,
    pub members: CheckedMembers,
    pub construction: Construction,
    pub comparison: CheckedComparison,
    pub comparison_safe: DerivedPrerequisites,
}
#[derive(Clone, Debug)]
pub(super) enum CheckedComparison {
    Structural,
    None,
    Selected(Box<CheckedSelection>),
}
#[allow(dead_code)]
#[derive(Clone, Debug)]
pub(super) struct CheckedSelection {
    pub capability: ast::ComparisonCapability,
    pub function: SymbolKey,
    pub function_index: usize,
    pub generic_to_owner: Vec<usize>,
    pub result: Ty,
    pub requirements: Vec<(Ty, Requirement)>,
    pub target_span: Span,
    pub key_span: Span,
    pub clause_span: Span,
}
/// A conjunction of argument comparison-safety properties; false dominates.
/// Ordinals refer to the owning nominal declaration's ordered parameters.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct DerivedPrerequisites {
    pub impossible: bool,
    pub arguments: BTreeSet<usize>,
}

fn problem(message: impl Into<String>, at: Span, detail: &str) -> Diagnostic {
    let mut evidence = Explanation::new(Reason::TypeConstraint);
    evidence.fact(FactValue::ActualType("source concept".into()), Some(at));
    evidence.fact(
        FactValue::Operation("comparison selection".into()),
        Some(at),
    );
    evidence.fact(
        FactValue::Requirement {
            rule: "R015".into(),
            detail: detail.into(),
        },
        Some(at),
    );
    issue("E_TYPE", "R015", message, at).explained(evidence)
}

impl Declaration {
    fn closed(&self) -> bool {
        match self {
            Self::Record(r) => r.closed_span.is_some(),
            Self::Variant(v) => v.closed_span.is_some(),
        }
    }
    pub(super) fn kind(&self) -> SymbolKind {
        match self {
            Self::Record(_) => SymbolKind::Record,
            Self::Variant(_) => SymbolKind::Variant,
        }
    }
    fn owner_construction(&self) -> bool {
        self.closed()
            || matches!(self, Self::Record(r) if r.fields.iter().any(|f| f.private_span.is_some()))
    }
}

impl Checker<'_> {
    pub(super) fn checked_concept(&self, name: &str) -> Option<&CheckedConcept> {
        self.concepts
            .get(name)
            .or_else(|| self.imported_headers.nominal(name).map(|row| &row.concept))
    }

    pub(super) fn imported_record_arity(&self, name: &str) -> Option<usize> {
        self.imported_headers
            .nominal(name)
            .filter(|row| matches!(row.concept.members, CheckedMembers::Record(_)))
            .map(|row| row.concept.parameters.len())
    }

    fn concept_key(&self, name: &str, declaration: &Declaration) -> Result<SymbolKey, Diagnostic> {
        let origin = self
            .standard_intrinsics
            .declarations
            .get(name)
            .ok_or_else(|| {
                problem(
                    "This type has no checked source owner.",
                    declaration.span(),
                    "Concept access needs the original declaration's checked source ownership.",
                )
            })?;
        let table = self
            .standard_intrinsics
            .source_ownership()?
            .ok_or_else(|| {
                problem(
                    "This type's source ownership is unavailable.",
                    declaration.span(),
                    "Check the complete source snapshot before using its concept contract.",
                )
            })?;
        let valid = table.declaration(&origin.key).is_some_and(|checked| {
            checked.kind() == declaration.kind() && checked.declaration_span() == declaration.span()
        });
        if !valid {
            return Err(problem(
                "This type does not match its checked source declaration.",
                declaration.span(),
                "The canonical type identity, declaration kind and original snapshot span must agree.",
            ));
        }
        Ok(origin.key.clone())
    }

    pub(super) fn prepare_concepts(&mut self) -> Result<(), Diagnostic> {
        let table = self.standard_intrinsics.source_ownership()?;
        if table.is_none() {
            if let Some(at) = self.module.comparisons.first().map(|c| c.span).or_else(|| {
                self.declarations
                    .values()
                    .find(|d| d.owner_construction())
                    .map(Declaration::span)
            }) {
                return Err(problem(
                    "This concept needs its checked source snapshot.",
                    at,
                    "Concept ownership is unavailable in this module-only analysis.",
                ));
            }
            return Ok(());
        }
        for (name, declaration) in self.declarations.clone() {
            if self.invalid_types.contains_key(&name) {
                continue;
            }
            let checked = self.transaction(|checker| {
                let key = checker.concept_key(&name, &declaration)?;
                let (parameters, env) =
                    checker.generic_environment(declaration.generics(), &BTreeMap::new())?;
                let closed = declaration.closed();
                let members = match &declaration {
                    Declaration::Record(r) => CheckedMembers::Record(
                        r.fields
                            .iter()
                            .map(|f| {
                                Ok(CheckedField {
                                    name: f.name.clone(),
                                    ty: checker.resolve_type(&f.ty, &env)?,
                                    access: if closed || f.private_span.is_some() {
                                        MemberAccess::Owner
                                    } else {
                                        MemberAccess::Public
                                    },
                                    source: f.span,
                                    modifier: f.private_span,
                                })
                            })
                            .collect::<Result<_, Diagnostic>>()?,
                    ),
                    Declaration::Variant(v) => CheckedMembers::Variant(
                        v.cases
                            .iter()
                            .map(|c| {
                                Ok((
                                    c.name.clone(),
                                    c.payload
                                        .as_ref()
                                        .map(|t| checker.resolve_type(t, &env))
                                        .transpose()?,
                                    c.span,
                                ))
                            })
                            .collect::<Result<_, Diagnostic>>()?,
                    ),
                };
                Ok(CheckedConcept {
                    declaration: key,
                    declaration_span: declaration.span(),
                    representation: if closed {
                        Representation::Closed
                    } else {
                        Representation::Ordinary
                    },
                    parameters,
                    members,
                    construction: if declaration.owner_construction() {
                        Construction::Owner
                    } else {
                        Construction::Public
                    },
                    comparison: if closed {
                        CheckedComparison::None
                    } else {
                        CheckedComparison::Structural
                    },
                    comparison_safe: DerivedPrerequisites::default(),
                })
            });
            match checked {
                Ok(concept) => {
                    self.concepts.insert(name, concept);
                }
                Err(error) => {
                    self.report(error.clone())?;
                    self.invalid_types.insert(name, error);
                }
            }
        }
        let mut selected = BTreeMap::<SymbolKey, Span>::new();
        for association in self.module.comparisons.clone() {
            let checked = self.transaction(|checker| checker.resolve_selection(&association));
            match checked {
                Ok((target, selection)) => {
                    let concept = &self.concepts[&target];
                    if let Some(previous) =
                        selected.insert(concept.declaration.clone(), association.clause_span)
                    {
                        let mut error = type_diagnostics::duplicate(
                            self.presentation_context(),
                            &association.target,
                            "comparison association",
                            association.clause_span,
                            Some(previous),
                            "E_TYPE",
                            "R015",
                        );
                        error.message = format!(
                            "`{}` already has a comparison selection.",
                            association.target
                        )
                        .into();
                        error.notes = vec!["Keep one `supports` clause for this type.".into()];
                        if let Some(evidence) = &mut error.explanation {
                            for fact in &mut evidence.facts {
                                if let FactValue::Requirement { detail, .. } = &mut fact.value {
                                    *detail = "A type has one comparison selection across inline, standalone and grouped clauses, including aliases.".into();
                                }
                            }
                        }
                        self.report(error.clone())?;
                        self.invalid_types.insert(target, error);
                    } else {
                        self.concepts
                            .get_mut(&target)
                            .expect("resolved concept")
                            .comparison = CheckedComparison::Selected(Box::new(selection));
                    }
                }
                Err(error) => self.report(error)?,
            }
        }
        // Every association is known before either safety or capability proof starts.
        // These finite conjunctions start at true and accumulate required arguments
        // and false seeds. Nominal references substitute the previous summaries,
        // so expanding recursive storage does not expand an unused declaration.
        let mut work = 0;
        loop {
            let mut updates = Vec::new();
            for (name, concept) in &self.concepts {
                let ty = Ty::Named(
                    name.clone(),
                    concept
                        .parameters
                        .iter()
                        .map(|id| self.rigid(*id))
                        .collect(),
                );
                let safety = self.derive_stored_safety(&ty, concept.declaration_span, &mut work)?;
                let arguments = safety
                    .rigids
                    .iter()
                    .filter_map(|id| concept.parameters.iter().position(|p| p == id))
                    .collect();
                let derived = DerivedPrerequisites {
                    impossible: safety.impossible,
                    arguments,
                };
                if concept.comparison_safe != derived {
                    updates.push((name.clone(), derived));
                }
            }
            if updates.is_empty() {
                break;
            }
            for (name, derived) in updates {
                self.concepts
                    .get_mut(&name)
                    .expect("collected concept")
                    .comparison_safe = derived;
            }
        }
        for (name, concept) in self.concepts.clone() {
            if let CheckedComparison::Selected(selection) = &concept.comparison {
                let requirement = if selection.capability == ast::ComparisonCapability::Order {
                    Requirement::Order
                } else {
                    Requirement::Equality
                };
                let required = TypeRequirement {
                    ty: selection.result.clone(),
                    requirement,
                    span: selection.clause_span,
                    operation: "the comparison key result".into(),
                    origin: Some(selection.key_span),
                    context: None,
                };
                self.check_requirement(&required)?;
                // Start at the concept too, detecting cycles reached through a bound.
                let own = Ty::Named(
                    name,
                    concept
                        .parameters
                        .iter()
                        .map(|id| self.rigid(*id))
                        .collect(),
                );
                self.check_requirement(&TypeRequirement {
                    ty: own,
                    ..required
                })?;
            }
        }
        Ok(())
    }

    fn resolve_selection(
        &mut self,
        association: &ast::TypeComparison,
    ) -> Result<(String, CheckedSelection), Diagnostic> {
        let target = if self.aliases.contains_key(&association.target)
            || self.imported_headers.alias(&association.target).is_some()
        {
            let ty = self.resolve_type(
                &ast::Type::Named(Box::new(ast::NamedType {
                    name: association.target.clone(),
                    span: association.target_span,
                })),
                &BTreeMap::new(),
            )?;
            let Ty::Named(name, arguments) = ty else {
                return Err(problem(
                    "A comparison clause needs a closed nominal type.",
                    association.target_span,
                    "Aliases preserve the target's declaration identity.",
                ));
            };
            if !arguments.is_empty() {
                return Err(problem(
                    "This alias selects one instantiation rather than the whole type.",
                    association.target_span,
                    "Attach the comparison to the generic type declaration.",
                ));
            }
            name
        } else {
            association.target.clone()
        };
        let concept = self
            .checked_concept(&target)
            .ok_or_else(|| {
                problem(
                    "This comparison target is not a checked source type.",
                    association.target_span,
                    "Name a closed type declared by this module.",
                )
            })?
            .clone();
        if concept.representation != Representation::Closed {
            return Err(problem(
                "Only a closed type selects its comparison key.",
                association.target_span,
                "Ordinary source types retain their structural comparison contract.",
            ));
        }
        let table = self
            .standard_intrinsics
            .source_ownership()?
            .expect("concept has source table");
        if table.owner(
            association.target_span.file(),
            association.target_span.revision(),
        ) != Some(&concept.declaration.module)
        {
            return Err(problem(
                "This comparison belongs in the type's declaring module.",
                association.target_span,
                "An alias or import does not confer ownership.",
            ));
        }
        let index = self.names.get(&association.key).copied().ok_or_else(|| {
            let mut diagnostic = self.name_problem(
                Reason::UnknownFunction,
                "E_SCOPE",
                &association.key,
                association.key_span,
                self.module
                    .functions
                    .iter()
                    .enumerate()
                    .filter(|(index, f)| {
                        table.owner(f.span.file(), f.span.revision())
                            == Some(&concept.declaration.module)
                            && self.checked_signature(*index).is_ok_and(|signature| {
                                if signature.effects != 0
                                    || signature.parameters.len() != 1
                                    || signature.rigids.len() != concept.parameters.len()
                                {
                                    return false;
                                }
                                let Ty::Named(owner, arguments) = &signature.parameters[0].1 else {
                                    return false;
                                };
                                if owner != &target || arguments.len() != concept.parameters.len() {
                                    return false;
                                }
                                let argument_generics: Option<BTreeSet<_>> = arguments
                                    .iter()
                                    .map(|argument| {
                                        if let Ty::Rigid { id, .. } = argument {
                                            Some(*id)
                                        } else {
                                            None
                                        }
                                    })
                                    .collect();
                                argument_generics.is_some_and(|arguments| {
                                    arguments.len() == concept.parameters.len()
                                        && arguments == signature.rigids.iter().copied().collect()
                                }) && self.comparison_candidate_support(
                                    &signature.result,
                                    if association.capability == ast::ComparisonCapability::Order {
                                        Requirement::Order
                                    } else {
                                        Requirement::Equality
                                    },
                                    association.key_span,
                                )
                            })
                    })
                    .map(|(_, f)| {
                        resolution_diagnostics::Candidate::value(&f.name, None, Some(f.name_span))
                    }),
            );
            if let Some(evidence) = &mut diagnostic.explanation {
                evidence.assistance_truncated |= self.assistance_work.get() >= 50_000;
            }
            diagnostic
        })?;
        let origin = self
            .standard_intrinsics
            .symbols
            .get(&(SymbolKind::Function, association.key.clone()))
            .ok_or_else(|| {
                problem(
                    "This key has no checked ordinary function declaration.",
                    association.key_span,
                    "Select an ordinary function declared by the type's module.",
                )
            })?;
        let owner_problem = || {
            problem(
                "The comparison key must belong to this type's module.",
                association.key_span,
                "A comparison association does not import or export its key function.",
            )
        };
        if origin.key.module != concept.declaration.module {
            return Err(owner_problem());
        }
        let function = self
            .module
            .checking()?
            .functions
            .get(index)
            .ok_or_else(owner_problem)?;
        if function.name != association.key
            || !table.declaration(&origin.key).is_some_and(|f| {
                f.kind() == SymbolKind::Function && f.declaration_span() == function.span
            })
        {
            return Err(owner_problem());
        }
        let signature = self.checked_signature(index)?.clone();
        let expected_type = Ty::Named(
            target.clone(),
            concept
                .parameters
                .iter()
                .map(|id| self.rigid(*id))
                .collect(),
        );
        let presentation = presentation::Presentation::prepare_iter(
            self.presentation_context(),
            association.key_span,
            std::iter::once(&expected_type)
                .chain(signature.parameters.iter().map(|(_, ty)| ty))
                .chain(std::iter::once(&signature.result)),
            [function.name.as_str(), target.as_str()].into_iter(),
        )?;
        let expected_owner = presentation.ty(&expected_type)?;
        let function_name = presentation.name(&function.name)?;
        let target_name = presentation.name(&target)?;
        if signature.effects != 0 {
            let effects = effect_strings(signature.effects);
            let mut evidence = Explanation::new(Reason::RequiredEffects);
            evidence.fact(
                FactValue::Operation("comparison key".into()),
                Some(association.key_span),
            );
            evidence.fact(
                FactValue::Effects {
                    required: presentation.strings(effects.iter().map(String::as_str))?,
                    available: vec![],
                },
                signature.origins.effects,
            );
            evidence.fact(
                FactValue::Name {
                    spelling: presentation.text(format_args!("{function_name}"))?,
                    namespace: "function".into(),
                },
                Some(function.name_span),
            );
            let mut diagnostic = issue(
                "E_EFFECT",
                "R015",
                presentation.text(format_args!(
                    "`{function_name}` requires {}; comparison keys must be pure.",
                    presentation.join(effects.iter().map(String::as_str), ", ", "")?
                ))?,
                association.key_span,
            )
            .explained(evidence);
            if let Some(span) = signature.origins.effects {
                diagnostic.labels.push(rava_source::Label {
                    span,
                    primary: false,
                    message: "This function declares those effects here.".into(),
                });
            }
            diagnostic.notes.push(presentation.text(format_args!(
                "Select or define a pure key that accepts one `{expected_owner}` value."
            ))?);
            return Err(diagnostic);
        }
        let invalid = |message: String, detail: String| -> Result<Diagnostic, Diagnostic> {
            let actual = presentation.function_type(
                &signature.parameters,
                &signature.result,
                signature.effects,
            )?;
            let mut evidence = Explanation::new(Reason::TypeConstraint);
            evidence.fact(
                FactValue::ActualType(presentation.text(format_args!("{actual}"))?),
                Some(function.name_span),
            );
            evidence.fact(
                FactValue::Operation("comparison key".into()),
                Some(association.key_span),
            );
            evidence.fact(
                FactValue::Requirement {
                    rule: "R015".into(),
                    detail: presentation.text(format_args!("{detail}"))?,
                },
                Some(association.target_span),
            );
            evidence.fact(
                FactValue::ExpectedType {
                    value: presentation.text(format_args!("{expected_owner}"))?,
                    requirement:
                        "the sole labelled parameter must accept the complete generic type".into(),
                },
                Some(association.target_span),
            );
            let mut parameters = presentation.vector(signature.parameters.len())?;
            for (label, ty) in &signature.parameters {
                parameters.push((
                    presentation.text(format_args!("{label}"))?,
                    presentation.ty(ty)?,
                ));
            }
            evidence.fact(
                FactValue::Signature {
                    name: presentation.text(format_args!("{function_name}"))?,
                    parameters,
                    result: presentation.ty(&signature.result)?,
                    effects: vec![],
                },
                Some(function.name_span),
            );
            let mut diagnostic =
                issue("E_TYPE", "R015", message, association.key_span).explained(evidence);
            diagnostic.labels.push(rava_source::Label {
                span: function.name_span,
                primary: false,
                message: "This function supplies the comparison key.".into(),
            });
            diagnostic.notes.push(detail);
            diagnostic
                .notes
                .push(presentation.text(format_args!("Declared signature: `{actual}`."))?);
            Ok(diagnostic)
        };
        if signature.parameters.len() != 1 {
            return Err(invalid(
                presentation.text(format_args!(
                    "`{function_name}` takes {} parameters; a comparison key takes one.",
                    signature.parameters.len()
                ))?,
                presentation.text(format_args!(
                    "Use one labelled parameter accepting the whole `{expected_owner}` value."
                ))?,
            )?);
        }
        if signature.rigids.len() != concept.parameters.len() {
            return Err(invalid(
                presentation.text(format_args!("`{target_name}` declares {} type parameters, but `{function_name}` declares {}.", concept.parameters.len(), signature.rigids.len()))?,
                presentation.text(format_args!("Give the key one function type parameter for each argument of `{expected_owner}`, and use each exactly once in that parameter type."))?,
            )?);
        }
        let wrong_owner = || {
            invalid(
                presentation.text(format_args!(
                    "`{function_name}` must accept a whole `{expected_owner}` value."
                ))?,
                presentation.text(format_args!(
                    "Use `{expected_owner}` as the type of the key's sole labelled parameter."
                ))?,
            )
        };
        let Ty::Named(owner, args) = &signature.parameters[0].1 else {
            return Err(wrong_owner()?);
        };
        if *owner != target || args.len() != concept.parameters.len() {
            return Err(wrong_owner()?);
        }
        let mut bijection = vec![usize::MAX; signature.rigids.len()];
        let mut substitution = BTreeMap::new();
        for (ordinal, argument) in args.iter().enumerate() {
            let Ty::Rigid { id, .. } = argument else {
                return Err(invalid(
                    presentation.text(format_args!("`{function_name}` must keep every type argument of `{target_name}` generic."))?,
                    presentation.text(format_args!("Replace the `{}` argument with a distinct function type parameter; the key applies to the whole `{expected_owner}` declaration.", presentation.ty(argument)?))?,
                )?);
            };
            let Some(function_ordinal) = signature.rigids.iter().position(|generic| generic == id)
            else {
                return Err(invalid(
                    presentation.text(format_args!("`{function_name}` needs its own type parameter in every argument of `{target_name}`."))?,
                    "Declare one function type parameter for each target argument and use each exactly once.".into(),
                )?);
            };
            if bijection[function_ordinal] != usize::MAX {
                return Err(invalid(
                    presentation.text(format_args!("`{function_name}` uses `{}` more than once in `{target_name}`.", presentation.ty(argument)?))?,
                    "Give each target argument a distinct function type parameter; each appears exactly once.".into(),
                )?);
            }
            bijection[function_ordinal] = ordinal;
            substitution.insert(*id, self.rigid(concept.parameters[ordinal]));
        }
        drop(presentation);
        let requirements = signature
            .constraints
            .iter()
            .map(|(ty, requirement)| {
                self.solver
                    .expand(ty, &substitution, association.key_span)
                    .map(|ty| (ty, *requirement))
            })
            .collect::<Result<Vec<_>, _>>()?;
        for (ty, requirement) in &requirements {
            if let Ty::Rigid { id, .. } = ty {
                self.rigid_requirements.insert(*id, *requirement);
            }
        }
        self.type_origin(
            &association.target,
            association.target_span,
            &BTreeMap::new(),
        )?;
        self.name_origin(
            &association.key,
            "function",
            association.key_span,
            Some(function.span),
            false,
        )?;
        Ok((
            target,
            CheckedSelection {
                capability: association.capability,
                function: origin.key.clone(),
                function_index: index,
                generic_to_owner: bijection,
                result: self.solver.expand(
                    &signature.result,
                    &substitution,
                    association.key_span,
                )?,
                requirements,
                target_span: association.target_span,
                key_span: association.key_span,
                clause_span: association.clause_span,
            },
        ))
    }
}

#[cfg(test)]
mod tests;
