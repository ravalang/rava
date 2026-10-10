//! Complete source inventories retain every row; selection borrows exact originals.
use super::*;
use crate::configuration::{BuildProfile, CheckedConfiguration};
use crate::package_identity::SemanticContext;
mod read;
mod selection;

#[derive(Debug)]
pub struct CompleteContentGraph {
    contents: Vec<InstanceContent>,
    modules: Vec<ModuleId>,
    sources: Vec<ContentModule>,
    packages: Vec<PackageContent>,
    root: Digest,
    context: SemanticContext,
    metadata_bytes: usize,
}
#[derive(Debug)]
struct PackageContent {
    instance: Digest,
    rows: Vec<Row>,
    choices: Vec<Choice>,
    feature_count: usize,
}
#[derive(Debug)]
struct Row {
    name: String,
    target: String,
    profile: BuildProfile,
    features: Vec<String>,
}
#[derive(Debug)]
struct Choice {
    module: usize,
    ordinary: usize,
    alternatives: Vec<usize>,
}
#[derive(Debug)]
pub struct CheckedContentSelection<'a> {
    complete: &'a CompleteContentGraph,
    configuration: &'a CheckedConfiguration,
    sources: Vec<usize>,
    rows: Vec<Option<usize>>,
    metadata_bytes: usize,
}
#[derive(Debug)]
pub struct ContentSourceRow<'a> {
    complete: &'a CompleteContentGraph,
    package: &'a PackageContent,
    row: Option<usize>,
    sources: Vec<usize>,
    metadata_bytes: usize,
}

