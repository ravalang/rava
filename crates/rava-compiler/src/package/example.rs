//! A generated public consumer borrows the selected inputs and retains one source.
use super::*;
use rava_core::source_ownership::SourceOwnershipTable;
use rava_source::identity::{SymbolKey, SymbolKind};
use std::mem::size_of;

const EXAMPLE_BYTES: usize = 65_536;

/// A snapshot computed from this exact retained Package, through the shared
/// canonical Inputs projection also consumed by tooling exports.
pub struct CheckedAnalysisBinding<'a> {
    base: &'a Package,
    version: u64,
    snapshot: String,
}
impl CheckedAnalysisBinding<'_> {
    pub fn version(&self) -> u64 {
        self.version
    }
    pub fn snapshot(&self) -> &str {
        &self.snapshot
    }
    /// Newly retained binding storage, excluding its borrowed Package.
    pub fn metadata_bytes(&self) -> usize {
        size_of::<Self>() + self.snapshot.capacity()
    }
}

pub struct PreparedExample<'a> {
    pub(super) base: &'a Package,
    pub(super) unit: ModuleUnit,
    pub(super) imports: Arc<Vec<local::CheckedImport>>,
    entry: SymbolKey,
    pub(super) metadata_bytes: usize,
}

pub struct CheckedExample<'a> {
    base: &'a Package,
    test: Result<crate::metadata::CheckedTest, Diagnostic>,
    owners: Arc<SourceOwnershipTable>,
    metadata_bytes: usize,
}
impl CheckedExample<'_> {
    /// Newly retained test and ownership storage, excluding Package and preparation.
    pub fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    pub fn test(&self) -> &Result<crate::metadata::CheckedTest, Diagnostic> {
        &self.test
    }
}

/// Public diagnostic identities for one checked attachment and its retained base.
/// All owners and declarations come from independent core source admission.
pub struct CheckedExampleEvidenceContext {
    owners: Arc<SourceOwnershipTable>,
    graph: Option<Arc<CheckedSourceGraph>>,
    base_metadata_bytes: usize,
    base_snapshot: String,
    analysis_snapshot: String,
}
impl CheckedExampleEvidenceContext {
    pub fn base_snapshot(&self) -> &str {
        &self.base_snapshot
    }
    pub fn analysis_snapshot(&self) -> &str {
        &self.analysis_snapshot
    }
    pub fn generated_owner(&self) -> &ModuleIdentity {
        self.owners.example().expect("checked attachment").owner()
    }
    pub fn entry(&self) -> &SymbolKey {
        self.owners.example().expect("checked attachment").entry()
    }
    pub fn generated_source(&self) -> &SourceSnapshot {
        self.owners.example().expect("checked attachment").source()
    }
    pub fn source_digest(&self) -> &str {
        self.owners
            .example()
            .expect("checked attachment")
            .content_digest()
    }
    /// Total retained metadata, including the shared base graph and source table.
    /// Generated text remains under its separate 64 KiB source allowance.
    pub fn metadata_bytes(&self) -> usize {
        self.base_metadata_bytes
            + local::snapshot_metadata(self.generated_source())
            + size_of::<[usize; 8]>()
            + self.additional_metadata_bytes()
    }
    /// Owned context and table storage; excludes the shared Package and generated snapshot.
    pub fn additional_metadata_bytes(&self) -> usize {
        size_of::<Self>()
            + self.base_snapshot.capacity()
            + self.analysis_snapshot.capacity()
            + self.owners.metadata_bytes()
            + 2 * size_of::<usize>()
    }
    fn snapshot(&self, value: Option<&str>) -> Result<(), rava_source::identity::IdentityError> {
        if value.is_some_and(|value| value != self.analysis_snapshot) {
            return Err(rava_source::identity::IdentityError::Encoding);
        }
        Ok(())
    }
    pub fn check_key(&self, key: &SymbolKey) -> Result<(), rava_source::identity::IdentityError> {
        use rava_source::identity::{IdentityError, IdentityWireContext};
        key.field_bytes(16_384)?;
        if let ModuleIdentity::Core { catalog_digest } = &key.module {
            return (catalog_digest == rava_stdlib::CORE_CATALOG_DIGEST)
                .then_some(())
                .ok_or(IdentityError::Encoding);
        }
        if &key.module != self.generated_owner() {
            IdentityWireContext::resolved_v2(self.graph.as_ref().map(|g| g.instances()))?
                .check_module(&key.module)?;
        }
        self.owners
            .declaration(key)
            .map(|_| ())
            .ok_or(IdentityError::Encoding)
    }
    pub fn check_type(
        &self,
        ty: &rava_source::identity::InlineType,
    ) -> Result<(), rava_source::identity::IdentityError> {
        ty.field_bytes(16_384)?;
        fn visit(
            context: &CheckedExampleEvidenceContext,
            ty: &rava_source::identity::InlineType,
        ) -> Result<(), rava_source::identity::IdentityError> {
            use rava_source::identity::InlineType;
            match ty {
                InlineType::Named {
                    declaration,
                    arguments,
                    ..
                } => {
                    context.check_key(declaration)?;
                    for argument in arguments {
                        visit(context, argument)?;
                    }
                }
                InlineType::Parameter { owner, .. } => context.check_key(owner)?,
                InlineType::Function {
                    parameters, result, ..
                } => {
                    for parameter in parameters {
                        visit(context, &parameter.ty)?;
                    }
                    visit(context, result)?;
                }
                InlineType::Validated { value, rule, .. } => {
                    visit(context, value)?;
                    context.check_key(rule)?;
                }
                InlineType::Opaque { .. } => {}
            }
            Ok(())
        }
        visit(self, ty)
    }
    pub fn check_public_type(
        &self,
        identity: &rava_source::identity::PublicTypeIdentity,
    ) -> Result<(), rava_source::identity::IdentityError> {
        identity.field_bytes(16_384)?;
        self.snapshot(identity.snapshot.as_deref())?;
        self.check_type(&identity.form)
    }
    pub fn check_public_case(
        &self,
        identity: &rava_source::identity::PublicCaseIdentity,
    ) -> Result<(), rava_source::identity::IdentityError> {
        identity.field_bytes(16_384)?;
        self.snapshot(identity.snapshot.as_deref())?;
        self.check_key(&identity.key)
    }
    pub fn check_public_operation(
        &self,
        identity: &rava_source::identity::PublicOperationIdentity,
    ) -> Result<(), rava_source::identity::IdentityError> {
        identity.field_bytes(16_384)?;
        self.snapshot(identity.snapshot.as_deref())?;
        self.check_key(&identity.key)
    }
}

