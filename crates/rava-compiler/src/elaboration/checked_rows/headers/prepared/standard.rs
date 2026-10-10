//! Exact checked Standard authority joins the same captured inventory as Local.
use super::*;

pub(super) fn inventory<'s>(
    modules: &'s ConfiguredModuleSet,
    store: &'s CheckedRowStore<'_>,
    standard: Option<&StoredStandardId>,
    budget: &mut Budget,
    work: &mut Work,
) -> Result<Option<StandardHeaderInventory<'s>>, Diagnostic> {
    let at = budget.span();
    let captured = modules
        .sources()
        .iter()
        .filter(|source| matches!(source.module(), ModuleIdentity::Standard { .. }));
    work.step(modules.sources().len())?;
    let count = captured.clone().count();
    let id = match (count, standard) {
        (0, None) => return Ok(None),
        (0, Some(_)) => {
            return Err(invalid(
                "An empty captured Standard union needs no checked Standard handle.",
                at,
            ));
        }
        (_, None) => {
            return Err(invalid(
                "The captured Standard union needs its exact successful checked owner.",
                at,
            ));
        }
        (_, Some(id)) => id,
    };
    if !store.standard_matches(id, modules, at)? {
        return Err(invalid(
            "The checked Standard owner must retain this exact captured module set.",
            at,
        ));
    }
    let common = store.standard_common(id, at)?;
    work.step(common.modules().len())?;
    if common.modules().len() != count {
        return Err(invalid(
            "The checked Standard owner needs the complete captured module inventory.",
            at,
        ));
    }
    let headers = store.standard_headers(id, at, budget.used() - store.metadata_bytes())?;
    budget.reserve(headers.peak_metadata_bytes())?;
    budget.release(headers.peak_metadata_bytes() - headers.metadata_bytes());
    for source in captured {
        work.owners(source.module(), source.module())?;
        let expected = source.snapshot();
        let domain = source.module().domain().expect("captured Standard domain");
        work.tree_name_lookup(64, domain)?;
        let catalog = crate::standard::captured_entry(domain).ok_or_else(|| {
            invalid(
                "Every prepared Standard original needs its compiled catalog identity.",
                at,
            )
        })?;
        work.step(
            expected.name().len()
                + catalog.sha256.len()
                + source.relative_path().len()
                + catalog.path.len(),
        )?;
        let actual = source_module(&headers, source.module(), work, at)?;
        if actual.content_digest() != catalog.sha256
            || source.relative_path() != catalog.path
            || !std::ptr::eq(actual.snapshot(), expected.as_ref())
            || actual.snapshot().file() != expected.file()
            || actual.snapshot().revision() != expected.revision()
            || actual.snapshot().name() != expected.name()
            || !std::ptr::eq(actual.snapshot().text(), expected.text())
        {
            return Err(invalid(
                "Standard preparation needs the captured original snapshots, paths and backing bytes.",
                at,
            ));
        }
    }
    // The destination Option is inline in PreparedImports; retain only the
    // inventory's newly owned declaration backing after this header transfer.
    budget.release(size_of::<StandardHeaderInventory>());
    Ok(Some(headers))
}

pub(super) fn source_module<'a>(
    headers: &StandardHeaderInventory<'a>,
    owner: &ModuleIdentity,
    work: &mut Work,
    at: Span,
) -> Result<CheckedSourceModule<'a>, Diagnostic> {
    headers.source_module_with_work(owner, at, &mut |count| work.step(count))
}
