use super::*;
use crate::{RecordId, TypeRole, VariantId};
use rava_source::identity::{InlineType, ModuleIdentity};
use std::collections::{BTreeMap, VecDeque};

pub(super) const SAFE: ConcreteSafety = ConcreteSafety {
    copyable: true,
    comparison_safe: true,
    transferable: TransferSafety::Guaranteed,
};
pub(super) fn types(program: &VerifiedProgram) -> Vec<Type> {
    [
        Type::Int,
        Type::Bool,
        Type::Unit,
        Type::Number,
        Type::String,
    ]
    .into_iter()
    .chain((0..program.records().len()).map(|i| Type::Record(RecordId(i))))
    .chain((0..program.variants().len()).map(|i| Type::Variant(VariantId(i))))
    .collect()
}
pub(super) fn meta(program: &VerifiedProgram, ty: Type) -> Option<&TypeMetadata> {
    program.metadata().iter().find(|m| m.ty == ty)
}
pub(super) fn children(program: &VerifiedProgram, ty: Type) -> Vec<Type> {
    match ty {
        Type::Record(id) => program.records()[id.0]
            .fields
            .iter()
            .map(|f| f.ty)
            .collect(),
        Type::Variant(id) => program.variants()[id.0]
            .cases
            .iter()
            .filter_map(|c| c.payload)
            .collect(),
        _ => vec![],
    }
}
/// Called only after the existing runtime-form validator has checked catalog identity and layout.
pub(super) fn builtin(meta: &TypeMetadata) -> Option<&str> {
    let nominal = meta.nominal.as_ref()?;
    match &nominal.declaration.module {
        ModuleIdentity::Core { catalog_digest }
            if catalog_digest == rava_stdlib::CORE_CATALOG_DIGEST =>
        {
            nominal.declaration.name.first().map(String::as_str)
        }
        ModuleIdentity::Standard {
            domain,
            bundle_digest,
        } if meta.role.is_carrier() && bundle_digest == rava_stdlib::BUNDLE_DIGEST => {
            crate::standard::carrier_role(meta.role as u8)
                .filter(|carrier| carrier.domain == domain)
                .map(|carrier| carrier.kernel)
        }
        _ => None,
    }
}
fn schema_builtin<S: crate::resources::Schema>(schema: &S, kind: u32) -> Option<&str> {
    let nominal = schema.nominal_ref(kind)?;
    match &nominal.declaration.module {
        ModuleIdentity::Core { catalog_digest }
            if catalog_digest == rava_stdlib::CORE_CATALOG_DIGEST =>
        {
            nominal.declaration.name.first().map(String::as_str)
        }
        ModuleIdentity::Standard {
            domain,
            bundle_digest,
        } if bundle_digest == rava_stdlib::BUNDLE_DIGEST => {
            crate::standard::carrier_role(schema.role(kind))
                .filter(|carrier| carrier.domain == domain)
                .map(|carrier| carrier.kernel)
        }
        _ => None,
    }
}
fn schema_seed<S: crate::resources::Schema>(schema: &S, kind: u32) -> ConcreteSafety {
    let mut result = SAFE;
    if schema.role(kind) == TypeRole::Function as u8 {
        result.comparison_safe = false;
        result.transferable = TransferSafety::InspectValue;
    }
    if let Some(name) = schema_builtin(schema, kind) {
        if name == "Stream" {
            result.copyable = false;
        }
        if matches!(name, "Stream" | "Cell") {
            result.transferable = TransferSafety::Forbidden;
        }
        // A bundled carrier compares only when its table row offers equality.
        if crate::standard::carrier_role(schema.role(kind)).is_some_and(|carrier| !carrier.equality)
        {
            result.comparison_safe = false;
        }
        if schema.role(kind) == TypeRole::RuntimeOpaque as u8
            && ![
                "Bytes",
                "RelativePath",
                "CivilTime",
                "Duration",
                "Instant",
                "Html",
                "Markdown",
                "Ui",
                "SafeUrl",
            ]
            .contains(&name)
        {
            result.comparison_safe = false;
        }
    }
    result
}
/// Derive bounded storage properties from the complete schema. Catalog identities
/// and layouts are checked before their resource seeds are used.
pub fn derive_schema_safety<S: crate::resources::Schema>(
    schema: &S,
    aggregate_kinds: &[u32],
) -> Result<BTreeMap<u32, ConcreteSafety>, VerificationError> {
    let bad = || err(V::ConceptCatalogIdentityInvalid);
    if aggregate_kinds.len() > crate::MAX_RECORD_TYPES + crate::MAX_VARIANT_TYPES {
        return Err(err(V::ConceptBudgetExceeded));
    }
    let mut types = std::collections::BTreeSet::from([0, 1, 2, 3, 4]);
    for kind in aggregate_kinds {
        if *kind <= 4 || !types.insert(*kind) {
            return Err(bad());
        }
    }
    let mut layouts = BTreeMap::new();
    let mut edges = 0usize;
    let mut bytes = 0usize;
    for kind in aggregate_kinds {
        let fields = schema.fields(*kind);
        let cases = schema.cases(*kind);
        if fields.is_some() == cases.is_some() {
            return Err(bad());
        }
        if let Some(form) = schema.type_form(*kind) {
            bytes = bytes
                .checked_add(form.encoded_len(65_536).map_err(|_| bad())?)
                .filter(|n| *n <= crate::MAX_SCHEMA_BYTES)
                .ok_or_else(|| err(V::ConceptBudgetExceeded))?;
            crate::validate_runtime_type_form(schema, *kind)?;
        } else {
            // Anonymous closure environments have exactly the captured fields and
            // are reached through a checked Function alternative.
            if schema.role(*kind) != TypeRole::Nominal as u8
                || schema.nominal_ref(*kind).is_some()
                || fields.as_ref().is_none_or(|fields| {
                    fields
                        .iter()
                        .enumerate()
                        .any(|(i, (name, _))| *name != format!("capture{i}"))
                })
                || !aggregate_kinds.iter().any(|owner| {
                    schema.role(*owner) == TypeRole::Function as u8
                        && schema.cases(*owner).is_some_and(|cases| {
                            cases.iter().any(|(_, payload)| *payload == Some(*kind))
                        })
                })
            {
                return Err(bad());
            }
        }
        let children: Vec<_> = if let Some(fields) = fields {
            if fields.len() > crate::MAX_RECORD_FIELDS {
                return Err(err(V::ConceptBudgetExceeded));
            }
            fields.into_iter().map(|(_, kind)| kind).collect()
        } else {
            let cases = cases.expect("one layout");
            if cases.len() > crate::MAX_VARIANT_CASES {
                return Err(err(V::ConceptBudgetExceeded));
            }
            cases.into_iter().filter_map(|(_, kind)| kind).collect()
        };
        edges = edges
            .checked_add(children.len())
            .filter(|n| *n <= crate::MAX_SEMANTIC_FACTS)
            .ok_or_else(|| err(V::ConceptBudgetExceeded))?;
        if children.iter().any(|kind| !types.contains(kind)) {
            return Err(bad());
        }
        layouts.insert(*kind, children);
    }
    let mut values: BTreeMap<_, _> = types
        .iter()
        .map(|kind| {
            (
                *kind,
                if *kind <= 4 {
                    SAFE
                } else {
                    schema_seed(schema, *kind)
                },
            )
        })
        .collect();
    let mut parents: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    for (kind, children) in &layouts {
        for child in children {
            parents.entry(*child).or_default().push(*kind);
        }
    }
    let mut pending: VecDeque<_> = types.into_iter().collect();
    let mut work = 0usize;
    while let Some(child) = pending.pop_front() {
        let value = values[&child];
        for parent in parents.get(&child).into_iter().flatten() {
            work = work
                .checked_add(1)
                .filter(|n| *n <= crate::MAX_SEMANTIC_FACTS)
                .ok_or_else(|| err(V::ConceptBudgetExceeded))?;
            let next = values.get_mut(parent).expect("validated child layout");
            let previous = *next;
            next.copyable &= value.copyable;
            next.comparison_safe &= value.comparison_safe;
            // Function alternatives cover all captures; transfer inspects the
            // active value's captures rather than every registered alternative.
            if schema.role(*parent) != TypeRole::Function as u8 {
                next.transferable = next.transferable.max(value.transferable);
            }
            if *next != previous {
                pending.push_back(*parent);
            }
        }
    }
    Ok(values)
}
struct LayoutSchema<'a> {
    records: &'a [RecordType],
    variants: &'a [VariantType],
    metadata: BTreeMap<u32, &'a TypeMetadata>,
}
impl crate::resources::Schema for LayoutSchema<'_> {
    fn rule_public(&self, kind: u32) -> Option<bool> {
        self.metadata.get(&kind)?.rule_public
    }
    fn nominal_ref(&self, kind: u32) -> Option<&crate::NominalIdentity> {
        self.metadata.get(&kind)?.nominal.as_ref()
    }
    fn type_form(&self, kind: u32) -> Option<&InlineType> {
        self.metadata.get(&kind)?.form.as_ref()
    }
    fn form_kind(&self, form: &InlineType) -> Option<u32> {
        self.metadata
            .iter()
            .find(|(_, m)| m.form.as_ref() == Some(form))
            .map(|(k, _)| *k)
    }
    fn name(&self, kind: u32) -> String {
        self.metadata
            .get(&kind)
            .map_or_else(|| kind.to_string(), |m| m.display_name.clone())
    }
    fn role(&self, kind: u32) -> u8 {
        self.metadata.get(&kind).map_or(0, |m| m.role as u8)
    }
    fn fields(&self, kind: u32) -> Option<Vec<(String, u32)>> {
        let index = kind.checked_sub(crate::RECORD_KIND_BASE)? as usize;
        self.records.get(index).map(|r| {
            r.fields
                .iter()
                .map(|f| (f.name.clone(), f.ty.native_kind()))
                .collect()
        })
    }
    fn cases(&self, kind: u32) -> Option<Vec<(String, Option<u32>)>> {
        let index = kind.checked_sub(crate::VARIANT_KIND_BASE)? as usize;
        self.variants.get(index).map(|v| {
            v.cases
                .iter()
                .map(|c| (c.name.clone(), c.payload.map(Type::native_kind)))
                .collect()
        })
    }
}
/// Producer adapter; the complete core verifier repeats the same derivation.
pub fn derive_layout_safety(
    records: &[RecordType],
    variants: &[VariantType],
    metadata: &[TypeMetadata],
) -> Result<BTreeMap<Type, ConcreteSafety>, VerificationError> {
    if records.len() > crate::MAX_RECORD_TYPES
        || variants.len() > crate::MAX_VARIANT_TYPES
        || metadata.len() != records.len() + variants.len()
    {
        return Err(err(V::ConceptSemanticRowsIncomplete));
    }
    for ty in records
        .iter()
        .flat_map(|r| r.fields.iter().map(|f| f.ty))
        .chain(
            variants
                .iter()
                .flat_map(|v| v.cases.iter().filter_map(|c| c.payload)),
        )
    {
        if !crate::valid_data_type(ty, records, variants) {
            return Err(err(V::ConceptCatalogIdentityInvalid));
        }
    }
    let types: Vec<_> = (0..records.len())
        .map(|i| Type::Record(RecordId(i)))
        .chain((0..variants.len()).map(|i| Type::Variant(VariantId(i))))
        .collect();
    let known: std::collections::BTreeSet<_> = types.iter().copied().collect();
    let mut indexed = BTreeMap::new();
    for row in metadata {
        if !known.contains(&row.ty) || indexed.insert(row.ty.native_kind(), row).is_some() {
            return Err(err(V::ConceptSemanticRowsIncomplete));
        }
    }
    let schema = LayoutSchema {
        records,
        variants,
        metadata: indexed,
    };
    let kinds: Vec<_> = types.iter().map(|t| t.native_kind()).collect();
    let safety = derive_schema_safety(&schema, &kinds)?;
    Ok([
        Type::Int,
        Type::Bool,
        Type::Unit,
        Type::Number,
        Type::String,
    ]
    .into_iter()
    .chain(types)
    .map(|ty| (ty, safety[&ty.native_kind()]))
    .collect())
}
pub(super) fn derive(
    program: &VerifiedProgram,
) -> Result<BTreeMap<Type, ConcreteSafety>, VerificationError> {
    derive_layout_safety(program.records(), program.variants(), program.metadata())
}
pub(super) fn native_order(meta: &TypeMetadata) -> bool {
    matches!(
        builtin(meta),
        Some("Nat" | "Index" | "Position" | "Instant" | "Duration")
    )
}
pub(super) fn native_leaf(meta: &TypeMetadata) -> bool {
    matches!(meta.role, TypeRole::RuntimeOpaque | TypeRole::Text)
        || meta.role.is_carrier()
        || native_order(meta)
}
pub(super) fn checked_form(meta: &TypeMetadata) -> bool {
    matches!(
        meta.form,
        Some(InlineType::Named { .. } | InlineType::Function { .. } | InlineType::Validated { .. })
    )
}
