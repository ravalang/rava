//! Transfer checked materialized sources into independently checked core ownership.
use super::*;
use crate::package::local::{CheckedSourceGraph, PhysicalSourceId};
use rava_core::{
    VerificationError,
    source_ownership::{AdmittedSourceModule, EquivalentSource, ResolvedSourceInputs, SnapshotRef},
    verification::Check,
};
use rava_source::package_identity::{
    InputError, Instance, InstanceContent, InstanceDependency, ModuleId, ModuleOwner, PackageId,
    ReleaseId, SemanticContext, Version,
};
use std::{fmt::Write, mem::size_of};

const METADATA_BYTES: usize = rava_source::package_identity::PACKAGE_METADATA_BYTES;

pub(crate) fn check_resolved(
    owners: Vec<SourceOwnership>,
    graph: &CheckedSourceGraph,
    extra_retained: usize,
) -> Result<Arc<SourceOwnershipTable>, Diagnostic> {
    check_with_limit(owners, graph, extra_retained, METADATA_BYTES)
}

pub(crate) fn check_resolved_with_example(
    owners: Vec<SourceOwnership>,
    graph: &CheckedSourceGraph,
    extra_retained: usize,
) -> Result<Arc<SourceOwnershipTable>, Diagnostic> {
    check_inputs(owners, graph, extra_retained, METADATA_BYTES, true)
}

fn check_with_limit(
    owners: Vec<SourceOwnership>,
    graph: &CheckedSourceGraph,
    extra_retained: usize,
    maximum: usize,
) -> Result<Arc<SourceOwnershipTable>, Diagnostic> {
    check_inputs(owners, graph, extra_retained, maximum, false)
}
fn check_inputs(
    mut owners: Vec<SourceOwnership>,
    graph: &CheckedSourceGraph,
    extra_retained: usize,
    maximum: usize,
    example: bool,
) -> Result<Arc<SourceOwnershipTable>, Diagnostic> {
    if let Some(selected) = graph.selected_graph() {
        return check_selected_view(owners, selected, extra_retained, maximum, example);
    }
    let at = graph.discovery().nodes()[0]
        .manifest_source()
        .span(0..0)
        .expect("admitted manifest start");
    let mut budget = Budget {
        used: 0,
        maximum: maximum.min(METADATA_BYTES),
        at,
    };
    budget.reserve(graph.metadata_bytes())?;
    budget.reserve(extra_retained)?;
    budget.reserve(2 * size_of::<usize>())?; // Final Arc control block.
    let core_maximum = budget.maximum - budget.used;
    budget.reserve(retained_bytes(&owners)?)?;
    budget.reserve(size_of::<ResolvedSourceInputs>() + size_of::<SourceOwnershipTable>())?;

    let root = checked(graph.instances().root().as_str(), &mut budget)?;
    let mut instances = budget.vector(graph.instances().instances().len())?;
    for (digest, instance) in graph.instances().instances() {
        instances.push((
            checked(digest.as_str(), &mut budget)?,
            copy_instance(instance, &mut budget)?,
        ));
    }
    let mut modules = budget.vector(graph.instances().modules().len())?;
    for module in graph.instances().modules() {
        modules.push(copy_module(module, &mut budget)?);
    }
    let mut contents = budget.vector(graph.content().contents().len())?;
    for content in graph.content().contents() {
        contents.push(match content {
            InstanceContent::Local {
                instance,
                canonical_content,
            } => InstanceContent::Local {
                instance: checked(instance.as_str(), &mut budget)?,
                canonical_content: budget.bytes(canonical_content)?,
            },
            InstanceContent::Published {
                instance,
                canonical_payload_index,
                canonical_manifest,
            } => InstanceContent::Published {
                instance: checked(instance.as_str(), &mut budget)?,
                canonical_payload_index: budget.bytes(canonical_payload_index)?,
                canonical_manifest: budget.bytes(canonical_manifest)?,
            },
        });
    }
    let representatives = graph
        .sources()
        .iter()
        .filter(|source| PhysicalSourceId::of(source.snapshot()) == source.representative())
        .count();
    let mut source_modules = budget.vector(representatives)?;
    let mut equivalents = budget.vector(graph.sources().len() - representatives)?;
    for source in graph.sources() {
        let physical = PhysicalSourceId::of(source.snapshot());
        if physical == source.representative() {
            let owner = owners
                .iter()
                .find(|owner| {
                    owner.snapshot.file() == physical.file
                        && owner.snapshot.revision() == physical.revision
                })
                .ok_or_else(|| invalid(Check::InvalidResolvedSourceMapping, at))?;
            if owner.module != *source.module() || owner.snapshot.text() != source.snapshot().text()
            {
                return Err(invalid(Check::InvalidResolvedSourceMapping, at));
            }
            source_modules.push(AdmittedSourceModule {
                module: copy_owner(source.module(), &mut budget)?,
                relative_path: budget.text(source.relative_path())?,
                length: source.snapshot().text().len(),
                source_digest: checked(&owner.content_digest, &mut budget)?,
            });
        } else {
            let representative = graph
                .representative(physical)
                .ok_or_else(|| invalid(Check::InvalidEquivalentSource, at))?;
            let id = PhysicalSourceId::of(representative.snapshot());
            let owner = owners
                .iter()
                .find(|owner| {
                    owner.snapshot.file() == id.file && owner.snapshot.revision() == id.revision
                })
                .ok_or_else(|| invalid(Check::InvalidEquivalentSource, at))?;
            equivalents.push(EquivalentSource {
                snapshot: source.snapshot().clone(),
                module: copy_owner(source.module(), &mut budget)?,
                representative: SnapshotRef {
                    file: id.file,
                    revision: id.revision,
                    content_digest: budget.text(&owner.content_digest)?,
                },
            });
        }
    }
    let inputs = ResolvedSourceInputs {
        root,
        instances,
        modules,
        contents,
        source_modules,
    };
    let table = if example {
        let generated = owners
            .pop()
            .ok_or_else(|| invalid(Check::SourceFunctionDeclarationMissing, at))?;
        SourceOwnershipTable::new_resolved_with_example(
            owners,
            equivalents,
            inputs,
            generated,
            core_maximum,
        )
    } else {
        SourceOwnershipTable::new_resolved_with_metadata_limit(
            owners,
            equivalents,
            inputs,
            core_maximum,
        )
    };
    table
        .map(Arc::new)
        .map_err(|error| error.at(at).diagnostic())
}

