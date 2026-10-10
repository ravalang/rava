//! Dependency-first source rows borrow their exact complete captured originals.
use super::super::{
    CapturedLocalFile, CapturedLocalNode, LocalNode, configured_modules::ConfiguredModuleSet,
    diagnostics, inputs::LocalMetadataBudget,
};
use crate::package::external::{Digest, MAX_DEPTH, MAX_EDGES, MAX_INSTANCES};
use rava_source::{
    Diagnostic, SourceSnapshot,
    package_identity::{ContentModule, ContentSourceRow, InputError, ModuleOwner},
};
use sha2::{Digest as _, Sha256};
use std::mem::size_of;

pub(crate) struct RowSchedule<'a> {
    modules: &'a ConfiguredModuleSet,
    order: Vec<usize>,
    metadata_bytes: usize,
    _peak_metadata_bytes: usize,
}
pub(crate) struct RowOriginals<'a> {
    row: ContentSourceRow<'a>,
    sources: Vec<RowOriginal<'a>>,
    metadata_bytes: usize,
    _peak_metadata_bytes: usize,
}
pub(crate) struct RowOriginal<'a> {
    node: LocalNode,
    content: &'a ContentModule,
    captured: &'a CapturedLocalFile,
}
struct Frame {
    instance: usize,
    next: usize,
}
pub(super) fn input(source: &SourceSnapshot, message: &str) -> Diagnostic {
    diagnostics::input(
        Some(source),
        source.span(0..0).ok(),
        "schedule every declared source row",
        message,
    )
}
fn shared(source: &SourceSnapshot, error: InputError) -> Diagnostic {
    if error.is_limit() {
        diagnostics::limit(
            "source-row metadata bytes",
            crate::package::external::MAX_METADATA_BYTES,
            crate::package::external::MAX_METADATA_BYTES + 1,
            source.span(0..0).ok(),
        )
    } else {
        input(source, error.0)
    }
}
/// Containing values admit their Vec headers; this helper admits backing storage.
pub(super) fn vector<T>(
    count: usize,
    budget: &mut LocalMetadataBudget,
    source: &SourceSnapshot,
) -> Result<Vec<T>, Diagnostic> {
    let at = source.span(0..0).ok();
    budget.reserve(count.saturating_mul(size_of::<T>()), at)?;
    let mut values = Vec::new();
    values
        .try_reserve_exact(count)
        .map_err(|_| input(source, "The host could not reserve source-row indexes."))?;
    budget.reserve(
        values
            .capacity()
            .saturating_sub(count)
            .saturating_mul(size_of::<T>()),
        at,
    )?;
    Ok(values)
}
impl<'a> RowSchedule<'a> {
    pub(crate) fn new(
        modules: &'a ConfiguredModuleSet,
        additional_retained: usize,
    ) -> Result<Self, Diagnostic> {
        let source = modules.discovery().nodes()[0].manifest_source();
        let at = source.span(0..0).ok();
        let baseline = modules.metadata_bytes().saturating_add(additional_retained);
        let mut budget = LocalMetadataBudget::from_retained(baseline, at)?;
        budget.reserve(size_of::<Self>(), at)?;
        let instances = modules.instances().instances();
        if instances.is_empty() || instances.len() > MAX_INSTANCES {
            return Err(input(
                source,
                "The source schedule requires the admitted bounded instance graph.",
            ));
        }
        let mut order = vector(instances.len(), &mut budget, source)?;
        let before_scratch = budget.used();
        budget.reserve(size_of::<Vec<u8>>() + size_of::<Vec<Frame>>(), at)?;
        let mut state = vector::<u8>(instances.len(), &mut budget, source)?;
        state.resize(instances.len(), 0);
        let mut stack = vector::<Frame>(MAX_DEPTH, &mut budget, source)?;
        let root = instances
            .binary_search_by(|(key, _)| key.cmp(modules.instances().root()))
            .map_err(|_| {
                input(
                    source,
                    "The source schedule needs its admitted root instance.",
                )
            })?;
        state[root] = 1;
        stack.push(Frame {
            instance: root,
            next: 0,
        });
        let mut edges = 0usize;
        while let Some(frame) = stack.last_mut() {
            let current = frame.instance;
            let dependencies = instances[current].1.dependencies();
            if let Some(dependency) = dependencies.get(frame.next) {
                frame.next += 1;
                edges += 1;
                if edges > MAX_EDGES {
                    return Err(diagnostics::limit(
                        "scheduled dependency edges",
                        MAX_EDGES,
                        edges,
                        at,
                    ));
                }
                let child = instances
                    .binary_search_by(|(key, _)| key.cmp(&dependency.instance))
                    .map_err(|_| {
                        input(
                            source,
                            "A scheduled dependency needs its admitted instance.",
                        )
                    })?;
                match state[child] {
                    2 => continue,
                    1 => {
                        return Err(input(
                            source,
                            "The source schedule contains a dependency cycle.",
                        ));
                    }
                    _ => {}
                }
                if stack.len() == MAX_DEPTH {
                    return Err(diagnostics::limit(
                        "scheduled dependency depth",
                        MAX_DEPTH,
                        MAX_DEPTH + 1,
                        at,
                    ));
                }
                state[child] = 1;
                stack.push(Frame {
                    instance: child,
                    next: 0,
                });
            } else {
                stack.pop();
                state[current] = 2;
                order.push(current);
            }
        }
        if order.len() != instances.len() {
            return Err(input(
                source,
                "Every admitted instance must be reachable from the source schedule root.",
            ));
        }
        let peak_metadata_bytes = budget.used() - baseline;
        let scratch = budget.used() - before_scratch;
        drop(stack);
        drop(state);
        budget.release(scratch);
        Ok(Self {
            modules,
            order,
            metadata_bytes: budget.used() - baseline,
            _peak_metadata_bytes: peak_metadata_bytes,
        })
    }
    pub(crate) fn instances(&self) -> impl Iterator<Item = &'a Digest> + '_ {
        self.order
            .iter()
            .map(|&index| &self.modules.instances().instances()[index].0)
    }
    pub(super) fn modules(&self) -> &'a ConfiguredModuleSet {
        self.modules
    }
    pub(crate) fn sources(&self) -> &'a [ContentModule] {
        self.modules.content().sources()
    }
    pub(crate) fn original_for(
        &self,
        content: &'a ContentModule,
    ) -> Result<RowOriginal<'a>, Diagnostic> {
        let fallback = self.modules.discovery().nodes()[0].manifest_source();
        let index = self
            .sources()
            .binary_search_by(|candidate| source_order(candidate, content));
        if !index.is_ok_and(|index| std::ptr::eq(&self.sources()[index], content)) {
            return Err(input(
                fallback,
                "The source record must belong to this exact complete captured graph.",
            ));
        }
        let ModuleOwner::Local { instance } = &content.module().owner else {
            return Err(input(
                fallback,
                "A scheduled local source needs its local instance owner.",
            ));
        };
        let representative = self.representative(instance)?;
        let source = representative.manifest_source();
        let file = exact_file(representative, content)?;
        for &node in self
            .modules
            .normalized()
            .physical_nodes(instance)
            .expect("representative checked")
        {
            let physical = self.physical(instance, node, source)?;
            let other = exact_file(physical, content)?;
            if other.source().text().as_bytes() != file.source().text().as_bytes() {
                return Err(input(
                    other.source(),
                    "Equivalent physical sources must retain the same exact original bytes.",
                ));
            }
        }
        Ok(RowOriginal {
            node: representative.id(),
            content,
            captured: file,
        })
    }
    fn representative(&self, instance: &Digest) -> Result<&'a CapturedLocalNode, Diagnostic> {
        let fallback = self.modules.discovery().nodes()[0].manifest_source();
        if !self.instances().any(|key| key == instance) {
            return Err(input(
                fallback,
                "The requested instance is absent from this source schedule.",
            ));
        }
        let first = self
            .modules
            .normalized()
            .physical_nodes(instance)
            .and_then(|nodes| nodes.first())
            .ok_or_else(|| {
                input(
                    fallback,
                    "A scheduled instance needs its complete captured physical originals.",
                )
            })?;
        self.physical(instance, *first, fallback)
    }
    fn physical(
        &self,
        instance: &Digest,
        node: LocalNode,
        at: &SourceSnapshot,
    ) -> Result<&'a CapturedLocalNode, Diagnostic> {
        let normalized = self
            .modules
            .normalized()
            .nodes()
            .get(node.number() as usize);
        let captured = self.modules.discovery().nodes().get(node.number() as usize);
        match (normalized, captured) {
            (Some(normalized), Some(captured))
                if normalized.node() == node
                    && normalized.instance_digest() == instance
                    && captured.id() == node =>
            {
                Ok(captured)
            }
            _ => Err(input(
                at,
                "The scheduled physical node must retain its exact normalized instance and original identity.",
            )),
        }
    }
    pub(crate) fn manifest_source(
        &self,
        instance: &Digest,
    ) -> Result<&'a SourceSnapshot, Diagnostic> {
        Ok(self.representative(instance)?.manifest_source())
    }
    pub(crate) fn row_names(
        &self,
        instance: &Digest,
    ) -> Result<impl Iterator<Item = Option<&'a str>> + '_, Diagnostic> {
        let source = self.representative(instance)?.manifest_source();
        let canonical = self
            .instances()
            .find(|key| *key == instance)
            .ok_or_else(|| {
                input(
                    source,
                    "The requested instance is absent from this source schedule.",
                )
            })?;
        self.modules.content().row_names(canonical).ok_or_else(|| {
            input(
                source,
                "The scheduled instance needs its complete declared source rows.",
            )
        })
    }
    pub(crate) fn originals(
        &self,
        instance: &Digest,
        name: Option<&str>,
        additional_retained: usize,
    ) -> Result<RowOriginals<'a>, Diagnostic> {
        let representative = self.representative(instance)?;
        let source = representative.manifest_source();
        let at = source.span(0..0).ok();
        let baseline = self
            .modules
            .metadata_bytes()
            .saturating_add(self.metadata_bytes)
            .saturating_add(additional_retained);
        let mut budget = LocalMetadataBudget::from_retained(baseline, at)?;
        // ContentSourceRow admits its embedded header; RowOriginals admits the rest.
        budget.reserve(
            size_of::<RowOriginals<'_>>() - size_of::<ContentSourceRow<'_>>(),
            at,
        )?;
        let row = self
            .modules
            .content()
            .source_row(instance, name, budget.remaining())
            .map_err(|error| shared(source, error))?;
        budget.reserve(row.metadata_bytes(), at)?;
        let mut sources = vector(row.sources().count(), &mut budget, source)?;
        for content in row.sources() {
            if !matches!(&content.module().owner, ModuleOwner::Local { instance: owner } if owner == instance)
            {
                return Err(input(
                    source,
                    "Each source row must retain its exact local instance owner.",
                ));
            }
            sources.push(self.original_for(content)?);
        }
        let metadata_bytes = budget.used() - baseline;
        Ok(RowOriginals {
            row,
            sources,
            metadata_bytes,
            _peak_metadata_bytes: metadata_bytes,
        })
    }
    pub(crate) fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    #[cfg(test)]
    pub(crate) fn peak_metadata_bytes(&self) -> usize {
        self._peak_metadata_bytes
    }
}
/// CompleteContentGraph orders local sources by domain, owner, then path.
pub(super) fn source_order(left: &ContentModule, right: &ContentModule) -> std::cmp::Ordering {
    left.module()
        .domain
        .cmp(&right.module().domain)
        .then_with(|| left.module().owner.cmp(&right.module().owner))
        .then_with(|| left.path().cmp(right.path()))
}
fn exact_file<'a>(
    node: &'a CapturedLocalNode,
    content: &ContentModule,
) -> Result<&'a CapturedLocalFile, Diagnostic> {
    let file = node
        .files()
        .iter()
        .find(|file| file.path().as_str() == content.path())
        .ok_or_else(|| {
            input(
                node.manifest_source(),
                "A scheduled source needs its exact captured relative path.",
            )
        })?;
    if file.length() != content.length()
        || file.digest() != content.digest()
        || file.source().text().len() as u64 != content.length()
        || !matches_digest(file.source().text().as_bytes(), content.digest())
    {
        return Err(input(
            file.source(),
            "The scheduled original must match its complete content length, digest and bytes.",
        ));
    }
    Ok(file)
}
fn matches_digest(bytes: &[u8], expected: &Digest) -> bool {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let actual = Sha256::digest(bytes);
    actual.iter().enumerate().all(|(index, byte)| {
        expected.as_str().as_bytes()[2 * index] == HEX[(byte >> 4) as usize]
            && expected.as_str().as_bytes()[2 * index + 1] == HEX[(byte & 15) as usize]
    })
}
impl<'a> RowOriginals<'a> {
    pub(crate) fn row(&self) -> &ContentSourceRow<'a> {
        &self.row
    }
    pub(crate) fn sources(&self) -> &[RowOriginal<'a>] {
        &self.sources
    }
    pub(crate) fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    pub(crate) fn peak_metadata_bytes(&self) -> usize {
        self._peak_metadata_bytes
    }
}
impl<'a> RowOriginal<'a> {
    pub(crate) fn node(&self) -> LocalNode {
        self.node
    }
    pub(crate) fn content(&self) -> &'a ContentModule {
        self.content
    }
    pub(crate) fn captured(&self) -> &'a CapturedLocalFile {
        self.captured
    }
}
#[cfg(test)]
mod tests;
