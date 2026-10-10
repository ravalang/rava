//! Checked import branches retain the caller's chosen original physical target.
use super::{
    identity::{copy_string, invalid, storage, vector},
    inputs::{LocalMetadataBudget, LocalNode},
    linked_symbols::copy_owner,
    materialized::{CheckedSourceGraph, PhysicalModuleSource, PhysicalSourceId},
};
use crate::package::diagnostics as d;
use rava_source::{
    Diagnostic, Span,
    diagnostic::{Explanation, FactValue, Reason},
    identity::ModuleIdentity,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ImportBranch {
    Own,
    Standard,
    Dependency,
}
#[derive(Debug)]
pub struct CheckedImport {
    source: ModuleIdentity,
    physical_source: PhysicalSourceId,
    span: Span,
    alias: String,
    target: ModuleIdentity,
    branch: ImportBranch,
    binding: Option<Span>,
    physical_target: PhysicalSourceId,
}
impl CheckedImport {
    pub fn source(&self) -> &ModuleIdentity {
        &self.source
    }
    pub fn physical_source(&self) -> PhysicalSourceId {
        self.physical_source
    }
    pub fn span(&self) -> Span {
        self.span
    }
    pub fn alias(&self) -> &str {
        &self.alias
    }
    pub fn target(&self) -> &ModuleIdentity {
        &self.target
    }
    pub fn branch(&self) -> ImportBranch {
        self.branch
    }
    pub fn binding(&self) -> Option<Span> {
        self.binding
    }
    pub fn physical_target(&self) -> PhysicalSourceId {
        self.physical_target
    }
}
mod standalone;
pub(crate) use standalone::check_standalone_example_imports;

pub(crate) trait ImportSources {
    fn discovery(&self) -> &super::LocalDiscovery;
    fn sources(&self) -> &[PhysicalModuleSource];
    fn modules(&self) -> &[super::materialized::MaterializedModule];
}
impl ImportSources for CheckedSourceGraph {
    fn discovery(&self) -> &super::LocalDiscovery {
        self.discovery()
    }
    fn sources(&self) -> &[PhysicalModuleSource] {
        self.sources()
    }
    fn modules(&self) -> &[super::materialized::MaterializedModule] {
        self.modules()
    }
}

impl<T: ImportSources> ImportSources for std::sync::Arc<T> {
    fn discovery(&self) -> &super::LocalDiscovery {
        self.as_ref().discovery()
    }
    fn sources(&self) -> &[PhysicalModuleSource] {
        self.as_ref().sources()
    }
    fn modules(&self) -> &[super::materialized::MaterializedModule] {
        self.as_ref().modules()
    }
}

struct Candidate<'a> {
    target: &'a PhysicalModuleSource,
    branch: ImportBranch,
    binding: Option<Span>,
}
fn failure(path: &str, at: Span, detail: &str, candidates: &[Candidate<'_>]) -> Diagnostic {
    let mut e = Explanation::new(if candidates.len() > 1 {
        Reason::ModuleCollision
    } else {
        Reason::ImportMissing
    });
    d::name(&mut e, path, "imported module", Some(at));
    if candidates.len() > 1 {
        for candidate in candidates {
            e.fact(
                FactValue::Source {
                    name: candidate.target.snapshot().name().into(),
                    byte_offset: None,
                    byte_length: None,
                },
                candidate.binding,
            );
        }
    } else {
        e.fact(
            FactValue::Alternatives {
                namespace: "import branch".into(),
                owner: None,
                names: vec![
                    "a mapped domain in this package".into(),
                    "an admitted Standard domain".into(),
                    "a direct dependency alias and exported domain".into(),
                ],
            },
            Some(at),
        );
    }
    d::requirement(&mut e, "R065", detail, Some(at));
    let mut diagnostic = d::finish(
        "E_IMPORT",
        "R065",
        format!(
            "`{path}` {}",
            if candidates.len() > 1 {
                "matches several module bindings."
            } else {
                "has no accessible module binding here."
            }
        ),
        Some(at),
        e,
        detail,
    );
    for candidate in candidates {
        if let Some(binding) = candidate.binding {
            d::related(
                &mut diagnostic,
                binding,
                "This manifest binding supplies a candidate.",
            );
        }
    }
    diagnostic
}
fn source_domain(source: &PhysicalModuleSource) -> &str {
    match source.module() {
        ModuleIdentity::Local { domain, .. } | ModuleIdentity::Standard { domain, .. } => domain,
        _ => unreachable!("local materializer admits Local and Standard sources"),
    }
}
fn target<'a>(
    graph: &'a impl ImportSources,
    index: &[usize],
    node: Option<LocalNode>,
    domain: &str,
) -> Option<&'a PhysicalModuleSource> {
    index
        .binary_search_by(|&i| {
            let source = &graph.sources()[i];
            source
                .node()
                .cmp(&node)
                .then_with(|| source_domain(source).cmp(domain))
        })
        .ok()
        .map(|i| &graph.sources()[index[i]])
}
fn module<'a>(
    graph: &'a impl ImportSources,
    source: &PhysicalModuleSource,
) -> Option<&'a super::materialized::MaterializedModule> {
    graph
        .modules()
        .binary_search_by(|module| module.owner.cmp(source.module()))
        .ok()
        .map(|i| &graph.modules()[i])
}