/// Admit selected owners against the retained complete graph and exact originals.
#[cfg(test)]
pub(crate) fn check_selected(
    owners: Vec<SourceOwnership>,
    graph: &crate::package::local::configured_modules::ConfiguredModuleSet,
    extra_retained: usize,
    example: bool,
) -> Result<Arc<SourceOwnershipTable>, Diagnostic> {
    check_selected_view(
        owners,
        graph.selected_graph(),
        extra_retained,
        METADATA_BYTES,
        example,
    )
}

fn check_selected_view(
    mut owners: Vec<SourceOwnership>,
    graph: crate::package::local::activation::SelectedGraph<'_>,
    extra_retained: usize,
    maximum: usize,
    example: bool,
) -> Result<Arc<SourceOwnershipTable>, Diagnostic> {
    let at = graph.at;
    let mut budget = Budget {
        used: 0,
        maximum: maximum.min(METADATA_BYTES),
        at,
    };
    budget.reserve(graph.metadata_bytes)?;
    budget.reserve(extra_retained)?;
    budget.reserve(2 * size_of::<usize>())?;
    let selection = graph
        .content
        .select(graph.configuration, budget.maximum - budget.used)
        .map_err(|error| {
            if error.is_limit() {
                budget.failure(budget.maximum + 1)
            } else {
                invalid(Check::InvalidResolvedSourceMapping, at)
            }
        })?;
    budget.reserve(selection.metadata_bytes())?;
    let external = budget.used;
    budget.reserve(retained_bytes(&owners)?)?;
    budget.reserve(size_of::<SourceOwnershipTable>())?;
    let representatives = graph
        .sources
        .iter()
        .filter(|row| PhysicalSourceId::of(row.snapshot()) == row.representative())
        .count();
    let before_assertions = budget.used;
    budget.reserve(size_of::<Vec<AdmittedSourceModule>>())?;
    let mut assertions = budget.vector(representatives)?;
    for source in graph
        .sources
        .iter()
        .filter(|row| PhysicalSourceId::of(row.snapshot()) == row.representative())
    {
        let physical = PhysicalSourceId::of(source.snapshot());
        let owner = owners
            .iter()
            .find(|owner| PhysicalSourceId::of(&owner.snapshot) == physical)
            .ok_or_else(|| invalid(Check::InvalidResolvedSourceMapping, at))?;
        if owner.module != *source.module() || owner.snapshot.text() != source.snapshot().text() {
            return Err(invalid(Check::InvalidResolvedSourceMapping, at));
        }
        assertions.push(AdmittedSourceModule {
            module: copy_owner(source.module(), &mut budget)?,
            relative_path: budget.text(source.relative_path())?,
            length: source.snapshot().text().len(),
            source_digest: checked(&owner.content_digest, &mut budget)?,
        });
    }
    let assertion_bytes = budget.used - before_assertions;
    let mut equivalents = budget.vector(graph.sources.len() - representatives)?;
    for source in graph
        .sources
        .iter()
        .filter(|row| PhysicalSourceId::of(row.snapshot()) != row.representative())
    {
        let representative = graph
            .representative(PhysicalSourceId::of(source.snapshot()))
            .ok_or_else(|| invalid(Check::InvalidEquivalentSource, at))?;
        let id = PhysicalSourceId::of(representative.snapshot());
        let owner = owners
            .iter()
            .find(|owner| PhysicalSourceId::of(&owner.snapshot) == id)
            .ok_or_else(|| invalid(Check::InvalidEquivalentSource, at))?;
        if source.relative_path() != representative.relative_path()
            || source.snapshot().text() != representative.snapshot().text()
            || source.module() != representative.module()
        {
            return Err(invalid(Check::InvalidEquivalentSource, at));
        }
        equivalents.push(EquivalentSource {
            snapshot: source.snapshot().clone(),
            module: copy_owner(source.module(), &mut budget)?,
            representative: SnapshotRef {
                file: id.file,
                revision: id.revision,
                content_digest: budget.text(&owner.content_digest)?,
            },
        });
    }
    let remaining = budget.maximum - external - assertion_bytes;
    let table = if example {
        let generated = owners
            .pop()
            .ok_or_else(|| invalid(Check::SourceFunctionDeclarationMissing, at))?;
        SourceOwnershipTable::new_selected_with_example(
            owners,
            equivalents,
            &selection,
            &assertions,
            generated,
            remaining,
        )
    } else {
        SourceOwnershipTable::new_selected_with_metadata_limit(
            owners,
            equivalents,
            &selection,
            &assertions,
            remaining,
        )
    };
    table
        .map(Arc::new)
        .map_err(|error| error.at(at).diagnostic())
}

