//! One generated public-consumer source beside unchanged checked input owners.
use super::*;

const EXAMPLE_BYTES: usize = 65_536;
const NONSTANDARD_MODULES: usize = 256;

/// Proof of the exact generated source and entry admitted with this table.
#[derive(Clone, Copy, Debug)]
pub struct CheckedExampleSource<'a> {
    source: &'a SourceOwnership,
    entry: &'a SourceDeclaration,
}
impl<'a> CheckedExampleSource<'a> {
    pub fn source(self) -> &'a SourceSnapshot {
        &self.source.snapshot
    }
    pub fn owner(self) -> &'a ModuleIdentity {
        &self.source.module
    }
    pub fn content_digest(self) -> &'a str {
        &self.source.content_digest
    }
    pub fn entry(self) -> &'a SymbolKey {
        &self.entry.key
    }
    pub fn entry_span(self) -> Span {
        self.entry.declaration_span
    }
}

fn domain(owner: &ModuleIdentity) -> Option<&str> {
    match owner {
        ModuleIdentity::Project { domain }
        | ModuleIdentity::Local { domain, .. }
        | ModuleIdentity::Published { domain, .. }
        | ModuleIdentity::Standard { domain, .. } => Some(domain),
        ModuleIdentity::Standalone { domain } => domain.as_deref(),
        ModuleIdentity::Core { .. } => None,
    }
}

impl SourceOwnershipTable {
    /// Independently authenticate the base graph, then admit one generated source.
    /// The remaining allowance covers both input vectors during their transfer.
    pub fn new_resolved_with_example(
        sources: Vec<SourceOwnership>,
        equivalents: Vec<EquivalentSource>,
        inputs: ResolvedSourceInputs,
        generated: SourceOwnership,
        maximum: usize,
    ) -> Result<Self, VerificationError> {
        Self::with_example(sources, equivalents, Some(inputs), None, generated, maximum)
    }

    /// Admit a configured standalone and its captured Standard modules before the
    /// generated public consumer, preserving the original null package graph.
    pub fn new_standalone_with_example(
        sources: Vec<SourceOwnership>,
        generated: SourceOwnership,
        maximum: usize,
    ) -> Result<Self, VerificationError> {
        let standalone = sources
            .iter()
            .filter(|s| matches!(s.module, ModuleIdentity::Standalone { .. }))
            .count();
        if standalone != 1
            || sources.iter().any(|s| {
                !matches!(
                    s.module,
                    ModuleIdentity::Standalone { .. } | ModuleIdentity::Standard { .. }
                )
            })
        {
            return Err(err(V::InvalidSourceOwner).at(source_anchor(&generated)));
        }
        Self::with_example(sources, Vec::new(), None, None, generated, maximum)
    }

    pub fn new_selected_with_example(
        sources: Vec<SourceOwnership>,
        equivalents: Vec<EquivalentSource>,
        selection: &rava_source::package_identity::CheckedContentSelection<'_>,
        source_modules: &[AdmittedSourceModule],
        generated: SourceOwnership,
        maximum: usize,
    ) -> Result<Self, VerificationError> {
        Self::with_example(
            sources,
            equivalents,
            None,
            Some((selection, source_modules)),
            generated,
            maximum,
        )
    }