pub(super) fn check_imports(
    graph: &impl ImportSources,
    budget: &mut LocalMetadataBudget,
) -> Result<Vec<CheckedImport>, Diagnostic> {
    let count = graph
        .sources()
        .iter()
        .try_fold(0usize, |n, source| {
            let unit = module(graph, source)?;
            n.checked_add(unit.parsed.module.imports.len())
        })
        .ok_or_else(|| {
            invalid(
                "Every physical source needs a checked semantic module.",
                None,
            )
        })?;
    let mut result = vector(count, budget, None)?;
    let source_index = source_index(graph, budget)?;
    for source in graph.sources() {
        let unit = module(graph, source).expect("count checked every owner");
        check_unit_imports(
            graph,
            &source_index,
            source.node(),
            source.snapshot(),
            source.module(),
            &unit.parsed.module.imports,
            &mut result,
            budget,
        )?;
    }
    result.sort_unstable_by_key(|row| (row.physical_source, row.span.range().start));
    budget.release(storage::<usize>(source_index.capacity()));
    Ok(result)
}

fn source_index(
    graph: &impl ImportSources,
    budget: &mut LocalMetadataBudget,
) -> Result<Vec<usize>, Diagnostic> {
    let mut index = vector(graph.sources().len(), budget, None)?;
    index.extend(0..graph.sources().len());
    index.sort_unstable_by(|&a, &b| {
        let a = &graph.sources()[a];
        let b = &graph.sources()[b];
        a.node()
            .cmp(&b.node())
            .then_with(|| source_domain(a).cmp(source_domain(b)))
    });
    Ok(index)
}

/// Resolve a generated public consumer in the selected application's environment.
pub(crate) fn check_example_imports(
    graph: &impl ImportSources,
    source: &rava_source::SourceSnapshot,
    owner: &ModuleIdentity,
    module: &rava_syntax::Module,
    retained_bytes: usize,
) -> Result<(Vec<CheckedImport>, usize), Diagnostic> {
    let mut budget = LocalMetadataBudget::from_retained(retained_bytes, source.span(0..0).ok())?;
    let before = budget.used();
    let budget = &mut budget;
    let index = source_index(graph, budget)?;
    let mut result = vector(module.imports.len(), budget, source.span(0..0).ok())?;
    check_unit_imports(
        graph,
        &index,
        Some(LocalNode(0)),
        source,
        owner,
        &module.imports,
        &mut result,
        budget,
    )?;
    budget.release(storage::<usize>(index.capacity()));
    Ok((result, budget.used() - before))
}

