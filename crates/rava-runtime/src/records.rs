//! Sealed record layouts, immutable nodes, and graph-aware retention.
use super::*;

pub const RECORD_KIND_BASE: u32 = 256;
pub const MAX_RECORD_TYPES: usize = 1024;
pub const MAX_RECORD_FIELDS: usize = 128;
pub const MAX_TOTAL_FIELDS: usize = 16_384;
pub const MAX_SCHEMA_BYTES: usize = 1_048_576;
pub const MAX_RECORD_NAME: usize = 256;

#[derive(Clone, Debug)]
pub(super) struct SchemaField {
    pub(super) name: String,
    pub(super) kind: Option<u32>,
}
#[derive(Clone, Debug)]
pub(super) struct RecordSchema {
    pub(super) name: String,
    pub(super) fields: Vec<SchemaField>,
}
#[derive(Clone, Debug)]
pub(super) struct RecordValue {
    pub kind: u32,
    pub fields: Vec<Option<u64>>,
}

pub(super) fn managed(kind: u32) -> bool {
    matches!(kind, 0 | 3 | 4) || kind >= RECORD_KIND_BASE
}
pub(super) fn valid_kind(kind: u32) -> bool {
    kind <= 4
        || (RECORD_KIND_BASE..RECORD_KIND_BASE + MAX_RECORD_TYPES as u32).contains(&kind)
        || (VARIANT_KIND_BASE..VARIANT_KIND_BASE + MAX_VARIANT_TYPES as u32).contains(&kind)
}
pub(super) fn identifier(name: &str, capital: bool) -> bool {
    let mut chars = name.bytes();
    let Some(first) = chars.next() else {
        return false;
    };
    (if capital {
        first.is_ascii_uppercase()
    } else {
        first.is_ascii_lowercase() || first == b'_'
    }) && chars.all(|c| c.is_ascii_alphanumeric() || c == b'_')
}

