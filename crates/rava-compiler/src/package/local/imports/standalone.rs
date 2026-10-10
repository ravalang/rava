//! Generated consumers import the selected standalone domain and captured Standard.
use super::*;

pub(crate) fn check_standalone_example_imports(
    package: &crate::package::Package,
    source: &rava_source::SourceSnapshot,
    owner: &ModuleIdentity,
    module: &rava_syntax::Module,
    retained_bytes: usize,
) -> Result<(Vec<CheckedImport>, usize), Diagnostic> {
    let at = source.span(0..0).ok();
    let mut budget = LocalMetadataBudget::from_retained(retained_bytes, at)?;
    let before = budget.used();
    let mut result = vector(module.imports.len(), &mut budget, at)?;
    check_aliases(source, &module.imports, &mut budget)?;
    for import in &module.imports {
        let project_span = |span: Span| {
            source.span(span.range()).map_err(|_| {
                invalid(
                    "The import range must belong to the selected original source.",
                    at,
                )
            })
        };
        let span = project_span(import.domain_span)?;
        let alias_span = project_span(import.alias_span)?;
        if import.alias == "Core" {
            return Err(d::alias(
                &import.alias,
                alias_span,
                None,
                "Core is reserved for built-in names. Choose another import alias.",
            ));
        }
        let mut selected = package.modules.values().filter(|unit| match unit.owner() {
            ModuleIdentity::Standalone {
                domain: Some(domain),
            }
            | ModuleIdentity::Standard { domain, .. } => domain == &import.domain,
            _ => false,
        });
        let target = selected.next().ok_or_else(|| {
            failure(
                &import.domain,
                span,
                "Choose the selected standalone domain or one of its captured Standard domains.",
                &[],
            )
        })?;
        if selected.next().is_some() {
            return Err(invalid(
                "This import must identify exactly one selected domain.",
                Some(span),
            ));
        }
        result.push(CheckedImport {
            source: copy_owner(owner, &mut budget, Some(span))?,
            physical_source: PhysicalSourceId::of(source),
            span: project_span(import.span)?,
            alias: copy_string(&import.alias, &mut budget, Some(alias_span))?,
            target: copy_owner(target.owner(), &mut budget, Some(span))?,
            branch: if matches!(target.owner(), ModuleIdentity::Standard { .. }) {
                ImportBranch::Standard
            } else {
                ImportBranch::Own
            },
            binding: None,
            physical_target: PhysicalSourceId::of(&target.source),
        });
    }
    Ok((result, budget.used() - before))
}
