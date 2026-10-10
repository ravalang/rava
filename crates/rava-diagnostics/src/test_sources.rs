//! Source and snapshot joins for private test diagnostics. Projected reports
//! retain portable keys and byte ranges; source bodies stay in this owned map.
use crate::{
    Sources, native,
    wire::{self, WireError},
};
use rava_source::{
    Diagnostic, Label, PresentationClipping, Severity, SourceSnapshot, Span,
    diagnostic::*,
    identity::{PublicCaseIdentity, PublicOperationIdentity, PublicTypeIdentity, valid_digest},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{cell::RefCell, collections::BTreeMap, sync::Arc};

mod resolved;
pub use resolved::{ResolvedSourceInput, ResolvedSourceKind};
mod admitted;
mod evidence;
pub mod example;
pub use admitted::AdmittedDiagnostic;
pub use evidence::{EvidenceIdentityContext, EvidenceSources};
mod physical;
pub use physical::{PhysicalId, PhysicalSource, PhysicalSources};

/// The original selected by a checked caller route for one logical source.
#[derive(Clone, Copy, Debug)]
pub struct SourceSelection<'a> {
    pub key: &'a str,
    pub physical: PhysicalId,
}

pub struct SourceMap {
    snapshot: String,
    entries: BTreeMap<String, PhysicalId>,
    aliases: BTreeMap<(u64, u64), Vec<PhysicalId>>,
    physical: PhysicalSources,
    source_bytes: usize,
    resolved: Option<resolved::Resolved>,
}
fn invalid(message: &'static str) -> WireError {
    WireError::Invalid(message)
}
fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn integer(value: &Value, key: &str) -> Result<u64, WireError> {
    value
        .get(key)
        .and_then(Value::as_u64)
        .ok_or_else(|| invalid("source integer"))
}
fn text<'a>(value: &'a Value, key: &str) -> Result<&'a str, WireError> {
    value
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| invalid("source text"))
}
fn keys(value: &Value, expected: &[&str]) -> Result<(), WireError> {
    let object = value.as_object().ok_or(WireError::Malformed)?;
    if object.len() != expected.len() || expected.iter().any(|key| !object.contains_key(*key)) {
        return Err(invalid("portable revision fields"));
    }
    Ok(())
}
fn read<T: serde::de::DeserializeOwned>(value: &Value, key: &str) -> Result<T, WireError> {
    serde_json::from_value(value.get(key).ok_or(WireError::Malformed)?.clone())
        .map_err(|_| WireError::Malformed)
}
fn encoded_size(value: &impl serde::Serialize) -> Result<usize, WireError> {
    struct Count(usize);
    impl std::io::Write for Count {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0 = self.0.saturating_add(bytes.len());
            if self.0 > wire::MAX_ENCODED_BYTES {
                return Err(std::io::ErrorKind::FileTooLarge.into());
            }
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut count = Count(0);
    serde_json::to_writer(&mut count, value).map_err(|_| WireError::Limit)?;
    Ok(count.0)
}
fn admit(value: &Value) -> Result<(), WireError> {
    encoded_size(value).map(|_| ())
}
fn replacing(
    size: &mut i128,
    object: &Value,
    key: &str,
    replacement: &impl serde::Serialize,
) -> Result<(), WireError> {
    *size += encoded_size(replacement)? as i128;
    if let Some(old) = object.get(key) {
        *size -= encoded_size(old)? as i128;
    } else {
        // One comma, the encoded key, and the colon in this nonempty object.
        *size += encoded_size(&key)? as i128 + 2;
    }
    Ok(())
}
impl SourceMap {
    /// Snapshot of the checked export that admitted this immutable source map.
    pub fn snapshot(&self) -> &str {
        &self.snapshot
    }
    pub fn new(snapshot: String) -> Result<Self, WireError> {
        if !valid_digest(&snapshot) {
            return Err(invalid("export snapshot"));
        }
        Ok(Self {
            snapshot,
            entries: BTreeMap::new(),
            aliases: BTreeMap::new(),
            physical: PhysicalSources::default(),
            source_bytes: 0,
            resolved: None,
        })
    }
    pub fn insert(
        &mut self,
        key: String,
        digest: String,
        source: Arc<SourceSnapshot>,
    ) -> Result<(), WireError> {
        if self.resolved.is_some() {
            return Err(invalid("resolved sources use the captured bulk inventory"));
        }
        if !valid_digest(&key) || !valid_digest(&digest) || hash(source.text().as_bytes()) != digest
        {
            return Err(invalid("retained source identity"));
        }
        if self.entries.contains_key(&key) {
            return Err(invalid("duplicate source key"));
        }
        let bytes = self
            .source_bytes
            .checked_add(source.text().len())
            .ok_or(WireError::Limit)?;
        if self.entries.len() >= 321
            || source.name().len() > 16_384
            || bytes > 20 * 1024 * 1024 + 65_536
        {
            return Err(WireError::Limit);
        }
        self.physical.insert(&key, &digest, source.clone())?;
        self.aliases
            .entry((source.file().number(), source.revision().number()))
            .or_default()
            .push((source.file(), source.revision()));
        self.entries.insert(key, (source.file(), source.revision()));
        self.source_bytes = bytes;
        Ok(())
    }
    pub fn bind_equivalent(
        &mut self,
        key: &str,
        source: Arc<SourceSnapshot>,
    ) -> Result<(), WireError> {
        if self.resolved.is_some() {
            return Err(invalid("resolved sources use the captured bulk inventory"));
        }
        let id = (source.file(), source.revision());
        self.physical.bind_equivalent(key, source)?;
        self.alias(id.0.number(), id.1.number(), id)
    }
    pub fn sources(&self) -> Sources<'_> {
        Sources::new(self.source_rows().map(|s| s.snapshot.as_ref()))
    }
    fn exact_source(
        &self,
        name: &str,
        digest: &str,
        bytes: usize,
    ) -> Result<PhysicalId, WireError> {
        let mut matched = self.source_rows().filter(|v| {
            v.snapshot.name() == name && v.digest == digest && v.snapshot.text().len() == bytes
        });
        let source = matched
            .next()
            .ok_or_else(|| invalid("unretained source identity"))?;
        if matched.any(|other| other.key != source.key) {
            return Err(invalid("ambiguous retained source identity"));
        }
        Ok((source.snapshot.file(), source.snapshot.revision()))
    }
    fn alias(&mut self, file: u64, revision: u64, id: PhysicalId) -> Result<(), WireError> {
        if file == 0 {
            return Err(invalid("source file identity"));
        }
        let aliases = self.aliases.entry((file, revision)).or_default();
        if !aliases.contains(&id) {
            aliases.push(id);
        }
        Ok(())
    }
    pub fn bind_source(&mut self, source: &SourceSnapshot) -> Result<(), WireError> {
        if let Some(resolved) = &mut self.resolved {
            return resolved.bind_snapshots(std::iter::once(source));
        }
        let digest = hash(source.text().as_bytes());
        let id = if let Some(retained) = self.physical.get((source.file(), source.revision())) {
            if retained.snapshot.name() != source.name()
                || retained.snapshot.text() != source.text()
            {
                return Err(invalid("bound source revision differs"));
            }
            (source.file(), source.revision())
        } else {
            self.exact_source(source.name(), &digest, source.text().len())?
        };
        self.alias(source.file().number(), source.revision().number(), id)
    }
    fn selected_source(
        &self,
        key: &str,
        selection: &[SourceSelection<'_>],
    ) -> Result<&SourceSnapshot, WireError> {
        if let Some(selected) = selection.iter().find(|selected| selected.key == key) {
            let retained = self
                .physical_get(selected.physical)
                .ok_or_else(|| invalid("selected physical source revision"))?;
            if retained.key != key {
                return Err(invalid("selected physical source owner"));
            }
            Ok(&retained.snapshot)
        } else {
            Ok(&self
                .logical_row(key)
                .ok_or_else(|| invalid("selected logical source"))?
                .snapshot)
        }
    }
    fn check_selection(&self, selection: &[SourceSelection<'_>]) -> Result<(), WireError> {
        if selection.len() > self.logical_count() {
            return Err(WireError::Limit);
        }
        for (index, selected) in selection.iter().enumerate() {
            if self.logical_row(selected.key).is_none()
                || selection[..index]
                    .iter()
                    .any(|prior| prior.key == selected.key)
            {
                return Err(invalid("duplicate or unknown physical selection"));
            }
            self.selected_source(selected.key, selection)?;
        }
        Ok(())
    }
    pub fn bind_native(&mut self, table: &native::Table) -> Result<(), WireError> {
        if let Some(resolved) = &mut self.resolved {
            return resolved.bind_native(table);
        }
        if table.sources.len() > 321 {
            return Err(WireError::Limit);
        }
        let mut selected = Vec::new();
        for source in &table.sources {
            if source.file_id == 0 || !valid_digest(&source.hash) {
                return Err(invalid("native source identity"));
            }
            selected.push((
                source.file_id,
                source.revision,
                self.exact_source(&source.name, &source.hash, source.bytes)?,
            ));
        }
        for (file, revision, key) in selected {
            self.alias(file, revision, key)?;
        }
        Ok(())
    }
    fn local_source(&self, location: &Value) -> Result<&PhysicalSource, WireError> {
        let candidates = self
            .alias_targets((
                integer(location, "file_id")?,
                integer(location, "revision")?,
            ))
            .ok_or_else(|| invalid("unknown source revision"))?;
        let name = location.get("source").and_then(Value::as_str);
        let hash = location.get("source_hash").and_then(Value::as_str);
        let mut selected = candidates
            .filter_map(|id| self.physical_get(id))
            .filter(|entry| {
                name.is_none_or(|name| name == entry.snapshot.name())
                    && hash.is_none_or(|hash| hash == entry.digest)
            });
        let source = selected
            .next()
            .ok_or_else(|| invalid("source identity differs from retained revision"))?;
        if selected.next().is_some() {
            return Err(invalid("ambiguous process-local source revision"));
        }
        Ok(source)
    }
    fn local_key(&self, location: &Value) -> Result<&str, WireError> {
        Ok(&self.local_source(location)?.key)
    }
    fn revision_key(&self, revision: &Value) -> Result<&str, WireError> {
        let candidates = self
            .alias_targets((
                integer(revision, "file_id")?,
                integer(revision, "revision")?,
            ))
            .ok_or_else(|| invalid("unknown validation source revision"))?;
        let mut sources = candidates.filter_map(|id| self.physical_get(id));
        let selected = sources
            .next()
            .ok_or_else(|| invalid("unknown validation source revision"))?;
        if sources.any(|other| other.key != selected.key) {
            return Err(invalid("ambiguous validation source revision"));
        }
        Ok(&selected.key)
    }
    fn portable_key<'a>(&'a self, location: &Value) -> Result<&'a str, WireError> {
        let key = text(location, "source")?;
        let entry = self
            .logical_row(key)
            .ok_or_else(|| invalid("unknown portable source"))?;
        if text(location, "source_hash")? != entry.digest {
            return Err(invalid("stale portable source"));
        }
        Ok(&entry.key)
    }
    fn span(&self, key: &str, location: &Value) -> Result<Span, WireError> {
        let start =
            usize::try_from(integer(location, "start")?).map_err(|_| invalid("source range"))?;
        let end =
            usize::try_from(integer(location, "end")?).map_err(|_| invalid("source range"))?;
        self.logical_row(key)
            .ok_or_else(|| invalid("unknown logical source"))?
            .snapshot
            .span(start..end)
            .map_err(|_| invalid("source range or UTF-8 boundary"))
    }
    fn coordinates(
        &self,
        key: &str,
        location: &Value,
        required: bool,
    ) -> Result<[usize; 6], WireError> {
        let source = &self
            .logical_row(key)
            .ok_or_else(|| invalid("unknown logical source"))?
            .snapshot;
        let span = self.span(key, location)?;
        let start = source
            .position(span.range().start)
            .map_err(|_| invalid("source start"))?;
        let end = source
            .position(span.range().end)
            .map_err(|_| invalid("source end"))?;
        let expected = [
            start.line,
            start.scalar_column,
            start.utf16_column,
            end.line,
            end.scalar_column,
            end.utf16_column,
        ];
        let names = [
            "line",
            "column",
            "utf16_column",
            "end_line",
            "end_column",
            "end_utf16_column",
        ];
        let absent = names.iter().all(|name| location[*name].is_null());
        if required || !absent {
            for (name, expected) in names.iter().zip(expected) {
                if location[*name].as_u64() != Some(expected as u64) {
                    return Err(invalid("received source coordinates differ"));
                }
            }
        }
        Ok(expected)
    }
    fn identities(
        &self,
        value: &Value,
        context: Option<&dyn EvidenceIdentityContext>,
    ) -> Result<(), WireError> {
        let Some(facts) = value["explanation"]["facts"].as_array() else {
            return Ok(());
        };
        for fact in facts {
            let value = &fact["value"];
            if matches!(
                value["kind"].as_str(),
                Some("failure_reason" | "failure_context")
            ) {
                self.fact_identity(&crate::wire_decode::fact_value(value)?, context)?;
            }
        }
        Ok(())
    }
    fn fact_identity(
        &self,
        value: &FactValue,
        context: Option<&dyn EvidenceIdentityContext>,
    ) -> Result<(), WireError> {
        let snapshot = |value: &Option<String>| {
            if value.as_ref().is_some_and(|s| s != &self.snapshot) {
                Err(invalid("evidence snapshot differs from export"))
            } else {
                Ok(())
            }
        };
        let ty = |value: &PublicTypeIdentity, invalid_name| {
            value.validate().map_err(|_| invalid(invalid_name))?;
            if let Some(context) = context {
                context
                    .check_type(value)
                    .map_err(|_| invalid("checked example type identity"))
            } else {
                snapshot(&value.snapshot)
            }
        };
        match value {
            FactValue::FailureReason {
                type_identity,
                case_identity,
            } => {
                ty(type_identity, "failure type identity")?;
                if let Some(case) = case_identity {
                    case.validate()
                        .map_err(|_| invalid("failure case identity"))?;
                    if let Some(context) = context {
                        context
                            .check_case(case)
                            .map_err(|_| invalid("checked example case identity"))?;
                    } else {
                        snapshot(&case.snapshot)?;
                    }
                }
            }
            FactValue::FailureContext {
                operation,
                context_type,
                ..
            } => {
                ty(context_type, "context identity")?;
                if let Some(operation) = operation {
                    operation
                        .validate()
                        .map_err(|_| invalid("operation identity"))?;
                    if let Some(context) = context {
                        context
                            .check_operation(operation)
                            .map_err(|_| invalid("checked example operation identity"))?;
                    } else {
                        snapshot(&operation.snapshot)?;
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }
    pub fn into_portable(&self, value: &mut Value) -> Result<(), WireError> {
        self.portable_with(value, None)
    }
    fn portable_with(
        &self,
        value: &mut Value,
        context: Option<&dyn EvidenceIdentityContext>,
    ) -> Result<(), WireError> {
        admit(value)?;
        wire::validate_diagnostic(value)?;
        self.identities(value, context)?;
        self.admit_transformation(value, false, &[])?;
        let mut changed = value.clone();
        for pointer in location_paths(value)? {
            let original = value.pointer(&pointer).ok_or(WireError::Malformed)?;
            let key = self.local_key(original)?;
            let coordinates = self.coordinates(key, original, false)?;
            let location = changed.pointer_mut(&pointer).ok_or(WireError::Malformed)?;
            location["source"] = key.into();
            location["source_hash"] = self
                .logical_row(key)
                .ok_or_else(|| invalid("unknown logical source"))?
                .digest
                .clone()
                .into();
            set_coordinates(location, coordinates);
        }
        for pointer in revision_paths(value)? {
            let original = value.pointer(&pointer).ok_or(WireError::Malformed)?;
            let key = self.revision_key(original)?;
            *changed.pointer_mut(&pointer).ok_or(WireError::Malformed)? = json!({"source":key,"source_hash":self.logical_row(key).ok_or_else(|| invalid("unknown logical source"))?.digest});
        }
        self.top_source(value, &mut changed, false, &[])?;
        *value = changed;
        Ok(())
    }
    pub fn into_local(&self, value: &mut Value) -> Result<(), WireError> {
        self.into_local_at(value, &[])
    }
    pub fn into_local_at(
        &self,
        value: &mut Value,
        selection: &[SourceSelection<'_>],
    ) -> Result<(), WireError> {
        self.local_with(value, selection, None)
    }
    fn local_with(
        &self,
        value: &mut Value,
        selection: &[SourceSelection<'_>],
        context: Option<&dyn EvidenceIdentityContext>,
    ) -> Result<(), WireError> {
        self.check_selection(selection)?;
        admit(value)?;
        self.admit_transformation(value, true, selection)?;
        let mut changed = value.clone();
        // Private revision keys are joined before the public diagnostic schema
        // validates its exact {file_id,revision} representation.
        for pointer in revision_paths(value)? {
            let original = value.pointer(&pointer).ok_or(WireError::Malformed)?;
            keys(original, &["source", "source_hash"])?;
            let key = self.portable_key(original)?;
            let source = self.selected_source(key, selection)?;
            *changed.pointer_mut(&pointer).ok_or(WireError::Malformed)? =
                json!({"file_id":source.file().number(),"revision":source.revision().number()});
        }
        wire::validate_diagnostic(&changed)?;
        self.identities(&changed, context)?;
        for pointer in location_paths(value)? {
            let original = value.pointer(&pointer).ok_or(WireError::Malformed)?;
            let key = self.portable_key(original)?;
            let coordinates = self.coordinates(key, original, true)?;
            let source = self.selected_source(key, selection)?;
            let location = changed.pointer_mut(&pointer).ok_or(WireError::Malformed)?;
            location["source"] = source.name().into();
            location["file_id"] = source.file().number().into();
            location["revision"] = source.revision().number().into();
            set_coordinates(location, coordinates);
        }
        self.top_source(value, &mut changed, true, selection)?;
        wire::validate_diagnostic(&changed)?;
        *value = changed;
        Ok(())
    }
    // Account for every substituted field before cloning the object or copying
    // a retained name. Both directions keep the same private transport bound.
    fn admit_transformation(
        &self,
        value: &Value,
        local: bool,
        selection: &[SourceSelection<'_>],
    ) -> Result<(), WireError> {
        let mut size = encoded_size(value)? as i128;
        for path in location_paths(value)? {
            let location = value.pointer(&path).ok_or(WireError::Malformed)?;
            let key = if local {
                self.portable_key(location)?
            } else {
                self.local_key(location)?
            };
            let coordinates = self.coordinates(key, location, local)?;
            let retained = self
                .logical_row(key)
                .ok_or_else(|| invalid("unknown logical source"))?;
            let source = self.selected_source(key, selection)?;
            replacing(
                &mut size,
                location,
                "source",
                &if local { source.name() } else { key },
            )?;
            if local {
                replacing(&mut size, location, "file_id", &source.file().number())?;
                replacing(&mut size, location, "revision", &source.revision().number())?;
            } else {
                replacing(&mut size, location, "source_hash", &retained.digest)?;
            }
            for (name, number) in [
                "line",
                "column",
                "utf16_column",
                "end_line",
                "end_column",
                "end_utf16_column",
            ]
            .into_iter()
            .zip(coordinates)
            {
                replacing(&mut size, location, name, &number)?;
            }
        }
        for path in revision_paths(value)? {
            let original = value.pointer(&path).ok_or(WireError::Malformed)?;
            let replacement = if local {
                keys(original, &["source", "source_hash"])?;
                let source = self.selected_source(self.portable_key(original)?, selection)?;
                json!({"file_id":source.file().number(),"revision":source.revision().number()})
            } else {
                let key = self.revision_key(original)?;
                json!({"source":key,"source_hash":self.logical_row(key).ok_or_else(|| invalid("unknown logical source"))?.digest})
            };
            size += encoded_size(&replacement)? as i128 - encoded_size(original)? as i128;
        }
        let labels = value["labels"].as_array().ok_or(WireError::Malformed)?;
        if let Some(primary) = labels
            .iter()
            .find(|label| label["primary"] == true)
            .or(labels.first())
        {
            let key = if local {
                self.portable_key(primary)?
            } else {
                self.local_key(primary)?
            };
            replacing(
                &mut size,
                value,
                "source",
                &if local {
                    self.selected_source(key, selection)?.name()
                } else {
                    key
                },
            )?;
        }
        if size > wire::MAX_ENCODED_BYTES as i128 {
            return Err(WireError::Limit);
        }
        Ok(())
    }
    /// Restore a portable diagnostic for the existing human renderer. The caller
    /// resolves code and rule through its closed static diagnostic inventory.
    pub fn restore(
        &self,
        portable: &Value,
        code: &'static str,
        rule: Option<&'static str>,
    ) -> Result<Diagnostic, WireError> {
        self.restore_at(portable, code, rule, &[])
    }
    pub fn restore_at(
        &self,
        portable: &Value,
        code: &'static str,
        rule: Option<&'static str>,
        selection: &[SourceSelection<'_>],
    ) -> Result<Diagnostic, WireError> {
        self.restore_with(portable, code, rule, selection, None)
    }
    fn restore_with(
        &self,
        portable: &Value,
        code: &'static str,
        rule: Option<&'static str>,
        selection: &[SourceSelection<'_>],
        context: Option<&dyn EvidenceIdentityContext>,
    ) -> Result<Diagnostic, WireError> {
        admit(portable)?;
        let mut value = portable.clone();
        self.local_with(&mut value, selection, context)?;
        restore_local(&value, &self.sources(), code, rule)
    }
    fn top_source(
        &self,
        original: &Value,
        changed: &mut Value,
        local: bool,
        selection: &[SourceSelection<'_>],
    ) -> Result<(), WireError> {
        let labels = original["labels"].as_array().ok_or(WireError::Malformed)?;
        let selected = labels
            .iter()
            .position(|l| l["primary"] == true)
            .or_else(|| (!labels.is_empty()).then_some(0));
        if let Some(index) = selected {
            let key = if local {
                self.portable_key(&labels[index])?
            } else {
                self.local_key(&labels[index])?
            };
            let expected = if local {
                key
            } else {
                self.local_source(&labels[index])?.snapshot.name()
            };
            if original["source"]
                .as_str()
                .is_some_and(|source| source != expected)
                || local && original["source"].as_str() != Some(expected)
            {
                return Err(invalid("top-level source identity"));
            }
            changed["source"] = if local {
                self.selected_source(key, selection)?.name()
            } else {
                key
            }
            .into();
        } else if !original["source"].is_null() {
            return Err(invalid("unanchored top-level source"));
        }
        Ok(())
    }
}
/// Restore already-local diagnostic JSON against the supplied immutable sources.
/// This presentation decoder validates schema and every anchor; export snapshot
/// admission remains the portable SourceMap join's responsibility.
pub fn restore_local(
    value: &Value,
    sources: &Sources<'_>,
    code: &'static str,
    rule: Option<&'static str>,
) -> Result<Diagnostic, WireError> {
    admit(value)?;
    wire::validate_diagnostic(value)?;
    let decoder = Decoder {
        sources,
        hashes: RefCell::new(BTreeMap::new()),
    };
    for path in location_paths(value)? {
        decoder.local_span(value.pointer(&path).ok_or(WireError::Malformed)?)?;
    }
    let labels = value["labels"].as_array().ok_or(WireError::Malformed)?;
    let primary = labels
        .iter()
        .find(|label| label["primary"] == true)
        .or(labels.first());
    let expected = primary
        .map(|label| decoder.source(label).map(SourceSnapshot::name))
        .transpose()?;
    if value["source"].as_str() != expected {
        return Err(invalid("top-level local source"));
    }
    decoder.restore(value, code, rule)
}
struct Decoder<'a, 's> {
    sources: &'a Sources<'s>,
    hashes: RefCell<BTreeMap<(u64, u64), String>>,
}
impl Decoder<'_, '_> {
    fn source(&self, location: &Value) -> Result<&SourceSnapshot, WireError> {
        let file = integer(location, "file_id")?;
        let revision = integer(location, "revision")?;
        self.sources
            .0
            .iter()
            .find(|((f, r), _)| f.number() == file && r.number() == revision)
            .map(|(_, source)| *source)
            .ok_or_else(|| invalid("unknown local source revision"))
    }
    fn local_span(&self, location: &Value) -> Result<Span, WireError> {
        let source = self.source(location)?;
        if location["source"].as_str() != Some(source.name()) {
            return Err(invalid("local source name"));
        }
        if let Some(digest) = location.get("source_hash") {
            let mut hashes = self.hashes.borrow_mut();
            let expected = hashes
                .entry((source.file().number(), source.revision().number()))
                .or_insert_with(|| hash(source.text().as_bytes()));
            if digest.as_str() != Some(expected.as_str()) {
                return Err(invalid("local source hash"));
            }
        }
        let start =
            usize::try_from(integer(location, "start")?).map_err(|_| invalid("source range"))?;
        let end =
            usize::try_from(integer(location, "end")?).map_err(|_| invalid("source range"))?;
        let span = source
            .span(start..end)
            .map_err(|_| invalid("source range or UTF-8 boundary"))?;
        let a = source
            .position(start)
            .map_err(|_| invalid("source position"))?;
        let b = source
            .position(end)
            .map_err(|_| invalid("source position"))?;
        for (key, expected) in [
            ("line", a.line),
            ("column", a.scalar_column),
            ("utf16_column", a.utf16_column),
            ("end_line", b.line),
            ("end_column", b.scalar_column),
            ("end_utf16_column", b.utf16_column),
        ] {
            if location[key].as_u64() != Some(expected as u64) {
                return Err(invalid("local source coordinates"));
            }
        }
        Ok(span)
    }
    fn restore(
        &self,
        value: &Value,
        code: &'static str,
        rule: Option<&'static str>,
    ) -> Result<Diagnostic, WireError> {
        if text(value, "code")? != code || value["rule"].as_str() != rule {
            return Err(invalid("static diagnostic name"));
        }
        let mut diagnostic = Diagnostic {
            severity: match text(value, "severity")? {
                "error" => Severity::Error,
                "warning" => Severity::Warning,
                _ => return Err(WireError::Malformed),
            },
            code,
            rule,
            message: read::<String>(value, "message")?.into_boxed_str(),
            labels: Vec::new(),
            notes: read(value, "notes")?,
            explanation: None,
            presentation_clipping: Box::new(PresentationClipping {
                message: read(&value["presentation_clipping"], "message")?,
                notes: read(&value["presentation_clipping"], "notes")?,
            }),
        };
        for label in value["labels"].as_array().ok_or(WireError::Malformed)? {
            diagnostic.labels.push(Label {
                span: self.local_span(label)?,
                message: read(label, "message")?,
                primary: read(label, "primary")?,
            });
        }
        if !value["explanation"].is_null() {
            diagnostic.explanation =
                Some(Box::new(self.restore_explanation(&value["explanation"])?));
        }
        Ok(diagnostic)
    }
    fn restore_explanation(&self, value: &Value) -> Result<Explanation, WireError> {
        let reason = Reason::ALL
            .iter()
            .copied()
            .find(|reason| Some(reason.id()) == value["reason"].as_str())
            .ok_or_else(|| invalid("diagnostic reason"))?;
        let mut explanation = Explanation::new(reason);
        explanation.source_presentation = match text(value, "source_presentation")? {
            "excerpt" => SourcePresentation::Excerpt,
            "location_only" => SourcePresentation::LocationOnly,
            _ => return Err(WireError::Malformed),
        };
        explanation.causes = read(value, "causes")?;
        explanation.assistance_truncated = read(value, "assistance_truncated")?;
        explanation.assistance_work = read(value, "assistance_work")?;
        for fact in value["facts"].as_array().ok_or(WireError::Malformed)? {
            explanation.facts.push(Fact {
                value: crate::wire_decode::fact_value(&fact["value"])?,
                clipped_fields: read(fact, "clipped_fields")?,
                origin: if fact["origin"].is_null() {
                    None
                } else {
                    Some(self.local_span(&fact["origin"])?)
                },
                knowledge: match text(fact, "knowledge")? {
                    "established" => Knowledge::Established,
                    "incomplete" => Knowledge::Incomplete,
                    "conflicting" => Knowledge::Conflicting,
                    _ => return Err(WireError::Malformed),
                },
            });
        }
        let mut validations = Vec::new();
        for proposal in value["proposals"].as_array().ok_or(WireError::Malformed)? {
            let mut edits = Vec::new();
            for edit in proposal["edits"].as_array().ok_or(WireError::Malformed)? {
                edits.push(SourceEdit {
                    span: self.local_span(&edit["location"])?,
                    replacement: read(edit, "replacement")?,
                });
            }
            let validation = if proposal["validation"].is_null() {
                None
            } else {
                let validation = &proposal["validation"];
                let mut spans = Vec::new();
                for revision in validation["source_revisions"]
                    .as_array()
                    .ok_or(WireError::Malformed)?
                {
                    spans.push(
                        self.source(revision)?
                            .span(0..0)
                            .map_err(|_| invalid("validation source"))?,
                    );
                }
                validations.push((
                    spans,
                    edits.iter().map(|edit| edit.span).collect::<Vec<_>>(),
                ));
                Some((
                    match text(validation, "scope")? {
                        "constraint" => ValidationScope::Constraint,
                        "enclosing_body" => ValidationScope::EnclosingBody,
                        _ => return Err(WireError::Malformed),
                    },
                    match text(validation, "result")? {
                        "checked" => ValidationResult::Checked,
                        "incomplete" => ValidationResult::Incomplete,
                        _ => return Err(WireError::Malformed),
                    },
                ))
            };
            explanation.proposals.push(Proposal {
                kind: match text(proposal, "kind")? {
                    "hint" => ProposalKind::Hint,
                    "example" => ProposalKind::Example,
                    "template" => ProposalKind::Template,
                    _ => return Err(WireError::Malformed),
                },
                // These checker-internal planning flags are absent from the
                // presentation schema; restored proposals remain suggestions.
                preferred: false,
                needs_ownership_check: true,
                message: read(proposal, "message")?,
                preview: read(proposal, "preview")?,
                preview_changes: read::<Vec<[usize; 2]>>(proposal, "preview_changes")?
                    .into_iter()
                    .map(|[start, end]| start..end)
                    .collect(),
                assumption: read(proposal, "assumption")?,
                edits,
                evidence: read(proposal, "evidence")?,
                validation,
            });
        }
        let revisions = |spans: &[Span]| {
            spans
                .iter()
                .map(|span| (span.file(), span.revision()))
                .collect::<Vec<_>>()
        };
        if let Some((first, _)) = validations.first() {
            if validations
                .iter()
                .all(|(spans, _)| revisions(spans) == revisions(first))
            {
                if first.is_empty() && validations.iter().any(|(_, edits)| !edits.is_empty()) {
                    return Err(invalid("empty validation sources for retained edits"));
                }
                explanation.validation_sources = first.clone();
            } else if !validations
                .iter()
                .all(|(spans, edits)| revisions(spans) == revisions(edits))
            {
                return Err(invalid("inconsistent proposal validation sources"));
            }
        }
        explanation.validate().map_err(invalid)?;
        Ok(explanation)
    }
}
fn set_coordinates(location: &mut Value, values: [usize; 6]) {
    for (name, value) in [
        "line",
        "column",
        "utf16_column",
        "end_line",
        "end_column",
        "end_utf16_column",
    ]
    .into_iter()
    .zip(values)
    {
        location[name] = value.into();
    }
}
fn location_paths(value: &Value) -> Result<Vec<String>, WireError> {
    let mut paths = Vec::new();
    for (index, _) in value["labels"]
        .as_array()
        .ok_or(WireError::Malformed)?
        .iter()
        .enumerate()
    {
        paths.push(format!("/labels/{index}"));
    }
    if value["explanation"].is_null() {
        return Ok(paths);
    }
    for (index, fact) in value["explanation"]["facts"]
        .as_array()
        .ok_or(WireError::Malformed)?
        .iter()
        .enumerate()
    {
        if !fact["origin"].is_null() {
            paths.push(format!("/explanation/facts/{index}/origin"));
        }
    }
    for (index, proposal) in value["explanation"]["proposals"]
        .as_array()
        .ok_or(WireError::Malformed)?
        .iter()
        .enumerate()
    {
        for (edit, _) in proposal["edits"]
            .as_array()
            .ok_or(WireError::Malformed)?
            .iter()
            .enumerate()
        {
            paths.push(format!(
                "/explanation/proposals/{index}/edits/{edit}/location"
            ));
        }
    }
    Ok(paths)
}
fn revision_paths(value: &Value) -> Result<Vec<String>, WireError> {
    let mut paths = Vec::new();
    if value["explanation"].is_null() {
        return Ok(paths);
    }
    for (index, proposal) in value["explanation"]["proposals"]
        .as_array()
        .ok_or(WireError::Malformed)?
        .iter()
        .enumerate()
    {
        if !proposal["validation"].is_null() {
            for (revision, _) in proposal["validation"]["source_revisions"]
                .as_array()
                .ok_or(WireError::Malformed)?
                .iter()
                .enumerate()
            {
                paths.push(format!(
                    "/explanation/proposals/{index}/validation/source_revisions/{revision}"
                ));
            }
        }
    }
    Ok(paths)
}

#[cfg(test)]
#[path = "test_sources/tests.rs"]
mod tests;
