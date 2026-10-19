//! Functional value roles, presentation and opaque-wrapper invariants.
use super::*;
use std::collections::{BTreeMap, VecDeque};
#[derive(Clone, Debug)]
pub(super) struct TypeMetadata {
    role: u8,
    label: String,
    pub(super) nominal: Option<rava_core::NominalIdentity>,
    pub(super) form: Option<rava_source::identity::InlineType>,
    pub(super) form_bytes: usize,
    pub(super) rule_public: Option<bool>,
}
impl Runtime {
    pub fn type_rule(&mut self, rule: rava_core::RuleMetadata) -> Result<(), RuntimeError> {
        self.editable_schema()?;
        rule.encoded_len(65_536)
            .map_err(|_| RuntimeError::InvalidKind)?;
        let size = rule
            .key
            .field_bytes(65_536)
            .map_err(|_| RuntimeError::InvalidKind)?;
        if rule.key.kind != rava_source::identity::SymbolKind::Rule
            || !rava_source::identity::valid_digest(&rule.fingerprint)
            || self.rules.iter().any(|(old, _)| {
                old.key == rule.key
                    && (old.subject == rule.subject
                        || old.public != rule.public
                        || old.fingerprint != rule.fingerprint)
            })
        {
            return Err(RuntimeError::InvalidKind);
        }
        if rule.subject > 4 {
            if rule.subject >= VARIANT_KIND_BASE {
                self.variant_schema_index(rule.subject)?;
            } else {
                self.schema_index(rule.subject)?;
            }
        }
        let size = size.saturating_add(rule.fingerprint.len());
        let capacity = if self.rules.len() == self.rules.capacity() {
            self.rules.capacity().saturating_mul(2).max(8)
        } else {
            self.rules.capacity()
        };
        let growth = capacity.saturating_sub(self.rules.capacity());
        let charge = size.saturating_add(
            growth.saturating_mul(std::mem::size_of::<(rava_core::RuleMetadata, usize)>()),
        );
        if self.metadata_bytes.saturating_add(charge) > 1_048_576 {
            return Err(RuntimeError::budget(
                "type metadata bytes",
                1_048_576,
                self.metadata_bytes.checked_add(charge).map(|n| n as u64),
            ));
        }
        if growth != 0 {
            self.rules
                .try_reserve_exact(capacity - self.rules.len())
                .map_err(|_| RuntimeError::allocation("rule metadata", Some(charge as u64)))?;
        }
        self.rules.push((rule, size));
        self.metadata_bytes += charge;
        Ok(())
    }
    pub fn type_rule_json(&mut self, bytes: &[u8]) -> Result<(), RuntimeError> {
        if bytes.len() > 65_536 {
            return Err(RuntimeError::InvalidKind);
        }
        let rule = serde_json::from_slice(bytes).map_err(|_| RuntimeError::InvalidKind)?;
        self.type_rule(rule)
    }
    pub fn type_role(&mut self, kind: u32, role: u32) -> Result<(), RuntimeError> {
        self.editable_schema()?;
        let known =
            u8::try_from(role).is_ok_and(|role| rava_core::TypeRole::from_code(role).is_ok());
        if !known || self.metadata.contains_key(&kind) {
            return Err(RuntimeError::InvalidKind);
        }
        if kind >= VARIANT_KIND_BASE {
            self.variant_schema_index(kind)?;
        } else {
            self.schema_index(kind)?;
        }
        if self.metadata_bytes.saturating_add(32) > 1_048_576 {
            return Err(RuntimeError::budget(
                "type metadata bytes",
                1_048_576,
                self.metadata_bytes.checked_add(32).map(|n| n as u64),
            ));
        }
        self.metadata.insert(
            kind,
            TypeMetadata {
                role: role as u8,
                label: String::new(),
                nominal: None,
                form: None,
                form_bytes: 0,
                rule_public: None,
            },
        );
        self.metadata_bytes += 32;
        Ok(())
    }
    /// Register bounded declaration identity independently from its presentation label.
    pub fn type_nominal(
        &mut self,
        kind: u32,
        nominal: rava_core::NominalIdentity,
    ) -> Result<(), RuntimeError> {
        self.editable_schema()?;
        let size = nominal
            .declaration
            .field_bytes(16_384)
            .map_err(|_| RuntimeError::InvalidKind)?;
        if nominal.arguments.len() > rava_core::MAX_PARAMETERS {
            return Err(RuntimeError::InvalidKind);
        }
        for argument in &nominal.arguments {
            if *argument > 4 {
                if *argument >= VARIANT_KIND_BASE {
                    self.variant_schema_index(*argument)?;
                } else {
                    self.schema_index(*argument)?;
                }
            }
        }
        let size = size.saturating_add(nominal.arguments.len().saturating_mul(4));
        if self.metadata_bytes.saturating_add(size) > 1_048_576 {
            return Err(RuntimeError::budget(
                "type metadata bytes",
                1_048_576,
                self.metadata_bytes.checked_add(size).map(|n| n as u64),
            ));
        }
        let metadata = self
            .metadata
            .get_mut(&kind)
            .ok_or(RuntimeError::InvalidKind)?;
        if metadata.nominal.is_some() {
            return Err(RuntimeError::InvalidKind);
        }
        metadata.nominal = Some(nominal);
        self.metadata_bytes += size;
        Ok(())
    }
    pub fn type_nominal_json(&mut self, kind: u32, bytes: &[u8]) -> Result<(), RuntimeError> {
        if bytes.len() > 65_536 {
            return Err(RuntimeError::InvalidKind);
        }
        let nominal = serde_json::from_slice(bytes).map_err(|_| RuntimeError::InvalidKind)?;
        self.type_nominal(kind, nominal)
    }
    pub fn type_form(
        &mut self,
        kind: u32,
        form: rava_source::identity::InlineType,
        rule_public: Option<bool>,
    ) -> Result<(), RuntimeError> {
        self.editable_schema()?;
        let size = form
            .encoded_len(65_536)
            .map_err(|_| RuntimeError::InvalidKind)?;
        if self.metadata_bytes.saturating_add(size) > 1_048_576 {
            return Err(RuntimeError::budget(
                "type metadata bytes",
                1_048_576,
                self.metadata_bytes.checked_add(size).map(|n| n as u64),
            ));
        }
        let metadata = self
            .metadata
            .get_mut(&kind)
            .ok_or(RuntimeError::InvalidKind)?;
        if metadata.form.is_some() {
            return Err(RuntimeError::InvalidKind);
        }
        metadata.form = Some(form);
        metadata.form_bytes = size;
        metadata.rule_public = rule_public;
        self.metadata_bytes += size;
        Ok(())
    }
    pub fn type_form_json(
        &mut self,
        kind: u32,
        bytes: &[u8],
        rule_public: Option<bool>,
    ) -> Result<(), RuntimeError> {
        if bytes.len() > 65_536 {
            return Err(RuntimeError::InvalidKind);
        }
        let form = serde_json::from_slice(bytes).map_err(|_| RuntimeError::InvalidKind)?;
        self.type_form(kind, form, rule_public)
    }
    /// Borrow the admitted form so evidence can perform its smaller field
    /// admission before cloning any public declaration or argument.
    pub fn checked_type_form(&self, kind: u32) -> Option<&rava_source::identity::InlineType> {
        self.metadata
            .get(&kind)
            .and_then(|metadata| metadata.form.as_ref())
    }
    pub fn type_label(&mut self, kind: u32, scalar: u32) -> Result<(), RuntimeError> {
        self.editable_schema()?;
        let ch = char::from_u32(scalar)
            .filter(|c| !c.is_control())
            .ok_or(RuntimeError::InvalidKind)?;
        let metadata = self
            .metadata
            .get_mut(&kind)
            .ok_or(RuntimeError::InvalidKind)?;
        if metadata.label.len().saturating_add(ch.len_utf8()) > 16_384 {
            return Err(RuntimeError::budget(
                "type label bytes",
                16_384,
                metadata
                    .label
                    .len()
                    .checked_add(ch.len_utf8())
                    .map(|n| n as u64),
            ));
        }
        if self.metadata_bytes.saturating_add(ch.len_utf8()) > 1_048_576 {
            return Err(RuntimeError::budget(
                "type metadata bytes",
                1_048_576,
                self.metadata_bytes
                    .checked_add(ch.len_utf8())
                    .map(|n| n as u64),
            ));
        }
        metadata.label.try_reserve(ch.len_utf8()).map_err(|_| {
            RuntimeError::allocation("type label bytes", Some(ch.len_utf8() as u64))
        })?;
        metadata.label.push(ch);
        self.metadata_bytes += ch.len_utf8();
        Ok(())
    }
    pub(super) fn role(&self, kind: u32) -> u8 {
        self.metadata.get(&kind).map_or(0, |m| m.role)
    }
    pub(super) fn display_type<'a>(&'a self, kind: u32, fallback: &'a str) -> &'a str {
        self.metadata
            .get(&kind)
            .map_or(fallback, |m| m.label.as_str())
    }
    pub(super) fn validate_type_metadata(&self) -> Result<BTreeSet<u32>, RuntimeError> {
        let mut builtin_identities = BTreeSet::new();
        for (rule, _) in &self.rules {
            if rule.subject > 4 && self.checked_type_form(rule.subject).is_none() {
                return Err(RuntimeError::InvalidKind);
            }
        }
        for (kind, metadata) in &self.metadata {
            if metadata.form.is_none() && metadata.rule_public.is_some() {
                return Err(RuntimeError::InvalidKind);
            }
            if metadata.form.is_some() {
                rava_core::validate_runtime_type_form(self, *kind)
                    .map_err(|error| RuntimeError::Verification(Box::new(error)))?;
            }
            if matches!(metadata.role, 16 | 33..=35) && !builtin_identities.insert(&metadata.label)
            {
                return Err(RuntimeError::InvalidKind);
            }
            if metadata.label.is_empty() {
                return Err(RuntimeError::Internal(
                    crate::checks::Check::TypeLabelIsUnfinished,
                ));
            }
            if metadata.role == 5
                && rava_core::resources::contains_affine(self, *kind)
                    .map_err(|e| RuntimeError::Verification(Box::new(e)))?
            {
                return Err(RuntimeError::InvalidKind);
            }
            let valid = match metadata.role {
                role if rava_core::standard::carrier_role(role).is_some() => {
                    let carrier =
                        rava_core::standard::carrier_role(role).ok_or(RuntimeError::InvalidKind)?;
                    rava_core::standard::validate_pattern(
                        self,
                        &rava_core::resources::Pattern::parse(carrier.public),
                        *kind,
                    )
                    .map_err(|error| RuntimeError::Verification(Box::new(error)))?;
                    true
                }
                16 | 33..=35 => {
                    self.validate_resource_shape(*kind)?;
                    true
                }
                18..=32 | 36 => {
                    self.validate_tree_role(*kind, metadata.role)?;
                    true
                }
                9..=17 => {
                    let fields = &self.schemas[self.schema_index(*kind)?].fields;
                    let names: Vec<_> = fields.iter().map(|f| f.name.as_str()).collect();
                    let expected: &[&str] = match metadata.role {
                        9 => &["values"],
                        10 => &["entries"],
                        11 => &["key", "items"],
                        12 => &["value"],
                        13 => &["value", "concerns"],
                        14 => &[
                            "subject",
                            "rule_name",
                            "rule_fingerprint",
                            "explanation",
                            "evidence",
                        ],
                        15 => &["rule_name", "rule_fingerprint", "explanation", "evidence"],
                        17 => &["key"],
                        _ => unreachable!(),
                    };
                    if names != expected {
                        false
                    } else {
                        match metadata.role {
                            9 | 10 => fields[0].kind.is_some_and(|k| self.role(k) == 4),
                            11 | 13 => fields[1].kind.is_some_and(|k| self.role(k) == 4),
                            14 | 15 => {
                                let i = usize::from(metadata.role == 14);
                                fields[i].kind == Some(4)
                                    && fields[i + 1].kind == Some(4)
                                    && fields[i + 2].kind.is_some_and(|k| self.role(k) == 16)
                                    && fields[i + 3].kind.is_some_and(|k| self.role(k) == 57)
                            }
                            _ => true,
                        }
                    }
                }
                0 => true,
                1 | 2 | 4 | 5 => {
                    let cases = &self.variant_schemas[self.variant_schema_index(*kind)?].cases;
                    match metadata.role {
                        1 => {
                            cases.len() == 2
                                && cases[0].name == "Present"
                                && cases[0].payload_kind != Some(NO_PAYLOAD)
                                && cases[1].name == "Absent"
                                && cases[1].payload_kind == Some(NO_PAYLOAD)
                        }
                        2 => {
                            cases.len() == 2
                                && cases[0].name == "Perfect"
                                && cases[1].name == "Imperfect"
                                && cases.iter().all(|c| c.payload_kind != Some(NO_PAYLOAD))
                        }
                        5 => {
                            cases.first().is_some_and(|c| {
                                c.name == "Invalid" && c.payload_kind == Some(NO_PAYLOAD)
                            }) && cases.iter().skip(1).all(|c| {
                                c.payload_kind == Some(NO_PAYLOAD)
                                    || c.payload_kind.is_some_and(|kind| {
                                        (RECORD_KIND_BASE
                                            ..RECORD_KIND_BASE + MAX_RECORD_TYPES as u32)
                                            .contains(&kind)
                                    })
                            })
                        }
                        4 => {
                            if cases.len() != 2
                                || cases[0].name != "Empty"
                                || cases[0].payload_kind != Some(NO_PAYLOAD)
                                || cases[1].name != "Cons"
                            {
                                false
                            } else if let Some(link) = cases[1].payload_kind {
                                if let Ok(index) = self.schema_index(link) {
                                    let fields = &self.schemas[index].fields;
                                    self.role(link) == 3
                                        && fields.len() == 2
                                        && fields[0].name == "left"
                                        && fields[1].name == "right"
                                        && fields[1].kind == Some(*kind)
                                } else {
                                    false
                                }
                            } else {
                                false
                            }
                        }
                        _ => false,
                    }
                }
                // What decided a failed rule: the false part, the counts, the bound and the
                // positions.
                57 => {
                    let fields = &self.schemas[self.schema_index(*kind)?].fields;
                    let names: Vec<_> = fields.iter().map(|f| f.name.as_str()).collect();
                    names == ["part", "checked", "held", "needed", "positions"]
                        && fields[0].kind == Some(4)
                        && fields[1].kind.is_some_and(|k| self.role(k) == 6)
                        && fields[2].kind.is_some_and(|k| self.role(k) == 6)
                        && fields[3].kind == Some(4)
                        && fields[4].kind.is_some_and(|k| self.role(k) == 4)
                }
                3 | 6 | 7 | 8 => {
                    let fields = &self.schemas[self.schema_index(*kind)?].fields;
                    match metadata.role {
                        3 => {
                            fields.len() == 2
                                && fields[0].name == "left"
                                && fields[1].name == "right"
                        }
                        6 => {
                            fields.len() == 1
                                && fields[0].name == "value"
                                && fields[0].kind == Some(0)
                        }
                        7 | 8 => {
                            fields.len() == 1
                                && fields[0].name == "value"
                                && fields[0].kind.is_some_and(|k| self.role(k) == 6)
                        }
                        _ => false,
                    }
                }
                _ => false,
            };
            if !valid {
                return Err(RuntimeError::Internal(
                    crate::checks::Check::FunctionalTypeLayoutDoesNotMatchItsRole,
                ));
            }
        }
        let mut parents: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
        for (i, record) in self.schemas.iter().enumerate() {
            for field in &record.fields {
                if let Some(kind) = field.kind {
                    parents
                        .entry(kind)
                        .or_default()
                        .push(RECORD_KIND_BASE + i as u32);
                }
            }
        }
        for (i, variant) in self.variant_schemas.iter().enumerate() {
            for case in &variant.cases {
                if let Some(kind) = case.payload_kind {
                    parents
                        .entry(kind)
                        .or_default()
                        .push(VARIANT_KIND_BASE + i as u32);
                }
            }
        }
        let mut blocked: BTreeSet<u32> = self
            .metadata
            .iter()
            .filter(|(_, m)| {
                m.role == 5
                    || rava_core::standard::carrier_role(m.role)
                        .is_some_and(|carrier| !carrier.equality)
                    || m.role == 33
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
                        .contains(&m.label.as_str())
            })
            .map(|(kind, _)| *kind)
            .collect();
        let mut queue: VecDeque<u32> = blocked.iter().copied().collect();
        while let Some(kind) = queue.pop_front() {
            for parent in parents.get(&kind).into_iter().flatten() {
                if blocked.insert(*parent) {
                    queue.push_back(*parent);
                }
            }
        }
        for (kind, metadata) in &self.metadata {
            let fields = if matches!(metadata.role, 9 | 10 | 11 | 13) {
                &self.schemas[self.schema_index(*kind)?].fields
            } else {
                continue;
            };
            let list_element = |kind: u32| -> Result<u32, RuntimeError> {
                if self.role(kind) != 4 {
                    return Err(RuntimeError::InvalidKind);
                }
                let cases = &self.variant_schemas[self.variant_schema_index(kind)?].cases;
                let link = cases
                    .get(1)
                    .and_then(|c| c.payload_kind)
                    .ok_or(RuntimeError::InvalidKind)?;
                self.schemas[self.schema_index(link)?]
                    .fields
                    .first()
                    .and_then(|f| f.kind)
                    .ok_or(RuntimeError::InvalidKind)
            };
            match metadata.role {
                9 => {
                    if blocked.contains(&list_element(
                        fields[0].kind.ok_or(RuntimeError::InvalidKind)?,
                    )?) {
                        return Err(RuntimeError::InvalidKind);
                    }
                }
                10 => {
                    let pair = list_element(fields[0].kind.ok_or(RuntimeError::InvalidKind)?)?;
                    if self.role(pair) != 3
                        || blocked.contains(
                            &self.schemas[self.schema_index(pair)?]
                                .fields
                                .first()
                                .and_then(|f| f.kind)
                                .ok_or(RuntimeError::InvalidKind)?,
                        )
                    {
                        return Err(RuntimeError::InvalidKind);
                    }
                }
                11 => {
                    if blocked.contains(&fields[0].kind.ok_or(RuntimeError::InvalidKind)?) {
                        return Err(RuntimeError::InvalidKind);
                    }
                }
                13 if self.role(list_element(
                    fields[1].kind.ok_or(RuntimeError::InvalidKind)?,
                )?) != 15 =>
                {
                    return Err(RuntimeError::InvalidKind);
                }
                _ => {}
            }
        }
        Ok(blocked)
    }
    pub(super) fn validate_role_value(
        &self,
        kind: u32,
        fields: &[Option<u64>],
    ) -> Result<(), RuntimeError> {
        match self.role(kind) {
            20 => {
                let value = fields
                    .first()
                    .copied()
                    .flatten()
                    .ok_or(RuntimeError::InvalidKind)?;
                if !data::finite_decimal(self.get_number(value)?) {
                    return Err(RuntimeError::InvalidKind);
                }
            }
            6 => {
                let value = fields
                    .first()
                    .copied()
                    .flatten()
                    .ok_or(RuntimeError::InvalidKind)?;
                if self.get(value)? < &BigInt::from(0) {
                    return Err(RuntimeError::InvalidKind);
                }
            }
            8 => {
                let wrapper = fields
                    .first()
                    .copied()
                    .flatten()
                    .ok_or(RuntimeError::InvalidKind)?;
                let Some(ManagedValue::Record(record)) = &self.slots[self.index(wrapper)?].value
                else {
                    return Err(RuntimeError::InvalidKind);
                };
                let value = record
                    .fields
                    .first()
                    .copied()
                    .flatten()
                    .ok_or(RuntimeError::InvalidKind)?;
                if self.get(value)? <= &BigInt::from(0) {
                    return Err(RuntimeError::InvalidKind);
                }
            }
            _ => {}
        }
        Ok(())
    }
}
