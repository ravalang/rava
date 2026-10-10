//! Imported checked names retain privacy and their original name-token spans.
use super::*;
use std::cmp::Ordering;

// The header operation borrows these exact inputs, then returns its owned
// Result. The preparation, operation and checked-Symbols callback borrows have
// separate live headers; the leaf also retains its borrowed header iterator.
pub(super) const WORKSPACE: usize = size_of::<(
    Option<PreparedModuleRef<'_, '_>>,
    &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    std::slice::Iter<'_, crate::elaboration::checked_rows::headers::CommonHeaderRef<'_>>,
    &mut Budget,
    &LinkedSymbols,
    &RefCell<Calls>,
    &mut BTreeMap<ModuleIdentity, Symbols>,
    CheckedSourceModule<'_>,
    Span,
    usize,
    Result<(), Diagnostic>,
)>()
    // The exact spelling query's adapter captures this borrowed charge pointer.
    + size_of::<&mut &mut dyn FnMut(usize) -> Result<(), Diagnostic>>()
    + Symbols::checked_work_metadata_bytes();

pub(super) fn collect(
    routes: &RowRoutes<'_, '_, '_>,
    imports: &mut PreparedImports<'_, '_>,
    linked: &LinkedSymbols,
    calls: &RefCell<Calls>,
    budget: &mut Budget,
) -> Result<BTreeMap<ModuleIdentity, Symbols>, Diagnostic> {
    let count = routes.plan().sources().len() + imports.source_modules().len();
    budget.reserve(tree::<ModuleIdentity, Symbols>(count))?;
    let mut namespaces = BTreeMap::new();
    let at = budget.span();
    let mut spellings = linked.entries().peekable();
    let spelling_workspace = std::mem::size_of_val(&spellings)
        + size_of::<Option<(&str, &SymbolKey)>>()
        + size_of::<Result<&str, Diagnostic>>()
        + size_of::<Ordering>();
    budget.reserve(spelling_workspace)?;
    for original in routes.plan().sources() {
        let module = original.declarations;
        imports.admit_work(
            (module.records.len()
                + module.variants.len()
                + module.aliases.len()
                + module.functions.len()
                + module.constants.len()
                + module.rules.len()
                + module.public.len()
                + module.imports.len()
                + module.tokens.len())
            .saturating_mul(16)
                + 1,
        )?;
        let bound = namespace_bound(original.declarations) + identity_bytes(original.owner);
        budget.reserve(bound)?;
        imports.admit_work(local_namespace_work(original.declarations))?;
        let symbols = Symbols::local(
            original.owner.domain().expect("Local domain"),
            original.declarations,
        )?;
        imports.admit_work(
            lookup_work(count, identity_bytes(original.owner)) + identity_bytes(original.owner) + 1,
        )?;
        let owner = original.owner.clone();
        reconcile(
            budget,
            bound,
            owner_bytes(&owner) + symbols.retained_bytes(),
        )?;
        if namespaces.insert(owner, symbols).is_some() {
            return Err(invalid(
                at,
                "Each selected local module needs one source namespace.",
            ));
        }
    }
    for index in 0..imports.source_modules().len() {
        let source = imports.source_modules()[index];
        imports.admit_work(source.declarations().len().saturating_mul(8) + 1)?;
        let bound = checked_bound(source) + identity_bytes(source.owner());
        budget.reserve(bound)?;
        let owner_work = identity_bytes(source.owner()) + 2;
        let headers_work = binary_work(imports.source_modules().len(), owner_work)
            .saturating_add(binary_work(imports.source_modules().len(), owner_work))
            .saturating_add(binary_work(imports.keys().len(), owner_work).saturating_mul(2));
        // The unchanged preparation lookup is admitted before its immutable
        // header view and mutable shared cursor are borrowed disjointly.
        imports.admit_work(headers_work)?;
        imports.with_headers_and_work(source.owner(), |headers, charge| {
            charge(4)?;
            let headers = headers.ok_or_else(|| {
                invalid(
                    at,
                    "Every prepared module needs its exact complete header inventory.",
                )
            })?;
            if !std::ptr::eq(headers.source().snapshot(), source.snapshot()) {
                return Err(invalid(
                    at,
                    "The prepared source namespace needs its exact stored wrapper.",
                ));
            }
            let symbols = Symbols::checked(headers.declarations(), at, &mut *charge)?;
            charge(
                headers.declarations().len().saturating_mul(32)
                    + source.declarations().len().saturating_mul(8)
                    + owner_work,
            )?;
            let owner = source.owner().clone();
            reconcile(
                budget,
                bound,
                owner_bytes(&owner) + symbols.retained_bytes(),
            )?;
            charge(lookup_work(namespaces.len(), owner_work))?;
            if namespaces.insert(owner, symbols).is_some() {
                return Err(invalid(
                    at,
                    "Prepared and selected module namespaces must be distinct.",
                ));
            }
            charge(headers.declarations().len().saturating_mul(2) + 1)?;
            let mut authored_bytes = 0usize;
            for header in headers.declarations() {
                charge(header.key().name.len())?;
                authored_bytes = authored_bytes
                    .saturating_add(header.key().name.iter().map(String::len).sum::<usize>());
            }
            charge(
                (calls.borrow().declarations.len() + calls.borrow().symbols.len())
                    .saturating_mul(32)
                    + 1,
            )?;
            let calls_before = calls_bytes(&calls.borrow());
            let calls_bound = calls_bound(
                headers.declarations().len() + 1,
                source.owner(),
                authored_bytes + 32,
                26,
            );
            budget.reserve(calls_bound)?;
            let mut calls = calls.borrow_mut();
            // Every header in this view already joins this exact checked owner.
            // Inspect the bundle/domain once, then only the candidate alias name.
            charge(identity_bytes(source.owner()).saturating_mul(2) + 5)?;
            // A bundled carrier's module installs its private kernel beside the
            // public alias (Design 112).
            let carrier_module = match source.owner() {
                ModuleIdentity::Standard {
                    bundle_digest,
                    domain,
                } if bundle_digest == rava_stdlib::BUNDLE_DIGEST => rava_core::standard::CARRIERS
                    .iter()
                    .find(|carrier| carrier.domain == domain),
                _ => None,
            };
            let mut carrier_alias = false;
            charge(headers.declarations().len().saturating_add(1))?;
            for header in headers.declarations() {
                charge(32)?;
                let key = header.key();
                let spelling = loop {
                    charge(5)?;
                    let Some(&(spelling, candidate)) = spellings.peek() else {
                        return Err(invalid(
                            header.name_span(),
                            "Each imported header needs its receiving spelling.",
                        ));
                    };
                    match LinkedSymbols::compare_key_with_work(candidate, key, &mut |n| charge(n))?
                    {
                        Ordering::Less => {
                            spellings.next();
                        }
                        Ordering::Equal => {
                            spellings.next();
                            break spelling;
                        }
                        Ordering::Greater => {
                            return Err(invalid(
                                header.name_span(),
                                "Each imported header needs its receiving spelling.",
                            ));
                        }
                    }
                };
                charge(
                    key_bytes(key)
                        .saturating_add(key.name.len().saturating_mul(3))
                        .saturating_add(spelling.len()),
                )?;
                let origin = DeclarationOrigin {
                    key: key.clone(),
                    public: header.public(),
                };
                let replaced = match key.kind {
                    SymbolKind::Record | SymbolKind::Variant | SymbolKind::Alias => {
                        charge(lookup_work(calls.declarations.len(), spelling.len()))?;
                        calls.declarations.insert(spelling.into(), origin)
                    }
                    SymbolKind::Function
                    | SymbolKind::Rule
                    | SymbolKind::Constant
                    | SymbolKind::Noun
                    | SymbolKind::Members => {
                        charge(lookup_work(calls.symbols.len(), spelling.len() + 1))?;
                        calls.symbols.insert((key.kind, spelling.into()), origin)
                    }
                    _ => {
                        return Err(invalid(
                            header.name_span(),
                            "Imported Calls require original top-level declarations.",
                        ));
                    }
                };
                if replaced.is_some() {
                    return Err(invalid(
                        header.name_span(),
                        "Each checked declaration needs one receiving Calls origin.",
                    ));
                }
                if let Some(carrier) = carrier_module
                    && key.kind == SymbolKind::Alias
                {
                    charge(2 * carrier.alias.len() + 4)?;
                    carrier_alias |= key.name == [carrier.alias];
                }
            }
            if let Some(carrier) = carrier_module.filter(|_| carrier_alias) {
                let kernel = crate::standard_intrinsics::kernel_binding(carrier);
                charge(
                    owner_work
                        + carrier.kernel.len()
                        + kernel.len()
                        + 4
                        + lookup_work(calls.declarations.len(), kernel.len()),
                )?;
                calls.declarations.insert(
                    kernel.into(),
                    DeclarationOrigin {
                        key: SymbolKey {
                            module: source.owner().clone(),
                            kind: SymbolKind::Builtin,
                            name: vec![carrier.kernel.into()],
                        },
                        public: false,
                    },
                );
            }
            charge((calls.declarations.len() + calls.symbols.len()).saturating_mul(32) + 1)?;
            reconcile(budget, calls_bound, calls_bytes(&calls) - calls_before)
        })?;
    }
    drop(spellings);
    budget.release(spelling_workspace);
    Ok(namespaces)
}

