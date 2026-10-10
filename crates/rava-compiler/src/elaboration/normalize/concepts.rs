//! Original concept contracts and their concrete selected source functions.
use super::*;
use crate::elaboration::concepts::{
    CheckedComparison, CheckedMembers, MemberAccess, Representation,
};
use rava_core::concepts as core;

#[derive(Clone, Debug)]
pub(crate) struct NormalizedConcept {
    pub access: core::RepresentationAccess,
    pub construction: core::Construction,
    pub comparison: NormalizedComparison,
}
#[derive(Clone, Debug)]
pub(crate) enum NormalizedComparison {
    None,
    Structural,
    Selected {
        capability: ast::ComparisonCapability,
        function: Option<String>,
        result: ast::Type,
    },
}
fn member(access: MemberAccess) -> core::MemberAccess {
    match access {
        MemberAccess::Public => core::MemberAccess::Public,
        MemberAccess::Owner => core::MemberAccess::Owner,
    }
}

pub(super) fn source_concepts(
    checker: &Checker<'_>,
) -> Result<Vec<core::SourceConcept>, Diagnostic> {
    checker
        .concepts
        .iter()
        .map(|(name, concept)| {
            let public = checker.standard_intrinsics.declarations[name].public;
            let members = match &concept.members {
                CheckedMembers::Record(fields) => fields
                    .iter()
                    .map(|field| core::SourceMember {
                        name: field.name.clone(),
                        access: member(field.access),
                    })
                    .collect(),
                CheckedMembers::Variant(cases) => cases
                    .iter()
                    .map(|(name, _, _)| core::SourceMember {
                        name: name.clone(),
                        access: if concept.representation == Representation::Closed {
                            core::MemberAccess::Owner
                        } else {
                            core::MemberAccess::Public
                        },
                    })
                    .collect(),
            };
            let comparison = match &concept.comparison {
                CheckedComparison::None => core::SourceComparison::None,
                CheckedComparison::Structural => core::SourceComparison::Structural,
                CheckedComparison::Selected(selection) => {
                    let mut substitution = vec![0; concept.parameters.len()];
                    for (function_ordinal, owner_ordinal) in
                        selection.generic_to_owner.iter().enumerate()
                    {
                        substitution[*owner_ordinal] = function_ordinal;
                    }
                    let requirements = selection
                        .requirements
                        .iter()
                        .map(|(ty, requirement)| {
                            let error = || {
                                rava_core::VerificationError::new(
                                    rava_core::verification::Check::ConceptSelectedKeyMismatch,
                                )
                                .at(selection.key_span)
                                .diagnostic()
                            };
                            let Ty::Rigid { id, .. } = ty else {
                                return Err(error());
                            };
                            let argument = concept
                                .parameters
                                .iter()
                                .position(|p| p == id)
                                .ok_or_else(error)?;
                            let capability = match requirement {
                                Requirement::Equality => core::ComparisonCapability::Equality,
                                Requirement::Order => core::ComparisonCapability::Order,
                                _ => return Err(error()),
                            };
                            Ok(core::SourceRequirement {
                                argument,
                                capability,
                            })
                        })
                        .collect::<Result<Vec<_>, Diagnostic>>()?;
                    let result = super::super::export::concept_result(
                        checker,
                        &selection.result,
                        &concept.declaration,
                        &concept.parameters,
                        selection.key_span,
                    )?;
                    match selection.capability {
                        ast::ComparisonCapability::Equality => {
                            core::SourceComparison::EqualityKey {
                                function: selection.function.clone(),
                                result,
                                substitution,
                                requirements,
                            }
                        }
                        ast::ComparisonCapability::Order => core::SourceComparison::OrderedKey {
                            function: selection.function.clone(),
                            result,
                            substitution,
                            requirements,
                        },
                    }
                }
            };
            Ok(core::SourceConcept {
                declaration: concept.declaration.clone(),
                public,
                type_parameters: concept.parameters.len(),
                members,
                representation: if concept.representation == Representation::Closed {
                    core::SourceRepresentation::Closed
                } else {
                    core::SourceRepresentation::Ordinary
                },
                comparison,
            })
        })
        .collect()
}

impl Normalizer<'_, '_> {
    pub(super) fn retain_concept(
        &mut self,
        name: &str,
        ty: &Ty,
        span: Span,
    ) -> Result<(), Diagnostic> {
        let Ty::Named(source, arguments) = ty else {
            return Ok(());
        };
        let Some(concept) = self.checker.checked_concept(source).cloned() else {
            return Ok(());
        };
        let public = self.checker.standard_intrinsics.declarations[source].public;
        let access = match concept.representation {
            Representation::Closed => core::RepresentationAccess::Closed,
            Representation::Ordinary => core::RepresentationAccess::Ordinary {
                fields: match &concept.members {
                    CheckedMembers::Record(fields) => {
                        fields.iter().map(|field| member(field.access)).collect()
                    }
                    CheckedMembers::Variant(_) => Vec::new(),
                },
            },
        };
        let construction = if !public
            || concept.construction == crate::elaboration::concepts::Construction::Owner
        {
            core::Construction::Owner
        } else {
            core::Construction::Public
        };
        let comparison = match &concept.comparison {
            CheckedComparison::None => NormalizedComparison::None,
            CheckedComparison::Structural => NormalizedComparison::Structural,
            CheckedComparison::Selected(selection) => {
                let concrete_arguments = selection
                    .generic_to_owner
                    .iter()
                    .map(|ordinal| arguments[*ordinal].clone())
                    .collect();
                let requirement = match selection.capability {
                    ast::ComparisonCapability::Equality => Requirement::Equality,
                    ast::ComparisonCapability::Order => Requirement::Order,
                };
                let function = if self
                    .checker
                    .comparison_failure(ty, requirement, selection.clause_span)?
                    .is_none()
                {
                    Some(self.request_function(
                        selection.function_index,
                        concrete_arguments,
                        selection.key_span,
                    )?)
                } else {
                    None
                };
                let substitution = concept
                    .parameters
                    .iter()
                    .copied()
                    .zip(arguments.iter().cloned())
                    .collect();
                let result = self.concrete(&selection.result, &substitution, span)?;
                let result = self.syntax_type(&result, span)?;
                NormalizedComparison::Selected {
                    capability: selection.capability,
                    function,
                    result,
                }
            }
        };
        self.concepts.insert(
            name.into(),
            NormalizedConcept {
                access,
                construction,
                comparison,
            },
        );
        Ok(())
    }
}