fn failure(source: &SourceSnapshot, detail: &str) -> Diagnostic {
    let at = source.span(0..0).expect("retained source start");
    let mut explanation = Explanation::new(Reason::MetadataReference);
    explanation.fact(
        FactValue::Source {
            name: source.name().into(),
            byte_offset: Some(at.range().start),
            byte_length: Some(at.range().len()),
        },
        Some(at),
    );
    explanation.fact(
        FactValue::Requirement {
            rule: "Design 59".into(),
            detail: detail.into(),
        },
        Some(at),
    );
    Diagnostic::at("E_METADATA", "R068", detail, at).explained(explanation)
}
fn text(value: &str, source: &SourceSnapshot) -> Result<String, Diagnostic> {
    let mut result = String::new();
    result
        .try_reserve_exact(value.len())
        .map_err(|_| failure(source, "The example metadata could not be allocated."))?;
    result.push_str(value);
    Ok(result)
}

fn analysis_digest(bytes: &[u8], source: &SourceSnapshot) -> Result<String, Diagnostic> {
    use sha2::Digest as _;
    use std::fmt::Write as _;
    let mut result = String::new();
    result.try_reserve_exact(64).map_err(|_| {
        failure(
            source,
            "The example analysis identity could not be allocated.",
        )
    })?;
    for byte in sha2::Sha256::digest(bytes) {
        write!(&mut result, "{byte:02x}").expect("writing into an admitted String");
    }
    Ok(result)
}

