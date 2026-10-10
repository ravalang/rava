//! Compiler-owned declaration facts for the shared documentation and test export.
//! Consumers attach prose and assign document-local type IDs to these checked facts.
pub use rava_source::canonical::{Error as CanonicalError, encode as canonical_json};
use rava_source::{
    Diagnostic, SourceSnapshot, Span,
    identity::{IdentityError, IdentityWireContext, InlineType, ModuleIdentity, SymbolKey},
};
use std::{collections::BTreeMap, sync::Arc};

pub(crate) mod admission;
mod typed;
pub use typed::{
    TypedMetadata, copy_typed_metadata, typed_metadata_heap_storage, typed_metadata_workspace_bytes,
};
mod inputs;
pub use inputs::{
    AdmittedInputs, CanonicalInputs, canonical_inputs, canonical_inputs_decoded_storage,
    canonical_inputs_with_retained,
};

pub const MAX_EXPORT_BYTES: usize = 16 * 1024 * 1024;
/// Preflight the retained JSON Value-tree storage of a borrowed projection.
/// Includes object nodes, array growth and owned strings; the error carries
/// the observed charge when the supplied allowance or projection limit is hit.
pub fn projected_json_storage<T: serde::Serialize + ?Sized>(
    value: &T,
    maximum: usize,
) -> Result<usize, usize> {
    crate::package::interface::admission::measure(value, maximum).map(|measure| measure.storage)
}

