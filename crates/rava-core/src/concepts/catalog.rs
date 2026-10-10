use super::*;
use crate::TypeRole;
use rava_source::identity::InlineType;

/// Existing catalog permissions used by concrete projection and admission.
/// Admission additionally validates the identity, form, and complete layout.
pub fn existing_type_permissions(
    meta: &TypeMetadata,
    fields: usize,
) -> Option<(RepresentationAccess, Construction)> {
    let ordinary = || RepresentationAccess::Ordinary {
        fields: vec![MemberAccess::Public; fields],
    };
    if meta.role == TypeRole::Function
        && meta.nominal.is_none()
        && matches!(meta.form, Some(InlineType::Function { .. }))
    {
        return Some((RepresentationAccess::RuntimeOnly, Construction::RuntimeOnly));
    }
    if meta.role == TypeRole::Validated
        && meta.nominal.is_none()
        && matches!(meta.form, Some(InlineType::Validated { .. }))
    {
        return Some((ordinary(), Construction::RuntimeOnly));
    }
    let name = safety::builtin(meta)?;
    if meta.role.is_carrier()
        || matches!(
            meta.role,
            TypeRole::RuntimeOpaque
                | TypeRole::Json
                | TypeRole::Set
                | TypeRole::Dictionary
                | TypeRole::Selector
        )
    {
        return Some((RepresentationAccess::RuntimeOnly, Construction::RuntimeOnly));
    }
    if let Some(shape) = crate::resources::shape(name) {
        return Some((
            ordinary(),
            if shape.constructible {
                Construction::Public
            } else {
                Construction::RuntimeOnly
            },
        ));
    }
    let construction = if matches!(
        meta.role,
        TypeRole::Nat
            | TypeRole::Index
            | TypeRole::Position
            | TypeRole::FiniteDecimal
            | TypeRole::ValidatedTree
    ) {
        Construction::RuntimeOnly
    } else {
        Construction::Public
    };
    Some((ordinary(), construction))
}

pub(super) fn verify(meta: &TypeMetadata, fields: usize) -> Result<(), VerificationError> {
    let expected = existing_type_permissions(meta, fields)
        .ok_or_else(|| err(V::ConceptCatalogIdentityInvalid))?;
    let actual = meta.semantics.as_ref().expect("complete semantics");
    if (actual.access.clone(), actual.construction) != expected {
        return Err(err(V::ConceptCatalogIdentityInvalid));
    }
    let comparison = if meta.role == TypeRole::Function {
        ComparisonSemantics::None
    } else if meta.role == TypeRole::Validated {
        ComparisonSemantics::Structural
    } else {
        ComparisonSemantics::ExistingBuiltin {
            contract: meta
                .nominal
                .as_ref()
                .ok_or_else(|| err(V::ConceptCatalogIdentityInvalid))?
                .declaration
                .clone(),
        }
    };
    if actual.comparison != comparison {
        return Err(err(V::ConceptCatalogIdentityInvalid));
    }
    Ok(())
}
