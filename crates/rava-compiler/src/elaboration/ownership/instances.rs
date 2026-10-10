//! Concrete generic ownership traverses every exact completed implementation.
use super::*;
use rava_source::identity::{InlineType, SymbolKey};
use std::mem::size_of;
mod admission;
mod canonical;
use types::TypeRecipe;
mod paths;
mod walk;
use admission::tree;
pub(super) use admission::{Ledger, Receipt};
pub(super) use paths::{Paths, paths};

struct Actuals {
    values: Vec<Actual>,
    _buffer: Receipt,
}
struct Collection<T> {
    values: Vec<T>,
    buffer: Receipt,
}
impl<T> Collection<T> {
    fn new(ledger: &Ledger) -> Result<Self, Diagnostic> {
        let (values, buffer) = ledger.vector(0)?;
        Ok(Self { values, buffer })
    }
    fn push(&mut self, ledger: &Ledger, value: T) -> Result<(), Diagnostic> {
        let before = ledger.used();
        crate::metadata::admission::push(Some(ledger), &mut self.values, value)?;
        self.buffer.absorb(ledger.retained_since(before));
        Ok(())
    }
}
struct EntryOwner<'a, 'm> {
    value: Box<Entry<'a, 'm>>,
    _allocation: Receipt,
}
struct Entry<'a, 'm> {
    view: checked_rows::CheckedRowView<'a, 'm>,
    ordinal: usize,
    actuals: Actuals,
    at: Span,
    _receipt: Receipt,
}
impl<'a, 'm> Entry<'a, 'm> {
    fn body(&self) -> &'a Function {
        self.view.checker().functions[self.ordinal]
            .as_ref()
            .expect("admitted affine body")
    }
    fn context<'s>(&'s self, ledger: &'s Ledger, state_bytes: usize) -> Context<'a, 's, 'm> {
        Context {
            checker: self.view.checker(),
            specialization: Some(Specialization {
                signature: &self.body().signature,
                owner: &self
                    .body()
                    .source_origin
                    .as_ref()
                    .expect("admitted affine original")
                    .declaration,
                actuals: &self.actuals.values,
                ledger,
                state_bytes,
            }),
        }
    }
}
pub(super) fn invalid(at: Span, detail: &str) -> Diagnostic {
    interface_concepts::reference_failure("concrete affine instance", detail, at)
}
pub(super) fn borrowed_changed(f: &Function, p: &Parameter) -> Diagnostic {
    crate::package::diagnostics::interface_mismatch(
        &f.name,
        "declared source mode",
        "concrete instance",
        &format!("borrowing mode for parameter `{}`", p.label),
        "borrowed",
        "consumed",
        p.binding.span,
        f.span,
    )
}