pub fn digest(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    use std::fmt::Write as _;
    let mut output = String::with_capacity(64);
    write!(&mut output, "{:x}", Sha256::digest(bytes)).expect("writing into admitted digest");
    output
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    Local,
    Public,
}
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Toolchain {
    pub version: String,
    pub compiler_digest: String,
    pub catalog_digest: String,
}
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModuleInput {
    pub module: ModuleIdentity,
    pub source_digest: String,
    pub interface_digest: String,
}
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Inputs {
    pub toolchain: Toolchain,
    pub language_profile: String,
    pub configuration_digest: String,
    pub modules: Vec<ModuleInput>,
}
#[derive(Clone, Debug)]
pub struct MetadataSource {
    pub module: ModuleIdentity,
    pub path: Option<String>,
    pub snapshot: Arc<SourceSnapshot>,
    pub selected: bool,
    pub comments: Vec<Span>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Visibility {
    Public,
    Private,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Availability {
    Available,
    Unavailable,
}
/// Checked prerequisite expressions shared by tooling and internal interfaces.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Property {
    ComparisonSafe,
    Copyable,
    Equality,
    Order,
    Transferable,
}
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArgumentRequirement {
    pub ordinal: usize,
    pub property: Property,
}
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
pub enum Eligibility {
    Yes,
    No,
    Dependent {
        arguments: Vec<ArgumentRequirement>,
        value_dependent: bool,
    },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Representation {
    Ordinary,
    Closed,
    Builtin,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Construction {
    Public,
    Owner,
    Runtime,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayoutVisibility {
    Complete,
    Partial,
    Hidden,
    Inapplicable,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComparisonMode {
    Structural,
    None,
    EqualityKey,
    OrderedKey,
    Builtin,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldAccess {
    Public,
    Owner,
}
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonContract {
    pub mode: ComparisonMode,
    pub equality: Eligibility,
    pub order: Eligibility,
}
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SafetyContract {
    pub copyable: Eligibility,
    pub comparison_safe: Eligibility,
    pub transferable: Eligibility,
}
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NamedTypeContract {
    pub representation: Representation,
    pub construction: Construction,
    pub layout_visibility: LayoutVisibility,
    pub comparison: ComparisonContract,
    pub safety: SafetyContract,
}
#[derive(Clone, Debug)]
pub struct CheckedKeyAssociation {
    pub declaration: SymbolKey,
    pub function: SymbolKey,
    pub association_span: Span,
    pub target_span: Span,
    pub key_span: Span,
    /// Owning generic ordinal to selected function generic ordinal.
    pub substitution: Vec<usize>,
}
#[derive(Clone, Debug, Default)]
pub(crate) struct CheckedExport {
    pub declarations: Vec<CheckedDeclaration>,
    pub named_contracts: BTreeMap<InlineType, NamedTypeContract>,
    pub requires_schema3: bool,
    pub key_associations: Vec<CheckedKeyAssociation>,
}
#[derive(Clone, Debug)]
pub enum CheckedLayout {
    Record { fields: Vec<CheckedField> },
    Variant { cases: Vec<CheckedCase> },
}
#[derive(Clone, Debug)]
pub struct CheckedField {
    pub name: String,
    pub ty: InlineType,
    pub access: FieldAccess,
}
#[derive(Clone, Debug)]
pub struct CheckedCase {
    pub name: String,
    pub payload: Option<InlineType>,
}
#[derive(Clone, Debug)]
pub struct CheckedGeneric {
    pub name: String,
    pub ty: InlineType,
    pub constraints: Vec<String>,
}
#[derive(Clone, Debug)]
pub struct CheckedParameter {
    pub label: String,
    pub binding: String,
    pub ty: InlineType,
}
#[derive(Clone, Debug)]
pub struct CheckedSignature {
    pub generics: Vec<CheckedGeneric>,
    pub parameters: Vec<CheckedParameter>,
    pub result: InlineType,
    pub effects: Vec<String>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TestResult {
    Bool,
    Rule,
    Assessment,
}
#[derive(Clone, Debug)]
pub struct CheckedTestParameter {
    pub label: String,
    pub capability_type: InlineType,
}
#[derive(Clone, Debug)]
pub struct CheckedTest {
    pub result: TestResult,
    pub parameters: Vec<CheckedTestParameter>,
    pub effects: Vec<String>,
}
#[derive(Clone, Debug)]
pub struct CheckedDeclaration {
    pub key: SymbolKey,
    pub visibility: Visibility,
    pub declaration: Option<Span>,
    /// Exact declaration start including a source `public` token, when present.
    pub attachment: Option<Span>,
    pub top_level: bool,
    pub ty: InlineType,
    pub layout: Option<CheckedLayout>,
    pub availability: Availability,
    pub availability_reason: Option<String>,
    pub signature: Option<CheckedSignature>,
    /// Present for functions; rejection is surfaced only when selected as a test.
    pub test: Option<Result<CheckedTest, Diagnostic>>,
}
/// Checked ownership context retained independently of the public Inputs wire shape.
#[derive(Clone, Debug)]
pub enum MetadataIdentity {
    ProjectV1,
    ResolvedV2(Option<Arc<crate::package::local::CheckedSourceGraph>>),
}
impl MetadataIdentity {
    pub fn wire_context(&self) -> Result<IdentityWireContext<'_>, IdentityError> {
        match self {
            Self::ProjectV1 => Ok(IdentityWireContext::project_v1()),
            Self::ResolvedV2(graph) => {
                IdentityWireContext::resolved_v2(graph.as_deref().map(|g| g.instances()))
            }
        }
    }
}
#[derive(Clone, Debug)]
pub struct CheckedMetadata {
    pub identity: MetadataIdentity,
    pub view: View,
    pub inputs: Inputs,
    pub sources: Vec<MetadataSource>,
    pub declarations: Vec<CheckedDeclaration>,
    pub named_contracts: BTreeMap<InlineType, NamedTypeContract>,
    pub requires_schema3: bool,
    pub key_associations: Vec<CheckedKeyAssociation>,
}

impl CheckedMetadata {
    pub fn wire_context(&self) -> Result<IdentityWireContext<'_>, IdentityError> {
        self.identity.wire_context()
    }
}

pub fn checked_source(
    source: Arc<SourceSnapshot>,
    context: &crate::standard::StandardContext,
    view: View,
) -> Result<CheckedMetadata, Vec<Diagnostic>> {
    let package = crate::package::Package::standalone_with_context(source, context)
        .map_err(|error| error.diagnostics)?;
    checked_package(&package, view)
}

/// Newly retained declaration metadata, excluding the caller and Package baseline.
#[derive(Debug)]
pub struct AdmittedMetadata {
    checked: CheckedMetadata,
    metadata_bytes: usize,
}
impl AdmittedMetadata {
    pub fn checked(&self) -> &CheckedMetadata {
        &self.checked
    }
    pub fn into_checked(self) -> CheckedMetadata {
        self.checked
    }
    pub fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
}
pub fn checked_package(
    package: &crate::package::Package,
    view: View,
) -> Result<CheckedMetadata, Vec<Diagnostic>> {
    if package.configuration().is_some() {
        checked_package_with_retained(package, view, 0).map(AdmittedMetadata::into_checked)
    } else {
        checked_package_legacy(package, view)
    }
}
/// `extra_retained_bytes` excludes the package's graph/immutable metadata receipt.
pub fn checked_package_with_retained(
    package: &crate::package::Package,
    view: View,
    extra_retained_bytes: usize,
) -> Result<AdmittedMetadata, Vec<Diagnostic>> {
    if view == View::Public {
        package
            .require_saved_configuration("publish configured metadata")
            .map_err(|error| vec![error])?;
    }
    checked_package_admitted(package, view, extra_retained_bytes).map_err(|mut errors| {
        for error in &mut errors {
            if error.explanation.as_ref().is_some_and(|explanation| {
                explanation.reason == rava_source::diagnostic::Reason::MetadataLimit
            }) {
                error.code = "E_LIMIT";
            }
        }
        errors
    })
}

fn checked_package_admitted(
    package: &crate::package::Package,
    view: View,
    extra_retained_bytes: usize,
) -> Result<AdmittedMetadata, Vec<Diagnostic>> {
    use crate::package::interface::admission::{Budget, MAXIMUM};
    use std::{cell::RefCell, mem::size_of};
    let span = package.manifest_source.span(0..0).expect("manifest start");
    let mut budget = Budget::new(MAXIMUM, span);
    let baseline = package
        .metadata_bytes()
        .saturating_add(extra_retained_bytes);
    budget.reserve(baseline).map_err(|e| vec![e])?;
    let program = package.compile_with_retained(None, extra_retained_bytes)?;
    let program_bytes = program.concepts().map_or(0, |c| {
        c.ownership().metadata_bytes() + 2 * size_of::<usize>()
    });
    budget.reserve(program_bytes).map_err(|e| vec![e])?;
    let interfaces = package
        .interfaces_with_metadata_limit(&program, budget.remaining())
        .map_err(|e| vec![e])?;
    let interface_bytes = interfaces
        .iter()
        .try_fold(768usize, |total, (owner, value)| {
            let a = budget.measure(owner)?;
            let b = budget.measure(value)?;
            Ok::<_, Diagnostic>(
                total
                    .saturating_add(a.storage)
                    .saturating_add(b.storage)
                    .saturating_add(192),
            )
        })
        .map_err(|e| vec![e])?;
    budget.reserve(interface_bytes).map_err(|e| vec![e])?;
    drop(program);
    budget.release(program_bytes);
    let built = (|| -> Result<_, Diagnostic> {
        let cell = RefCell::new(&mut budget);
        let alloc = Some(&cell as &dyn admission::Allocation);
        admission::reserve(alloc, size_of::<CheckedMetadata>())?;
        let configuration = package.configuration().ok_or_else(|| {
            crate::elaboration::interface_concepts::reference_failure(
                package.manifest_source.name(),
                "Retained worker metadata requires its selected Configuration.",
                span,
            )
        })?;
        let configuration_digest = admission::text(alloc, configuration.digest().as_str())?;
        let catalog_digest = admission::text(alloc, rava_stdlib::CORE_CATALOG_DIGEST)?;
        let mut sources = admission::vector(alloc, package.modules.len())?;
        let mut rows = admission::vector(alloc, package.modules.len())?;
        let mut keys_bytes = 0usize;
        let header = || -> Result<_, Diagnostic> {
            Ok((
                admission::text(alloc, env!("CARGO_PKG_VERSION"))?,
                admission::text(alloc, rava_stdlib::COMPILER_DIGEST)?,
                admission::text(alloc, rava_stdlib::LANGUAGE_PROFILE)?,
            ))
        };
        let header = header()?;
        for (owner, unit) in &package.modules {
            let key = cell.borrow_mut().key(owner)?;
            keys_bytes += key.capacity();
            let interface = &interfaces[owner];
            let before = cell.borrow().used();
            let encoded = cell.borrow_mut().key(interface)?;
            admission::reserve(alloc, 64)?;
            let interface_digest = digest(&encoded);
            drop(encoded);
            let released = cell.borrow().used() - before - 64;
            cell.borrow_mut().release(released);
            admission::reserve(alloc, 64)?;
            rows.push((
                key,
                ModuleInput {
                    module: admission::copy(alloc, owner)?,
                    source_digest: digest(unit.source.text().as_bytes()),
                    interface_digest,
                },
            ));
            let comments = admission::collect(
                alloc,
                unit.ast
                    .tokens
                    .iter()
                    .filter(|t| matches!(t.kind, rava_syntax::Kind::Comment))
                    .count(),
                unit.ast
                    .tokens
                    .iter()
                    .filter(|t| matches!(t.kind, rava_syntax::Kind::Comment))
                    .map(|t| Ok(t.span)),
            )?;
            sources.push(MetadataSource {
                module: admission::copy(alloc, owner)?,
                path: if package.metadata_standalone() == Some(unit.domain.as_str()) {
                    None
                } else {
                    Some(admission::text(alloc, &unit.path)?)
                },
                snapshot: Arc::clone(&unit.source),
                selected: unit.is_project(),
                comments,
            });
        }
        // Sorting borrows the admitted canonical keys and moves each identity once.
        rows.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        let rows_bytes = rows.capacity() * size_of::<(Vec<u8>, ModuleInput)>();
        let mut modules = admission::vector(alloc, rows.len())?;
        for (_, row) in rows {
            modules.push(row);
        }
        cell.borrow_mut().release(keys_bytes + rows_bytes);
        sources.sort_unstable_by(|a, b| a.module.cmp(&b.module).then(a.path.cmp(&b.path)));
        Ok((
            sources,
            modules,
            configuration_digest,
            catalog_digest,
            header,
        ))
    })()
    .map_err(|e| vec![e])?;
    drop(interfaces);
    budget.release(interface_bytes);
    let (
        sources,
        modules,
        configuration_digest,
        catalog_digest,
        (version, compiler_digest, language_profile),
    ) = built;
    let (module, calls) = package
        .linked_with_standard_with_metadata_limit(
            true,
            None,
            budget.used().saturating_sub(package.metadata_bytes()),
        )
        .map_err(|e| vec![e])?;
    let calls_bytes = calls
        .linked_symbols
        .as_ref()
        .map_or(0, |s| s.metadata_bytes())
        + calls
            .source_ownership()
            .map_err(|e| vec![e])?
            .map_or(0, |s| s.metadata_bytes() + 2 * size_of::<usize>())
        + calls
            .presentation
            .as_ref()
            .map_or(0, |p| p.metadata_bytes());
    budget.reserve(calls_bytes).map_err(|e| vec![e])?;
    if let Some(presentation) = &calls.presentation {
        budget.attach_presentation(presentation);
    }
    let facts = crate::elaboration::export::checked_with_budget(
        module,
        &calls,
        &sources,
        view,
        &mut budget,
    )?;
    budget.synchronize_presentation().map_err(|e| vec![e])?;
    let final_calls_bytes = calls
        .linked_symbols
        .as_ref()
        .map_or(0, |s| s.metadata_bytes())
        + calls
            .source_ownership()
            .map_err(|e| vec![e])?
            .map_or(0, |s| s.metadata_bytes() + 2 * size_of::<usize>())
        + calls
            .presentation
            .as_ref()
            .map_or(0, |p| p.metadata_bytes());
    // Linking and rendered-name scratch drop with Calls. Only copied facts survive.
    let retained = budget.used() - baseline - final_calls_bytes;
    let checked = CheckedMetadata {
        identity: MetadataIdentity::ResolvedV2(package.resolved_sources_arc()),
        view,
        inputs: Inputs {
            toolchain: Toolchain {
                version,
                compiler_digest,
                catalog_digest,
            },
            language_profile,
            configuration_digest,
            modules,
        },
        sources,
        declarations: facts.declarations,
        named_contracts: facts.named_contracts,
        requires_schema3: facts.requires_schema3,
        key_associations: facts.key_associations,
    };
    Ok(AdmittedMetadata {
        checked,
        metadata_bytes: retained,
    })
}

/// Check the captured graph before deriving documentation and test facts. This
/// function reads no source, grant or lock pathname after package capture.
fn checked_package_legacy(
    package: &crate::package::Package,
    view: View,
) -> Result<CheckedMetadata, Vec<Diagnostic>> {
    use serde_json::json;
    let program = package.compile(None)?;
    let interfaces = package.interfaces(&program).map_err(|e| vec![e])?;
    let hash_value = |value: &serde_json::Value| {
        input_digest(value, MAX_EXPORT_BYTES, &package.manifest_source).map_err(|error| vec![error])
    };
    let (identity, configuration_digest, catalog_digest) =
        if let Some(configuration) = package.configuration() {
            (
                MetadataIdentity::ResolvedV2(package.resolved_sources_arc()),
                configuration.digest().as_str().to_owned(),
                rava_stdlib::CORE_CATALOG_DIGEST.to_owned(),
            )
        } else {
            let lock = package.lock_data(&program).map_err(|e| vec![e])?;
            let configuration = json!({
                "manifest_digest":digest(package.manifest_source.text().as_bytes()),
                "lock":lock,
                "standard":package.standard_identity(),
                "profile":rava_stdlib::LANGUAGE_PROFILE,
            });
            (
                MetadataIdentity::ProjectV1,
                hash_value(&configuration)?,
                rava_stdlib::CORE_CATALOG_DIGEST.to_owned(),
            )
        };
    let mut sources = Vec::new();
    let mut modules = Vec::new();
    for (owner, unit) in &package.modules {
        let module = owner.clone();
        modules.push(ModuleInput {
            module: module.clone(),
            source_digest: digest(unit.source.text().as_bytes()),
            interface_digest: hash_value(&interfaces[owner])?,
        });
        sources.push(MetadataSource {
            module,
            path: if package.metadata_standalone() == Some(unit.domain.as_str()) {
                None
            } else {
                Some(unit.path.clone())
            },
            snapshot: unit.source.clone(),
            selected: unit.is_project(),
            comments: unit
                .ast
                .tokens
                .iter()
                .filter(|t| matches!(t.kind, rava_syntax::Kind::Comment))
                .map(|t| t.span)
                .collect(),
        });
    }
    modules.sort_by_key(|m| {
        canonical_json(
            &serde_json::to_value(&m.module).expect("module identity"),
            MAX_EXPORT_BYTES,
        )
        .expect("bounded module identity")
    });
    sources.sort_by_key(|s| (s.module.clone(), s.path.clone()));
    let (module, calls) = package
        .linked_with_standard(true, None)
        .map_err(|e| vec![e])?;
    let facts = crate::elaboration::export::checked(module, &calls, &sources, view)?;
    Ok(CheckedMetadata {
        identity,
        view,
        inputs: Inputs {
            toolchain: Toolchain {
                version: env!("CARGO_PKG_VERSION").into(),
                compiler_digest: rava_stdlib::COMPILER_DIGEST.into(),
                catalog_digest,
            },
            language_profile: rava_stdlib::LANGUAGE_PROFILE.into(),
            configuration_digest,
            modules,
        },
        sources,
        declarations: facts.declarations,
        named_contracts: facts.named_contracts,
        requires_schema3: facts.requires_schema3,
        key_associations: facts.key_associations,
    })
}

fn input_digest(
    value: &serde_json::Value,
    maximum: usize,
    source: &SourceSnapshot,
) -> Result<String, Diagnostic> {
    use rava_source::diagnostic::{Explanation, FactValue, Reason};
    let span = source.span(0..0).expect("source start");
    let diagnostic = |reason, detail: String, budget: Option<usize>| {
        let mut explanation = Explanation::new(reason);
        explanation.fact(
            FactValue::Source {
                name: source.name().into(),
                byte_offset: Some(0),
                byte_length: Some(0),
            },
            Some(span),
        );
        let code = if let Some(observed) = budget {
            explanation.fact(
                FactValue::Budget {
                    name: "canonical tooling identity bytes".into(),
                    maximum: Some(maximum as u64),
                    observed: Some(observed as u64),
                },
                Some(span),
            );
            "E_LIMIT"
        } else {
            explanation.fact(
                FactValue::Requirement {
                    rule: "Design 59".into(),
                    detail: detail.clone(),
                },
                Some(span),
            );
            "E_METADATA"
        };
        Diagnostic::at(code, "Design 59", detail, span).explained(explanation)
    };
    // Measure without retaining encoded bytes, including escapes and the final LF.
    let observed = rava_source::canonical::encoded_len(value, usize::MAX).map_err(|error| {
        diagnostic(
            Reason::MetadataReference,
            format!("The checked tooling identity cannot be canonically measured: {error:?}."),
            None,
        )
    })?;
    if observed > maximum {
        return Err(diagnostic(
            Reason::MetadataLimit,
            "The tooling identity exceeds its encoded byte limit.".into(),
            Some(observed),
        ));
    }
    canonical_json(value, maximum)
        .map(|bytes| digest(&bytes))
        .map_err(|error| {
            diagnostic(
                Reason::MetadataReference,
                format!("The admitted tooling identity could not be encoded: {error:?}."),
                None,
            )
        })
}

#[cfg(test)]
mod diagnostic_tests {
    use super::*;
    use rava_source::{
        SourceLimit, SourceStore,
        diagnostic::{FactValue, Reason},
    };
    #[test]
    fn tooling_identity_limit_reports_measured_canonical_bytes_and_original_source() {
        let mut store = SourceStore::default();
        store.add("unrelated", b"", SourceLimit::default()).unwrap();
        let source = store
            .add("rava.toml", b"[project]", SourceLimit::default())
            .unwrap();
        let value = serde_json::json!({"name":"é\n"});
        let bytes = canonical_json(&value, 1024).unwrap();
        assert_eq!(
            input_digest(&value, bytes.len(), &source).unwrap(),
            digest(&bytes)
        );
        let error = input_digest(&value, bytes.len() - 1, &source).unwrap_err();
        assert_eq!(error.code, "E_LIMIT");
        let evidence = error.explanation.unwrap();
        evidence.validate().unwrap();
        assert_eq!(evidence.reason, Reason::MetadataLimit);
        assert!(evidence.facts.iter().any(|fact| matches!(&fact.value, FactValue::Budget { maximum: Some(maximum), observed: Some(observed), .. } if *maximum == bytes.len() as u64 - 1 && *observed == bytes.len() as u64)));
        for fact in evidence.facts {
            source.slice(fact.origin.unwrap()).unwrap();
        }
        let error = input_digest(&serde_json::json!(1.5), 1024, &source).unwrap_err();
        assert_eq!(error.code, "E_METADATA");
        let evidence = error.explanation.unwrap();
        evidence.validate().unwrap();
        assert_eq!(evidence.reason, Reason::MetadataReference);
    }
}

#[cfg(test)]
mod retention_tests;
