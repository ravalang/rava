//! Checked canonical package graphs, independent of filesystem or source roles.
use super::{Digest, InputError, Instance, ModuleId, ModuleOwner, SemanticContext, encoding};
use std::{cmp::Ordering, mem::size_of};

pub(super) const MAX_INSTANCES: usize = 256;
pub(super) const MAX_MODULES: usize = 256;
pub(super) const MAX_EDGES: usize = 4096;
pub(super) const MAX_DEPTH: usize = 64;
pub(super) const MAX_METADATA_BYTES: usize = super::PACKAGE_METADATA_BYTES;

pub(super) struct Budget {
    used: usize,
    maximum: usize,
}
impl super::document::DocumentBudget for Budget {
    fn reserve_document(&mut self, bytes: usize) -> Result<(), InputError> {
        self.reserve(bytes)
    }
}
impl Budget {
    #[cfg(test)]
    pub(super) fn new(used: usize) -> Result<Self, InputError> {
        Self::with_limit(used, MAX_METADATA_BYTES)
    }
    pub(super) fn with_limit(used: usize, maximum: usize) -> Result<Self, InputError> {
        let mut value = Self {
            used: 0,
            maximum: maximum.min(MAX_METADATA_BYTES),
        };
        value.reserve(used)?;
        Ok(value)
    }
    pub(super) fn reserve(&mut self, bytes: usize) -> Result<(), InputError> {
        self.used = self
            .used
            .checked_add(bytes)
            .filter(|value| *value <= self.maximum)
            .ok_or(InputError(
                "package identity metadata exceeds the admitted allowance",
            ))?;
        Ok(())
    }
    pub(super) fn release(&mut self, bytes: usize) {
        self.used -= bytes;
    }
    pub(super) fn used(&self) -> usize {
        self.used
    }
    pub(super) fn vector<T>(&mut self, count: usize) -> Result<Vec<T>, InputError> {
        self.reserve(vector_bytes::<T>(count))?;
        let mut value = Vec::new();
        value
            .try_reserve_exact(count)
            .map_err(|_| InputError("cannot allocate package identity records"))?;
        Ok(value)
    }
    pub(super) fn text(&mut self, text: &str) -> Result<String, InputError> {
        self.reserve(text.len())?;
        let mut value = String::new();
        value
            .try_reserve_exact(text.len())
            .map_err(|_| InputError("cannot allocate package identity text"))?;
        value.push_str(text);
        Ok(value)
    }
}
pub(super) fn vector_bytes<T>(count: usize) -> usize {
    size_of::<Vec<T>>().saturating_add(count.saturating_mul(size_of::<T>()))
}
pub(super) fn require(value: bool, message: &'static str) -> Result<(), InputError> {
    value.then_some(()).ok_or(InputError(message))
}
pub(super) fn domain(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 1024
        && value.split('.').all(|part| {
            part.as_bytes().first().is_some_and(u8::is_ascii_uppercase)
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        })
}
pub(super) fn owner_parts(owner: &ModuleOwner) -> Option<(&str, &str)> {
    match owner {
        ModuleOwner::Local { instance } => Some((instance.as_str(), "local")),
        ModuleOwner::Published { instance } => Some((instance.as_str(), "published")),
        ModuleOwner::Standard { .. } => None,
    }
}
pub(super) fn module_order(left: &ModuleId, right: &ModuleId) -> Ordering {
    // Domain grammar is ASCII; ModuleId's canonical keys are domain, then owner.
    left.domain
        .cmp(&right.domain)
        .then_with(|| owner_parts(&left.owner).cmp(&owner_parts(&right.owner)))
}
fn record_bytes(instance: &Instance) -> usize {
    let context = instance.semantic_context();
    let mut bytes = context.language_profile.capacity().saturating_add(
        context
            .standard_bundle_digest
            .as_ref()
            .map_or(0, |value| value.storage_bytes()),
    );
    bytes = bytes.saturating_add(
        instance
            .dependencies()
            .len()
            .saturating_mul(size_of::<super::InstanceDependency>()),
    );
    for dependency in instance.dependencies() {
        bytes = bytes
            .saturating_add(dependency.alias.storage_bytes())
            .saturating_add(dependency.instance.storage_bytes());
    }
    match instance {
        Instance::Local {
            local_content_digest,
            dependencies,
            ..
        } => bytes
            .saturating_add(local_content_digest.storage_bytes())
            .saturating_add(
                (dependencies.capacity() - dependencies.len())
                    .saturating_mul(size_of::<super::InstanceDependency>()),
            ),
        Instance::Published {
            release,
            dependencies,
            ..
        } => bytes
            .saturating_add(release.content_digest.storage_bytes())
            .saturating_add(release.package.package_key.storage_bytes())
            .saturating_add(release.package.source_id.storage_bytes())
            .saturating_add(release.version.storage_bytes())
            .saturating_add(
                (dependencies.capacity() - dependencies.len())
                    .saturating_mul(size_of::<super::InstanceDependency>()),
            ),
    }
}

