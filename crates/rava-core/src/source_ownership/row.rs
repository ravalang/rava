//! Ownership for one exact source row and borrowed completed dependency headers.
use super::*;
use rava_source::package_identity::{ContentModule, ContentSourceRow};

#[derive(Clone, Copy, Debug)]
pub struct CheckedSourceModule<'a> {
    source: &'a SourceOwnership,
}
impl<'a> CheckedSourceModule<'a> {
    pub fn owner(&self) -> &'a ModuleIdentity {
        &self.source.module
    }
    pub fn snapshot(&self) -> &'a SourceSnapshot {
        &self.source.snapshot
    }
    pub fn content_digest(&self) -> &'a str {
        &self.source.content_digest
    }
    pub fn declarations(&self) -> impl ExactSizeIterator<Item = CheckedSourceDeclaration<'a>> + 'a {
        let owner = self.source;
        owner
            .declarations
            .iter()
            .map(move |declaration| CheckedSourceDeclaration {
                owner,
                declaration,
                snapshot: &owner.snapshot,
                span: declaration.declaration_span,
            })
    }
}

#[derive(Debug)]
pub struct AdmittedRowOwnership {
    table: SourceOwnershipTable,
    metadata_bytes: usize,
    peak_metadata_bytes: usize,
}
impl AdmittedRowOwnership {
    pub fn table(&self) -> &SourceOwnershipTable {
        &self.table
    }
    pub fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    pub fn peak_metadata_bytes(&self) -> usize {
        self.peak_metadata_bytes
    }
    pub fn into_table(self) -> SourceOwnershipTable {
        self.table
    }
}

struct Ledger {
    used: usize,
    peak: usize,
    maximum: usize,
}
impl Ledger {
    fn add(&mut self, bytes: usize) -> Result<(), VerificationError> {
        add_bytes(&mut self.used, bytes, self.maximum)?;
        self.peak = self.peak.max(self.used);
        Ok(())
    }
    fn release(&mut self, bytes: usize) {
        self.used -= bytes;
    }
    fn vector<T>(&mut self, count: usize) -> Result<Vec<T>, VerificationError> {
        self.add(count.saturating_mul(size_of::<T>()))?;
        let value = allocated::<T>(count)?;
        self.add(
            value
                .capacity()
                .saturating_sub(count)
                .saturating_mul(size_of::<T>()),
        )?;
        Ok(value)
    }
    fn text<E: From<VerificationError>>(
        &mut self,
        text: &str,
        work: &mut index_work::Work<'_, E>,
    ) -> Result<String, E> {
        work.step(3)?;
        // The immutable source owns the input. Admit its complete physical
        // copy before reserving/writing the new destination backing.
        work.step(text.len())?;
        self.add(text.len())?;
        let mut value = String::new();
        value.try_reserve_exact(text.len()).map_err(|_| {
            budget(
                "source ownership allocation bytes",
                self.maximum,
                text.len(),
            )
        })?;
        self.add(value.capacity().saturating_sub(text.len()))?;
        value.push_str(text);
        Ok(value)
    }
    fn module<E: From<VerificationError>>(
        &mut self,
        module: &ModuleIdentity,
        work: &mut index_work::Work<'_, E>,
    ) -> Result<ModuleIdentity, E> {
        work.step(1)?;
        Ok(match module {
            ModuleIdentity::Local { instance, domain } => ModuleIdentity::Local {
                instance: self.text(instance, work)?,
                domain: self.text(domain, work)?,
            },
            ModuleIdentity::Standard {
                bundle_digest,
                domain,
            } => ModuleIdentity::Standard {
                bundle_digest: self.text(bundle_digest, work)?,
                domain: self.text(domain, work)?,
            },
            _ => return Err(err(V::InvalidResolvedSourceMapping).into()),
        })
    }
    fn source<E: From<VerificationError>>(
        &mut self,
        source: &SourceOwnership,
        work: &mut index_work::Work<'_, E>,
    ) -> Result<SourceOwnership, E> {
        work.step(9)?;
        // Source header is in the pre-admitted combined vector. Index storage is
        // reserved now and retained until the shared index builder materializes it.
        self.add(size_of::<SnapshotIndex>() + size_of::<usize>())?;
        self.add(
            source
                .declarations
                .len()
                .saturating_mul(size_of::<(usize, usize)>()),
        )?;
        let content_digest = self.text(&source.content_digest, work)?;
        let module = self.module(&source.module, work)?;
        work.step(3)?;
        let mut declarations = self.vector::<SourceDeclaration>(source.declarations.len())?;
        for declaration in &source.declarations {
            work.step(7)?;
            let owner = self.module(&declaration.key.module, work)?;
            work.step(3)?;
            let mut name = self.vector::<String>(declaration.key.name.len())?;
            for part in &declaration.key.name {
                work.step(1)?;
                name.push(self.text(part, work)?);
            }
            work.step(3)?;
            declarations.push(SourceDeclaration {
                key: SymbolKey {
                    module: owner,
                    kind: declaration.key.kind,
                    name,
                },
                kind: declaration.kind,
                declaration_span: declaration.declaration_span,
            });
        }
        work.step(3)?;
        Ok(SourceOwnership {
            snapshot: Arc::clone(&source.snapshot),
            content_digest,
            module,
            declarations,
        })
    }
}