pub(in crate::elaboration) fn check_imported_instances(
    checker: &Checker<'_>,
    store: &checked_rows::store::CheckedRowStore<'_>,
    retained_metadata: usize,
    at: Span,
) -> Result<usize, Diagnostic> {
    let ledger = Ledger::new(retained_metadata, at)?;
    run(checker, store, &ledger, at)?;
    Ok(ledger.peak())
}
fn run<'a, 'm>(
    checker: &'a Checker<'m>,
    store: &'a checked_rows::store::CheckedRowStore<'_>,
    ledger: &Ledger,
    at: Span,
) -> Result<(), Diagnostic> {
    let _workspace = ledger.ticket(
        checked_rows::store::CheckedRowStore::function_query_workspace_bytes()
            + types::shape_query_workspace_bytes()
            + types::shape_recipe_workspace_bytes()
            + (rava_syntax::MAX_DEPTH + 1)
                * (size_of::<walk::Frame<'_>>()
                    + size_of::<Ty>() * 4
                    + size_of::<TypeRecipe<'_>>() * 4
                    + size_of::<Paths>() * 2)
            + workspace_controls(),
    )?;
    let mut entries = Collection::<EntryOwner<'a, 'm>>::new(ledger)?;
    let view = checked_rows::CheckedRowView::new(checker);
    for (ordinal, function) in checker.functions.iter().enumerate() {
        ledger.step(3, at)?;
        let Some(function) = function else { continue };
        if function.signature.rigids.is_empty() {
            publish(
                ledger,
                &mut entries,
                entry(
                    view,
                    ordinal,
                    Actuals {
                        values: vec![],
                        _buffer: ledger.ticket(0)?,
                    },
                    ledger,
                    function.span,
                )?,
            )?;
        }
    }
    // Checked instance rows without a concrete caller stay symbolic. Their
    // source edges are revisited when a concrete caller body is reached.
    for (ordinal, arguments, at) in &checker.generic_instances {
        ledger.step(4, *at)?;
        let mut determined = true;
        for argument in arguments {
            if !canonical::concrete(checker, argument, ledger, *at, 0)? {
                determined = false;
                break;
            }
        }
        if !determined {
            continue;
        }
        let callable = view.callable(*ordinal, *at)?;
        let caller = Context {
            checker,
            specialization: Some(Specialization {
                signature: callable.signature,
                owner: &callable.origin.declaration,
                actuals: &[],
                ledger,
                state_bytes: 0,
            }),
        };
        let mut pending = Collection::new(ledger)?;
        discover(
            &caller,
            view,
            *ordinal,
            arguments,
            store,
            ledger,
            *at,
            &mut pending,
        )?;
        for candidate in pending.values.drain(..) {
            publish(ledger, &mut entries, candidate)?;
        }
    }
    let mut cursor = 0;
    let mut specialized = 0usize;
    while cursor < entries.values.len() {
        ledger.step(4, at)?;
        let current = &entries.values[cursor].value;
        let function = current.body();
        validate_signature(function, ledger, current.at)?;
        let context = current.context(ledger, 0);
        if !function.signature.rigids.is_empty() {
            specialized += 1;
            if specialized > MAX_SPECIALIZATIONS {
                return Err(type_diagnostics::limit(
                    "affine specializations",
                    MAX_SPECIALIZATIONS,
                    specialized,
                    "R052",
                    current.at,
                ));
            }
            if current
                .actuals
                .values
                .iter()
                .any(|actual| !actual.paths.is_empty())
            {
                let state_bytes = walk::state_envelope(&context, function, ledger)?;
                let context = current.context(ledger, state_bytes);
                check_context(&context, function)?;
            }
        }
        let mut pending = Collection::new(ledger)?;
        walk::body(
            function,
            ledger,
            &mut |_binding| Ok(()),
            &mut |_ty, _span| Ok(()),
            &mut |target, span| {
                if let Target::Named(ordinal, arguments) = target {
                    discover(
                        &context,
                        current.view,
                        *ordinal,
                        arguments,
                        store,
                        ledger,
                        span,
                        &mut pending,
                    )?;
                }
                Ok(())
            },
        )?;
        for candidate in pending.values.drain(..) {
            publish(ledger, &mut entries, candidate)?;
        }
        cursor += 1;
    }
    drop(entries);
    Ok(())
}
fn workspace_controls() -> usize {
    // Canonical substitution retains one complete partly built identity and
    // fallible result per source level. Worklist/lookup controls overlap it;
    // their Vec/Box backing is separately admitted by Collection/EntryOwner.
    type CanonicalFrame<'a> = (
        &'a InlineType,
        &'a SymbolKey,
        InlineType,
        SymbolKey,
        std::slice::Iter<'a, InlineType>,
        std::slice::Iter<'a, rava_source::identity::InlineParameter>,
        Result<InlineType, Diagnostic>,
        [usize; 8],
        Span,
    );
    size_of::<Ledger>()
        + size_of::<Receipt>() * 4
        + size_of::<Collection<EntryOwner<'static, 'static>>>()
        + size_of::<Collection<Entry<'static, 'static>>>()
        + size_of::<Result<Entry<'static, 'static>, Diagnostic>>()
        + (MAX_TYPE_DEPTH + 1) * size_of::<CanonicalFrame<'_>>()
}
fn validate_signature(f: &Function, ledger: &Ledger, at: Span) -> Result<(), Diagnostic> {
    ledger.step(5, at)?;
    if f.signature.rigids.len() != f.signature.generic_names.len()
        || f.signature.rigids.len() > rava_core::MAX_PARAMETERS
    {
        return Err(invalid(
            at,
            "An affine function keeps its complete ordered generic inventory.",
        ));
    }
    for (ordinal, rigid) in f.signature.rigids.iter().enumerate() {
        for prior in &f.signature.rigids[..ordinal] {
            ledger.step(2, at)?;
            if prior == rigid {
                return Err(invalid(at, "Affine generic rigid ordinals are unique."));
            }
        }
    }
    Ok(())
}
fn entry<'a, 'm>(
    view: checked_rows::CheckedRowView<'a, 'm>,
    ordinal: usize,
    actuals: Actuals,
    ledger: &Ledger,
    at: Span,
) -> Result<Entry<'a, 'm>, Diagnostic> {
    ledger.step(5, at)?;
    let function = view
        .checker()
        .functions
        .get(ordinal)
        .and_then(Option::as_ref)
        .ok_or_else(|| {
            invalid(
                at,
                "Every affine implementation needs its exact borrowed checked body.",
            )
        })?;
    validate_signature(function, ledger, at)?;
    if function.source_origin.is_none() {
        return Err(invalid(
            at,
            "An affine implementation retains its exact original declaration.",
        ));
    }
    if actuals.values.len() != function.signature.rigids.len() {
        return Err(invalid(
            at,
            "Every affine generic ordinal needs its exact concrete caller actual.",
        ));
    }
    let receipt = ledger.ticket(size_of::<Entry<'a, 'm>>())?;
    Ok(Entry {
        view,
        ordinal,
        actuals,
        at,
        _receipt: receipt,
    })
}
#[allow(clippy::too_many_arguments)]
fn discover<'a, 'm>(
    caller: &Context<'_, '_, '_>,
    view: checked_rows::CheckedRowView<'a, 'm>,
    ordinal: usize,
    arguments: &[Ty],
    store: &'a checked_rows::store::CheckedRowStore<'_>,
    ledger: &Ledger,
    at: Span,
    pending: &mut Collection<Entry<'a, 'm>>,
) -> Result<(), Diagnostic> {
    ledger.step(6, at)?;
    let callable = view.callable(ordinal, at)?;
    if callable.signature.rigids.len() != arguments.len() {
        return Err(invalid(
            at,
            "The called affine actual inventory matches its complete declaration order.",
        ));
    }
    if let Some(slot) = view.imported_function(ordinal) {
        let members = store.members(slot.family(), at)?;
        ledger.step(3, at)?;
        if members.is_empty() {
            return Err(invalid(
                at,
                "An affine imported callable needs its complete retained family.",
            ));
        }
        for member in members {
            ledger.step(3, at)?;
            let body = store.function_with_work(member, at, &mut |n| ledger.step(n, at))?;
            let actuals =
                canonical::actuals(caller, &callable.origin.declaration, arguments, ledger, at)?;
            let candidate = entry(body.view(), body.ordinal(), actuals, ledger, at)?;
            pending.push(ledger, candidate)?;
        }
    } else {
        let actuals =
            canonical::actuals(caller, &callable.origin.declaration, arguments, ledger, at)?;
        pending.push(ledger, entry(view, ordinal, actuals, ledger, at)?)?;
    }
    Ok(())
}
fn publish<'a, 'm>(
    ledger: &Ledger,
    entries: &mut Collection<EntryOwner<'a, 'm>>,
    candidate: Entry<'a, 'm>,
) -> Result<(), Diagnostic> {
    for existing in &entries.values {
        let existing = &existing.value;
        ledger.step(5, candidate.at)?;
        if existing.ordinal != candidate.ordinal
            || !std::ptr::eq(existing.view.checker(), candidate.view.checker())
        {
            continue;
        }
        if existing.actuals.values.len() != candidate.actuals.values.len() {
            continue;
        }
        let mut same = true;
        for (a, b) in existing
            .actuals
            .values
            .iter()
            .zip(&candidate.actuals.values)
        {
            if !canonical::equal(&a.form, &b.form, ledger, candidate.at, 0)? {
                same = false;
                break;
            }
        }
        if same {
            return Ok(());
        }
    }
    let allocation = ledger.ticket(size_of::<Entry<'a, 'm>>())?;
    entries.push(
        ledger,
        EntryOwner {
            value: Box::new(candidate),
            _allocation: allocation,
        },
    )
}

#[cfg(test)]
mod tests;
