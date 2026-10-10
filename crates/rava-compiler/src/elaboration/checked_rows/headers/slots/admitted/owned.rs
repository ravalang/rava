//! New provenance backing copies the representative and fresh receiving IDs.
use super::*;

pub(super) fn text(
    value: &str,
    budget: &mut Budget,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<String, Diagnostic> {
    charge(2)?;
    let bytes = value.len();
    charge(bytes.saturating_add(2))?;
    budget.reserve(bytes)?;
    let mut result = String::new();
    result.try_reserve_exact(bytes).map_err(|_| {
        budget.failure(
            budget
                .used()
                .saturating_add(budget.remaining())
                .saturating_add(1),
        )
    })?;
    budget.reserve(result.capacity().saturating_sub(bytes))?;
    result.push_str(value);
    Ok(result)
}
fn key(
    value: &SymbolKey,
    budget: &mut Budget,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<SymbolKey, Diagnostic> {
    charge(4)?;
    let mut name = budget.vector(value.name.len())?;
    for piece in &value.name {
        charge(1)?;
        name.push(text(piece, budget, charge)?);
    }
    let module = match &value.module {
        ModuleIdentity::Standalone { domain } => ModuleIdentity::Standalone {
            domain: domain
                .as_ref()
                .map(|text_value| text(text_value, budget, charge))
                .transpose()?,
        },
        ModuleIdentity::Project { domain } => ModuleIdentity::Project {
            domain: text(domain, budget, charge)?,
        },
        ModuleIdentity::Core { catalog_digest } => ModuleIdentity::Core {
            catalog_digest: text(catalog_digest, budget, charge)?,
        },
        ModuleIdentity::Standard {
            bundle_digest,
            domain,
        } => ModuleIdentity::Standard {
            bundle_digest: text(bundle_digest, budget, charge)?,
            domain: text(domain, budget, charge)?,
        },
        ModuleIdentity::Local { instance, domain } => ModuleIdentity::Local {
            instance: text(instance, budget, charge)?,
            domain: text(domain, budget, charge)?,
        },
        ModuleIdentity::Published { instance, domain } => ModuleIdentity::Published {
            instance: text(instance, budget, charge)?,
            domain: text(domain, budget, charge)?,
        },
    };
    Ok(SymbolKey {
        module,
        kind: value.kind,
        name,
    })
}
pub(super) fn origin(
    value: &CheckedOrigin,
    receiving: &[usize],
    budget: &mut Budget,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<CheckedOrigin, Diagnostic> {
    charge(7)?;
    let declaration = key(&value.declaration, budget, charge)?;
    let content_digest = text(&value.source.content_digest, budget, charge)?;
    let mut rigids = budget.vector(receiving.len())?;
    for id in receiving {
        charge(2)?;
        rigids.push(*id);
    }
    Ok(CheckedOrigin {
        declaration,
        source: SnapshotRef {
            file: value.source.file,
            revision: value.source.revision,
            content_digest,
        },
        declaration_span: value.declaration_span,
        derivation: value.derivation,
        rigids,
    })
}
type Workspace<'a> = (
    [&'a str; 2],
    &'a CheckedOrigin,
    &'a [usize],
    String,
    SymbolKey,
    ModuleIdentity,
    SnapshotRef,
    Vec<String>,
    Vec<usize>,
    CheckedOrigin,
    Result<String, Diagnostic>,
    Result<SymbolKey, Diagnostic>,
    Result<CheckedOrigin, Diagnostic>,
    &'a mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    [usize; 4],
);
pub(super) fn workspace_bytes() -> usize {
    size_of::<Workspace<'_>>()
}
