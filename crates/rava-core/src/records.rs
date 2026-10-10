//! Program-local nominal record identities and verified field layouts.
use super::*;
use crate::verification::Check as V;
pub const RECORD_KIND_BASE: u32 = 256;
pub const MAX_RECORD_TYPES: usize = 1024;
pub const MAX_RECORD_FIELDS: usize = 128;
pub const MAX_TOTAL_RECORD_FIELDS: usize = 16_384;
pub const MAX_RECORD_NAME: usize = 256;
pub const MAX_SCHEMA_BYTES: usize = 1_048_576;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct RecordId(pub usize);
#[derive(Clone, Debug)]
pub struct RecordField {
    pub name: String,
    pub ty: Type,
    pub span: Span,
}
#[derive(Clone, Debug)]
pub struct RecordType {
    pub name: String,
    pub fields: Vec<RecordField>,
    pub span: Span,
}
impl Type {
    pub fn is_managed(self) -> bool {
        matches!(
            self,
            Self::Int | Self::Number | Self::String | Self::Record(_) | Self::Variant(_)
        )
    }
    pub fn native_kind(self) -> u32 {
        match self {
            Self::Variant(id) => VARIANT_KIND_BASE + id.0 as u32,
            Self::Int => 0,
            Self::Bool => 1,
            Self::Unit => 2,
            Self::Number => 3,
            Self::String => 4,
            Self::Record(id) => RECORD_KIND_BASE + id.0 as u32,
        }
    }
}
pub fn type_name(ty: Type, records: &[RecordType]) -> &str {
    match ty {
        Type::Variant(_) => "unknown variant",
        Type::Int => "Int",
        Type::Bool => "Bool",
        Type::Unit => "Unit",
        Type::Number => "Number",
        Type::String => "String",
        Type::Record(id) => records
            .get(id.0)
            .map_or("unknown record", |r| r.name.as_str()),
    }
}
pub fn valid_type(ty: Type, records: &[RecordType]) -> bool {
    !matches!(ty, Type::Variant(_)) && !matches!(ty, Type::Record(id) if id.0 >= records.len())
}
pub fn valid_record_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes.next().is_some_and(|b| b.is_ascii_uppercase())
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
}
pub fn valid_qualified_type_name(name: &str) -> bool {
    !name.is_empty() && name.split('.').all(valid_record_name)
}
pub fn valid_field_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes
        .next()
        .is_some_and(|b| b.is_ascii_lowercase() || b == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
}
pub fn verify_record_types(records: &[RecordType]) -> Result<(), VerificationError> {
    verify_record_types_with_variants(records, &[])
}
pub fn verify_record_types_with_variants(
    records: &[RecordType],
    variants: &[VariantType],
) -> Result<(), VerificationError> {
    verify_record_structure(records, variants, false)
}
pub(super) fn verify_record_structure(
    records: &[RecordType],
    variants: &[VariantType],
    validated_sources: bool,
) -> Result<(), VerificationError> {
    if records.len() > MAX_RECORD_TYPES {
        return Err(err(V::RecordTypeBudgetExceeded).budget(
            "record types",
            MAX_RECORD_TYPES,
            records.len(),
        ));
    }
    let mut names = BTreeSet::new();
    let mut total = 0usize;
    let mut bytes = 0usize;
    for record in records {
        if !valid_qualified_type_name(&record.name)
            || !names.insert(&record.name)
            || reserved_type_name(&record.name)
        {
            return Err(err(V::InvalidReservedOrDuplicateRecordName)
                .at(record.span)
                .subject(&record.name));
        }
        if record.name.len() > MAX_RECORD_NAME
            || record.fields.is_empty()
            || record.fields.len() > MAX_RECORD_FIELDS
        {
            return Err(err(V::RecordLayoutDimensionsExceeded)
                .at(record.span)
                .subject(&record.name));
        }
        total = total.saturating_add(record.fields.len());
        bytes = bytes.saturating_add(128 + record.name.len() + record.fields.len() * 64);
        let mut field_names = BTreeSet::new();
        for field in &record.fields {
            if !valid_field_name(&field.name) || !field_names.insert(&field.name) {
                return Err(err(V::InvalidOrDuplicateRecordFieldName)
                    .at(field.span)
                    .subject(format!("{}.{}", record.name, field.name)));
            }
            if field.name.len() > MAX_RECORD_NAME {
                return Err(err(V::RecordFieldNameBudgetExceeded)
                    .budget("field name bytes", MAX_RECORD_NAME, field.name.len())
                    .at(field.span)
                    .subject(format!("{}.{}", record.name, field.name)));
            }
            if !valid_data_type(field.ty, records, variants) {
                return Err(err(V::UnknownRecordFieldType)
                    .at(field.span)
                    .subject(format!("{}.{}", record.name, field.name)));
            }
            if !validated_sources
                && (field.span.file() != record.span.file()
                    || field.span.revision() != record.span.revision())
            {
                return Err(err(V::RecordFieldBelongsToAnotherSourceRevision)
                    .at(field.span)
                    .subject(format!("{}.{}", record.name, field.name)));
            }
            bytes = bytes.saturating_add(field.name.len());
        }
    }
    if total > MAX_TOTAL_RECORD_FIELDS {
        return Err(err(V::RecordSchemaBudgetExceeded).budget(
            "record fields",
            MAX_TOTAL_RECORD_FIELDS,
            total,
        ));
    }
    if bytes > MAX_SCHEMA_BYTES {
        return Err(err(V::RecordSchemaBudgetExceeded).budget(
            "record schema bytes",
            MAX_SCHEMA_BYTES,
            bytes,
        ));
    }
    Ok(())
}

pub fn reserved_type_name(name: &str) -> bool {
    [
        "Int",
        "Number",
        "String",
        "Bool",
        "Unit",
        "List",
        "Set",
        "Dictionary",
        "Option",
        "Outcome",
        "Pair",
        "Function",
        "Validated",
        "Text",
        "Bytes",
        "Nat",
        "Index",
        "Position",
    ]
    .contains(&name)
}