impl Runtime {
    pub(super) fn schema_index(&self, kind: u32) -> Result<usize, RuntimeError> {
        let index = kind
            .checked_sub(RECORD_KIND_BASE)
            .ok_or(RuntimeError::InvalidKind)? as usize;
        if index < self.schemas.len() {
            Ok(index)
        } else {
            Err(RuntimeError::InvalidKind)
        }
    }
    pub(super) fn editable_schema(&self) -> Result<(), RuntimeError> {
        if self.schemas_sealed || !self.frames.is_empty() {
            Err(RuntimeError::Internal(
                crate::checks::Check::RecordSchemasAreFrozen,
            ))
        } else {
            Ok(())
        }
    }
    pub fn schema_begin(&mut self, kind: u32, fields: usize) -> Result<(), RuntimeError> {
        self.editable_schema()?;
        if kind != RECORD_KIND_BASE + self.schemas.len() as u32 {
            return Err(RuntimeError::InvalidKind);
        }
        if self.schemas.len() >= MAX_RECORD_TYPES {
            return Err(RuntimeError::budget(
                "record layouts",
                MAX_RECORD_TYPES as u64,
                Some(self.schemas.len() as u64 + 1),
            ));
        }
        if fields == 0 {
            return Err(RuntimeError::Internal(
                crate::checks::Check::ARecordLayoutRequiresAtLeastOneField,
            ));
        }
        if fields > MAX_RECORD_FIELDS {
            return Err(RuntimeError::budget(
                "fields per record",
                MAX_RECORD_FIELDS as u64,
                Some(fields as u64),
            ));
        }
        let total = self
            .schema_fields
            .checked_add(fields)
            .ok_or(RuntimeError::budget(
                "record fields",
                MAX_TOTAL_FIELDS as u64,
                None,
            ))?;
        if total > MAX_TOTAL_FIELDS {
            return Err(RuntimeError::budget(
                "record fields",
                MAX_TOTAL_FIELDS as u64,
                Some(total as u64),
            ));
        }
        let charge = self.schema_bytes.saturating_add(128 + fields * 64);
        if charge > MAX_SCHEMA_BYTES {
            return Err(RuntimeError::budget(
                "record schema bytes",
                MAX_SCHEMA_BYTES as u64,
                Some(charge as u64),
            ));
        }
        let mut values = Vec::new();
        values
            .try_reserve_exact(fields)
            .map_err(|_| RuntimeError::allocation("record field slots", Some(fields as u64)))?;
        values.extend((0..fields).map(|_| SchemaField {
            name: String::new(),
            kind: None,
        }));
        self.schemas
            .try_reserve(1)
            .map_err(|_| RuntimeError::allocation("record layout slots", Some(1)))?;
        self.schemas.push(RecordSchema {
            name: String::new(),
            fields: values,
        });
        self.schema_fields = total;
        self.schema_bytes = charge;
        Ok(())
    }
    /// None names the record; Some(index) names a field.
    pub fn schema_name(
        &mut self,
        kind: u32,
        field: Option<usize>,
        scalar: u32,
    ) -> Result<(), RuntimeError> {
        self.editable_schema()?;
        let ch = char::from_u32(scalar)
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || field.is_none() && *c == '.')
            .ok_or(RuntimeError::InvalidKind)?;
        let index = self.schema_index(kind)?;
        let name = match field {
            None => &mut self.schemas[index].name,
            Some(field) => {
                &mut self.schemas[index]
                    .fields
                    .get_mut(field)
                    .ok_or(RuntimeError::InvalidKind)?
                    .name
            }
        };
        if name.len() >= MAX_RECORD_NAME {
            return Err(RuntimeError::budget(
                "record name bytes",
                MAX_RECORD_NAME as u64,
                Some(name.len() as u64 + 1),
            ));
        }
        if self.schema_bytes >= MAX_SCHEMA_BYTES {
            return Err(RuntimeError::budget(
                "record schema bytes",
                MAX_SCHEMA_BYTES as u64,
                Some(self.schema_bytes as u64 + 1),
            ));
        }
        name.try_reserve(1)
            .map_err(|_| RuntimeError::allocation("record name bytes", Some(1)))?;
        name.push(ch);
        self.schema_bytes += 1;
        Ok(())
    }
    pub fn schema_field(
        &mut self,
        kind: u32,
        field: usize,
        value_kind: u32,
    ) -> Result<(), RuntimeError> {
        self.editable_schema()?;
        if !valid_kind(value_kind) {
            return Err(RuntimeError::InvalidKind);
        }
        let index = self.schema_index(kind)?;
        let slot = self.schemas[index]
            .fields
            .get_mut(field)
            .ok_or(RuntimeError::InvalidKind)?;
        if slot.kind.is_some() {
            return Err(RuntimeError::Internal(
                crate::checks::Check::RecordFieldAlreadyDefined,
            ));
        }
        slot.kind = Some(value_kind);
        Ok(())
    }
    pub fn seal_schemas(&mut self) -> Result<(), RuntimeError> {
        if self.schemas_sealed {
            return Ok(());
        }
        let mut names = BTreeSet::new();
        for schema in &self.schemas {
            if !schema.name.split('.').all(|part| identifier(part, true))
                || !names.insert(schema.name.as_str())
            {
                return Err(RuntimeError::Internal(
                    crate::checks::Check::InvalidOrDuplicateRecordName,
                ));
            }
            let mut fields = BTreeSet::new();
            for field in &schema.fields {
                if !identifier(&field.name, false) || !fields.insert(&field.name) {
                    return Err(RuntimeError::Internal(
                        crate::checks::Check::InvalidOrDuplicateRecordFieldName,
                    ));
                }
                let kind = field.kind.ok_or(RuntimeError::Internal(
                    crate::checks::Check::UnfinishedRecordLayout,
                ))?;
                if kind >= VARIANT_KIND_BASE {
                    self.variant_schema_index(kind)?;
                } else if kind >= RECORD_KIND_BASE {
                    self.schema_index(kind)?;
                }
            }
        }
        self.validate_variant_schemas(&names)?;
        self.unequal_types = self.validate_type_metadata()?;
        self.mutable = self.metadata.keys().any(|k| {
            let n = self.display_type(*k, "");
            n.starts_with("Cell of ") || n.starts_with("Stream of ")
        });
        self.seal_semantics()?;
        self.schemas_sealed = true;
        Ok(())
    }
    pub(super) fn schema(&self, kind: u32) -> Result<&RecordSchema, RuntimeError> {
        if !self.schemas_sealed {
            return Err(RuntimeError::Internal(
                crate::checks::Check::RecordSchemasAreUnfinished,
            ));
        }
        Ok(&self.schemas[self.schema_index(kind)?])
    }
    pub fn start_record(&mut self, kind: u32) -> Result<Handle, RuntimeError> {
        let role = self.role(kind);
        if (matches!(role, 16 | 33 | 36) || rava_core::standard::carrier_role(role).is_some())
            && !self.allow_opaque
        {
            return Err(RuntimeError::InvalidKind);
        }
        let count = self.schema(kind)?.fields.len();
        let mut fields = Vec::new();
        fields
            .try_reserve_exact(count)
            .map_err(|_| RuntimeError::allocation("record field slots", Some(count as u64)))?;
        fields.resize(count, None);
        let handle = self.allocate_value(ManagedValue::Record(RecordValue { kind, fields }))?;
        let index = self.index(handle)?;
        self.slots[index].building = true;
        Ok(handle)
    }
    pub fn record_set(
        &mut self,
        handle: Handle,
        field: usize,
        value: u64,
        kind: u32,
    ) -> Result<(), RuntimeError> {
        let index = self.index(handle)?;
        let frame = self.frames.last().ok_or(RuntimeError::MissingFrame)?;
        if !self.slots[index].building || self.slots[index].owner != frame.id {
            return Err(RuntimeError::Internal(
                crate::checks::Check::RecordBuilderBelongsToItsCreatingFrame,
            ));
        }
        let Some(ManagedValue::Record(record)) = &self.slots[index].value else {
            return Err(RuntimeError::InvalidKind);
        };
        let expected = self
            .schema(record.kind)?
            .fields
            .get(field)
            .and_then(|f| f.kind)
            .ok_or(RuntimeError::InvalidKind)?;
        if expected != kind {
            return Err(RuntimeError::InvalidKind);
        }
        if record
            .fields
            .get(field)
            .ok_or(RuntimeError::InvalidKind)?
            .is_some()
        {
            return Err(RuntimeError::Internal(
                crate::checks::Check::RecordFieldAlreadyInitialized,
            ));
        }
        self.validate_value(value, kind)?;
        self.tick()?;
        let Some(ManagedValue::Record(record)) = &mut self.slots[index].value else {
            unreachable!()
        };
        record.fields[field] = Some(value);
        Ok(())
    }
    pub fn seal_record(&mut self, handle: Handle) -> Result<Handle, RuntimeError> {
        let index = self.index(handle)?;
        let frame = self.frames.last().ok_or(RuntimeError::MissingFrame)?;
        if !self.slots[index].building || self.slots[index].owner != frame.id {
            return Err(RuntimeError::Internal(
                crate::checks::Check::RecordBuilderBelongsToItsCreatingFrame,
            ));
        }
        let Some(ManagedValue::Record(record)) = &self.slots[index].value else {
            return Err(RuntimeError::InvalidKind);
        };
        for (value, field) in record.fields.iter().zip(&self.schema(record.kind)?.fields) {
            self.validate_value(
                value.ok_or(RuntimeError::Internal(
                    crate::checks::Check::RecordFieldIsMissing,
                ))?,
                field.kind.expect("sealed schema"),
            )?;
        }
        self.validate_role_value(record.kind, &record.fields)?;
        self.tick()?;
        self.slots[index].building = false;
        Ok(handle)
    }
    pub fn record_kind(&self, handle: Handle) -> Result<u32, RuntimeError> {
        let index = self.index(handle)?;
        if self.slots[index].building {
            return Err(RuntimeError::Internal(
                crate::checks::Check::RecordIsStillUnderConstruction,
            ));
        }
        match &self.slots[index].value {
            Some(ManagedValue::Record(record)) => {
                self.schema(record.kind)?;
                Ok(record.kind)
            }
            _ => Err(RuntimeError::InvalidKind),
        }
    }
    pub(super) fn record(&self, handle: Handle, kind: u32) -> Result<&RecordValue, RuntimeError> {
        if self.record_kind(handle)? != kind {
            return Err(RuntimeError::InvalidKind);
        }
        match self.slots[self.index(handle)?].value.as_ref() {
            Some(ManagedValue::Record(record)) => Ok(record),
            _ => Err(RuntimeError::InvalidKind),
        }
    }
    pub fn project_record(
        &mut self,
        handle: Handle,
        record_kind: u32,
        field: usize,
        kind: u32,
    ) -> Result<u64, RuntimeError> {
        let role = self.role(record_kind);
        if matches!(role, 33 | 36) || rava_core::standard::carrier_role(role).is_some() {
            return Err(RuntimeError::InvalidKind);
        }
        let record = self.record(handle, record_kind)?;
        let expected = self
            .schema(record_kind)?
            .fields
            .get(field)
            .and_then(|f| f.kind)
            .ok_or(RuntimeError::InvalidKind)?;
        if expected != kind {
            return Err(RuntimeError::InvalidKind);
        }
        let value = record
            .fields
            .get(field)
            .copied()
            .flatten()
            .ok_or(RuntimeError::InvalidKind)?;
        self.validate_value(value, kind)?;
        self.tick()?;
        Ok(value)
    }
    pub(super) fn actual_kind(&self, handle: Handle) -> Result<u32, RuntimeError> {
        let index = self.index(handle)?;
        if self.slots[index].building {
            return Err(RuntimeError::Internal(
                crate::checks::Check::ManagedValueIsStillUnderConstruction,
            ));
        }
        match self.slots[index].value.as_ref() {
            Some(ManagedValue::Int(_)) => Ok(0),
            Some(ManagedValue::Number(_)) => Ok(3),
            Some(ManagedValue::String(_)) => Ok(4),
            Some(ManagedValue::Record(value)) => Ok(value.kind),
            Some(ManagedValue::Variant(value)) => Ok(value.kind),
            None => Err(RuntimeError::InvalidHandle),
        }
    }
    pub(super) fn aggregate_children(
        &self,
        handle: Handle,
        kind: u32,
    ) -> Result<Vec<(u64, u32)>, RuntimeError> {
        if kind >= VARIANT_KIND_BASE {
            let value = self.variant(handle, kind)?;
            let payload_kind = self.variant_schema(kind)?.cases[value.case]
                .payload_kind
                .expect("sealed case");
            return Ok(value
                .payload
                .into_iter()
                .map(|p| (p, payload_kind))
                .collect());
        }
        let record = self.record(handle, kind)?;
        let schema = self.schema(kind)?;
        Ok(record
            .fields
            .iter()
            .zip(&schema.fields)
            .map(|(v, f)| (v.expect("sealed field"), f.kind.expect("sealed schema")))
            .collect())
    }
    /// Mark the graph before changing scope ownership. Ancestor graphs can be skipped.
    pub(super) fn reachable(
        &mut self,
        root: Handle,
        owner: Option<u64>,
    ) -> Result<BTreeSet<Handle>, RuntimeError> {
        self.reachable_roots(&[root], owner)
    }
    pub(super) fn reachable_roots(
        &mut self,
        roots: &[Handle],
        owner: Option<u64>,
    ) -> Result<BTreeSet<Handle>, RuntimeError> {
        let mut seen = BTreeSet::new();
        let mut work = Vec::new();
        let traversal = self.traversal_limit();
        if roots.len() > traversal {
            return Err(RuntimeError::budget(
                "record traversal edges",
                traversal as u64,
                Some(roots.len() as u64),
            ));
        }
        if self.mutable {
            self.revised_charge(0, roots.len().saturating_mul(16))?;
        }
        work.try_reserve_exact(roots.len()).map_err(|_| {
            RuntimeError::allocation("record traversal entries", Some(roots.len() as u64))
        })?;
        work.extend_from_slice(roots);
        let mut edges = roots.len();
        while let Some(handle) = work.pop() {
            let index = self.index(handle)?;
            if owner.is_some_and(|id| self.slots[index].owner != id) || seen.contains(&handle) {
                continue;
            }
            if self.mutable {
                self.revised_charge(
                    0,
                    (seen.len() + 1)
                        .saturating_mul(64)
                        .saturating_add(work.len().saturating_mul(16)),
                )?;
            }
            seen.insert(handle);
            let kind = self.actual_kind(handle)?;
            if kind >= RECORD_KIND_BASE {
                self.tick()?;
                let children = self.aggregate_children(handle, kind)?;
                edges = edges
                    .checked_add(children.len())
                    .ok_or(RuntimeError::budget(
                        "record traversal edges",
                        traversal as u64,
                        None,
                    ))?;
                if edges > traversal {
                    return Err(RuntimeError::budget(
                        "record traversal edges",
                        traversal as u64,
                        Some(edges as u64),
                    ));
                }
                if self.mutable {
                    self.revised_charge(
                        0,
                        seen.len()
                            .saturating_mul(64)
                            .saturating_add((work.len() + children.len()).saturating_mul(16)),
                    )?;
                }
                work.try_reserve(children.len()).map_err(|_| {
                    RuntimeError::allocation(
                        "record traversal entries",
                        Some(children.len() as u64),
                    )
                })?;
                for (value, kind) in children {
                    self.validate_value(value, kind)?;
                    if managed(kind) && !seen.contains(&value) {
                        work.push(value);
                    }
                }
            }
        }
        Ok(seen)
    }
    pub fn record_equal(&mut self, a: Handle, b: Handle) -> Result<bool, RuntimeError> {
        let kind = self.actual_kind(a)?;
        if kind < RECORD_KIND_BASE || self.actual_kind(b)? != kind {
            return Err(RuntimeError::InvalidKind);
        }
        self.values_equal(a, b, kind)
    }
    pub(super) fn render_record(&self, root: Handle, kind: u32) -> Result<String, RuntimeError> {
        enum Part<'a> {
            Text(&'a str),
            Value(u64, u32),
            ListTail(u64, u32, bool),
            CarrierTail(u64, u32, bool, bool),
        }
        /// The rendered text and its `RAVA_MAX_RENDER_BYTES` limit.
        struct Output {
            text: String,
            limit: usize,
        }
        fn append(out: &mut Output, text: &str) -> Result<(), RuntimeError> {
            if out.text.len().saturating_add(text.len()) > out.limit {
                return Err(RuntimeError::budget(
                    "rendered value bytes",
                    out.limit as u64,
                    Some(out.text.len().saturating_add(text.len()) as u64),
                ));
            }
            out.text.try_reserve(text.len()).map_err(|_| {
                RuntimeError::allocation("rendered value bytes", Some(text.len() as u64))
            })?;
            out.text.push_str(text);
            Ok(())
        }
        let mut out = Output {
            text: String::new(),
            limit: self.budgets.render_bytes,
        };
        let render_values = self.budgets.render_values;
        let mut work = vec![Part::Value(root, kind)];
        let mut count = 0usize;
        while let Some(part) = work.pop() {
            match part {
                Part::Text(text) => append(&mut out, text)?,
                Part::ListTail(value, kind, first) => {
                    count += 1;
                    if count > render_values {
                        return Err(RuntimeError::budget(
                            "rendered value count",
                            render_values as u64,
                            Some(count as u64),
                        ));
                    }
                    let list = self.variant(value, kind)?;
                    if list.case == 0 {
                        append(&mut out, "]")?;
                    } else {
                        let link_kind = self.variant_schema(kind)?.cases[1]
                            .payload_kind
                            .ok_or(RuntimeError::InvalidKind)?;
                        let link =
                            self.record(list.payload.ok_or(RuntimeError::InvalidKind)?, link_kind)?;
                        let head_kind = self.schema(link_kind)?.fields[0]
                            .kind
                            .ok_or(RuntimeError::InvalidKind)?;
                        if !first {
                            append(&mut out, ", ")?;
                        }
                        work.push(Part::ListTail(
                            link.fields[1].ok_or(RuntimeError::InvalidKind)?,
                            kind,
                            false,
                        ));
                        work.push(Part::Value(
                            link.fields[0].ok_or(RuntimeError::InvalidKind)?,
                            head_kind,
                        ));
                    }
                }
                Part::CarrierTail(value, kind, first, dictionary) => {
                    count += 1;
                    if count > render_values {
                        return Err(RuntimeError::budget(
                            "rendered value count",
                            render_values as u64,
                            Some(count as u64),
                        ));
                    }
                    let list = self.variant(value, kind)?;
                    if list.case == 0 {
                        append(&mut out, "}")?;
                    } else {
                        let link_kind = self.payload_kind(kind, 1)?;
                        let link =
                            self.record(list.payload.ok_or(RuntimeError::InvalidKind)?, link_kind)?;
                        let element_kind = self.field_kind(link_kind, 0)?;
                        let element = link.fields[0].ok_or(RuntimeError::InvalidKind)?;
                        if !first {
                            append(&mut out, ", ")?;
                        }
                        work.push(Part::CarrierTail(
                            link.fields[1].ok_or(RuntimeError::InvalidKind)?,
                            kind,
                            false,
                            dictionary,
                        ));
                        if dictionary {
                            let pair = self.record(element, element_kind)?;
                            work.push(Part::Value(
                                pair.fields[1].ok_or(RuntimeError::InvalidKind)?,
                                self.field_kind(element_kind, 1)?,
                            ));
                            work.push(Part::Text(": "));
                            work.push(Part::Value(
                                pair.fields[0].ok_or(RuntimeError::InvalidKind)?,
                                self.field_kind(element_kind, 0)?,
                            ));
                        } else {
                            work.push(Part::Value(element, element_kind));
                        }
                    }
                }
                Part::Value(value, kind) => {
                    count += 1;
                    if count > render_values {
                        return Err(RuntimeError::budget(
                            "rendered value count",
                            render_values as u64,
                            Some(count as u64),
                        ));
                    }
                    self.validate_value(value, kind)?;
                    match self.role(kind) {
                        37 => {
                            let (items, bytes) = self.arguments_counts(value, kind)?;
                            count = count.checked_add(items).ok_or_else(|| {
                                RuntimeError::budget(
                                    "rendered value count",
                                    render_values as u64,
                                    None,
                                )
                            })?;
                            if count > render_values {
                                return Err(RuntimeError::budget(
                                    "rendered value count",
                                    render_values as u64,
                                    Some(count as u64),
                                ));
                            }
                            append(
                                &mut out,
                                &format!("Arguments ({items} arguments, {bytes} bytes)"),
                            )?;
                            continue;
                        }
                        33 | 36 => {
                            append(&mut out, self.display_type(kind, "opaque"))?;
                            continue;
                        }
                        // Other bundled carriers show only their name: a
                        // Generator neither its seed nor its position, a grant
                        // not its handle.
                        role if rava_core::standard::carrier_role(role).is_some() => {
                            let carrier = rava_core::standard::carrier_role(role)
                                .ok_or(RuntimeError::InvalidKind)?;
                            append(&mut out, carrier.alias)?;
                            continue;
                        }
                        1 | 2 => {
                            let variant = self.variant(value, kind)?;
                            let label = match (self.role(kind), variant.case) {
                                (1, 0) => "present",
                                (1, _) => "absent",
                                (2, 0) => "perfect",
                                _ => "imperfect",
                            };
                            append(&mut out, label)?;
                            if let Some(payload) = variant.payload {
                                append(&mut out, "(")?;
                                work.push(Part::Text(")"));
                                work.push(Part::Value(
                                    payload,
                                    self.variant_schema(kind)?.cases[variant.case]
                                        .payload_kind
                                        .ok_or(RuntimeError::InvalidKind)?,
                                ));
                            }
                            continue;
                        }
                        3 => {
                            let record = self.record(value, kind)?;
                            let schema = self.schema(kind)?;
                            append(&mut out, "(")?;
                            work.push(Part::Text(")"));
                            work.push(Part::Value(
                                record.fields[1].ok_or(RuntimeError::InvalidKind)?,
                                schema.fields[1].kind.ok_or(RuntimeError::InvalidKind)?,
                            ));
                            work.push(Part::Text(", "));
                            work.push(Part::Value(
                                record.fields[0].ok_or(RuntimeError::InvalidKind)?,
                                schema.fields[0].kind.ok_or(RuntimeError::InvalidKind)?,
                            ));
                            continue;
                        }
                        4 => {
                            append(&mut out, "[")?;
                            work.push(Part::ListTail(value, kind, true));
                            continue;
                        }
                        5 => {
                            append(&mut out, "<function>")?;
                            continue;
                        }
                        6..=8 => {
                            let record = self.record(value, kind)?;
                            let schema = self.schema(kind)?;
                            if self.role(kind) != 6 {
                                append(
                                    &mut out,
                                    if self.role(kind) == 7 {
                                        "index("
                                    } else {
                                        "position("
                                    },
                                )?;
                                work.push(Part::Text(")"));
                            }
                            work.push(Part::Value(
                                record.fields[0].ok_or(RuntimeError::InvalidKind)?,
                                schema.fields[0].kind.ok_or(RuntimeError::InvalidKind)?,
                            ));
                            continue;
                        }
                        9 | 10 => {
                            let record = self.record(value, kind)?;
                            let list_kind = self.field_kind(kind, 0)?;
                            append(
                                &mut out,
                                if self.role(kind) == 9 {
                                    "set{"
                                } else {
                                    "dictionary{"
                                },
                            )?;
                            work.push(Part::CarrierTail(
                                record.fields[0].ok_or(RuntimeError::InvalidKind)?,
                                list_kind,
                                true,
                                self.role(kind) == 10,
                            ));
                            continue;
                        }
                        16 => {
                            let projected = self.text_projection(value, kind)?;
                            append(&mut out, "\"")?;
                            for ch in projected.chars() {
                                match ch {
                                    '"' => append(&mut out, "\\\"")?,
                                    '\\' => append(&mut out, "\\\\")?,
                                    '\n' => append(&mut out, "\\n")?,
                                    '\r' => append(&mut out, "\\r")?,
                                    '\t' => append(&mut out, "\\t")?,
                                    ch if ch.is_control() => {
                                        append(&mut out, &format!("\\u{{{:x}}}", ch as u32))?
                                    }
                                    ch => append(&mut out, ch.encode_utf8(&mut [0; 4]))?,
                                }
                            }
                            append(&mut out, "\"")?;
                            continue;
                        }
                        _ => {}
                    }
                    match kind {
                        0 => append(&mut out, &self.get(value)?.to_string())?,
                        1 => append(&mut out, if value == 0 { "false" } else { "true" })?,
                        2 => append(&mut out, "()")?,
                        3 => {
                            let number = self.get_number(value)?;
                            append(&mut out, &number.to_string())?;
                        }
                        4 => {
                            append(&mut out, "\"")?;
                            for ch in self.get_string(value)?.chars() {
                                match ch {
                                    '"' => append(&mut out, "\\\"")?,
                                    '\\' => append(&mut out, "\\\\")?,
                                    '\n' => append(&mut out, "\\n")?,
                                    '\r' => append(&mut out, "\\r")?,
                                    '\t' => append(&mut out, "\\t")?,
                                    ch if ch.is_control() => {
                                        append(&mut out, &format!("\\u{{{:x}}}", ch as u32))?
                                    }
                                    ch => append(&mut out, ch.encode_utf8(&mut [0; 4]))?,
                                }
                            }
                            append(&mut out, "\"")?;
                        }
                        kind if kind >= VARIANT_KIND_BASE => {
                            let variant = self.variant(value, kind)?;
                            let schema = self.variant_schema(kind)?;
                            let case = &schema.cases[variant.case];
                            append(&mut out, self.display_type(kind, &schema.name))?;
                            append(&mut out, ".")?;
                            append(&mut out, &case.name)?;
                            if let Some(payload) = variant.payload {
                                append(&mut out, "(")?;
                                work.try_reserve(2).map_err(|_| {
                                    RuntimeError::allocation("rendering entries", Some(2))
                                })?;
                                work.push(Part::Text(")"));
                                work.push(Part::Value(
                                    payload,
                                    case.payload_kind.expect("sealed case"),
                                ));
                            }
                        }
                        kind => {
                            let record = self.record(value, kind)?;
                            let schema = self.schema(kind)?;
                            append(&mut out, self.display_type(kind, &schema.name))?;
                            append(&mut out, " { ")?;
                            work.try_reserve(schema.fields.len() * 4 + 1).map_err(|_| {
                                RuntimeError::allocation(
                                    "rendering entries",
                                    Some(schema.fields.len() as u64 * 4 + 1),
                                )
                            })?;
                            work.push(Part::Text(" }"));
                            for (index, field) in schema.fields.iter().enumerate().rev() {
                                if self.role(kind) == 14 && index == 0 {
                                    continue;
                                }
                                if index + 1 < schema.fields.len() {
                                    work.push(Part::Text(", "));
                                }
                                work.push(Part::Value(
                                    record.fields[index].expect("sealed field"),
                                    field.kind.expect("sealed schema"),
                                ));
                                work.push(Part::Text(": "));
                                work.push(Part::Text(&field.name));
                            }
                        }
                    }
                }
            }
        }
        append(&mut out, "\n")?;
        Ok(out.text)
    }
}
