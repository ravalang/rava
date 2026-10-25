//! Checked graph transfer between task-local runtimes. Wire handles are internal identities.
use super::*;
use std::{collections::BTreeMap, sync::Arc};

#[derive(Clone, Debug)]
struct Node {
    value: ManagedValue,
    bytes: Option<Arc<[u8]>>,
    pattern: Option<Arc<pattern_engine::Program>>,
    replacement: Option<Arc<pattern_engine::Replacement>>,
    audio: Option<rava_media::Audio>,
    http_context: Option<rava_host::http_server::RequestContext>,
    image: Option<rava_media::images::Image>,
    provider: Option<(u64, rava_host::providers::ProviderHandle)>,
}
#[derive(Debug)]
pub(super) struct Snapshot {
    nodes: BTreeMap<u64, Node>,
    pub charge: usize,
}
#[derive(Clone)]
pub(super) struct Schemas {
    semantics_required: bool,
    semantic_registration: Option<rava_core::concepts::registration::Registration>,
    checked_semantics: Option<rava_core::concepts::registration::CheckedRegistration>,
    records: Vec<records::RecordSchema>,
    variants: Vec<variants::VariantSchema>,
    metadata: BTreeMap<u32, metadata::TypeMetadata>,
    unequal_types: BTreeSet<u32>,
    schema_fields: usize,
    schema_bytes: usize,
    variant_cases: usize,
    variant_bytes: usize,
    metadata_bytes: usize,
    mutable: bool,
}
impl Runtime {
    /// A snapshot for another task's runtime, through a result or a channel. A grant narrowed
    /// here cannot leave: other runtimes' hosts do not hold its slot.
    pub(super) fn leaving_snapshot(
        &mut self,
        roots: &[(u64, u32)],
        maximum: usize,
    ) -> Result<Snapshot, RuntimeError> {
        if !self.grant_records.is_empty() {
            let managed = roots
                .iter()
                .filter_map(|(v, k)| records::managed(*k).then_some(*v))
                .collect::<Vec<_>>();
            for handle in self.reachable_roots(&managed, None)? {
                if self.grant_records.contains_key(&handle) {
                    let kind = self.actual_kind(handle)?;
                    return Err(RuntimeError::Host(rava_host::HostError::resource(
                        "transfer task value",
                        self.display_type(kind, ""),
                        "it was narrowed inside the producing task",
                        "Narrow the grant in the task that uses it, or return what the task produced with it.",
                    )));
                }
            }
        }
        self.snapshot(roots, maximum)
    }
    pub(super) fn snapshot(
        &mut self,
        roots: &[(u64, u32)],
        maximum: usize,
    ) -> Result<Snapshot, RuntimeError> {
        for (value, kind) in roots {
            self.validate_value(*value, *kind)?;
        }
        let managed = roots
            .iter()
            .filter_map(|(v, k)| records::managed(*k).then_some(*v))
            .collect::<Vec<_>>();
        let handles = self.reachable_roots(&managed, None)?;
        let mut charge = 0usize;
        for handle in &handles {
            let kind = self.actual_kind(*handle)?;
            let name = self
                .display_type(kind, "")
                .split(" of ")
                .next()
                .unwrap_or("");
            if self
                .semantic_transfer_allowed(kind)
                .map_or_else(|| matches!(name, "Cell" | "Stream"), |allowed| !allowed)
            {
                return Err(RuntimeError::Host(rava_host::HostError::resource(
                    "transfer task value",
                    name,
                    "it is local to the producing task",
                    "Capture transferable data and construct Cells and Streams inside the task that uses them.",
                )));
            }
            let node = self.slots[self.index(*handle)?]
                .value
                .as_ref()
                .ok_or(RuntimeError::InvalidHandle)?;
            let extra = self.pattern_programs.get(handle).map_or(0, |p| p.charge)
                + self
                    .pattern_replacements
                    .get(handle)
                    .map_or(0, |p| p.charge)
                + self.byte_buffers.get(handle).map_or(0, |b| b.len() + 64)
                + if self.image_values.contains_key(handle) {
                    256
                } else {
                    0
                }
                + if self.http_contexts.contains_key(handle) {
                    128
                } else {
                    0
                }
                + if self.audio_values.contains_key(handle) {
                    256
                } else {
                    0
                }
                + if self.provider_handles.contains_key(handle) {
                    64
                } else {
                    0
                };
            charge = charge
                .checked_add(node.charge())
                .and_then(|n| n.checked_add(extra + 96))
                .ok_or(RuntimeError::budget(
                    "task transfer bytes",
                    maximum as u64,
                    None,
                ))?;
            if charge > maximum {
                return Err(RuntimeError::budget(
                    "task transfer bytes",
                    maximum as u64,
                    Some(charge as u64),
                ));
            }
            if self.role(kind) == rava_core::patterns::PATTERN_ROLE
                && !self.pattern_programs.contains_key(handle)
                || self.role(kind) == rava_core::patterns::REPLACEMENT_ROLE
                    && !self.pattern_replacements.contains_key(handle)
            {
                return Err(RuntimeError::InvalidHandle);
            }
            if name == "Bytes" && !self.byte_buffers.contains_key(handle) {
                return Err(RuntimeError::InvalidHandle);
            }
            if self.image_values.contains_key(handle)
                || self.metadata.get(&kind).and_then(|m| m.nominal.as_ref()).is_some_and(|n| {
                    n.declaration.kind == rava_source::identity::SymbolKind::Record
                        && n.declaration.name == ["Image"]
                        && matches!(&n.declaration.module, rava_source::identity::ModuleIdentity::Standard { domain, .. } if domain == "Rava.Decisions")
                })
            {
                self.decision_image(*handle, kind)?;
            }
            if name == "Audio" {
                let audio = self
                    .audio_values
                    .get(handle)
                    .ok_or(RuntimeError::InvalidHandle)?;
                let bytes = self.rf(*handle, kind, 0)?;
                if !Arc::ptr_eq(
                    audio.encoded(),
                    self.byte_buffers
                        .get(&bytes)
                        .ok_or(RuntimeError::InvalidHandle)?,
                ) {
                    return Err(RuntimeError::InvalidHandle);
                }
            }
            if matches!(name, "SpeechProvider" | "TextProvider" | "MailProvider") {
                let (root, token) = self
                    .provider_handles
                    .get(handle)
                    .ok_or(RuntimeError::InvalidHandle)?;
                if self.rf(*handle, kind, 0)? != *root {
                    return Err(RuntimeError::InvalidHandle);
                }
                // A shared token keeps its original grant; revocation is checked by each operation.
                let _ = token;
            }
        }
        let mut nodes = BTreeMap::new();
        for handle in handles {
            nodes.insert(
                handle,
                Node {
                    value: self.slots[self.index(handle)?]
                        .value
                        .as_ref()
                        .ok_or(RuntimeError::InvalidHandle)?
                        .clone(),
                    bytes: self.byte_buffers.get(&handle).cloned(),
                    pattern: self.pattern_programs.get(&handle).cloned(),
                    replacement: self.pattern_replacements.get(&handle).cloned(),
                    audio: self.audio_values.get(&handle).cloned(),
                    http_context: self.http_contexts.get(&handle).cloned(),
                    image: self.image_values.get(&handle).cloned(),
                    provider: self.provider_handles.get(&handle).copied(),
                },
            );
        }
        Ok(Snapshot { nodes, charge })
    }
    pub(super) fn import_snapshot(
        &mut self,
        snapshot: &Snapshot,
        root: u64,
        kind: u32,
    ) -> Result<u64, RuntimeError> {
        if !records::managed(kind) {
            self.validate_value(root, kind)?;
            return Ok(root);
        }
        let mut seen = BTreeSet::new();
        let mut queue = vec![(root, kind)];
        while let Some((handle, kind)) = queue.pop() {
            if !records::managed(kind) || !seen.insert(handle) {
                continue;
            }
            let node = snapshot
                .nodes
                .get(&handle)
                .ok_or(RuntimeError::InvalidHandle)?;
            match &node.value {
                ManagedValue::Record(value) => {
                    if value.kind != kind {
                        return Err(RuntimeError::InvalidKind);
                    }
                    let schema = self.schema(kind)?;
                    for (field, t) in value.fields.iter().zip(&schema.fields) {
                        queue.push((
                            field.ok_or(RuntimeError::InvalidKind)?,
                            t.kind.ok_or(RuntimeError::InvalidKind)?,
                        ));
                    }
                }
                ManagedValue::Variant(value) => {
                    if value.kind != kind {
                        return Err(RuntimeError::InvalidKind);
                    }
                    if let Some(payload) = value.payload {
                        queue.push((
                            payload,
                            self.variant_schema(kind)?.cases[value.case]
                                .payload_kind
                                .ok_or(RuntimeError::InvalidKind)?,
                        ));
                    }
                }
                ManagedValue::Int(_) if kind == 0 => (),
                ManagedValue::Number(_) if kind == 3 => (),
                ManagedValue::String(_) if kind == 4 => (),
                _ => return Err(RuntimeError::InvalidKind),
            }
            if seen.len() > self.limits.values {
                return Err(RuntimeError::budget(
                    "task transfer nodes",
                    self.limits.values as u64,
                    Some(seen.len() as u64),
                ));
            }
        }
        let mut mapping = BTreeMap::new();
        for old in &seen {
            let node = &snapshot.nodes[old];
            let handle = self.allocate_value(node.value.clone())?;
            mapping.insert(*old, handle);
        }
        for old in &seen {
            let handle = mapping[old];
            let index = self.index(handle)?;
            let mut value = match &snapshot.nodes[old].value {
                ManagedValue::Record(r) => Some(ManagedValue::Record(r.clone())),
                ManagedValue::Variant(v) => Some(ManagedValue::Variant(v.clone())),
                _ => None,
            };
            let translate = |v: u64, k: u32| -> Result<u64, RuntimeError> {
                if records::managed(k) {
                    mapping.get(&v).copied().ok_or(RuntimeError::InvalidHandle)
                } else {
                    Ok(v)
                }
            };
            match value.as_mut() {
                Some(ManagedValue::Record(value)) => {
                    for (field, t) in value
                        .fields
                        .iter_mut()
                        .zip(&self.schema(value.kind)?.fields)
                    {
                        *field = Some(translate(
                            field.ok_or(RuntimeError::InvalidKind)?,
                            t.kind.ok_or(RuntimeError::InvalidKind)?,
                        )?);
                    }
                }
                Some(ManagedValue::Variant(value)) => {
                    if let Some(v) = value.payload {
                        value.payload = Some(translate(
                            v,
                            self.variant_schema(value.kind)?.cases[value.case]
                                .payload_kind
                                .ok_or(RuntimeError::InvalidKind)?,
                        )?);
                    }
                }
                _ => (),
            }
            if let Some(value) = value {
                self.slots[index].value = Some(value);
            }
            let node = &snapshot.nodes[old];
            if let Some(program) = &node.pattern {
                if self.role(self.actual_kind(handle)?) != rava_core::patterns::PATTERN_ROLE {
                    return Err(RuntimeError::InvalidKind);
                }
                self.revised_charge(0, program.charge)?;
                self.charged_bytes += program.charge;
                self.pattern_programs.insert(handle, program.clone());
            }
            if let Some(replacement) = &node.replacement {
                if self.role(self.actual_kind(handle)?) != rava_core::patterns::REPLACEMENT_ROLE {
                    return Err(RuntimeError::InvalidKind);
                }
                self.revised_charge(0, replacement.charge)?;
                self.charged_bytes += replacement.charge;
                self.pattern_replacements
                    .insert(handle, replacement.clone());
            }
            if let Some(bytes) = &node.bytes {
                let amount = bytes.len() + 64;
                self.revised_charge(0, amount)?;
                self.charged_bytes += amount;
                self.byte_buffers.insert(handle, bytes.clone());
            }
            if let Some(image) = &node.image {
                self.revised_charge(0, 256)?;
                self.charged_bytes += 256;
                self.image_values.insert(handle, image.clone());
            }
            if let Some(context) = &node.http_context {
                self.revised_charge(0, 128)?;
                self.charged_bytes += 128;
                self.http_contexts.insert(handle, context.clone());
            }
            if let Some(audio) = &node.audio {
                self.revised_charge(0, 256)?;
                self.charged_bytes += 256;
                self.audio_values.insert(handle, audio.clone());
            }
            if let Some((grant, token)) = node.provider {
                self.revised_charge(0, 64)?;
                self.charged_bytes += 64;
                self.provider_handles.insert(
                    handle,
                    (
                        *mapping.get(&grant).ok_or(RuntimeError::InvalidHandle)?,
                        token,
                    ),
                );
            }
        }
        // A returned value of a grant this runtime narrowed keeps that grant's slot alive.
        if !self.created_grants.is_empty() {
            for handle in mapping.values().copied() {
                if let Some(number) = self.grant_number_of(handle) {
                    self.count_grant_value(handle, number);
                }
            }
        }
        let result = *mapping.get(&root).ok_or(RuntimeError::InvalidHandle)?;
        self.validate_value(result, kind)?;
        Ok(result)
    }
    pub(super) fn task_schemas(&self) -> Schemas {
        Schemas {
            semantics_required: self.semantics_required,
            semantic_registration: self.semantic_registration.clone(),
            checked_semantics: self.checked_semantics.clone(),
            records: self.schemas.clone(),
            variants: self.variant_schemas.clone(),
            metadata: self.metadata.clone(),
            unequal_types: self.unequal_types.clone(),
            schema_fields: self.schema_fields,
            schema_bytes: self.schema_bytes,
            variant_cases: self.variant_cases,
            variant_bytes: self.variant_schema_bytes,
            metadata_bytes: self.metadata_bytes,
            mutable: self.mutable,
        }
    }
    pub(super) fn install_task_schemas(&mut self, s: &Schemas) {
        self.semantics_required = s.semantics_required;
        self.semantic_registration = s.semantic_registration.clone();
        self.checked_semantics = s.checked_semantics.clone();
        self.schemas = s.records.clone();
        self.variant_schemas = s.variants.clone();
        self.metadata = s.metadata.clone();
        self.unequal_types = s.unequal_types.clone();
        self.schema_fields = s.schema_fields;
        self.schema_bytes = s.schema_bytes;
        self.variant_cases = s.variant_cases;
        self.variant_schema_bytes = s.variant_bytes;
        self.metadata_bytes = s.metadata_bytes;
        self.schemas_sealed = true;
        self.mutable = s.mutable;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const B: u32 = RECORD_KIND_BASE;
    fn schema(r: &mut Runtime, kind: u32, name: &str, role: u32, fields: &[(&str, u32)]) {
        r.schema_begin(kind, fields.len()).unwrap();
        for c in name.split_whitespace().next().unwrap().chars() {
            r.schema_name(kind, None, c as u32).unwrap();
        }
        r.type_role(kind, role).unwrap();
        for c in name.chars() {
            r.type_label(kind, c as u32).unwrap();
        }
        for (i, (field, ty)) in fields.iter().enumerate() {
            r.schema_field(kind, i, *ty).unwrap();
            for c in field.chars() {
                r.schema_name(kind, Some(i), c as u32).unwrap();
            }
        }
    }
    fn setup() -> Runtime {
        let mut r = Runtime::default();
        schema(&mut r, B, "Bytes", 33, &[("_storage", 2)]);
        schema(&mut r, B + 1, "Shared", 0, &[("left", B), ("right", B)]);
        schema(
            &mut r,
            B + 2,
            "Cell of (Int)",
            33,
            &[("_task", 0), ("_grant", 0), ("_value", 0)],
        );
        schema(&mut r, B + 3, "Boxed", 0, &[("value", B + 2)]);
        r.seal_schemas().unwrap();
        r.enter().unwrap();
        r
    }
    fn child(parent: &Runtime) -> Runtime {
        let mut r = Runtime::default();
        r.install_task_schemas(&parent.task_schemas());
        r.enter().unwrap();
        r
    }
    #[test]
    fn a_user_record_named_image_transfers_as_an_ordinary_record() {
        let mut parent = Runtime::default();
        schema(&mut parent, B, "Image", 0, &[("value", 0)]);
        parent.seal_schemas().unwrap();
        parent.enter().unwrap();
        let number = parent.allocate(42.into()).unwrap();
        let value = parent.build_record(B, &[number]).unwrap();
        let wire = parent.snapshot(&[(value, B)], 1 << 20).unwrap();
        let mut child = child(&parent);
        let imported = child.import_snapshot(&wire, value, B).unwrap();
        let field = child.rf(imported, B, 0).unwrap();
        assert_eq!(child.get(field).unwrap(), &num_bigint::BigInt::from(42));
    }
    #[test]
    fn shared_encoded_children_keep_alias_identity_across_runtimes() {
        let mut parent = setup();
        let bytes = parent.wrapped_bytes(B, b"original").unwrap();
        let pair = parent.build_record(B + 1, &[bytes, bytes]).unwrap();
        let wire = parent.snapshot(&[(pair, B + 1)], 1 << 20).unwrap();
        let mut child = child(&parent);
        let imported = child.import_snapshot(&wire, pair, B + 1).unwrap();
        let a = child.rf(imported, B + 1, 0).unwrap();
        let b = child.rf(imported, B + 1, 1).unwrap();
        assert_eq!(a, b);
        assert!(Arc::ptr_eq(
            &parent.byte_buffers[&bytes],
            &child.byte_buffers[&a]
        ));
        parent.renew(0, 2).unwrap();
        assert_eq!(child.byte_buffers[&a].as_ref(), b"original");
        child.renew(0, 2).unwrap();
        assert!(child.byte_buffers.is_empty());
        assert_eq!(child.charged_bytes(), 0);
    }
    #[test]
    fn direct_and_nested_task_local_resources_fail_preflight() {
        let mut parent = setup();
        let owner = parent.allocate(1.into()).unwrap();
        let grant = parent.allocate(0.into()).unwrap();
        let value = parent.allocate(42.into()).unwrap();
        let cell = parent.build_record(B + 2, &[owner, grant, value]).unwrap();
        let boxed = parent.build_record(B + 3, &[cell]).unwrap();
        assert!(matches!(
            parent.snapshot(&[(cell, B + 2)], 1 << 20),
            Err(RuntimeError::Host(_))
        ));
        assert!(matches!(
            parent.snapshot(&[(boxed, B + 3)], 1 << 20),
            Err(RuntimeError::Host(_))
        ));
    }
    #[test]
    fn transfer_budget_failure_keeps_the_source_alive() {
        let mut parent = setup();
        let data = parent.wrapped_bytes(B, &vec![7; 4096]).unwrap();
        let before = parent.charged_bytes();
        assert!(matches!(
            parent.snapshot(&[(data, B)], 128),
            Err(RuntimeError::Limit(_))
        ));
        assert_eq!(parent.charged_bytes(), before);
        assert_eq!(parent.byte_buffers[&data].len(), 4096);
    }
    #[test]
    fn failed_import_rolls_back_every_new_handle_and_buffer() {
        let mut parent = setup();
        let bytes = parent.wrapped_bytes(B, &vec![7; 4096]).unwrap();
        let pair = parent.build_record(B + 1, &[bytes, bytes]).unwrap();
        let wire = parent.snapshot(&[(pair, B + 1)], 1 << 20).unwrap();
        for heap in [128, 256, 1024, 4096] {
            let mut r = child(&parent);
            r.heap_budget = heap;
            let result = r.collection_transaction(|r| r.import_snapshot(&wire, pair, B + 1));
            assert!(result.is_err());
            assert_eq!(r.live, 0);
            assert_eq!(r.charged_bytes(), 0);
            assert!(r.byte_buffers.is_empty());
        }
    }
    #[test]
    fn wrong_root_kind_and_stale_handles_are_rejected() {
        let mut parent = setup();
        let value = parent.wrapped_bytes(B, b"data").unwrap();
        let wire = parent.snapshot(&[(value, B)], 1 << 20).unwrap();
        let mut r = child(&parent);
        assert!(
            r.collection_transaction(|r| r.import_snapshot(&wire, value, 0))
                .is_err()
        );
        parent.renew(0, 2).unwrap();
        assert!(parent.snapshot(&[(value, B)], 1 << 20).is_err());
        assert!(r.byte_buffers.is_empty());
    }
    #[test]
    fn repeated_transfer_cycles_release_all_temporary_storage() {
        let mut parent = setup();
        for _ in 0..128 {
            let bytes = parent.wrapped_bytes(B, b"cycle").unwrap();
            let pair = parent.build_record(B + 1, &[bytes, bytes]).unwrap();
            let wire = parent.snapshot(&[(pair, B + 1)], 1 << 20).unwrap();
            let mut r = child(&parent);
            let v = r.import_snapshot(&wire, pair, B + 1).unwrap();
            assert_eq!(r.rf(v, B + 1, 0).unwrap(), r.rf(v, B + 1, 1).unwrap());
            r.renew(0, 2).unwrap();
            parent.renew(0, 2).unwrap();
            assert_eq!(r.live, 0);
            assert_eq!(parent.live, 0);
        }
    }
}