#[derive(Debug)]
pub struct CheckedInstanceGraph {
    root: Digest,
    instances: Vec<(Digest, Instance)>,
    modules: Vec<ModuleId>,
    metadata_bytes: usize,
}
impl CheckedInstanceGraph {
    pub fn admit(
        root: Digest,
        instances: Vec<(Digest, Instance)>,
        modules: Vec<ModuleId>,
    ) -> Result<Self, InputError> {
        Self::admit_with_metadata_limit(root, instances, modules, MAX_METADATA_BYTES)
    }
    pub fn admit_with_metadata_limit(
        root: Digest,
        instances: Vec<(Digest, Instance)>,
        modules: Vec<ModuleId>,
        maximum: usize,
    ) -> Result<Self, InputError> {
        require(
            !instances.is_empty() && instances.len() <= MAX_INSTANCES,
            "resolved graph needs 1–256 instances",
        )?;
        require(
            modules.len() <= MAX_MODULES,
            "resolved graph exceeds 256 nonstandard modules",
        )?;
        let mut budget = Budget::with_limit(
            size_of::<Self>().saturating_add(root.storage_bytes()),
            maximum,
        )?;
        budget.reserve(
            instances
                .capacity()
                .saturating_mul(size_of::<(Digest, Instance)>()),
        )?;
        budget.reserve(modules.capacity().saturating_mul(size_of::<ModuleId>()))?;
        for (index, (digest, instance)) in instances.iter().enumerate() {
            require(
                index == 0 || instances[index - 1].0 < *digest,
                "instances must be unique and sorted by digest",
            )?;
            budget.reserve(
                digest
                    .storage_bytes()
                    .saturating_add(record_bytes(instance)),
            )?;
            let dependencies = instance.dependencies();
            require(
                dependencies.len() <= super::MAX_DIRECT_EDGES,
                "instance exceeds 64 dependencies",
            )?;
            for (position, edge) in dependencies.iter().enumerate() {
                require(
                    position == 0 || dependencies[position - 1].alias < edge.alias,
                    "dependency aliases must be unique and sorted",
                )?;
                require(
                    !dependencies[..position].iter().any(|prior| {
                        prior
                            .alias
                            .as_str()
                            .eq_ignore_ascii_case(edge.alias.as_str())
                    }),
                    "dependency aliases collide by case",
                )?;
            }
        }
        // Fixed borrowed sorting and SHA state used by the canonical hash walk.
        let hash_scratch = encoding::instance_scratch_bytes();
        budget.reserve(hash_scratch)?;
        for (_, instance) in &instances {
            require(
                instance.semantic_context() == instances[0].1.semantic_context(),
                "instances disagree on semantic context",
            )?;
        }
        for (digest, instance) in &instances {
            require(
                encoding::instance_hash(instance)?.as_slice() == digest.as_str().as_bytes(),
                "instance digest differs from its canonical record",
            )?;
        }
        budget.release(hash_scratch);
        for (index, (_, instance)) in instances.iter().enumerate() {
            if let Instance::Published { release, .. } = instance {
                for (_, previous) in &instances[..index] {
                    if let Instance::Published {
                        release: previous, ..
                    } = previous
                    {
                        require(
                            release.package != previous.package
                                || release.version != previous.version
                                || release.content_digest == previous.content_digest,
                            "one published version has conflicting content",
                        )?;
                    }
                }
            }
        }
        let root_index = instances
            .binary_search_by(|(key, _)| key.cmp(&root))
            .map_err(|_| InputError("root instance is missing"))?;
        require(
            matches!(instances[root_index].1, Instance::Local { .. }),
            "resolved graph root must be local",
        )?;
        for (index, module) in modules.iter().enumerate() {
            require(domain(&module.domain), "module domain is invalid")?;
            require(
                index == 0 || module_order(&modules[index - 1], module) == Ordering::Less,
                "modules must be unique and canonically sorted",
            )?;
            let (digest, kind) = owner_parts(&module.owner).ok_or(InputError(
                "Standard modules belong to the separately verified catalog",
            ))?;
            let owner = instances
                .binary_search_by(|(key, _)| key.as_str().cmp(digest))
                .map_err(|_| InputError("module instance is missing"))?;
            require(
                matches!(
                    (&instances[owner].1, kind),
                    (Instance::Local { .. }, "local") | (Instance::Published { .. }, "published")
                ),
                "module owner kind differs from its instance",
            )?;
            require(
                !modules[..index].iter().any(|previous| {
                    previous.owner == module.owner
                        && previous.domain.eq_ignore_ascii_case(&module.domain)
                }),
                "module domains collide by case",
            )?;
            budget.reserve(
                module
                    .domain
                    .capacity()
                    .saturating_add(match &module.owner {
                        ModuleOwner::Local { instance } | ModuleOwner::Published { instance } => {
                            instance.storage_bytes()
                        }
                        ModuleOwner::Standard { .. } => unreachable!(),
                    }),
            )?;
        }
        validate_edges(&instances, root_index, &mut budget)?;
        Ok(Self {
            root,
            instances,
            modules,
            metadata_bytes: budget.used(),
        })
    }
    pub fn root(&self) -> &Digest {
        &self.root
    }
    pub fn instances(&self) -> &[(Digest, Instance)] {
        &self.instances
    }
    pub fn modules(&self) -> &[ModuleId] {
        &self.modules
    }
    pub fn instance(&self, digest: &str) -> Option<&Instance> {
        self.instances
            .binary_search_by(|(key, _)| key.as_str().cmp(digest))
            .ok()
            .map(|index| &self.instances[index].1)
    }
    pub fn contains_module(&self, module: &ModuleId) -> bool {
        self.modules
            .binary_search_by(|key| module_order(key, module))
            .is_ok()
    }
    pub fn semantic_context(&self) -> &SemanticContext {
        self.instances[0].1.semantic_context()
    }
    pub fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    pub fn into_parts(self) -> (Digest, Vec<(Digest, Instance)>, Vec<ModuleId>) {
        (self.root, self.instances, self.modules)
    }
}