impl Package {
    pub fn checked_analysis_binding(
        &self,
        version: u64,
    ) -> Result<CheckedAnalysisBinding<'_>, Vec<Diagnostic>> {
        self.checked_analysis_binding_with_retained(version, 0)
    }
    pub fn checked_analysis_binding_with_retained(
        &self,
        version: u64,
        extra: usize,
    ) -> Result<CheckedAnalysisBinding<'_>, Vec<Diagnostic>> {
        let extra = extra.saturating_add(size_of::<CheckedAnalysisBinding>());
        let checked = crate::metadata::checked_package_with_retained(
            self,
            crate::metadata::View::Local,
            extra,
        )?;
        let retained = self
            .metadata_bytes()
            .saturating_add(extra)
            .saturating_add(checked.metadata_bytes());
        let inputs =
            crate::metadata::canonical_inputs_with_retained(checked.checked(), version, retained)
                .map_err(|e| vec![e])?;
        let (document, snapshot, _) = inputs.into_document_parts();
        drop(document);
        Ok(CheckedAnalysisBinding {
            base: self,
            version,
            snapshot,
        })
    }

    pub fn prepare_example(
        &self,
        source: Arc<SourceSnapshot>,
    ) -> Result<PreparedExample<'_>, Vec<Diagnostic>> {
        self.prepare_example_with_retained(source, 0)
    }
    pub fn prepare_example_with_retained(
        &self,
        source: Arc<SourceSnapshot>,
        extra: usize,
    ) -> Result<PreparedExample<'_>, Vec<Diagnostic>> {
        let reject = |detail| vec![failure(&source, detail)];
        if self.resolved_sources.is_none() && self.configuration.is_none() {
            return Err(reject(
                "This attachment requires a configured standalone or checked package.",
            ));
        }
        let mut budget = example_budget(self, &source, extra).map_err(|e| vec![e])?;
        budget
            .reserve(local::snapshot_metadata(&source))
            .map_err(|e| vec![e])?;
        if source.text().len() > EXAMPLE_BYTES {
            return Err(reject(
                "A documentation example may contain at most 65,536 source bytes.",
            ));
        }
        if self
            .modules
            .values()
            .filter(|unit| !matches!(unit.owner(), ModuleIdentity::Standard { .. }))
            .count()
            >= MAX_MODULES
        {
            return Err(reject(
                "This example would exceed the 256 nonstandard module limit.",
            ));
        }
        if self.modules.values().any(|unit| {
            unit.source.file() == source.file() && unit.source.revision() == source.revision()
        }) {
            return Err(reject(
                "The generated example needs its own original source snapshot.",
            ));
        }
        let parsed = ast::parse_recovering(&source);
        if !parsed.diagnostics.is_empty() {
            return Err(parsed.diagnostics);
        }
        let domain = parsed.module.domain.as_deref().ok_or_else(|| {
            reject("An executable documentation example needs an explicit domain.")
        })?;
        if self.modules.values().any(|unit| unit.domain == domain) {
            return Err(reject(
                "The example domain already belongs to a selected module.",
            ));
        }
        if parsed
            .module
            .functions
            .iter()
            .filter(|function| function.name == "main")
            .count()
            != 1
        {
            return Err(reject(
                "An executable documentation example needs exactly one main function.",
            ));
        }
        // AST storage retains the parser/compiler bounds; the shared ledger covers
        // this wrapper, source identity, routes and the later linker/owner tables.
        let metadata_bytes = size_of::<PreparedExample>()
            + size_of::<Vec<local::CheckedImport>>()
            + local::snapshot_metadata(&source)
            + 10 * size_of::<usize>()
            + 3 * domain.len()
            + size_of::<String>()
            + 4
            + source.name().len();
        budget
            .reserve(metadata_bytes - local::snapshot_metadata(&source))
            .map_err(|e| vec![e])?;
        let retained = budget.used();
        let owner = ModuleIdentity::Standalone {
            domain: Some(text(domain, &source).map_err(|e| vec![e])?),
        };
        let mut name = Vec::new();
        name.try_reserve_exact(1)
            .map_err(|_| reject("The example entry could not be allocated."))?;
        name.push(text("main", &source).map_err(|e| vec![e])?);
        let entry = SymbolKey {
            module: ModuleIdentity::Standalone {
                domain: Some(text(domain, &source).map_err(|e| vec![e])?),
            },
            kind: SymbolKind::Function,
            name,
        };
        let (imports, import_bytes) = match self.resolved_sources.as_ref() {
            Some(graph) => {
                local::check_example_imports(graph, &source, &owner, &parsed.module, retained)
            }
            None => local::check_standalone_example_imports(
                self,
                &source,
                &owner,
                &parsed.module,
                retained,
            ),
        }
        .map_err(|e| vec![e])?;
        let unit = ModuleUnit {
            domain: text(domain, &source).map_err(|e| vec![e])?,
            path: text(source.name(), &source).map_err(|e| vec![e])?,
            source,
            complete: parsed.complete().cloned(),
            ast: parsed.module,
            origin: ModuleOrigin::Resolved,
            owner,
            role: SourceRole::Application,
        };
        Ok(PreparedExample {
            base: self,
            unit,
            imports: Arc::new(imports),
            entry,
            metadata_bytes: metadata_bytes + import_bytes,
        })
    }
}

