//! The representative headers retain this capture's exact original row bytes.
use super::*;
use crate::package::local::CapturedLocalFile;

const WORKSPACE: usize = size_of::<Vec<&CapturedLocalFile>>()
    + size_of::<CheckedSourceModule<'static>>()
    + 16 * size_of::<usize>();

pub(super) fn validate(
    modules: &ConfiguredModuleSet,
    store: &CheckedRowStore<'_>,
    completed: &[(&Digest, &StoredDependencyId)],
    inventories: &[CommonHeaderInventory<'_>],
    budget: &mut Budget,
    work: &mut Work,
) -> Result<(), Diagnostic> {
    let at = budget.span();
    budget.reserve(WORKSPACE)?;
    for (&(digest, dependency), headers) in completed.iter().zip(inventories) {
        let before = budget.used();
        let groups = modules.normalized().physical_groups();
        let group = work::find(groups, |(key, _)| {
            work.step(key.as_str().len() + digest.as_str().len())?;
            Ok(key.cmp(digest))
        })?
        .and_then(|index| groups[index].1.first())
        .ok_or_else(|| {
            invalid(
                "An imported instance needs its captured physical representative.",
                at,
            )
        })?;
        let number = group.number() as usize;
        let normalized = modules.normalized().nodes().get(number);
        let captured = modules.discovery().nodes().get(number);
        let (Some(normalized), Some(captured)) = (normalized, captured) else {
            return Err(invalid(
                "An imported physical representative needs its exact captured node.",
                at,
            ));
        };
        work.step(digest.as_str().len() + normalized.instance_digest().as_str().len())?;
        if normalized.node() != *group
            || normalized.instance_digest() != digest
            || captured.id() != *group
        {
            return Err(invalid(
                "The imported representative must retain its exact instance and physical node.",
                at,
            ));
        }
        let first = store
            .dependency_rows(dependency, at)?
            .first()
            .ok_or_else(|| {
                invalid(
                    "A completed import needs its representative checked row.",
                    at,
                )
            })?;
        let checked = store.row(first, at)?;
        let name = checked.row_name();
        let row = modules.content().source_row(digest, name, budget.remaining())
            .map_err(|error| if error.is_limit() {
                budget.failure(MAXIMUM.saturating_add(1))
            } else {
                invalid("The imported checked representative needs this capture's exact source row.", at)
            })?;
        budget.reserve(row.metadata_bytes())?;
        let common = store.common(dependency, at)?;
        work.step(common.modules().len())?;
        if row.sources().count() != common.modules().len() {
            return Err(invalid(
                "Imported headers must cover the complete captured module row.",
                at,
            ));
        }
        let mut files = budget.vector(captured.files().len())?;
        for file in captured.files() {
            work.step(1)?;
            files.push(file);
        }
        work::sort(&mut files, |a, b| {
            work.step(a.path().as_str().len() + b.path().as_str().len())?;
            Ok(a.path().cmp(b.path()))
        })?;
        for (module, content) in common.modules().iter().zip(row.sources()) {
            let source = headers.source_module(module.owner(), at)?;
            let ModuleIdentity::Local { instance, domain } = source.owner() else {
                return Err(invalid(
                    "A Local import needs its exact Local module owner.",
                    at,
                ));
            };
            work.step(
                instance.len()
                    + digest.as_str().len()
                    + domain.len()
                    + content.module().domain.len(),
            )?;
            if instance != digest.as_str() || domain != &content.module().domain {
                return Err(invalid(
                    "Imported module identities must match their complete captured row.",
                    at,
                ));
            }
            let index = work::find(&files, |file| {
                work.step(file.path().as_str().len() + content.path().len())?;
                Ok(file.path().as_str().cmp(content.path()))
            })?
            .ok_or_else(|| invalid("An imported source needs its captured original path.", at))?;
            let original = files[index];
            let expected = original.source();
            let actual = source.snapshot();
            work.step(
                original.digest().as_str().len()
                    + content.digest().as_str().len()
                    + source.content_digest().len()
                    + actual.name().len()
                    + expected.name().len(),
            )?;
            if original.length() != content.length()
                || original.digest() != content.digest()
                || source.content_digest() != content.digest().as_str()
                || actual.file() != expected.file()
                || actual.revision() != expected.revision()
                || actual.name() != expected.name()
                || !std::ptr::eq(actual.text(), expected.text())
            {
                return Err(invalid(
                    "The imported module must retain this capture's exact original snapshot and backing bytes.",
                    at,
                ));
            }
        }
        drop(files);
        drop(row);
        budget.release(budget.used() - before);
    }
    budget.release(WORKSPACE);
    Ok(())
}
