//! Checked source provenance shared by concept checking and core verification.
//!
//! The loader/frontend supplies declarations collected from admitted source.
//! This boundary validates their identities and original locations. Whole-program
//! checks use these facts when validating source operations and generated recipes.
use crate::{
    MAX_FUNCTIONS, MAX_PARAMETERS, MAX_SCHEMA_BYTES, MAX_SEMANTIC_FACTS, RecordType, Type,
    VariantType, VerificationError, err, valid_data_type, verification::Check as V,
};
use rava_source::{
    FileId, RevisionId, SourceSnapshot, Span,
    identity::{IdentityError, ModuleIdentity, SymbolKey, SymbolKind, valid_digest},
};
use sha2::{Digest, Sha256};
use std::{mem::size_of, sync::Arc};

mod example;
mod index_work;
mod query;
mod resolved;
mod row;
mod selected;
pub use example::CheckedExampleSource;
pub use rava_source::package_identity::InstanceContent;
pub use resolved::{AdmittedSourceModule, ResolvedSourceInputs};
pub use row::{AdmittedRowOwnership, CheckedSourceModule};

const IDENTITY_BYTES: usize = 16_384;

#[derive(Clone, Debug)]
pub struct SourceDeclaration {
    pub key: SymbolKey,
    pub kind: SymbolKind,
    pub declaration_span: Span,
}
#[derive(Clone, Debug)]
pub struct SourceOwnership {
    pub snapshot: Arc<SourceSnapshot>,
    pub content_digest: String,
    pub module: ModuleIdentity,
    pub declarations: Vec<SourceDeclaration>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SnapshotRef {
    pub file: FileId,
    pub revision: RevisionId,
    pub content_digest: String,
}
#[derive(Clone, Debug)]
pub struct EquivalentSource {
    pub snapshot: Arc<SourceSnapshot>,
    pub module: ModuleIdentity,
    pub representative: SnapshotRef,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SourceDerivation {
    Body,
    Lambda { ordinal: usize },
    SourceLowering { ordinal: usize },
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceFunctionOrigin {
    pub declaration: SymbolKey,
    pub type_arguments: Vec<Type>,
    pub derivation: SourceDerivation,
    pub source: SnapshotRef,
    pub declaration_span: Span,
}

/// All fields are private; views borrow facts admitted against retained snapshots.
#[derive(Debug)]
pub struct SourceOwnershipTable {
    sources: Vec<SourceOwnership>,
    equivalents: Vec<EquivalentSource>,
    snapshots: Vec<SnapshotIndex>,
    declarations: Vec<(usize, usize)>,
    metadata_bytes: usize,
    example: Option<(usize, usize)>,
}
#[derive(Debug)]
struct SnapshotIndex {
    file: FileId,
    revision: RevisionId,
    source: usize,
    equivalent: Option<usize>,
}
#[derive(Clone, Copy, Debug)]
pub struct CheckedSourceDeclaration<'a> {
    owner: &'a SourceOwnership,
    declaration: &'a SourceDeclaration,
    snapshot: &'a SourceSnapshot,
    span: Span,
}
impl<'a> CheckedSourceDeclaration<'a> {
    pub fn key(self) -> &'a SymbolKey {
        &self.declaration.key
    }
    pub fn kind(self) -> SymbolKind {
        self.declaration.kind
    }
    pub fn declaration_span(self) -> Span {
        self.span
    }
    pub fn snapshot(self) -> &'a SourceSnapshot {
        self.snapshot
    }
    pub fn owner(self) -> &'a ModuleIdentity {
        &self.owner.module
    }
    pub fn content_digest(self) -> &'a str {
        &self.owner.content_digest
    }
    pub fn snapshot_ref(self) -> SnapshotRef {
        SnapshotRef {
            file: self.snapshot().file(),
            revision: self.snapshot().revision(),
            content_digest: self.content_digest().into(),
        }
    }
}
#[derive(Clone, Copy, Debug)]
pub struct CheckedSourceFunctionOrigin<'a> {
    origin: &'a SourceFunctionOrigin,
    declaration: CheckedSourceDeclaration<'a>,
    function_span: Span,
}
impl<'a> CheckedSourceFunctionOrigin<'a> {
    pub fn origin(self) -> &'a SourceFunctionOrigin {
        self.origin
    }
    pub fn declaration(self) -> CheckedSourceDeclaration<'a> {
        self.declaration
    }
    pub fn owner(self) -> &'a ModuleIdentity {
        self.declaration.owner()
    }
    pub fn function_span(self) -> Span {
        self.function_span
    }
}

