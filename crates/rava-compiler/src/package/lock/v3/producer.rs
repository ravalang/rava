//! A complete local lock is derived from one checked package and selection.
use crate::package::{
    ModuleUnit, Package,
    interface::admission,
    local::{
        CapturedLocalNode, NormalizedLocalNode,
        activation::AdmittedModule,
        envelope::CheckedLocalEnvelope,
        identity::{self, Envelope, IdentityFiles, Record, Writer, storage},
        inputs::LocalMetadataBudget,
    },
};
use rava_source::{
    Diagnostic, Span,
    canonical::Error,
    canonical_input::{Document, DocumentBudget, Value as CanonicalValue},
    identity::ModuleIdentity,
    native::{LockedNative, NativeObservation, NativeSelection},
    package_identity::{Digest, InputError, ModuleId, ModuleOwner, SemanticContext},
};
use serde_json::Value;
use std::{collections::BTreeMap, mem::size_of};
mod inputs;
mod records;
use records::*;

pub(crate) struct EvidenceObjects {
    source: Vec<u8>,
    family: Vec<u8>,
    contexts: Vec<CheckedContext>,
    interface: Vec<u8>,
    source_digest: Digest,
    family_digest: Digest,
    interface_digest: Digest,
}
struct CheckedContext {
    bytes: Vec<u8>,
    digest: Digest,
}
pub(crate) struct CheckedLock {
    bytes: Vec<u8>,
    evidence: Vec<EvidenceObjects>,
    metadata_bytes: usize,
}
struct Budget {
    inner: LocalMetadataBudget,
    baseline: usize,
    at: Option<Span>,
    failure: Option<Diagnostic>,
}
impl Budget {
    fn new(remaining: usize, at: Option<Span>) -> Result<Self, Diagnostic> {
        let baseline = super::METADATA.saturating_sub(remaining.min(super::METADATA));
        Ok(Self {
            inner: LocalMetadataBudget::from_retained(baseline, at)?,
            baseline,
            at,
            failure: None,
        })
    }
    fn reserve(&mut self, bytes: usize) -> Result<(), Diagnostic> {
        self.inner.reserve(bytes, self.at)
    }
    fn vector<T>(&mut self, count: usize) -> Result<Vec<T>, Diagnostic> {
        identity::vector(count, &mut self.inner, self.at)
    }
    fn encode(&mut self, value: &impl Record) -> Result<Vec<u8>, Diagnostic> {
        identity::measured_len(value, super::MAXIMUM.min(self.inner.remaining()), self.at)?;
        identity::canonical(value, &mut self.inner, self.at)
    }
    fn hash(&mut self, bytes: &[u8]) -> Result<Digest, Diagnostic> {
        identity::admitted_hash(bytes, &mut self.inner, self.at)
    }
    fn release_vec<T>(&mut self, value: Vec<T>) {
        let charge = storage::<T>(value.capacity());
        drop(value);
        self.inner.release(charge);
    }
    fn parse<'a>(&mut self, bytes: &'a [u8]) -> Result<Document<'a>, Diagnostic> {
        Document::parse(bytes, self).map_err(|error| {
            self.failure
                .take()
                .unwrap_or_else(|| invalid(self.at, error.0))
        })
    }
    fn release_document(&mut self, value: Document<'_>) {
        let bytes = value.charge();
        drop(value);
        self.inner.release(bytes);
    }
}
impl DocumentBudget for Budget {
    fn reserve_document(&mut self, bytes: usize) -> Result<(), InputError> {
        self.reserve(bytes).map_err(|error| {
            self.failure = Some(error);
            InputError("lock evidence metadata exceeds its remaining allowance")
        })
    }
}
pub(super) fn invalid(at: Option<Span>, detail: &str) -> Diagnostic {
    crate::package::diagnostics::path(
        "E_LOCK",
        "lock inputs",
        std::path::Path::new("rava.lock"),
        detail,
        at,
        None,
    )
}
struct Input<'a> {
    normalized: &'a NormalizedLocalNode,
    captured: &'a CapturedLocalNode,
}
struct Selected<'a> {
    module: &'a ModuleId,
    unit: &'a ModuleUnit,
    digest: &'a str,
}
struct Standard<'a> {
    unit: &'a ModuleUnit,
    entry: &'static crate::standard::Entry,
    interface_digest: Digest,
}
fn unit_for<'a>(package: &'a Package, module: &ModuleId) -> Option<&'a ModuleUnit> {
    let ModuleOwner::Local { instance } = &module.owner else {
        return None;
    };
    package.modules.values().find(|unit| matches!(unit.owner(),ModuleIdentity::Local{instance: i,domain} if i==instance.as_str() && domain==&module.domain))
}
/// Which native selections construction accepts, and what it checks of them.
#[derive(Clone, Copy)]
enum Rows {
    /// A lock to publish: the selections must match this package.
    Publish,
    /// A previous lock being restored: its recorded selections stand.
    Recorded,
    /// Qualification inputs: no selections.
    Qualification,
}
impl CheckedLock {
    #[cfg(test)]
    pub(crate) fn build(
        package: &Package,
        envelope: &CheckedLocalEnvelope<'_>,
        remaining: usize,
    ) -> Result<Self, Vec<Diagnostic>> {
        Self::build_with_native(package, envelope, remaining, &LockedNative::default())
    }
    /// The lock with the host's native selections, which construction checks
    /// against this package (Design 111, implementation notes).
    pub(crate) fn build_with_native(
        package: &Package,
        envelope: &CheckedLocalEnvelope<'_>,
        remaining: usize,
        native: &LockedNative,
    ) -> Result<Self, Vec<Diagnostic>> {
        Self::construct(package, envelope, remaining, Rows::Publish, native)
            .map_err(|error| vec![error])
    }
    /// The previous lock a refresh restores, with the native selections it
    /// recorded. They were checked when that lock was published; the restored
    /// package has no directory to derive them from again, and the refreshed
    /// lock takes its own selections from the host policy.
    pub(crate) fn build_with_recorded_native(
        package: &Package,
        envelope: &CheckedLocalEnvelope<'_>,
        remaining: usize,
        native: &LockedNative,
    ) -> Result<Self, Vec<Diagnostic>> {
        Self::construct(package, envelope, remaining, Rows::Recorded, native)
            .map_err(|error| vec![error])
    }
    /// The same lock for qualification inputs (Design 65 section 6): native
    /// packages are allowed because the result is never published as a lock.
    pub(crate) fn build_for_qualification(
        package: &Package,
        envelope: &CheckedLocalEnvelope<'_>,
        remaining: usize,
    ) -> Result<Self, Vec<Diagnostic>> {
        Self::construct(
            package,
            envelope,
            remaining,
            Rows::Qualification,
            &LockedNative::default(),
        )
        .map_err(|error| vec![error])
    }
    fn construct(
        package: &Package,
        envelope: &CheckedLocalEnvelope<'_>,
        remaining: usize,
        rows: Rows,
        native: &LockedNative,
    ) -> Result<Self, Diagnostic> {
        package.require_saved_configuration("publish a configured lock")?;
        let at = package.manifest_source.span(0..0).ok();
        let graph = envelope.source_graph();
        let native_graph = graph
            .discovery()
            .nodes()
            .iter()
            .any(|node| node.manifest().native.is_some());
        match rows {
            Rows::Qualification => {
                if !native.is_empty() {
                    return Err(invalid(
                        at,
                        "Qualification inputs carry no admitted native selections.",
                    ));
                }
            }
            Rows::Publish => {
                if native_graph || !native.is_empty() {
                    crate::package::native::check_locked(package, native)?;
                }
            }
            Rows::Recorded => {}
        }
        if !package
            .resolved_sources()
            .is_some_and(|g| std::ptr::eq(g, graph))
            || !package
                .configuration()
                .is_some_and(|c| std::ptr::eq(c.as_ref(), envelope.configuration()))
        {
            return Err(invalid(
                at,
                "Lock construction requires the same checked package, source graph and Configuration.",
            ));
        }
        let configured = graph
            .discovery()
            .nodes()
            .iter()
            .any(|n| n.manifest().data.get("build").is_some());
        let contracts = if configured {
            let values = graph.content().contracts().ok_or_else(|| {
                invalid(
                    at,
                    "Conditional locks require the complete checked source-family admission.",
                )
            })?;
            if graph
                .content()
                .checked_row_count()
                .is_none_or(|count| count == 0)
                || values.len() != graph.instances().modules().len()
                || graph.instances().modules().iter().any(|module| {
                    !values
                        .iter()
                        .any(|contract| owner_matches(contract.owner(), module))
                })
            {
                return Err(invalid(
                    at,
                    "Conditional lock evidence needs every exact admitted Local module and row.",
                ));
            }
            Some(values)
        } else {
            None
        };
        let retained_inputs = graph
            .metadata_bytes()
            .saturating_add(envelope.metadata_bytes());
        let mut budget = Budget::new(
            remaining.min(super::METADATA.saturating_sub(retained_inputs)),
            at,
        )?;
        budget.reserve(size_of::<Self>())?;
        let workspace = size_of::<Budget>()
            + size_of::<Document<'_>>()
            + size_of::<CanonicalValue<'_>>() * 3
            + size_of::<CheckedContext>()
            + size_of::<Result<Document<'_>, Diagnostic>>()
            + size_of::<Result<Vec<u8>, Diagnostic>>()
            + size_of::<[usize; 16]>();
        budget.reserve(workspace)?;
        // The compiler already counts the graph. Carry the other live records
        // through linker, ownership and diagnostic presentation admission.
        let program = package
            .compile_with_retained(
                None,
                budget.inner.used().saturating_sub(graph.metadata_bytes()),
            )
            .map_err(|mut errors| {
                if errors.is_empty() {
                    invalid(at, "Source checking failed without a diagnostic.")
                } else {
                    errors.remove(0)
                }
            })?;
        let program_metadata = program.concepts().map_or(0, |c| {
            c.ownership()
                .metadata_bytes()
                .saturating_add(2 * size_of::<usize>())
        });
        budget.reserve(program_metadata)?;
        let interfaces =
            package.interfaces_with_metadata_limit(&program, budget.inner.remaining())?;
        let mut interface_storage = 768usize;
        for (owner, value) in &interfaces {
            let measured = admission::measure(value, budget.inner.remaining()).map_err(|_| {
                invalid(
                    at,
                    "Checked interface metadata exceeds the remaining lock allowance.",
                )
            })?;
            interface_storage = interface_storage
                .saturating_add(measured.storage)
                .saturating_add(768)
                .saturating_add(
                    admission::measure(owner, budget.inner.remaining())
                        .map_err(|_| invalid(at, "Module identity exceeds the lock allowance."))?
                        .storage,
                );
        }
        budget.reserve(interface_storage)?;
        drop(program);
        budget.inner.release(program_metadata);
        let mut inputs = budget.vector(graph.instances().instances().len())?;
        for (instance, _) in graph.instances().instances() {
            let normalized = graph
                .normalized_nodes()
                .iter()
                .find(|n| n.instance_digest() == instance)
                .ok_or_else(|| {
                    invalid(
                        at,
                        "Every locked instance requires its normalized original inputs.",
                    )
                })?;
            let captured = &graph.discovery().nodes()[normalized.node().number() as usize];
            inputs.push(Input {
                normalized,
                captured,
            });
        }
        let mut selected = budget.vector(graph.instances().modules().len())?;
        for module in graph.instances().modules() {
            let unit = unit_for(package, module).ok_or_else(|| {
                invalid(
                    at,
                    "Every locked module requires its checked selected source.",
                )
            })?;
            let ModuleOwner::Local { instance } = &module.owner else {
                return Err(invalid(at, "A local lock requires local module owners."));
            };
            let input = &inputs[inputs
                .binary_search_by(|i| i.normalized.instance_digest().cmp(instance))
                .map_err(|_| invalid(at, "A selected source needs its instance input index."))?];
            let file = &input.captured.files()[input
                .captured
                .files()
                .binary_search_by_key(&unit.path.as_str(), |f| f.path().as_str())
                .map_err(|_| invalid(at, "A selected source needs its indexed path."))?];
            selected.push(Selected {
                module,
                unit,
                digest: file.digest().as_str(),
            });
        }
        let mut standard = budget.vector(
            package
                .modules
                .values()
                .filter(|u| matches!(u.owner(), ModuleIdentity::Standard { .. }))
                .count(),
        )?;
        for unit in package
            .modules
            .values()
            .filter(|u| matches!(u.owner(), ModuleIdentity::Standard { .. }))
        {
            let entry = crate::standard::captured_entry(&unit.domain).ok_or_else(|| {
                invalid(
                    at,
                    "Every Standard module requires its compiled catalog entry.",
                )
            })?;
            let interface = interfaces
                .get(unit.owner())
                .ok_or_else(|| invalid(at, "A Standard interface is missing."))?;
            let bytes = budget.encode(&Json(interface, 0))?;
            let interface_digest = budget.hash(&bytes)?;
            budget.release_vec(bytes);
            standard.push(Standard {
                unit,
                entry,
                interface_digest,
            });
        }
        standard.sort_unstable_by_key(|s| s.unit.domain.as_str());
        if standard.is_empty() != graph.standard_requirements().is_empty() {
            return Err(invalid(
                at,
                "The lock must retain the complete selected Standard closure.",
            ));
        }
        let mut evidence = budget.vector(inputs.len())?;
        let mut checked_rows = 0usize;
        for input in &inputs {
            let source = budget.encode(&Envelope::new("rava.source-index", SourceIndex(input)))?;
            let source_digest = budget.hash(&source)?;
            let context_value = Context(graph.instances().semantic_context());
            let manifest = budget.parse(input.normalized.manifest_bytes())?;
            let build = manifest
                .root()
                .field("value")
                .and_then(|value| value.field("build"))
                .map_err(|error| invalid(at, error.0))?;
            let family = budget.encode(&Envelope::new(
                "rava.configuration-family",
                Family {
                    build,
                    context: &context_value,
                },
            ))?;
            let family_digest = budget.hash(&family)?;
            let rows = if build.null() {
                None
            } else {
                Some(
                    build
                        .field("configurations")
                        .map_err(|error| invalid(at, error.0))?,
                )
            };
            let count = rows.map_or(1, CanonicalValue::count);
            if count == 0 || count > 64 {
                return Err(invalid(
                    at,
                    "A lock family needs its admitted finite configuration rows.",
                ));
            }
            checked_rows = checked_rows.saturating_add(count);
            let mut contexts = budget.vector(count)?;
            if let Some(rows) = rows {
                for row in rows.array().map_err(|error| invalid(at, error.0))? {
                    let bytes = budget.encode(&Envelope::new(
                        "rava.source-context",
                        SourceContext {
                            row: Some(row),
                            context: &context_value,
                        },
                    ))?;
                    let digest = budget.hash(&bytes)?;
                    contexts.push(CheckedContext { bytes, digest });
                }
            } else {
                let bytes = budget.encode(&Envelope::new(
                    "rava.source-context",
                    SourceContext {
                        row: None,
                        context: &context_value,
                    },
                ))?;
                let digest = budget.hash(&bytes)?;
                contexts.push(CheckedContext { bytes, digest });
            }
            contexts.sort_unstable_by(|left, right| left.digest.cmp(&right.digest));
            if contexts
                .windows(2)
                .any(|pair| pair[0].digest == pair[1].digest)
            {
                return Err(invalid(
                    at,
                    "Each checked configuration row needs one distinct context digest.",
                ));
            }
            budget.release_document(manifest);
            let interface = budget.encode(&Envelope::new(
                "rava.common-interface",
                CommonInterface {
                    interfaces: &interfaces,
                    contracts,
                    instance: input.normalized.instance_digest(),
                },
            ))?;
            let interface_digest = budget.hash(&interface)?;
            evidence.push(EvidenceObjects {
                source,
                family,
                contexts,
                interface,
                source_digest,
                family_digest,
                interface_digest,
            });
        }
        if configured && graph.content().checked_row_count() != Some(checked_rows) {
            return Err(invalid(
                at,
                "Lock contexts must cover the same completed Local source rows.",
            ));
        }
        let bytes = budget.encode(&LockRecord {
            envelope,
            inputs: &inputs,
            selected: &selected,
            standard: &standard,
            evidence: &evidence,
            native,
        })?;
        // The structural reader independently checks the producer's final bytes.
        let validation =
            super::LockDocument::read(&bytes, budget.inner.used()).map_err(|e| invalid(at, e.0))?;
        drop(validation);
        budget.release_vec(inputs);
        budget.release_vec(selected);
        let standard_charge = standard.len() * 66;
        budget.release_vec(standard);
        budget.inner.release(standard_charge);
        drop(interfaces);
        budget.inner.release(interface_storage);
        budget.inner.release(workspace);
        Ok(Self {
            bytes,
            evidence,
            metadata_bytes: budget.inner.used() - budget.baseline,
        })
    }
    pub(crate) fn bytes(&self) -> &[u8] {
        &self.bytes
    }
    pub(crate) fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    pub(crate) fn matches(&self, original: &super::LockDocument<'_>) -> bool {
        original.root().canonical_bytes() == &self.bytes[..self.bytes.len() - 1]
    }
    pub(crate) fn evidence_objects(&self) -> impl Iterator<Item = (&str, &[u8])> {
        self.evidence.iter().flat_map(|e| {
            [
                (e.source_digest.as_str(), e.source.as_slice()),
                (e.family_digest.as_str(), e.family.as_slice()),
                (e.interface_digest.as_str(), e.interface.as_slice()),
            ]
            .into_iter()
            .chain(
                e.contexts
                    .iter()
                    .map(|context| (context.digest.as_str(), context.bytes.as_slice())),
            )
        })
    }
}

fn owner_matches(owner: &ModuleIdentity, module: &ModuleId) -> bool {
    matches!((owner, &module.owner),
        (ModuleIdentity::Local { instance, domain }, ModuleOwner::Local { instance: expected })
            if instance == expected.as_str() && domain == &module.domain)
}

#[cfg(test)]
mod tests;