fn validate_edges(
    instances: &[(Digest, Instance)],
    root: usize,
    budget: &mut Budget,
) -> Result<(), InputError> {
    let edges = instances
        .iter()
        .try_fold(0usize, |total, (_, value)| {
            total.checked_add(value.dependencies().len())
        })
        .ok_or(InputError("instance edge count overflow"))?;
    require(edges <= MAX_EDGES, "resolved graph exceeds 4096 edges")?;
    let count = instances.len();
    let before = budget.used();
    let mut offsets = budget.vector::<usize>(count + 1)?;
    let mut children = budget.vector::<usize>(edges)?;
    let mut indegree = budget.vector::<usize>(count)?;
    let mut depth = budget.vector::<usize>(count)?;
    let mut queue = budget.vector::<usize>(count)?;
    indegree.resize(count, 0);
    depth.resize(count, 0);
    for (_, instance) in instances {
        offsets.push(children.len());
        for edge in instance.dependencies() {
            let index = instances
                .binary_search_by(|(key, _)| key.cmp(&edge.instance))
                .map_err(|_| InputError("dependency instance is missing"))?;
            children.push(index);
            indegree[index] += 1;
        }
    }
    offsets.push(children.len());
    require(
        indegree[root] == 0,
        "root instance has an incoming dependency",
    )?;
    queue.push(root);
    depth[root] = 1;
    let mut next = 0;
    while next < queue.len() {
        let owner = queue[next];
        next += 1;
        for &child in &children[offsets[owner]..offsets[owner + 1]] {
            depth[child] = depth[child].max(depth[owner] + 1);
            require(depth[child] <= MAX_DEPTH, "resolved graph exceeds depth 64")?;
            indegree[child] -= 1;
            if indegree[child] == 0 {
                queue.push(child);
            }
        }
    }
    require(
        queue.len() == count,
        "resolved graph contains a cycle or unreachable instance",
    )?;
    drop((offsets, children, indegree, depth, queue));
    budget.release(budget.used() - before);
    Ok(())
}