    fn with_example(
        sources: Vec<SourceOwnership>,
        equivalents: Vec<EquivalentSource>,
        inputs: Option<ResolvedSourceInputs>,
        selected: Option<(
            &rava_source::package_identity::CheckedContentSelection<'_>,
            &[AdmittedSourceModule],
        )>,
        generated: SourceOwnership,
        maximum: usize,
    ) -> Result<Self, VerificationError> {
        let maximum = maximum.min(resolved::PACKAGE_BYTES);
        let table_maximum = maximum.min(MAX_SCHEMA_BYTES);
        let at = |failure: VerificationError| failure.at(source_anchor(&generated));
        let ModuleIdentity::Standalone { domain: Some(name) } = &generated.module else {
            return Err(at(err(V::InvalidSourceOwner)));
        };
        if sources
            .iter()
            .any(|source| domain(&source.module) == Some(name))
        {
            return Err(at(err(V::DuplicateSourceModuleOwner)));
        }
        if generated.snapshot.text().len() > EXAMPLE_BYTES {
            return Err(at(budget(
                "generated example source bytes",
                EXAMPLE_BYTES,
                generated.snapshot.text().len(),
            )));
        }
        let count = sources
            .iter()
            .filter(|source| !matches!(source.module, ModuleIdentity::Standard { .. }))
            .count()
            + 1;
        if count > NONSTANDARD_MODULES {
            return Err(at(budget(
                "generated example nonstandard modules",
                NONSTANDARD_MODULES,
                count,
            )));
        }
        let mut entries = generated
            .declarations
            .iter()
            .enumerate()
            .filter(|(_, declaration)| {
                declaration.kind == SymbolKind::Function
                    && declaration.key.name.len() == 1
                    && declaration.key.name[0] == "main"
            });
        let entry = entries
            .next()
            .map(|(index, _)| index)
            .ok_or_else(|| at(err(V::SourceFunctionDeclarationMissing)))?;
        if entries.next().is_some() {
            return Err(at(err(V::DuplicateSourceDeclaration)));
        }
        // The original assertions and equivalences retain resolved-only validation.
        let base = preflight(
            &sources,
            &equivalents,
            (sources.capacity(), equivalents.capacity()),
            MAX_SEMANTIC_FACTS,
            table_maximum,
            inputs.is_some() || selected.is_some(),
        )?;
        let extra = preflight(
            std::slice::from_ref(&generated),
            &[],
            (0, 0),
            MAX_SEMANTIC_FACTS,
            table_maximum,
            false,
        )?;
        let facts = sources
            .iter()
            .map(|source| source.declarations.len() + 1)
            .sum::<usize>()
            .saturating_add(equivalents.len())
            .saturating_add(generated.declarations.len() + 1);
        if facts > MAX_SEMANTIC_FACTS {
            return Err(at(budget(
                "source ownership facts",
                MAX_SEMANTIC_FACTS,
                facts,
            )));
        }
        // Replace the old source vector with one exact-capacity combined vector.
        // The two headers describe the same final table; retained declaration/index
        // storage is otherwise additive. The old source allocation stays live until
        // the move finishes and is included in the construction peak below.
        let old_storage = sources
            .capacity()
            .saturating_mul(size_of::<SourceOwnership>());
        let new_storage = (sources.len() + 1).saturating_mul(size_of::<SourceOwnership>());
        let mut retained = base - old_storage;
        add_bytes(
            &mut retained,
            extra - size_of::<SourceOwnershipTable>(),
            table_maximum,
        )?;
        add_bytes(&mut retained, new_storage, table_maximum)?;
        let mut peak = retained;
        add_bytes(&mut peak, old_storage, maximum)?;
        if let Some((selection, assertions)) = selected {
            super::selected::admit(&sources, selection, assertions)?;
        }
        if let Some(inputs) = inputs {
            resolved::admit(&sources, inputs, peak, maximum)?;
        }
        let generated_index = sources.len();
        let mut combined = allocated(sources.len() + 1)?;
        if selected.is_some() {
            let excess = combined
                .capacity()
                .saturating_sub(sources.len() + 1)
                .saturating_mul(size_of::<SourceOwnership>());
            add_bytes(&mut peak, excess, maximum)?;
            add_bytes(&mut retained, excess, table_maximum)?;
        }
        combined.extend(sources);
        combined.push(generated);
        let mut table = Self::build_with_limit(
            combined,
            equivalents,
            retained,
            selected.is_some().then_some(table_maximum),
        )?;
        table.example = Some((generated_index, entry));
        Ok(table)
    }

    pub fn example(&self) -> Option<CheckedExampleSource<'_>> {
        let (source, entry) = self.example?;
        let source = &self.sources[source];
        Some(CheckedExampleSource {
            source,
            entry: &source.declarations[entry],
        })
    }
}