fn checked_bound(source: CheckedSourceModule<'_>) -> usize {
    let count = source.declarations().len();
    let text = source
        .declarations()
        .map(|d| d.key().name.iter().map(String::len).sum::<usize>())
        .sum::<usize>();
    // Field keys conservatively contribute to all seven namespace trees too.
    4 * tree::<String, ()>(count)
        + tree::<(String, String), SymbolKind>(count)
        + tree::<(String, String), Span>(count)
        + tree::<String, Vec<String>>(count)
        + text.saturating_mul(4)
        + count.saturating_mul(32 + 4 * size_of::<String>())
}
pub(super) fn retained(namespaces: &BTreeMap<ModuleIdentity, Symbols>) -> usize {
    tree::<ModuleIdentity, Symbols>(namespaces.len())
        + namespaces
            .iter()
            .map(|(owner, symbols)| owner_bytes(owner) + symbols.retained_bytes())
            .sum::<usize>()
}
fn reconcile(budget: &mut Budget, reserved: usize, actual: usize) -> Result<(), Diagnostic> {
    if actual > reserved {
        budget.reserve(actual - reserved)?;
    } else {
        budget.release(reserved - actual);
    }
    Ok(())
}
pub(super) fn owner_bytes(owner: &ModuleIdentity) -> usize {
    match owner {
        ModuleIdentity::Project { domain } => domain.capacity(),
        ModuleIdentity::Local { instance, domain }
        | ModuleIdentity::Published { instance, domain } => instance.capacity() + domain.capacity(),
        ModuleIdentity::Standard {
            bundle_digest,
            domain,
        } => bundle_digest.capacity() + domain.capacity(),
        ModuleIdentity::Core { catalog_digest } => catalog_digest.capacity(),
        ModuleIdentity::Standalone { domain } => domain.as_ref().map_or(0, String::capacity),
    }
}
fn origin_bytes(origin: &DeclarationOrigin) -> usize {
    owner_bytes(&origin.key.module)
        + origin.key.name.capacity() * size_of::<String>()
        + origin.key.name.iter().map(String::capacity).sum::<usize>()
}
fn calls_bytes(calls: &Calls) -> usize {
    tree::<String, DeclarationOrigin>(calls.declarations.len())
        + tree::<(SymbolKind, String), DeclarationOrigin>(calls.symbols.len())
        + calls
            .declarations
            .iter()
            .map(|(name, origin)| name.capacity() + origin_bytes(origin))
            .sum::<usize>()
        + calls
            .symbols
            .iter()
            .map(|((_, name), origin)| name.capacity() + origin_bytes(origin))
            .sum::<usize>()
}