#[allow(clippy::too_many_arguments)]
fn check_unit_imports(
    graph: &impl ImportSources,
    source_index: &[usize],
    node: Option<LocalNode>,
    source: &rava_source::SourceSnapshot,
    owner: &ModuleIdentity,
    imports: &[rava_syntax::Import],
    result: &mut Vec<CheckedImport>,
    budget: &mut LocalMetadataBudget,
) -> Result<(), Diagnostic> {
    check_aliases(source, imports, budget)?;
    for import in imports {
        let project_span = |span: Span| {
            source.span(span.range()).map_err(|_| {
                invalid(
                    "The import range must belong to the selected original source.",
                    source.span(0..0).ok(),
                )
            })
        };
        let at = project_span(import.domain_span)?;
        let alias_at = project_span(import.alias_span)?;
        if import.alias == "Core" {
            return Err(d::alias(
                &import.alias,
                alias_at,
                None,
                "Core is reserved for built-in names. Choose another import alias.",
            ));
        }
        let mut candidates: [Option<Candidate<'_>>; 3] = [None, None, None];
        let mut count = 0;
        let mut missing = "Choose a mapped domain, an admitted Standard domain, or a direct dependency alias followed by an exported domain.";
        if let Some(node) = node {
            let captured = &graph.discovery().nodes()[node.number() as usize];
            if let Some(target) = target(graph, source_index, Some(node), &import.domain) {
                candidates[count] = Some(Candidate {
                    target,
                    branch: ImportBranch::Own,
                    binding: captured.manifest().span(
                        captured.manifest_source(),
                        &["modules", &import.domain],
                        false,
                    ),
                });
                count += 1;
            }
            if crate::standard::admits_catalog_domain(
                &captured.manifest().standard,
                &import.domain,
            )? && let Some(target) = target(graph, source_index, None, &import.domain)
            {
                candidates[count] = Some(Candidate {
                    target,
                    branch: ImportBranch::Standard,
                    binding: captured
                        .manifest()
                        .standard_span(captured.manifest_source(), &import.domain),
                });
                count += 1;
            }
            if let Some((alias, domain)) = import.domain.split_once('.')
                && let Some(edge) = graph
                    .discovery()
                    .edges()
                    .binary_search_by(|edge| {
                        edge.from()
                            .cmp(&node)
                            .then_with(|| edge.alias().as_str().cmp(alias))
                    })
                    .ok()
                    .map(|i| &graph.discovery().edges()[i])
            {
                let dependency = &graph.discovery().nodes()[edge.to().number() as usize];
                if dependency
                    .manifest()
                    .package
                    .as_ref()
                    .is_some_and(|p| p.exports.iter().any(|export| export == domain))
                {
                    if let Some(target) = target(graph, source_index, Some(edge.to()), domain) {
                        candidates[count] = Some(Candidate {
                            target,
                            branch: ImportBranch::Dependency,
                            binding: Some(edge.origin().span()),
                        });
                        count += 1;
                    }
                } else {
                    missing =
                        "The selected dependency must export this domain in its package metadata.";
                }
            }
        } else if let Some(target) = target(graph, source_index, None, &import.domain) {
            candidates[count] = Some(Candidate {
                target,
                branch: ImportBranch::Standard,
                binding: None,
            });
            count += 1;
        }
        if count != 1 {
            let present = candidates.iter().filter_map(Option::as_ref);
            let mut e = failure(&import.domain, at, missing, &[]);
            if count > 1 {
                // Three stack slots cover the only admitted resolution branches.
                let mut explanation = Explanation::new(Reason::ModuleCollision);
                d::name(
                    &mut explanation,
                    &import.domain,
                    "imported module",
                    Some(at),
                );
                for candidate in present {
                    explanation.fact(
                        FactValue::Source {
                            name: candidate.target.snapshot().name().into(),
                            byte_offset: None,
                            byte_length: None,
                        },
                        candidate.binding,
                    );
                    if let Some(binding) = candidate.binding {
                        d::related(&mut e, binding, "This binding also matches the import.");
                    }
                }
                d::requirement(
                    &mut explanation,
                    "R065",
                    "Rename a manifest dependency alias or mapped domain so this import selects exactly one module.",
                    Some(at),
                );
                e.message = format!("`{}` matches several module bindings.", import.domain).into();
                e.explanation = Some(Box::new(explanation));
                e.notes = vec!["Rename a manifest dependency alias or mapped domain so this import selects exactly one module.".into()];
            }
            return Err(e);
        }
        let selected = candidates[0].take().expect("one candidate");
        result.push(CheckedImport {
            source: copy_owner(owner, budget, Some(at))?,
            physical_source: PhysicalSourceId::of(source),
            span: project_span(import.span)?,
            alias: copy_string(&import.alias, budget, Some(alias_at))?,
            target: copy_owner(selected.target.module(), budget, Some(at))?,
            branch: selected.branch,
            binding: selected.binding,
            physical_target: PhysicalSourceId::of(selected.target.snapshot()),
        });
    }
    Ok(())
}

fn check_aliases(
    source: &rava_source::SourceSnapshot,
    imports: &[rava_syntax::Import],
    budget: &mut LocalMetadataBudget,
) -> Result<(), Diagnostic> {
    let mut alias_order = vector(imports.len(), budget, source.span(0..0).ok())?;
    alias_order.extend(0..imports.len());
    alias_order.sort_unstable_by(|&a, &b| imports[a].alias.cmp(&imports[b].alias).then(a.cmp(&b)));
    for pair in alias_order.windows(2) {
        let (previous, current) = (&imports[pair[0]], &imports[pair[1]]);
        if previous.alias == current.alias {
            let at = source
                .span(current.alias_span.range())
                .map_err(|_| invalid("The import alias must retain its original range.", None))?;
            let previous = source.span(previous.alias_span.range()).map_err(|_| {
                invalid(
                    "The prior import alias must retain its original range.",
                    None,
                )
            })?;
            return Err(d::alias(
                &current.alias,
                at,
                Some(previous),
                "Each import in a module needs a distinct alias.",
            ));
        }
    }
    budget.release(storage::<usize>(alias_order.capacity()));
    drop(alias_order);
    Ok(())
}
