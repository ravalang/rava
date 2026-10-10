use super::*;
use crate::package::{diagnostics as d, local::CapturedLocalNode};
use rava_source::{
    SourceSnapshot,
    diagnostic::{Explanation, FactValue, Reason},
};

pub(super) fn domain(owner: &ModuleIdentity) -> &str {
    match owner {
        ModuleIdentity::Local { domain, .. } | ModuleIdentity::Standard { domain, .. } => domain,
        _ => unreachable!("captured row owners are Local or Standard"),
    }
}
pub(super) fn originals<'captured>(
    schedule: &RowSchedule<'captured>,
    plan: &RowPlan<'_, 'captured>,
) -> Result<(), Diagnostic> {
    let fallback = schedule.modules().discovery().nodes()[0].manifest_source();
    let originals = plan.originals().sources();
    if originals.len() != plan.sources().len() {
        return Err(input(
            fallback,
            "The routed source table must match its complete original row.",
        ));
    }
    for (original, source) in originals.iter().zip(plan.sources()) {
        let expected = schedule.original_for(original.content())?;
        if expected.node() != original.node()
            || !std::ptr::eq(expected.captured(), original.captured())
            || !std::ptr::eq(source.source, original.captured().source())
            || !matches!(source.owner, ModuleIdentity::Local { instance, domain }
                if instance == plan.originals().row().instance().as_str()
                && domain == &original.content().module().domain)
            || source.declarations.domain.as_deref() != Some(domain(source.owner))
        {
            return Err(input(
                fallback,
                "Every route must borrow the row's exact captured source and parsed module identity.",
            ));
        }
        for import in &source.declarations.imports {
            for span in [import.span, import.domain_span, import.alias_span] {
                source.source.slice(span).map_err(|_| {
                    input(
                        source.source,
                        "The import must retain its exact original file, revision and byte range.",
                    )
                })?;
            }
        }
    }
    Ok(())
}
#[derive(Clone, Copy)]
enum CandidateTarget<'a> {
    Own(usize),
    Standard(usize),
    Dependency {
        instance: &'a Digest,
        domain: &'a str,
    },
}
#[derive(Clone, Copy)]
struct Candidate<'a> {
    target: CandidateTarget<'a>,
    binding: Option<Span>,
    source: &'a SourceSnapshot,
}
fn missing(import: &rava_syntax::Import, detail: &str, binding: Option<Span>) -> Diagnostic {
    let at = import.domain_span;
    let mut explanation = Explanation::new(Reason::ImportMissing);
    d::name(
        &mut explanation,
        &import.domain,
        "imported module",
        Some(at),
    );
    explanation.fact(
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
    d::requirement(&mut explanation, "R065", detail, Some(at));
    let mut diagnostic = d::finish(
        "E_IMPORT",
        "R065",
        format!("`{}` has no accessible module binding here.", import.domain),
        Some(at),
        explanation,
        detail,
    );
    if let Some(binding) = binding {
        d::related(
            &mut diagnostic,
            binding,
            "This manifest binding supplies the dependency.",
        );
    }
    diagnostic
}
fn collision(import: &rava_syntax::Import, candidates: &[Option<Candidate<'_>>]) -> Diagnostic {
    let at = import.domain_span;
    let mut explanation = Explanation::new(Reason::ModuleCollision);
    d::name(
        &mut explanation,
        &import.domain,
        "imported module",
        Some(at),
    );
    for candidate in candidates.iter().flatten() {
        explanation.fact(
            FactValue::Source {
                name: candidate.source.name().into(),
                byte_offset: None,
                byte_length: None,
            },
            candidate.binding,
        );
    }
    let detail = "Rename a manifest dependency alias or mapped domain so this import selects exactly one module.";
    d::requirement(&mut explanation, "R065", detail, Some(at));
    let mut error = d::finish(
        "E_IMPORT",
        "R065",
        format!("`{}` matches several module bindings.", import.domain),
        Some(at),
        explanation,
        detail,
    );
    for candidate in candidates.iter().flatten() {
        if let Some(binding) = candidate.binding {
            d::related(&mut error, binding, "This binding also matches the import.");
        }
    }
    error
}
fn captured<'a>(
    modules: &'a ConfiguredModuleSet,
    plan: &RowPlan<'_, '_>,
    source: usize,
) -> &'a CapturedLocalNode {
    &modules.discovery().nodes()[plan.originals().sources()[source].node().number() as usize]
}
#[allow(clippy::too_many_arguments)]
pub(super) fn target(
    modules: &ConfiguredModuleSet,
    plan: &RowPlan<'_, '_>,
    source: usize,
    import: &rava_syntax::Import,
    standard: &[usize],
    store: &CheckedRowStore<'_>,
    completed: &[(&Digest, &StoredDependencyId)],
    budget: &mut LocalMetadataBudget,
) -> Result<(RowTarget, Option<Span>), Diagnostic> {
    if import.alias == "Core" {
        return Err(d::alias(
            &import.alias,
            import.alias_span,
            None,
            "Core is reserved for built-in names. Choose another import alias.",
        ));
    }
    let caller = captured(modules, plan, source);
    let mut candidates = [None; 3];
    let mut count = 0;
    if let Ok(index) = plan
        .sources()
        .binary_search_by(|source| domain(source.owner).cmp(&import.domain))
    {
        candidates[count] = Some(Candidate {
            target: CandidateTarget::Own(index),
            source: plan.sources()[index].source,
            binding: caller.manifest.build_manifest().and_then(|manifest| {
                let path = plan.originals().sources()[index].content().path();
                manifest
                    .sources()
                    .binary_search_by(|source| source.path().cmp(path))
                    .ok()
                    .map(|index| &manifest.sources()[index])
                    .filter(|source| source.domain() == import.domain)
                    .and_then(|source| source.span())
            }),
        });
        count += 1;
    }
    if crate::standard::admits_catalog_domain(&caller.manifest().standard, &import.domain)?
        && let Ok(index) = standard.binary_search_by(|&index| {
            domain(modules.sources()[index].module()).cmp(&import.domain)
        })
    {
        let index = standard[index];
        candidates[count] = Some(Candidate {
            target: CandidateTarget::Standard(index),
            source: modules.sources()[index].snapshot(),
            binding: caller
                .manifest()
                .standard_span(caller.manifest_source(), &import.domain),
        });
        count += 1;
    }
    let mut detail = "Choose a mapped domain, an admitted Standard domain, or a direct dependency alias followed by an exported domain.";
    let mut failed_binding = None;
    if let Some((alias, exported_domain)) = import.domain.split_once('.')
        && let Ok(index) = modules.discovery().edges().binary_search_by(|edge| {
            edge.from()
                .cmp(&caller.id())
                .then_with(|| edge.alias().as_str().cmp(alias))
        })
    {
        let edge = &modules.discovery().edges()[index];
        let child = &modules.discovery().nodes()[edge.to().number() as usize];
        let child_identity = &modules.normalized().nodes()[edge.to().number() as usize];
        let binding = edge.origin().span();
        let canonical = modules
            .instances()
            .instance(plan.originals().row().instance().as_str())
            .and_then(|instance| {
                instance
                    .dependencies()
                    .iter()
                    .find(|edge| edge.alias.as_str() == alias)
            });
        if canonical
            .is_none_or(|dependency| &dependency.instance != child_identity.instance_digest())
            || child_identity.node() != edge.to()
            || child.id() != edge.to()
        {
            return Err(missing(
                import,
                "The captured dependency binding must match this row's normalized instance edge.",
                Some(binding),
            ));
        }
        if child
            .manifest()
            .package
            .as_ref()
            .is_some_and(|package| package.exports.iter().any(|name| name == exported_domain))
        {
            // Manifest admission already establishes an exact mapped module for every export.
            candidates[count] = Some(Candidate {
                target: CandidateTarget::Dependency {
                    instance: child_identity.instance_digest(),
                    domain: exported_domain,
                },
                binding: Some(binding),
                source: child.manifest_source(),
            });
            count += 1;
        } else {
            detail = "The selected dependency must export this domain in its package metadata.";
            failed_binding = Some(binding);
        }
    }
    if count == 0 {
        return Err(missing(import, detail, failed_binding));
    }
    if count > 1 {
        return Err(collision(import, &candidates));
    }
    let candidate = candidates[0].expect("one matching branch");
    let target = match candidate.target {
        CandidateTarget::Own(source) => RowTarget::Own { source },
        CandidateTarget::Standard(source) => RowTarget::Standard { source },
        CandidateTarget::Dependency { instance, domain } => {
            let handle = completed.binary_search_by(|(key, _)| key.cmp(&instance)).ok()
                .map(|index| completed[index].1)
                .ok_or_else(|| missing(import,
                    "Complete every declared source row of this dependency before checking this import.", candidate.binding))?;
            let module = ModuleIdentity::Local {
                instance: copy_string(instance.as_str(), budget, Some(import.domain_span))?,
                domain: copy_string(domain, budget, Some(import.domain_span))?,
            };
            if store
                .common(handle, import.domain_span)?
                .module(&module)
                .is_none()
            {
                return Err(missing(
                    import,
                    "The completed dependency must retain this exact exported module contract.",
                    candidate.binding,
                ));
            }
            RowTarget::Dependency {
                _dependency: handle.clone(),
                module,
            }
        }
    };
    Ok((target, candidate.binding))
}
pub(super) fn aliases(
    plan: &RowPlan<'_, '_>,
    ranges: &[Range<usize>],
    order: &[usize],
) -> Result<(), Diagnostic> {
    let original = |index: usize| {
        let source = ranges.partition_point(|range| range.end <= index);
        (
            source,
            &plan.sources()[source].declarations.imports[index - ranges[source].start],
        )
    };
    for pair in order.windows(2) {
        let (source_a, a) = original(pair[0]);
        let (source_b, b) = original(pair[1]);
        if source_a == source_b && a.alias == b.alias {
            return Err(d::alias(
                &b.alias,
                b.alias_span,
                Some(a.alias_span),
                "Each import in a module needs a distinct alias.",
            ));
        }
    }
    Ok(())
}
fn copy_string(
    value: &str,
    budget: &mut LocalMetadataBudget,
    at: Option<Span>,
) -> Result<String, Diagnostic> {
    budget.reserve(value.len(), at)?;
    let mut copy = String::new();
    copy.try_reserve_exact(value.len())
        .map_err(|_| crate::package::local::identity::allocation(at))?;
    budget.reserve(copy.capacity().saturating_sub(value.len()), at)?;
    copy.push_str(value);
    Ok(copy)
}