fn invalid(check: Check, at: Span) -> Diagnostic {
    VerificationError::new(check).at(at).diagnostic()
}
struct Budget {
    used: usize,
    maximum: usize,
    at: Span,
}
impl Budget {
    fn failure(&self, observed: usize) -> Diagnostic {
        VerificationError::new(Check::SourceOwnershipBudgetExceeded)
            .budget(
                "resolved ownership bridge metadata bytes",
                self.maximum,
                observed,
            )
            .at(self.at)
            .diagnostic()
    }
    fn reserve(&mut self, bytes: usize) -> Result<(), Diagnostic> {
        let next = self.used.saturating_add(bytes);
        if next > self.maximum {
            return Err(self.failure(next));
        }
        self.used = next;
        Ok(())
    }
    fn vector<T>(&mut self, count: usize) -> Result<Vec<T>, Diagnostic> {
        let bytes = count.saturating_mul(size_of::<T>());
        self.reserve(bytes)?;
        let mut values = Vec::new();
        values
            .try_reserve_exact(count)
            .map_err(|_| self.failure(self.used))?;
        self.reserve(
            values
                .capacity()
                .saturating_sub(count)
                .saturating_mul(size_of::<T>()),
        )?;
        Ok(values)
    }
    fn text(&mut self, text: &str) -> Result<String, Diagnostic> {
        self.reserve(text.len())?;
        let mut result = String::new();
        result
            .try_reserve_exact(text.len())
            .map_err(|_| self.failure(self.used))?;
        self.reserve(result.capacity().saturating_sub(text.len()))?;
        result.push_str(text);
        Ok(result)
    }
    fn bytes(&mut self, bytes: &[u8]) -> Result<Vec<u8>, Diagnostic> {
        let mut result = self.vector(bytes.len())?;
        result.extend_from_slice(bytes);
        Ok(result)
    }
}
fn checked<T: TryFrom<String, Error = InputError>>(
    text: &str,
    budget: &mut Budget,
) -> Result<T, Diagnostic> {
    T::try_from(budget.text(text)?)
        .map_err(|_| invalid(Check::InvalidResolvedSourceMapping, budget.at))
}
/// Retained owner records, excluding shared snapshot allocations and future table indexes.
pub(crate) fn retained_bytes(owners: &Vec<SourceOwnership>) -> Result<usize, Diagnostic> {
    let mut total = owners.capacity().checked_mul(size_of::<SourceOwnership>());
    let module = |owner: &ModuleIdentity| -> Option<usize> {
        match owner {
            ModuleIdentity::Project { domain } => Some(domain.capacity()),
            ModuleIdentity::Standalone { domain } => {
                Some(domain.as_ref().map_or(0, String::capacity))
            }
            ModuleIdentity::Core { catalog_digest } => Some(catalog_digest.capacity()),
            ModuleIdentity::Local { instance, domain }
            | ModuleIdentity::Published { instance, domain } => {
                instance.capacity().checked_add(domain.capacity())
            }
            ModuleIdentity::Standard {
                bundle_digest,
                domain,
            } => bundle_digest.capacity().checked_add(domain.capacity()),
        }
    };
    let mut add = |value: Option<usize>| {
        total = total.and_then(|n| n.checked_add(value?));
    };
    for owner in owners {
        add(Some(owner.content_digest.capacity()));
        add(module(&owner.module));
        add(owner
            .declarations
            .capacity()
            .checked_mul(size_of::<SourceDeclaration>()));
        for declaration in &owner.declarations {
            add(module(&declaration.key.module));
            add(declaration
                .key
                .name
                .capacity()
                .checked_mul(size_of::<String>()));
            for name in &declaration.key.name {
                add(Some(name.capacity()));
            }
        }
    }
    let observed = total.unwrap_or(usize::MAX);
    if observed > METADATA_BYTES {
        let mut error = VerificationError::new(Check::SourceOwnershipBudgetExceeded).budget(
            "resolved source owner records",
            METADATA_BYTES,
            observed,
        );
        if let Some(owner) = owners.first() {
            error = error.at(owner.snapshot.span(0..0).expect("original source start"));
        }
        return Err(error.diagnostic());
    }
    Ok(observed)
}
fn copy_owner(owner: &ModuleIdentity, budget: &mut Budget) -> Result<ModuleIdentity, Diagnostic> {
    Ok(match owner {
        ModuleIdentity::Local { instance, domain } => ModuleIdentity::Local {
            instance: budget.text(instance)?,
            domain: budget.text(domain)?,
        },
        ModuleIdentity::Published { instance, domain } => ModuleIdentity::Published {
            instance: budget.text(instance)?,
            domain: budget.text(domain)?,
        },
        ModuleIdentity::Standard {
            bundle_digest,
            domain,
        } => ModuleIdentity::Standard {
            bundle_digest: budget.text(bundle_digest)?,
            domain: budget.text(domain)?,
        },
        _ => return Err(invalid(Check::InvalidSourceOwner, budget.at)),
    })
}
fn copy_module(module: &ModuleId, budget: &mut Budget) -> Result<ModuleId, Diagnostic> {
    Ok(ModuleId {
        domain: budget.text(&module.domain)?,
        owner: match &module.owner {
            ModuleOwner::Local { instance } => ModuleOwner::Local {
                instance: checked(instance.as_str(), budget)?,
            },
            ModuleOwner::Published { instance } => ModuleOwner::Published {
                instance: checked(instance.as_str(), budget)?,
            },
            ModuleOwner::Standard { bundle_digest } => ModuleOwner::Standard {
                bundle_digest: checked(bundle_digest.as_str(), budget)?,
            },
        },
    })
}
fn copy_instance(instance: &Instance, budget: &mut Budget) -> Result<Instance, Diagnostic> {
    let mut dependencies = budget.vector(instance.dependencies().len())?;
    for dependency in instance.dependencies() {
        dependencies.push(InstanceDependency {
            alias: checked(dependency.alias.as_str(), budget)?,
            instance: checked(dependency.instance.as_str(), budget)?,
        });
    }
    let context = instance.semantic_context();
    let semantic_context = SemanticContext {
        language_profile: budget.text(&context.language_profile)?,
        standard_bundle_digest: context
            .standard_bundle_digest
            .as_ref()
            .map(|digest| checked(digest.as_str(), budget))
            .transpose()?,
    };
    Ok(match instance {
        Instance::Local {
            local_content_digest,
            ..
        } => Instance::Local {
            local_content_digest: checked(local_content_digest.as_str(), budget)?,
            semantic_context,
            dependencies,
        },
        Instance::Published { release, .. } => Instance::Published {
            release: ReleaseId {
                package: PackageId {
                    source_id: checked(release.package.source_id.as_str(), budget)?,
                    package_key: checked(release.package.package_key.as_str(), budget)?,
                },
                version: copy_version(&release.version, budget)?,
                content_digest: checked(release.content_digest.as_str(), budget)?,
            },
            semantic_context,
            dependencies,
        },
    })
}
fn copy_version(version: &Version, budget: &mut Budget) -> Result<Version, Diagnostic> {
    struct Text {
        bytes: [u8; 96],
        length: usize,
    }
    impl std::fmt::Write for Text {
        fn write_str(&mut self, text: &str) -> std::fmt::Result {
            let end = self.length.checked_add(text.len()).ok_or(std::fmt::Error)?;
            self.bytes
                .get_mut(self.length..end)
                .ok_or(std::fmt::Error)?
                .copy_from_slice(text.as_bytes());
            self.length = end;
            Ok(())
        }
    }
    let mut text = Text {
        bytes: [0; 96],
        length: 0,
    };
    write!(&mut text, "{version}")
        .map_err(|_| invalid(Check::InvalidResolvedSourceGraph, budget.at))?;
    budget.reserve(version.storage_bytes())?;
    Version::parse(std::str::from_utf8(&text.bytes[..text.length]).expect("version is ASCII"))
        .map_err(|_| invalid(Check::InvalidResolvedSourceGraph, budget.at))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::package::local::{LocalIdentityContext, capture, identify_local, materialize_local};
    use crate::standard::StandardContext;
    use rava_source::package_identity::Digest;
    use std::{
        fs,
        path::PathBuf,
        sync::atomic::{AtomicU64, Ordering},
    };

    static NEXT: AtomicU64 = AtomicU64::new(0);
    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!(
                "rava-source-bridge-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&root).unwrap();
            let fixture = Self(root);
            let project = "[project]\nname='ownership'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n";
            for name in ["root", "left", "right"] {
                fs::create_dir(fixture.0.join(name)).unwrap();
                let body = if name == "root" {
                    "domain Library\ndef main() ret Int =\n  return 0\n"
                } else {
                    "# café\r\ndomain Library\r\npublic def answer() ret Int =\r\n  return 42\r\n"
                };
                fs::write(fixture.0.join(name).join("main.rava"), body).unwrap();
                let manifest = if name == "root" {
                    format!(
                        "{project}[modules]\nLibrary='main.rava'\n[dependencies.Left]\npath='../left/rava.toml'\n[dependencies.Right]\npath='../right/rava.toml'\n"
                    )
                } else {
                    format!(
                        "{project}[package]\nname='library'\nversion='1.0.0'\nexports=['Library']\n[modules]\nLibrary='main.rava'\n"
                    )
                };
                fs::write(fixture.0.join(name).join("rava.toml"), manifest).unwrap();
            }
            fixture
        }
        fn graph(&self) -> CheckedSourceGraph {
            let discovery = Arc::new(capture(&self.0.join("root/rava.toml")).unwrap());
            let context = LocalIdentityContext::new(
                "0.1/M06-04-tasks",
                Digest::parse(rava_stdlib::BUNDLE_DIGEST).unwrap(),
            )
            .unwrap();
            let identities = identify_local(&discovery, &context).unwrap();
            materialize_local(
                discovery,
                identities,
                &StandardContext::from_root("/absent-source-bridge-standard"),
            )
            .unwrap()
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn owners(graph: &CheckedSourceGraph) -> Vec<SourceOwnership> {
        graph
            .sources()
            .iter()
            .filter(|source| PhysicalSourceId::of(source.snapshot()) == source.representative())
            .map(|source| {
                let module = ast::parse(source.snapshot()).unwrap();
                collect(source.snapshot().clone(), &module, source.module().clone())
            })
            .collect()
    }
    #[test]
    fn copies_keep_original_locations_and_distinct_same_domain_owners() {
        let fixture = Fixture::new();
        let graph = fixture.graph();
        let table = check_resolved(owners(&graph), &graph, 0).unwrap();
        assert_eq!(table.source_count(), 3);
        assert_eq!(table.declaration_count(), 2);
        for source in graph.sources() {
            let snapshot = source.snapshot();
            assert_eq!(
                table.owner(snapshot.file(), snapshot.revision()),
                Some(source.module())
            );
            assert_eq!(
                table
                    .snapshot(snapshot.file(), snapshot.revision())
                    .unwrap()
                    .name(),
                snapshot.name()
            );
            if snapshot.text().contains("answer") {
                let key = SymbolKey {
                    module: source.module().clone(),
                    kind: SymbolKind::Function,
                    name: vec!["answer".into()],
                };
                let declaration = table
                    .declaration_at(&key, snapshot.file(), snapshot.revision())
                    .unwrap();
                assert_eq!(declaration.snapshot().name(), snapshot.name());
                assert!(
                    snapshot
                        .slice(declaration.declaration_span())
                        .unwrap()
                        .contains("return 42")
                );
                assert!(snapshot.text().contains("café\r\n"));
            }
        }
    }
    #[test]
    fn changed_and_extra_representative_assertions_are_rejected() {
        let fixture = Fixture::new();
        let graph = fixture.graph();
        let mut changed = owners(&graph);
        changed[0].content_digest = "0".repeat(64);
        assert!(check_resolved(changed, &graph, 0).is_err());
        let mut duplicated = owners(&graph);
        duplicated.push(duplicated[0].clone());
        assert!(check_resolved(duplicated, &graph, 0).is_err());
        let mut missing = owners(&graph);
        missing.pop();
        assert!(check_resolved(missing, &graph, 0).is_err());
    }
    #[test]
    fn retained_graph_linker_and_owner_capacity_share_the_limit() {
        let fixture = Fixture::new();
        let graph = fixture.graph();
        let owners = owners(&graph);
        let retained = retained_bytes(&owners).unwrap();
        assert!(retained >= owners.capacity() * size_of::<SourceOwnership>());
        let maximum = graph.metadata_bytes() + retained;
        let diagnostic = check_with_limit(owners.clone(), &graph, 0, maximum).unwrap_err();
        assert!(!diagnostic.labels.is_empty());
        assert!(check_resolved(owners.clone(), &graph, METADATA_BYTES).is_err());
        assert!(check_resolved(owners, &graph, 0).is_ok());
    }
}