// The table header already contains its final Vec headers. These name the
// simultaneously live constructor/copy headers and the stack hashing workspace.
const WORKSPACE: usize = size_of::<Ledger>()
    + 2 * size_of::<Vec<SourceOwnership>>()
    + size_of::<SourceOwnership>()
    + size_of::<SourceDeclaration>()
    + size_of::<SymbolKey>()
    + 2 * size_of::<ModuleIdentity>()
    + size_of::<Vec<String>>()
    + size_of::<String>()
    + size_of::<(
        &[CheckedSourceModule<'_>],
        CheckedSourceModule<'_>,
        &SourceOwnership,
        [usize; 2],
    )>()
    + size_of::<Sha256>();
const WRAPPER: usize = size_of::<AdmittedRowOwnership>() - size_of::<SourceOwnershipTable>();

// The existing workspace owns copied source/key/module/string values. These
// are the additional simultaneous cursor/input/control and generic failure
// layouts while the private source -> module -> text copy calls are nested.
fn copy_workspace<E>() -> usize {
    size_of::<(
        [&mut index_work::Work<'_, E>; 4],
        &mut Ledger,
        [&SourceOwnership; 2],
        [&str; 2],
        std::slice::Iter<'_, SourceDeclaration>,
        std::slice::Iter<'_, String>,
        [usize; 8],
    )>() + size_of::<Result<SourceOwnership, E>>().saturating_sub(size_of::<SourceOwnership>())
        + size_of::<Result<ModuleIdentity, E>>().saturating_sub(size_of::<ModuleIdentity>())
        + size_of::<Result<String, E>>().saturating_sub(size_of::<String>())
}

// Inner table phases receive the remaining metadata allowance. Restore the
// simultaneously retained row workspace in their byte-limit observations.
pub(super) fn include_workspace(
    mut error: VerificationError,
    retained: usize,
) -> VerificationError {
    if let Some((resource, maximum, observed)) = &mut error.1.budget
        && resource == "source ownership metadata bytes"
    {
        *maximum = maximum.saturating_add(retained);
        *observed = observed.saturating_add(retained);
    }
    error
}

fn mapping(source: &SourceOwnership) -> VerificationError {
    err(V::InvalidResolvedSourceMapping).at(source_anchor(source))
}
fn matches(source: &SourceOwnership, candidate: &ContentModule) -> bool {
    resolved::compare_module(&source.module, candidate.module()).is_eq()
        && candidate.length() == source.snapshot.text().len() as u64
        && candidate.digest().as_str() == source.content_digest
}
fn standard(view: CheckedSourceModule<'_>, row: &ContentSourceRow<'_>) -> Option<usize> {
    let source = view.source;
    let ModuleIdentity::Standard {
        bundle_digest,
        domain,
    } = &source.module
    else {
        return None;
    };
    if bundle_digest != rava_stdlib::BUNDLE_DIGEST
        || row
            .semantic_context()
            .standard_bundle_digest
            .as_ref()
            .map(|v| v.as_str())
            != Some(bundle_digest.as_str())
    {
        return None;
    }
    let payload = rava_stdlib::PAYLOAD_FILES.iter().find(|file| {
        file.path.strip_suffix(".rava").is_some_and(|path| {
            domain
                .bytes()
                .map(|c| if c == b'.' { b'/' } else { c })
                .eq(path.bytes())
        })
    })?;
    // This sealed view already binds the digest to the immutable snapshot.
    // Exact compiled payload equality retains its bundle content authority.
    (payload.bytes == source.snapshot.text().as_bytes()).then_some(payload.bytes.len())
}

pub(super) fn checked_digest<E>(
    source: &SourceOwnership,
    checked: CheckedSourceModule<'_>,
    work: &mut index_work::Work<'_, E>,
) -> Result<bool, E> {
    work.step(6)?;
    if !std::ptr::eq(source.snapshot.as_ref(), checked.snapshot()) {
        return Ok(false);
    }
    Ok(work
        .bytes(
            source.content_digest.as_bytes(),
            checked.content_digest().as_bytes(),
        )?
        .is_eq())
}

fn validate(
    sources: &[SourceOwnership],
    row: &ContentSourceRow<'_>,
    imported: &[CheckedSourceModule<'_>],
) -> Result<(), VerificationError> {
    if sources.len() != row.sources().count() {
        return Err(err(V::InvalidResolvedSourceMapping));
    }
    for (index, source) in sources.iter().enumerate() {
        if !matches!(&source.module, ModuleIdentity::Local { instance, .. } if instance == row.instance().as_str())
            || !row.sources().any(|candidate| matches(source, candidate))
            || sources[..index]
                .iter()
                .any(|other| other.module == source.module)
            || !digest_matches(source.snapshot.text().as_bytes(), &source.content_digest)
        {
            return Err(mapping(source));
        }
    }
    let mut standard_count = 0;
    let mut standard_bytes = 0usize;
    let mut local_count = sources.len();
    for (index, view) in imported.iter().enumerate() {
        let source = view.source;
        if index > 0 && imported[index - 1].owner() >= view.owner()
            || sources.iter().any(|local| local.module == source.module)
        {
            return Err(mapping(source));
        }
        match &source.module {
            ModuleIdentity::Local { .. } => {
                local_count += 1;
                if !row
                    .declared_sources()
                    .iter()
                    .any(|candidate| matches(source, candidate))
                {
                    return Err(mapping(source));
                }
            }
            ModuleIdentity::Standard { .. } => {
                standard_count += 1;
                standard_bytes = standard_bytes
                    .saturating_add(standard(*view, row).ok_or_else(|| mapping(source))?);
            }
            _ => return Err(mapping(source)),
        }
        if local_count > 256 || standard_count > 64 || standard_bytes > 4 * 1024 * 1024 {
            return Err(mapping(source));
        }
    }
    Ok(())
}

impl SourceOwnershipTable {
    pub fn module(&self, owner: &ModuleIdentity) -> Option<CheckedSourceModule<'_>> {
        self.sources
            .iter()
            .find(|source| &source.module == owner)
            .map(|source| CheckedSourceModule { source })
    }
    /// Queries the same original representative as `module`, admitting each visit.
    pub fn module_with_work<'a, E>(
        &'a self,
        owner: &ModuleIdentity,
        charge: &mut impl FnMut(usize) -> Result<(), E>,
    ) -> Result<Option<CheckedSourceModule<'a>>, E> {
        Ok(super::query::module_source_with_work(self, owner, charge)?
            .map(|source| CheckedSourceModule { source }))
    }
    pub fn new_row_with_metadata_limit(
        sources: Vec<SourceOwnership>,
        equivalents: Vec<EquivalentSource>,
        row: &ContentSourceRow<'_>,
        imported: &[CheckedSourceModule<'_>],
        maximum: usize,
    ) -> Result<AdmittedRowOwnership, VerificationError> {
        Self::admit_row_with_work(
            sources,
            equivalents,
            row,
            imported,
            maximum,
            index_work::Work { callback: None },
        )
    }
    /// Build the exact row ownership indexes on the caller's shared work cursor.
    pub fn new_row_with_metadata_limit_and_work<E: From<VerificationError>>(
        sources: Vec<SourceOwnership>,
        equivalents: Vec<EquivalentSource>,
        row: &ContentSourceRow<'_>,
        imported: &[CheckedSourceModule<'_>],
        maximum: usize,
        work: &mut impl FnMut(usize) -> Result<(), E>,
    ) -> Result<AdmittedRowOwnership, E> {
        Self::admit_row_with_work(
            sources,
            equivalents,
            row,
            imported,
            maximum,
            index_work::Work {
                callback: Some(work),
            },
        )
    }
    fn admit_row_with_work<E: From<VerificationError>>(
        mut sources: Vec<SourceOwnership>,
        equivalents: Vec<EquivalentSource>,
        row: &ContentSourceRow<'_>,
        imported: &[CheckedSourceModule<'_>],
        maximum: usize,
        mut work: index_work::Work<'_, E>,
    ) -> Result<AdmittedRowOwnership, E> {
        let workspace = WORKSPACE
            + copy_workspace::<E>()
            + size_of::<Result<bool, E>>()
            + if work.metered() {
                index_work::workspace::<E>()
            } else {
                0
            };
        let maximum = maximum.min(resolved::PACKAGE_BYTES).min(MAX_SCHEMA_BYTES);
        let count = sources.len().saturating_add(imported.len());
        if sources.len() > 256 {
            return Err(budget("row local source modules", 256, sources.len()).into());
        }
        if count > 320 {
            return Err(budget("row source modules", 320, count).into());
        }
        let facts = imported.iter().fold(
            sources.len().saturating_add(equivalents.len()),
            |count, view| {
                count
                    .saturating_add(1)
                    .saturating_add(view.source.declarations.len())
            },
        );
        let facts = sources.iter().fold(facts, |count, source| {
            count.saturating_add(source.declarations.len())
        });
        if facts > MAX_SEMANTIC_FACTS {
            return Err(budget("source ownership facts", MAX_SEMANTIC_FACTS, facts).into());
        }
        let mut ledger = Ledger {
            used: 0,
            peak: 0,
            maximum,
        };
        ledger.add(workspace + WRAPPER)?;
        let original = preflight(
            &sources,
            &equivalents,
            (sources.capacity(), equivalents.capacity()),
            MAX_SEMANTIC_FACTS,
            maximum - ledger.used,
            true,
        )
        .map_err(|error| include_workspace(error, ledger.used))?;
        ledger.add(original)?;
        validate(&sources, row, imported)?;
        let mut combined = ledger.vector::<SourceOwnership>(count)?;
        let original_storage = sources
            .capacity()
            .saturating_mul(size_of::<SourceOwnership>());
        combined.append(&mut sources);
        drop(sources);
        ledger.release(original_storage);
        for view in imported {
            combined.push(ledger.source(view.source, &mut work)?);
        }
        let projected = ledger.used - workspace - WRAPPER;
        let (table, table_peak) = Self::build_with_peak_and_work(
            combined,
            equivalents,
            projected,
            Some(maximum - workspace - WRAPPER),
            workspace + WRAPPER,
            imported,
            &mut work,
        )?;
        ledger.peak = ledger.peak.max(table_peak + workspace + WRAPPER);
        let metadata_bytes = table.metadata_bytes + WRAPPER;
        Ok(AdmittedRowOwnership {
            table,
            metadata_bytes,
            peak_metadata_bytes: ledger.peak,
        })
    }
}

#[cfg(test)]
#[path = "row_tests.rs"]
mod tests;