fn budget(resource: &str, maximum: usize, observed: usize) -> VerificationError {
    err(V::SourceOwnershipBudgetExceeded).budget(resource, maximum, observed)
}
fn add_bytes(total: &mut usize, count: usize, maximum: usize) -> Result<(), VerificationError> {
    let observed = total
        .checked_add(count)
        .ok_or_else(|| budget("source ownership metadata bytes", maximum, usize::MAX))?;
    if observed > maximum {
        return Err(budget("source ownership metadata bytes", maximum, observed));
    }
    *total = observed;
    Ok(())
}
fn count_facts(
    sources: &[SourceOwnership],
    equivalent_count: usize,
    maximum: usize,
) -> Result<(), VerificationError> {
    let count = sources
        .iter()
        .try_fold(sources.len(), |count, source| {
            count.checked_add(source.declarations.len())
        })
        .and_then(|count| count.checked_add(equivalent_count))
        .ok_or_else(|| budget("source ownership facts", maximum, usize::MAX))?;
    if count > maximum {
        return Err(budget("source ownership facts", maximum, count));
    }
    Ok(())
}
fn module_bytes(module: &ModuleIdentity, resolved: bool) -> Result<usize, VerificationError> {
    let (domain, digest) = match module {
        ModuleIdentity::Project { domain } if !resolved => (Some(domain.as_str()), None),
        ModuleIdentity::Standalone { domain } if !resolved => (domain.as_deref(), None),
        ModuleIdentity::Local { instance, domain }
        | ModuleIdentity::Published { instance, domain }
            if resolved && valid_digest(instance) =>
        {
            (Some(domain.as_str()), Some(instance.as_str()))
        }
        ModuleIdentity::Standard {
            bundle_digest,
            domain,
        } => {
            if !domain.starts_with("Rava.") || !valid_digest(bundle_digest) {
                return Err(err(V::InvalidSourceOwner));
            }
            (Some(domain.as_str()), Some(bundle_digest.as_str()))
        }
        ModuleIdentity::Core { .. } => return Err(err(V::CoreCatalogCannotOwnSource)),
        _ => return Err(err(V::InvalidSourceOwner)),
    };
    let bytes = domain
        .map_or(0, str::len)
        .checked_add(digest.map_or(0, str::len))
        .ok_or_else(|| budget("source owner identity bytes", IDENTITY_BYTES, usize::MAX))?;
    if bytes > IDENTITY_BYTES {
        return Err(budget("source owner identity bytes", IDENTITY_BYTES, bytes));
    }
    if domain.is_some_and(|domain| domain.is_empty() || domain.chars().any(char::is_control)) {
        return Err(err(V::InvalidSourceOwner));
    }
    Ok(bytes)
}
fn module_storage(module: &ModuleIdentity) -> usize {
    match module {
        ModuleIdentity::Project { domain } => domain.capacity(),
        ModuleIdentity::Core { catalog_digest } => catalog_digest.capacity(),
        ModuleIdentity::Standalone { domain } => domain.as_ref().map_or(0, String::capacity),
        ModuleIdentity::Local { instance, domain }
        | ModuleIdentity::Published { instance, domain } => {
            instance.capacity().saturating_add(domain.capacity())
        }
        ModuleIdentity::Standard {
            bundle_digest,
            domain,
        } => bundle_digest.capacity().saturating_add(domain.capacity()),
    }
}
fn key_bytes(key: &SymbolKey) -> Result<usize, VerificationError> {
    key.field_bytes(IDENTITY_BYTES)
        .map_err(|failure| match failure {
            IdentityError::Limit => budget(
                "source declaration identity bytes",
                IDENTITY_BYTES,
                IDENTITY_BYTES + 1,
            ),
            _ => err(V::InvalidSourceDeclarationIdentity),
        })
}
fn declaration_identity(value: &SourceDeclaration) -> Result<usize, VerificationError> {
    let bytes = key_bytes(&value.key)?;
    let components = match value.kind {
        SymbolKind::Builtin => return Err(err(V::InvalidSourceDeclarationIdentity)),
        SymbolKind::Field | SymbolKind::Case => 2,
        _ => 1,
    };
    if value.kind != value.key.kind || value.key.name.len() != components {
        return Err(err(V::InvalidSourceDeclarationIdentity));
    }
    Ok(bytes)
}
fn source_anchor(source: &SourceOwnership) -> Span {
    source
        .snapshot
        .span(0..0)
        .expect("a retained snapshot has its start")
}
fn allocated<T>(count: usize) -> Result<Vec<T>, VerificationError> {
    #[cfg(test)]
    let count = count.saturating_add(TEST_INDEX_SPARE.with(|extra| extra.get()));
    let mut values = Vec::new();
    values.try_reserve_exact(count).map_err(|_| {
        budget(
            "source ownership allocation bytes",
            MAX_SCHEMA_BYTES,
            count.saturating_mul(size_of::<T>()),
        )
    })?;
    Ok(values)
}
#[cfg(test)]
std::thread_local! {
    static TEST_INDEX_SPARE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
fn digest_matches(bytes: &[u8], expected: &str) -> bool {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let digest = Sha256::digest(bytes);
    expected.len() == digest.len() * 2
        && digest
            .iter()
            .zip(expected.as_bytes().chunks_exact(2))
            .all(|(&byte, pair)| {
                pair[0] == HEX[usize::from(byte >> 4)] && pair[1] == HEX[usize::from(byte & 15)]
            })
}
fn admitted_span(source: &SourceOwnership, span: Span) -> Result<(), VerificationError> {
    if span.range().is_empty() || source.snapshot.slice(span).is_err() {
        return Err(err(V::InvalidSourceDeclarationSpan).at(source_anchor(source)));
    }
    Ok(())
}
fn preflight(
    sources: &[SourceOwnership],
    equivalents: &[EquivalentSource],
    capacities: (usize, usize),
    facts: usize,
    maximum: usize,
    resolved: bool,
) -> Result<usize, VerificationError> {
    count_facts(sources, equivalents.len(), facts)?;
    let mut bytes = 0;
    add_bytes(&mut bytes, size_of::<SourceOwnershipTable>(), maximum)?;
    add_bytes(
        &mut bytes,
        capacities.0.saturating_mul(size_of::<SourceOwnership>()),
        maximum,
    )?;
    add_bytes(
        &mut bytes,
        capacities.1.saturating_mul(size_of::<EquivalentSource>()),
        maximum,
    )?;
    for source in sources {
        let anchor = source_anchor(source);
        module_bytes(&source.module, resolved).map_err(|e| e.at(anchor))?;
        if !valid_digest(&source.content_digest) {
            return Err(err(V::SourceContentDigestMismatch).at(anchor));
        }
        // Retained input, physical index and temporary module-order index.
        add_bytes(
            &mut bytes,
            size_of::<SnapshotIndex>()
                + size_of::<usize>()
                + source.content_digest.capacity()
                + module_storage(&source.module),
            maximum,
        )
        .map_err(|e| e.at(anchor))?;
        add_bytes(
            &mut bytes,
            source
                .declarations
                .capacity()
                .saturating_mul(size_of::<SourceDeclaration>()),
            maximum,
        )
        .map_err(|e| e.at(anchor))?;
        for declaration in &source.declarations {
            admitted_span(source, declaration.declaration_span)?;
            let span = declaration.declaration_span;
            declaration_identity(declaration).map_err(|e| e.at(span))?;
            if declaration.key.module != source.module {
                return Err(err(V::SourceDeclarationOwnerMismatch).at(span));
            }
            // Lookup indexes borrow the one retained declaration identity.
            add_bytes(
                &mut bytes,
                size_of::<(usize, usize)>()
                    + declaration
                        .key
                        .name
                        .capacity()
                        .saturating_mul(size_of::<String>())
                    + module_storage(&declaration.key.module),
                maximum,
            )
            .map_err(|e| e.at(span))?;
            for name in &declaration.key.name {
                add_bytes(&mut bytes, name.capacity(), maximum).map_err(|e| e.at(span))?;
            }
        }
    }
    for source in equivalents {
        let anchor = source.snapshot.span(0..0).expect("retained source start");
        module_bytes(&source.module, resolved).map_err(|e| e.at(anchor))?;
        if !valid_digest(&source.representative.content_digest) {
            return Err(err(V::InvalidEquivalentSource).at(anchor));
        }
        add_bytes(
            &mut bytes,
            size_of::<SnapshotIndex>()
                + module_storage(&source.module)
                + source.representative.content_digest.capacity(),
            maximum,
        )
        .map_err(|e| e.at(anchor))?;
    }
    Ok(bytes)
}
impl SourceOwnershipTable {
    pub fn new(sources: Vec<SourceOwnership>) -> Result<Self, VerificationError> {
        Self::admit(sources, MAX_SEMANTIC_FACTS, MAX_SCHEMA_BYTES)
    }
    /// Admit immutable standalone ownership within its caller's remaining storage.
    pub fn new_with_metadata_limit(
        sources: Vec<SourceOwnership>,
        maximum: usize,
    ) -> Result<Self, VerificationError> {
        let maximum = maximum.min(MAX_SCHEMA_BYTES);
        let metadata_bytes = preflight(
            &sources,
            &[],
            (sources.capacity(), 0),
            MAX_SEMANTIC_FACTS,
            maximum,
            false,
        )?;
        let (mut table, peak) =
            Self::build_with_peak(sources, Vec::new(), metadata_bytes, Some(maximum))?;
        // This established constructor reports a conservative complete peak,
        // including the module-order scratch dropped before return. Preserve
        // that receipt while reconciling actual index capacities under its limit.
        table.metadata_bytes = peak;
        Ok(table)
    }
    fn admit(
        sources: Vec<SourceOwnership>,
        facts: usize,
        bytes: usize,
    ) -> Result<Self, VerificationError> {
        let metadata_bytes =
            preflight(&sources, &[], (sources.capacity(), 0), facts, bytes, false)?;
        Self::build(sources, Vec::new(), metadata_bytes)
    }
    pub fn new_resolved(
        sources: Vec<SourceOwnership>,
        equivalents: Vec<EquivalentSource>,
        inputs: ResolvedSourceInputs,
    ) -> Result<Self, VerificationError> {
        Self::new_resolved_with_metadata_limit(
            sources,
            equivalents,
            inputs,
            resolved::PACKAGE_BYTES,
        )
    }
    /// Admit ownership while reserving the caller's remaining package storage.
    /// The allowance includes source inputs, checked graph/content temporaries
    /// and table indexes, and is clamped to the fixed package metadata ceiling.
    pub fn new_resolved_with_metadata_limit(
        sources: Vec<SourceOwnership>,
        equivalents: Vec<EquivalentSource>,
        inputs: ResolvedSourceInputs,
        maximum: usize,
    ) -> Result<Self, VerificationError> {
        Self::admit_resolved(
            sources,
            equivalents,
            inputs,
            MAX_SEMANTIC_FACTS,
            MAX_SCHEMA_BYTES,
            maximum,
        )
    }
    fn admit_resolved(
        sources: Vec<SourceOwnership>,
        equivalents: Vec<EquivalentSource>,
        inputs: ResolvedSourceInputs,
        facts: usize,
        bytes: usize,
        maximum: usize,
    ) -> Result<Self, VerificationError> {
        let metadata_bytes = preflight(
            &sources,
            &equivalents,
            (sources.capacity(), equivalents.capacity()),
            facts,
            bytes,
            true,
        )?;
        resolved::admit(&sources, inputs, metadata_bytes, maximum)?;
        Self::build(sources, equivalents, metadata_bytes)
    }
    fn build(
        sources: Vec<SourceOwnership>,
        equivalents: Vec<EquivalentSource>,
        metadata_bytes: usize,
    ) -> Result<Self, VerificationError> {
        Self::build_with_limit(sources, equivalents, metadata_bytes, None)
    }
    fn build_with_limit(
        sources: Vec<SourceOwnership>,
        equivalents: Vec<EquivalentSource>,
        metadata_bytes: usize,
        maximum: Option<usize>,
    ) -> Result<Self, VerificationError> {
        Self::build_with_peak(sources, equivalents, metadata_bytes, maximum).map(|(table, _)| table)
    }
    fn build_with_peak(
        sources: Vec<SourceOwnership>,
        equivalents: Vec<EquivalentSource>,
        metadata_bytes: usize,
        maximum: Option<usize>,
    ) -> Result<(Self, usize), VerificationError> {
        Self::build_with_peak_and_work(
            sources,
            equivalents,
            metadata_bytes,
            maximum,
            0,
            &[],
            &mut index_work::Work { callback: None },
        )
    }
    fn build_with_peak_and_work<E: From<VerificationError>>(
        sources: Vec<SourceOwnership>,
        equivalents: Vec<EquivalentSource>,
        mut metadata_bytes: usize,
        maximum: Option<usize>,
        retained_workspace: usize,
        checked_imports: &[CheckedSourceModule<'_>],
        work: &mut index_work::Work<'_, E>,
    ) -> Result<(Self, usize), E> {
        fn excess<T>(
            values: &Vec<T>,
            count: usize,
            bytes: &mut usize,
            maximum: Option<usize>,
        ) -> Result<(), VerificationError> {
            if let Some(maximum) = maximum {
                add_bytes(
                    bytes,
                    values
                        .capacity()
                        .saturating_sub(count)
                        .saturating_mul(size_of::<T>()),
                    maximum,
                )?;
            }
            Ok(())
        }
        let verify = |error| E::from(row::include_workspace(error, retained_workspace));
        work.step(3)?;
        let first_import = sources
            .len()
            .checked_sub(checked_imports.len())
            .ok_or_else(|| err(V::InvalidResolvedSourceMapping))?;
        let mut snapshots = allocated(sources.len() + equivalents.len()).map_err(verify)?;
        excess(
            &snapshots,
            sources.len() + equivalents.len(),
            &mut metadata_bytes,
            maximum,
        )
        .map_err(verify)?;
        let mut modules = allocated(sources.len()).map_err(verify)?;
        excess(&modules, sources.len(), &mut metadata_bytes, maximum).map_err(verify)?;
        work.step(sources.len())?;
        let count = sources.iter().map(|s| s.declarations.len()).sum();
        let mut declarations = allocated(count).map_err(verify)?;
        excess(&declarations, count, &mut metadata_bytes, maximum).map_err(verify)?;
        for (source_index, source) in sources.iter().enumerate() {
            work.step(3)?;
            let anchor = source_anchor(source);
            snapshots.push(SnapshotIndex {
                file: source.snapshot.file(),
                revision: source.snapshot.revision(),
                source: source_index,
                equivalent: None,
            });
            modules.push(source_index);
            // Row composition copies this exact immutable checked suffix. Its
            // shared snapshot and copied digest retain the originating proof;
            // all raw/local records still require the complete hash walk.
            let digest_valid = if source_index >= first_import {
                row::checked_digest(source, checked_imports[source_index - first_import], work)?
            } else {
                digest_matches(source.snapshot.text().as_bytes(), &source.content_digest)
            };
            if !digest_valid {
                return Err(err(V::SourceContentDigestMismatch).at(anchor).into());
            }
            for declaration in 0..source.declarations.len() {
                work.step(1)?;
                declarations.push((source_index, declaration));
            }
        }
        if work.metered() {
            index_work::sort(&mut snapshots, |a, b| work.snapshot(a, b))?;
        } else {
            snapshots.sort_unstable_by_key(|row| (row.file, row.revision));
        }
        for pair in snapshots.windows(2) {
            if work.snapshot(&pair[0], &pair[1])?.is_eq() {
                return Err(err(V::DuplicateSourceOwnership)
                    .at(source_anchor(&sources[pair[1].source]))
                    .into());
            }
        }
        if work.metered() {
            index_work::sort(&mut modules, |a, b| -> Result<std::cmp::Ordering, E> {
                work.step(2)?;
                let order = work.owner(&sources[*a].module, &sources[*b].module)?;
                if order.is_eq() {
                    work.step(2)?;
                    Ok(a.cmp(b))
                } else {
                    Ok(order)
                }
            })?;
        } else {
            modules.sort_unstable_by(|a, b| {
                sources[*a]
                    .module
                    .cmp(&sources[*b].module)
                    .then_with(|| a.cmp(b))
            });
        }
        for pair in modules.windows(2) {
            work.step(2)?;
            if work
                .owner(&sources[pair[0]].module, &sources[pair[1]].module)?
                .is_eq()
            {
                return Err(err(V::DuplicateSourceModuleOwner)
                    .at(source_anchor(&sources[pair[1]]))
                    .into());
            }
        }
        let key = |&(source, declaration): &(usize, usize)| {
            &sources[source].declarations[declaration].key
        };
        if work.metered() {
            index_work::sort(&mut declarations, |a, b| -> Result<std::cmp::Ordering, E> {
                work.step(5)?;
                // Preflight joins every key to its source owner. Equal source
                // indices share that immutable component throughout this sort.
                let order = if a.0 == b.0 {
                    work.same_owner_key(key(a), key(b))?
                } else {
                    work.key(key(a), key(b))?
                };
                if order.is_eq() {
                    work.step(4)?;
                    Ok(a.cmp(b))
                } else {
                    Ok(order)
                }
            })?;
        } else {
            declarations.sort_unstable_by(|a, b| key(a).cmp(key(b)).then_with(|| a.cmp(b)));
        }
        for pair in declarations.windows(2) {
            work.step(5)?;
            let order = if pair[0].0 == pair[1].0 {
                work.same_owner_key(key(&pair[0]), key(&pair[1]))?
            } else {
                work.key(key(&pair[0]), key(&pair[1]))?
            };
            if order.is_eq() {
                let (source, declaration) = pair[1];
                return Err(err(V::DuplicateSourceDeclaration)
                    .at(sources[source].declarations[declaration].declaration_span)
                    .into());
            }
        }
        for (index, equivalent) in equivalents.iter().enumerate() {
            work.step(1)?;
            let anchor = equivalent
                .snapshot
                .span(0..0)
                .expect("retained source start");
            let reference = &equivalent.representative;
            // Search only representatives: equivalence chains cannot establish ownership.
            let position = if work.metered() {
                index_work::representative(&snapshots[..sources.len()], reference, &mut |n| {
                    work.step(n)
                })?
            } else {
                snapshots[..sources.len()]
                    .binary_search_by_key(&(reference.file, reference.revision), |row| {
                        (row.file, row.revision)
                    })
                    .ok()
            }
            .ok_or_else(|| err(V::InvalidEquivalentSource).at(anchor))?;
            work.step(2)?;
            let source_index = snapshots[position].source;
            let source = &sources[source_index];
            if !work
                .bytes(
                    reference.content_digest.as_bytes(),
                    source.content_digest.as_bytes(),
                )?
                .is_eq()
                || !work.owner(&equivalent.module, &source.module)?.is_eq()
                || !work
                    .bytes(
                        equivalent.snapshot.text().as_bytes(),
                        source.snapshot.text().as_bytes(),
                    )?
                    .is_eq()
            {
                return Err(err(V::InvalidEquivalentSource).at(anchor).into());
            }
            work.step(1)?;
            snapshots.push(SnapshotIndex {
                file: equivalent.snapshot.file(),
                revision: equivalent.snapshot.revision(),
                source: source_index,
                equivalent: Some(index),
            });
        }
        if work.metered() {
            index_work::sort(&mut snapshots, |a, b| work.snapshot(a, b))?;
        } else {
            snapshots.sort_unstable_by_key(|row| (row.file, row.revision));
        }
        for pair in snapshots.windows(2) {
            if work.snapshot(&pair[0], &pair[1])?.is_eq() {
                return Err(err(V::DuplicateSourceOwnership)
                    .at(source_anchor(&sources[pair[1].source]))
                    .into());
            }
        }
        let peak_metadata_bytes = metadata_bytes;
        let scratch = modules.capacity().saturating_mul(size_of::<usize>());
        drop(modules);
        if maximum.is_some() {
            metadata_bytes -= scratch;
        }
        Ok((
            Self {
                sources,
                equivalents,
                snapshots,
                declarations,
                metadata_bytes,
                example: None,
            },
            peak_metadata_bytes,
        ))
    }
    pub fn owner(&self, file: FileId, revision: RevisionId) -> Option<&ModuleIdentity> {
        Some(&self.sources[self.physical(file, revision)?.source].module)
    }
    pub fn declaration(&self, key: &SymbolKey) -> Option<CheckedSourceDeclaration<'_>> {
        let position = self
            .declarations
            .binary_search_by(|&(source, declaration)| {
                self.sources[source].declarations[declaration].key.cmp(key)
            })
            .ok()?;
        let (source, declaration) = self.declarations[position];
        let owner = &self.sources[source];
        let declaration = &owner.declarations[declaration];
        Some(CheckedSourceDeclaration {
            owner,
            declaration,
            snapshot: &owner.snapshot,
            span: declaration.declaration_span,
        })
    }
    pub fn declaration_at(
        &self,
        key: &SymbolKey,
        file: FileId,
        revision: RevisionId,
    ) -> Option<CheckedSourceDeclaration<'_>> {
        let mut declaration = self.declaration(key)?;
        let physical = self.physical(file, revision)?;
        if self.sources[physical.source].module != *declaration.owner() {
            return None;
        }
        declaration.snapshot = self.physical_snapshot(physical);
        declaration.span = declaration.snapshot.span(declaration.span.range()).ok()?;
        Some(declaration)
    }
    fn physical(&self, file: FileId, revision: RevisionId) -> Option<&SnapshotIndex> {
        let position = self
            .snapshots
            .binary_search_by_key(&(file, revision), |row| (row.file, row.revision))
            .ok()?;
        Some(&self.snapshots[position])
    }
    fn physical_snapshot(&self, row: &SnapshotIndex) -> &SourceSnapshot {
        match row.equivalent {
            None => &self.sources[row.source].snapshot,
            Some(index) => &self.equivalents[index].snapshot,
        }
    }
    pub fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    pub fn source_count(&self) -> usize {
        self.snapshots.len()
    }
    pub fn snapshot(&self, file: FileId, revision: RevisionId) -> Option<&SourceSnapshot> {
        Some(self.physical_snapshot(self.physical(file, revision)?))
    }
    pub fn declaration_count(&self) -> usize {
        self.declarations.len()
    }
    pub(crate) fn declaration_keys(&self) -> impl ExactSizeIterator<Item = &SymbolKey> + Clone {
        self.declarations
            .iter()
            .map(|&(source, declaration)| &self.sources[source].declarations[declaration].key)
    }
    pub(crate) fn same_originals(&self, other: &Self) -> bool {
        self.source_count() == other.source_count()
            && self.declaration_count() == other.declaration_count()
            && self.snapshots.iter().all(|row| {
                let source = self.physical_snapshot(row);
                other
                    .snapshot(row.file, row.revision)
                    .is_some_and(|original| {
                        source.name() == original.name()
                            && source.text() == original.text()
                            && self.owner(row.file, row.revision)
                                == other.owner(row.file, row.revision)
                    })
            })
            && self
                .declaration_keys()
                .zip(other.declaration_keys())
                .all(|(left, right)| {
                    left == right
                        && self.declaration(left).map(|d| d.declaration_span())
                            == other.declaration(right).map(|d| d.declaration_span())
                })
    }
    pub fn verify_function_origin<'a>(
        &'a self,
        origin: &'a SourceFunctionOrigin,
        function_span: Span,
        records: &[RecordType],
        variants: &[VariantType],
    ) -> Result<CheckedSourceFunctionOrigin<'a>, VerificationError> {
        let location = self
            .snapshot(origin.source.file, origin.source.revision)
            .filter(|snapshot| snapshot.slice(origin.declaration_span).is_ok())
            .map(|_| origin.declaration_span);
        let locate = |error: VerificationError| match location {
            Some(span) => error.at(span),
            None => error,
        };
        key_bytes(&origin.declaration).map_err(locate)?;
        let representative = self
            .declaration(&origin.declaration)
            .ok_or_else(|| locate(err(V::SourceFunctionDeclarationMissing)))?;
        let declaration = self
            .declaration_at(
                &origin.declaration,
                origin.source.file,
                origin.source.revision,
            )
            .ok_or_else(|| {
                err(V::SourceFunctionDeclarationMismatch).at(representative.declaration_span())
            })?;
        let at = |e: VerificationError| e.at(declaration.declaration_span());
        let callable = match origin.derivation {
            SourceDerivation::Body => {
                matches!(declaration.kind(), SymbolKind::Function | SymbolKind::Rule)
            }
            SourceDerivation::Lambda { .. } | SourceDerivation::SourceLowering { .. } => matches!(
                declaration.kind(),
                SymbolKind::Function | SymbolKind::Constant | SymbolKind::Rule
            ),
        };
        if !callable {
            return Err(at(err(V::SourceFunctionDeclarationMismatch)));
        }
        if origin.source.file != declaration.snapshot().file()
            || origin.source.revision != declaration.snapshot().revision()
            || origin.source.content_digest != declaration.content_digest()
            || origin.declaration_span != declaration.declaration_span()
        {
            return Err(at(err(V::SourceFunctionDeclarationMismatch)));
        }
        let range = function_span.range();
        let full = declaration.declaration_span().range();
        if range.is_empty()
            || declaration.snapshot().slice(function_span).is_err()
            || range.start < full.start
            || range.end > full.end
        {
            return Err(at(err(V::SourceFunctionDerivationMismatch)));
        }
        match origin.derivation {
            SourceDerivation::Body if function_span != declaration.declaration_span() => {
                return Err(at(err(V::SourceFunctionDerivationMismatch)));
            }
            SourceDerivation::Lambda { ordinal } | SourceDerivation::SourceLowering { ordinal }
                if ordinal >= MAX_FUNCTIONS =>
            {
                return Err(at(budget(
                    "source function derivation ordinals",
                    MAX_FUNCTIONS,
                    ordinal.saturating_add(1),
                )));
            }
            _ => {}
        }
        if origin.type_arguments.len() > MAX_PARAMETERS {
            return Err(at(budget(
                "source function type arguments",
                MAX_PARAMETERS,
                origin.type_arguments.len(),
            )));
        }
        if origin
            .type_arguments
            .iter()
            .any(|ty| !valid_data_type(*ty, records, variants))
        {
            return Err(at(err(V::SourceFunctionTypeArgumentInvalid)));
        }
        Ok(CheckedSourceFunctionOrigin {
            origin,
            declaration,
            function_span,
        })
    }
}

#[cfg(test)]
#[path = "source_ownership_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "source_ownership/resolved_tests.rs"]
mod resolved_tests;