impl<'a> PreparedExample<'a> {
    /// Newly retained preparation storage, including its generated snapshot.
    pub fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    pub fn source(&self) -> &Arc<SourceSnapshot> {
        &self.unit.source
    }
    pub fn entry(&self) -> &SymbolKey {
        &self.entry
    }
    pub fn evidence_context(
        &self,
        binding: &CheckedAnalysisBinding<'_>,
        checked: &CheckedExample<'_>,
    ) -> Result<CheckedExampleEvidenceContext, Diagnostic> {
        self.evidence_context_with_retained(binding, checked, 0)
    }
    pub fn evidence_context_with_retained(
        &self,
        binding: &CheckedAnalysisBinding<'_>,
        checked: &CheckedExample<'_>,
        extra: usize,
    ) -> Result<CheckedExampleEvidenceContext, Diagnostic> {
        if !std::ptr::eq(binding.base, self.base)
            || !std::ptr::eq(checked.base, self.base)
            || binding.version != 3
        {
            return Err(failure(
                self.source(),
                "The example and export must share the same checked package.",
            ));
        }
        let generated = checked.owners.example().ok_or_else(|| {
            failure(
                self.source(),
                "The checked generated source is unavailable.",
            )
        })?;
        if generated.entry() != &self.entry
            || generated.source().file() != self.source().file()
            || generated.source().revision() != self.source().revision()
            || generated.source().text() != self.source().text()
        {
            return Err(failure(
                self.source(),
                "The checked example differs from this generated snapshot.",
            ));
        }
        let retained = extra
            .saturating_add(self.metadata_bytes())
            .saturating_add(binding.metadata_bytes())
            .saturating_add(checked.metadata_bytes());
        let mut budget = example_budget(self.base, self.source(), retained)?;
        // The envelope has two bounded digests. Four KiB covers its JSON tree,
        // canonical writer overlap, context header and both retained strings.
        budget.reserve(4096)?;
        let envelope = serde_json::json!({
            "schema":"rava.documentation-example-analysis", "version":1,
            "value":{"base_snapshot":binding.snapshot(),"source_digest":generated.content_digest()}
        });
        let bytes = rava_source::canonical::encode(&envelope, 1024).map_err(|_| {
            failure(
                self.source(),
                "The example analysis identity could not be encoded.",
            )
        })?;
        Ok(CheckedExampleEvidenceContext {
            owners: checked.owners.clone(),
            graph: self.base.resolved_sources.clone(),
            base_metadata_bytes: self.base.metadata_bytes(),
            base_snapshot: text(binding.snapshot(), self.source())?,
            analysis_snapshot: analysis_digest(&bytes, self.source())?,
        })
    }
    pub fn check(&self) -> Result<CheckedExample<'a>, Vec<Diagnostic>> {
        self.check_with_retained(0)
    }
    pub fn check_with_retained(&self, extra: usize) -> Result<CheckedExample<'a>, Vec<Diagnostic>> {
        let (module, calls) = self
            .base
            .linked_with_example_retained(self, extra)
            .map_err(|e| vec![e])?;
        let baseline = extra.saturating_add(self.metadata_bytes());
        let mut budget = example_budget(self.base, self.source(), baseline).map_err(|e| vec![e])?;
        let calls_bytes = calls_metadata(&calls);
        budget
            .reserve(calls_bytes + size_of::<CheckedExample>())
            .map_err(|e| vec![e])?;
        if let Some(presentation) = &calls.presentation {
            budget.attach_presentation(presentation);
        }
        let before = budget.used();
        let test = crate::elaboration::export::checked_example_with_budget(
            module,
            &calls,
            &self.entry,
            &mut budget,
        )?;
        budget.synchronize_presentation().map_err(|e| vec![e])?;
        let growth = budget
            .used()
            .saturating_sub(before)
            .saturating_sub(calls_metadata(&calls).saturating_sub(calls_bytes));
        let owners = calls
            .source_ownership
            .as_ref()
            .ok_or_else(|| {
                vec![failure(
                    self.source(),
                    "The example ownership table is unavailable.",
                )]
            })?
            .as_ref()
            .map_err(|e| vec![e.clone()])?
            .clone();
        let metadata_bytes =
            size_of::<CheckedExample>() + growth + owners.metadata_bytes() + 2 * size_of::<usize>();
        Ok(CheckedExample {
            base: self.base,
            test,
            owners,
            metadata_bytes,
        })
    }
    pub fn compile(&self) -> Result<rava_core::VerifiedProgram, Vec<Diagnostic>> {
        self.compile_with_retained(0)
    }
    pub fn compile_with_retained(
        &self,
        extra: usize,
    ) -> Result<rava_core::VerifiedProgram, Vec<Diagnostic>> {
        self.base
            .compile_selected_with_example_retained(None, Some(&self.entry), Some(self), extra)
    }
    pub fn compile_with_evidence(
        &self,
        binding: &CheckedAnalysisBinding<'_>,
        checked: &CheckedExample<'_>,
    ) -> Result<rava_core::VerifiedProgram, Vec<Diagnostic>> {
        self.compile_with_evidence_retained(binding, checked, 0)
    }
    pub fn compile_with_evidence_retained(
        &self,
        binding: &CheckedAnalysisBinding<'_>,
        checked: &CheckedExample<'_>,
        extra: usize,
    ) -> Result<rava_core::VerifiedProgram, Vec<Diagnostic>> {
        let context = self
            .evidence_context_with_retained(binding, checked, extra)
            .map_err(|e| vec![e])?;
        // The base graph and generated snapshot are already in the linker's
        // baseline. This additional table/context remains live during lowering.
        // The checked argument and context share one ownership table. Include
        // the new context header/digests alongside both explicit input receipts.
        let extra = extra
            .saturating_add(binding.metadata_bytes())
            .saturating_add(checked.metadata_bytes())
            .saturating_add(
                context.additional_metadata_bytes()
                    - checked.owners.metadata_bytes()
                    - 2 * size_of::<usize>(),
            );
        let program = self.base.compile_selected_with_example_retained(
            None,
            Some(&self.entry),
            Some(self),
            extra,
        )?;
        let ownership_bytes = program.concepts().map_or(0, |c| {
            c.ownership().metadata_bytes() + 2 * size_of::<usize>()
        });
        let retained = self
            .base
            .metadata_bytes()
            .saturating_add(self.metadata_bytes())
            .saturating_add(extra)
            .saturating_add(ownership_bytes);
        let maximum = external::MAX_METADATA_BYTES
            .checked_sub(retained)
            .ok_or_else(|| {
                vec![failure(
                    self.source(),
                    "The example evidence exceeds the shared metadata allowance.",
                )]
            })?;
        program
            .with_example_evidence(
                context.base_snapshot(),
                context.analysis_snapshot(),
                &context.owners,
                maximum,
            )
            .map_err(|e| vec![e.diagnostic(self.source().span(0..0).expect("retained source"))])
    }
}

fn example_budget(
    package: &Package,
    source: &SourceSnapshot,
    extra: usize,
) -> Result<interface::admission::Budget, Diagnostic> {
    let at = source.span(0..0).expect("retained example source");
    let mut budget = interface::admission::Budget::package(
        external::MAX_METADATA_BYTES,
        at,
        "documentation example metadata bytes",
    );
    budget.reserve(package.metadata_bytes().saturating_add(extra))?;
    Ok(budget)
}
fn calls_metadata(calls: &crate::standard_intrinsics::Calls) -> usize {
    calls
        .linked_symbols
        .as_ref()
        .map_or(0, |s| s.metadata_bytes())
        + calls
            .source_ownership
            .as_ref()
            .and_then(|s| s.as_ref().ok())
            .map_or(0, |s| s.metadata_bytes() + 2 * size_of::<usize>())
        + calls
            .presentation
            .as_ref()
            .map_or(0, |s| s.metadata_bytes())
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod standalone_tests;
