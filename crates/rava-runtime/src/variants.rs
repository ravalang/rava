//! Frozen variant schemas and immutable active-case values.
use super::*;

pub const VARIANT_KIND_BASE: u32 = 4096;
pub const MAX_VARIANT_TYPES: usize = 1024;
pub const MAX_VARIANT_CASES: usize = 128;
pub const NO_PAYLOAD: u32 = 5;
#[derive(Clone, Debug)]
pub(super) struct CaseSchema {
    pub name: String,
    pub payload_kind: Option<u32>,
}
#[derive(Clone, Debug)]
pub(super) struct VariantSchema {
    pub name: String,
    pub cases: Vec<CaseSchema>,
}
#[derive(Clone, Debug)]
pub(super) struct VariantValue {
    pub kind: u32,
    pub case: usize,
    pub payload: Option<u64>,
}
impl Runtime {
    pub(super) fn variant_schema_index(&self, kind: u32) -> Result<usize, RuntimeError> {
        let index = kind
            .checked_sub(VARIANT_KIND_BASE)
            .ok_or(RuntimeError::InvalidKind)? as usize;
        if index < self.variant_schemas.len() {
            Ok(index)
        } else {
            Err(RuntimeError::InvalidKind)
        }
    }
    pub fn variant_schema_begin(&mut self, kind: u32, cases: usize) -> Result<(), RuntimeError> {
        self.editable_schema()?;
        if kind != VARIANT_KIND_BASE + self.variant_schemas.len() as u32 {
            return Err(RuntimeError::InvalidKind);
        }
        if self.variant_schemas.len() >= MAX_VARIANT_TYPES {
            return Err(RuntimeError::budget(
                "variant layouts",
                MAX_VARIANT_TYPES as u64,
                Some(self.variant_schemas.len() as u64 + 1),
            ));
        }
        if cases == 0 {
            return Err(RuntimeError::Internal(
                crate::checks::Check::AVariantLayoutRequiresAtLeastOneCase,
            ));
        }
        if cases > MAX_VARIANT_CASES {
            return Err(RuntimeError::budget(
                "cases per variant",
                MAX_VARIANT_CASES as u64,
                Some(cases as u64),
            ));
        }
        let total = self.variant_cases.saturating_add(cases);
        let bytes = self.variant_schema_bytes.saturating_add(128 + 64 * cases);
        if total > 16_384 {
            return Err(RuntimeError::budget(
                "variant cases",
                16_384,
                Some(total as u64),
            ));
        }
        if bytes > records::MAX_SCHEMA_BYTES {
            return Err(RuntimeError::budget(
                "variant schema bytes",
                records::MAX_SCHEMA_BYTES as u64,
                Some(bytes as u64),
            ));
        }
        let mut entries = Vec::new();
        entries
            .try_reserve_exact(cases)
            .map_err(|_| RuntimeError::allocation("variant case slots", Some(cases as u64)))?;
        entries.extend((0..cases).map(|_| CaseSchema {
            name: String::new(),
            payload_kind: None,
        }));
        self.variant_schemas
            .try_reserve(1)
            .map_err(|_| RuntimeError::allocation("variant layout slots", Some(1)))?;
        self.variant_schemas.push(VariantSchema {
            name: String::new(),
            cases: entries,
        });
        self.variant_cases = total;
        self.variant_schema_bytes = bytes;
        Ok(())
    }
    /// None selects the type name; Some(index) selects a case name.
    pub fn variant_schema_name(
        &mut self,
        kind: u32,
        case: Option<usize>,
        scalar: u32,
    ) -> Result<(), RuntimeError> {
        self.editable_schema()?;
        let ch = char::from_u32(scalar)
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || case.is_none() && *c == '.')
            .ok_or(RuntimeError::InvalidKind)?;
        let id = self.variant_schema_index(kind)?;
        let name = match case {
            None => &mut self.variant_schemas[id].name,
            Some(case) => {
                &mut self.variant_schemas[id]
                    .cases
                    .get_mut(case)
                    .ok_or(RuntimeError::InvalidKind)?
                    .name
            }
        };
        if name.len() >= records::MAX_RECORD_NAME {
            return Err(RuntimeError::budget(
                "variant name bytes",
                records::MAX_RECORD_NAME as u64,
                Some(name.len() as u64 + 1),
            ));
        }
        if self.variant_schema_bytes >= records::MAX_SCHEMA_BYTES {
            return Err(RuntimeError::budget(
                "variant schema bytes",
                records::MAX_SCHEMA_BYTES as u64,
                Some(self.variant_schema_bytes as u64 + 1),
            ));
        }
        name.try_reserve(1)
            .map_err(|_| RuntimeError::allocation("variant name bytes", Some(1)))?;
        name.push(ch);
        self.variant_schema_bytes += 1;
        Ok(())
    }
    pub fn variant_schema_case(
        &mut self,
        kind: u32,
        case: usize,
        payload_kind: u32,
    ) -> Result<(), RuntimeError> {
        self.editable_schema()?;
        if payload_kind != NO_PAYLOAD && !records::valid_kind(payload_kind) {
            return Err(RuntimeError::InvalidKind);
        }
        let id = self.variant_schema_index(kind)?;
        let target = self.variant_schemas[id]
            .cases
            .get_mut(case)
            .ok_or(RuntimeError::InvalidKind)?;
        if target.payload_kind.is_some() {
            return Err(RuntimeError::Internal(
                crate::checks::Check::VariantCaseAlreadyDefined,
            ));
        }
        target.payload_kind = Some(payload_kind);
        Ok(())
    }
    pub(super) fn validate_variant_schemas(
        &self,
        names: &BTreeSet<&str>,
    ) -> Result<(), RuntimeError> {
        // Name collision checking is completed separately to keep borrowed name lifetimes local.
        let mut variants = BTreeSet::new();
        for schema in &self.variant_schemas {
            if !schema
                .name
                .split('.')
                .all(|part| records::identifier(part, true))
                || names.contains(schema.name.as_str())
                || !variants.insert(schema.name.as_str())
            {
                return Err(RuntimeError::Internal(
                    crate::checks::Check::InvalidOrDuplicateVariantTypeName,
                ));
            }
            let mut cases = BTreeSet::new();
            for case in &schema.cases {
                if !records::identifier(&case.name, true) || !cases.insert(&case.name) {
                    return Err(RuntimeError::Internal(
                        crate::checks::Check::InvalidOrDuplicateVariantCaseName,
                    ));
                }
                let kind = case.payload_kind.ok_or(RuntimeError::Internal(
                    crate::checks::Check::UnfinishedVariantSchema,
                ))?;
                if kind >= VARIANT_KIND_BASE {
                    self.variant_schema_index(kind)?;
                } else if kind >= RECORD_KIND_BASE {
                    self.schema_index(kind)?;
                }
            }
        }
        Ok(())
    }
    pub(super) fn variant_schema(&self, kind: u32) -> Result<&VariantSchema, RuntimeError> {
        if !self.schemas_sealed {
            return Err(RuntimeError::Internal(
                crate::checks::Check::VariantSchemasAreUnfinished,
            ));
        }
        Ok(&self.variant_schemas[self.variant_schema_index(kind)?])
    }
    pub fn new_variant(
        &mut self,
        kind: u32,
        case: usize,
        value: u64,
        payload_kind: u32,
    ) -> Result<Handle, RuntimeError> {
        let expected = self
            .variant_schema(kind)?
            .cases
            .get(case)
            .and_then(|c| c.payload_kind)
            .ok_or(RuntimeError::InvalidKind)?;
        if payload_kind != expected {
            return Err(RuntimeError::InvalidKind);
        }
        let payload = if expected == NO_PAYLOAD {
            if value != 0 {
                return Err(RuntimeError::InvalidKind);
            }
            None
        } else {
            self.validate_value(value, expected)?;
            Some(value)
        };
        self.allocate_value(ManagedValue::Variant(VariantValue {
            kind,
            case,
            payload,
        }))
    }
    pub fn variant_kind(&self, handle: Handle) -> Result<u32, RuntimeError> {
        let index = self.index(handle)?;
        if self.slots[index].building {
            return Err(RuntimeError::Internal(
                crate::checks::Check::VariantIsUnderConstruction,
            ));
        }
        match &self.slots[index].value {
            Some(ManagedValue::Variant(value)) => {
                self.variant_schema(value.kind)?
                    .cases
                    .get(value.case)
                    .ok_or(RuntimeError::InvalidKind)?;
                Ok(value.kind)
            }
            _ => Err(RuntimeError::InvalidKind),
        }
    }
    pub(super) fn variant(&self, handle: Handle, kind: u32) -> Result<&VariantValue, RuntimeError> {
        if self.variant_kind(handle)? != kind {
            return Err(RuntimeError::InvalidKind);
        }
        match &self.slots[self.index(handle)?].value {
            Some(ManagedValue::Variant(value)) => Ok(value),
            _ => Err(RuntimeError::InvalidKind),
        }
    }
    pub fn is_variant_case(
        &mut self,
        handle: Handle,
        kind: u32,
        case: usize,
    ) -> Result<bool, RuntimeError> {
        self.variant_schema(kind)?
            .cases
            .get(case)
            .ok_or(RuntimeError::InvalidKind)?;
        let found = self.variant(handle, kind)?.case == case;
        self.tick()?;
        Ok(found)
    }
    pub fn variant_payload(
        &mut self,
        handle: Handle,
        kind: u32,
        case: usize,
        payload_kind: u32,
    ) -> Result<u64, RuntimeError> {
        let value = self.variant(handle, kind)?;
        let expected = self
            .variant_schema(kind)?
            .cases
            .get(case)
            .and_then(|c| c.payload_kind)
            .ok_or(RuntimeError::InvalidKind)?;
        if value.case != case || expected != payload_kind || expected == NO_PAYLOAD {
            return Err(RuntimeError::InvalidKind);
        }
        let payload = value.payload.ok_or(RuntimeError::InvalidKind)?;
        self.validate_value(payload, payload_kind)?;
        self.tick()?;
        Ok(payload)
    }
    pub fn variant_compare(&mut self, a: Handle, b: Handle) -> Result<i32, RuntimeError> {
        let kind = self.variant_kind(a)?;
        self.check_raw_comparison(kind, true)?;
        if self.unequal_types.contains(&kind) {
            return Err(RuntimeError::InvalidKind);
        }
        if self
            .variant_schema(kind)?
            .cases
            .iter()
            .any(|c| c.payload_kind != Some(NO_PAYLOAD))
        {
            return Err(RuntimeError::InvalidKind);
        }
        let order = self
            .variant(a, kind)?
            .case
            .cmp(&self.variant(b, kind)?.case);
        self.tick()?;
        Ok(match order {
            std::cmp::Ordering::Less => -1,
            std::cmp::Ordering::Equal => 0,
            std::cmp::Ordering::Greater => 1,
        })
    }
}