fn temporary_vector<T>(budget: &mut Budget, count: usize) -> Result<Vec<T>, InputError> {
    let value = budget.vector::<T>(count)?;
    budget.reserve(
        value
            .capacity()
            .saturating_sub(count)
            .saturating_mul(size_of::<T>()),
    )?;
    Ok(value)
}
fn vector<T>(budget: &mut Budget, count: usize) -> Result<Vec<T>, InputError> {
    // The containing record already admits the Vec header, including while
    // its backing allocation is constructed.
    budget.reserve(count.saturating_mul(size_of::<T>()))?;
    let mut value = Vec::new();
    value
        .try_reserve_exact(count)
        .map_err(|_| InputError("cannot allocate package identity records"))?;
    budget.reserve(
        value
            .capacity()
            .saturating_sub(count)
            .saturating_mul(size_of::<T>()),
    )?;
    Ok(value)
}
fn text(budget: &mut Budget, value: &str) -> Result<String, InputError> {
    let copy = budget.text(value)?;
    budget.reserve(copy.capacity().saturating_sub(value.len()))?;
    Ok(copy)
}
fn digest(budget: &mut Budget, value: &Digest) -> Result<Digest, InputError> {
    Digest::try_from(text(budget, value.as_str())?)
}
fn copy_module(budget: &mut Budget, module: &ModuleId) -> Result<ModuleId, InputError> {
    let ModuleOwner::Local { instance } = &module.owner else {
        return Err(InputError("complete local content has a nonlocal owner"));
    };
    Ok(ModuleId {
        owner: ModuleOwner::Local {
            instance: digest(budget, instance)?,
        },
        domain: text(budget, &module.domain)?,
    })
}
impl CompleteContentGraph {
    /// The allowance includes the instance graph and transferred preimages.
    pub fn admit_with_metadata_limit(
        graph: &CheckedInstanceGraph,
        contents: Vec<InstanceContent>,
        maximum: usize,
    ) -> Result<Self, InputError> {
        require(
            contents.len() == graph.instances().len(),
            "each instance needs exactly one content preimage",
        )?;
        let retained = contents.iter().fold(
            size_of::<Self>().saturating_add(
                contents
                    .capacity()
                    .saturating_mul(size_of::<InstanceContent>()),
            ),
            |sum, value| sum.saturating_add(value.heap_bytes()),
        );
        let mut budget =
            Budget::with_limit(graph.metadata_bytes().saturating_add(retained), maximum)?;
        let root = digest(&mut budget, graph.root())?;
        let context = SemanticContext {
            language_profile: text(&mut budget, &graph.semantic_context().language_profile)?,
            standard_bundle_digest: graph
                .semantic_context()
                .standard_bundle_digest
                .as_ref()
                .map(|value| digest(&mut budget, value))
                .transpose()?,
        };
        let mut modules = vector(&mut budget, graph.modules().len())?;
        for module in graph.modules() {
            modules.push(copy_module(&mut budget, module)?);
        }
        // This fixed ceiling also bounds the temporary permutation used below.
        let mut sources = vector(&mut budget, MAX_MODULES)?;
        let mut packages = vector(&mut budget, contents.len())?;
        let mut standard = temporary_vector::<String>(&mut budget, 64)?;
        let mut total_bytes = 0u64;
        for ((expected, instance), content) in graph.instances().iter().zip(&contents) {
            require(
                expected == content.instance(),
                "content preimages must match sorted instance order",
            )?;
            match (instance, content) {
                (
                    Instance::Local {
                        local_content_digest,
                        ..
                    },
                    InstanceContent::Local {
                        canonical_content, ..
                    },
                ) => {
                    require(
                        encoding::hexadecimal(canonical_content).as_slice()
                            == local_content_digest.as_str().as_bytes(),
                        "local content differs from its instance digest",
                    )?;
                    let document = Document::parse(canonical_content, &mut budget)?;
                    let admission = LocalAdmission {
                        graph,
                        owner: expected,
                        instance,
                    };
                    let manifest = read_manifest(
                        &admission,
                        document.root(),
                        &mut standard,
                        &mut budget,
                        true,
                    )?;
                    packages.push(read::package(
                        &admission,
                        manifest,
                        document.root().field("value")?.field("files")?,
                        &modules,
                        &mut sources,
                        &mut total_bytes,
                        &mut budget,
                    )?);
                    let charge = document.charge();
                    drop(document);
                    budget.release(charge);
                }
                (Instance::Published { .. }, InstanceContent::Published { .. }) => {
                    return Err(InputError(
                        "published content admission requires its authenticated payload provider",
                    ));
                }
                _ => return Err(InputError("instance and content preimage kinds differ")),
            }
        }
        require(
            standard.is_empty() != context.standard_bundle_digest.is_some(),
            "Standard context must match the complete manifest union",
        )?;
        require(
            packages.iter().map(|p| p.choices.len()).sum::<usize>() == modules.len(),
            "content module inventory differs from the admitted graph",
        )?;
        let charge = size_of::<Vec<String>>()
            + standard.capacity() * size_of::<String>()
            + standard.iter().map(String::capacity).sum::<usize>();
        drop(standard);
        budget.release(charge);
        sort_sources(&mut sources, &mut packages, &mut budget)?;
        Ok(Self {
            contents,
            modules,
            sources,
            packages,
            root,
            context,
            metadata_bytes: budget.used() - graph.metadata_bytes(),
        })
    }
    pub fn modules(&self) -> &[ModuleId] {
        &self.modules
    }
    pub fn sources(&self) -> &[ContentModule] {
        &self.sources
    }
    pub fn source(&self, module: &ModuleId, path: &str) -> Option<&ContentModule> {
        self.sources
            .binary_search_by(|value| {
                module_order(&value.module, module).then_with(|| value.path.as_str().cmp(path))
            })
            .ok()
            .map(|index| &self.sources[index])
    }
    pub fn contents(&self) -> &[InstanceContent] {
        &self.contents
    }
    pub fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    fn package(&self, instance: &Digest) -> Option<&PackageContent> {
        self.packages
            .binary_search_by(|p| p.instance.cmp(instance))
            .ok()
            .map(|i| &self.packages[i])
    }
}
fn sort_sources(
    sources: &mut [ContentModule],
    packages: &mut [PackageContent],
    budget: &mut Budget,
) -> Result<(), InputError> {
    let start = budget.used();
    let mut order = temporary_vector::<usize>(budget, sources.len())?;
    order.extend(0..sources.len());
    order.sort_unstable_by(|a, b| {
        module_order(&sources[*a].module, &sources[*b].module)
            .then_with(|| sources[*a].path.cmp(&sources[*b].path))
    });
    // Original index -> final index. Both vectors remain admitted while sorting.
    let mut permutation = temporary_vector::<usize>(budget, sources.len())?;
    permutation.resize(sources.len(), 0);
    for (new, old) in order.iter().enumerate() {
        permutation[*old] = new;
    }
    for package in packages {
        for choice in &mut package.choices {
            choice.ordinary = permutation[choice.ordinary];
            for index in &mut choice.alternatives {
                *index = permutation[*index];
            }
        }
    }
    for i in 0..sources.len() {
        while permutation[i] != i {
            let target = permutation[i];
            sources.swap(i, target);
            permutation.swap(i, target);
        }
    }
    drop(order);
    drop(permutation);
    budget.release(budget.used() - start);
    Ok(())
}
