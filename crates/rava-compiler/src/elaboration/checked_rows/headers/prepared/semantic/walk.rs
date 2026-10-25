//! Iterative canonical-type traversal with one preparation work ledger.
use super::super::super::projection::{HeaderComparison, HeaderMembers, HeaderSignature};
use super::*;
use crate::elaboration::{MAX_MATERIALIZED_TYPE_NODES, MAX_TYPE_DEPTH, builtin_arity, export};
use rava_source::identity::{InlineParameter, InlineType};

pub(super) enum Reference<'a> {
    Nominal(&'a SymbolKey, usize, bool),
    Rule(&'a SymbolKey, &'a str),
    Operation(&'a SymbolKey),
}
impl Reference<'_> {
    pub(super) fn key(&self) -> &SymbolKey {
        match self {
            Self::Nominal(key, ..) | Self::Rule(key, ..) | Self::Operation(key) => key,
        }
    }
}
enum Frame<'a> {
    Type(&'a InlineType, usize),
    Arguments(std::slice::Iter<'a, InlineType>, usize),
    Parameters(std::slice::Iter<'a, InlineParameter>, usize),
}
const FRAMES: usize = MAX_TYPE_DEPTH * 3 + 3;
const WORKSPACE: usize = size_of::<[Option<Frame<'static>>; FRAMES]>() + size_of::<[usize; 8]>();
type Visitor<'a> = dyn FnMut(Reference<'_>, &mut Work) -> Result<(), Diagnostic> + 'a;

pub(super) fn header(
    value: &AdmittedHeader<'_>,
    budget: &mut Budget,
    work: &mut Work,
    mut visit: impl FnMut(Reference<'_>, &mut Work) -> Result<(), Diagnostic>,
) -> Result<(), Diagnostic> {
    let at = value.declaration_span();
    let owner = value.key();
    match value.kind() {
        HeaderKind::Nominal(nominal) => {
            let count = nominal.generics.len();
            match &nominal.members {
                HeaderMembers::Record(fields) => {
                    for field in fields {
                        form(&field.ty, owner, count, at, budget, work, &mut visit)?;
                    }
                }
                HeaderMembers::Variant(cases) => {
                    for case in cases {
                        if let Some(ty) = &case.payload {
                            form(ty, owner, count, at, budget, work, &mut visit)?;
                        }
                    }
                }
            }
            if let HeaderComparison::Selected {
                function,
                result,
                requirements,
                ..
            } = &nominal.comparison
            {
                visit(Reference::Operation(function), work)?;
                form(result, owner, count, at, budget, work, &mut visit)?;
                for (ty, _) in requirements {
                    form(ty, owner, count, at, budget, work, &mut visit)?;
                }
            }
        }
        HeaderKind::Function(value) => signature(value, owner, at, budget, work, &mut visit)?,
        HeaderKind::Alias(ty) | HeaderKind::Constant(ty) | HeaderKind::Noun(ty) => {
            form(ty, owner, 0, at, budget, work, &mut visit)?;
        }
        HeaderKind::Rule(rule) => form(&rule.subject, owner, 0, at, budget, work, &mut visit)?,
        HeaderKind::FieldMembers {
            subject,
            collection,
            ..
        } => {
            form(subject, owner, 0, at, budget, work, &mut visit)?;
            form(collection, owner, 0, at, budget, work, &mut visit)?;
        }
        HeaderKind::Members {
            subject,
            selector,
            signature: checked,
        } => {
            visit(Reference::Operation(selector), work)?;
            form(subject, owner, 0, at, budget, work, &mut visit)?;
            signature(checked, selector, at, budget, work, &mut visit)?;
        }
    }
    Ok(())
}
fn signature(
    signature: &HeaderSignature<'_>,
    owner: &SymbolKey,
    at: Span,
    budget: &mut Budget,
    work: &mut Work,
    visit: &mut Visitor<'_>,
) -> Result<(), Diagnostic> {
    for parameter in &signature.parameters {
        work.step(parameter.label.len())?;
        form(
            &parameter.ty,
            owner,
            signature.generics.len(),
            at,
            budget,
            work,
            visit,
        )?;
    }
    form(
        &signature.result,
        owner,
        signature.generics.len(),
        at,
        budget,
        work,
        visit,
    )?;
    for (ty, _) in &signature.constraints {
        form(ty, owner, signature.generics.len(), at, budget, work, visit)?;
    }
    Ok(())
}
fn form(
    root: &InlineType,
    owner: &SymbolKey,
    generics: usize,
    at: Span,
    budget: &mut Budget,
    work: &mut Work,
    visit: &mut Visitor<'_>,
) -> Result<(), Diagnostic> {
    budget.reserve(WORKSPACE)?;
    {
        let mut frames: [Option<Frame<'_>>; FRAMES] = [const { None }; FRAMES];
        let mut length = 1;
        let mut nodes = 0usize;
        frames[0] = Some(Frame::Type(root, 0));
        while length > 0 {
            length -= 1;
            let frame = frames[length].take().expect("retained traversal frame");
            match frame {
                Frame::Arguments(mut values, depth) => {
                    if let Some(value) = values.next() {
                        frames[length] = Some(Frame::Arguments(values, depth));
                        frames[length + 1] = Some(Frame::Type(value, depth));
                        length += 2;
                    }
                }
                Frame::Parameters(mut values, depth) => {
                    if let Some(value) = values.next() {
                        work.step(value.label.len())?;
                        frames[length] = Some(Frame::Parameters(values, depth));
                        frames[length + 1] = Some(Frame::Type(&value.ty, depth));
                        length += 2;
                    }
                }
                Frame::Type(ty, depth) => {
                    work.step(1)?;
                    nodes += 1;
                    if depth >= MAX_TYPE_DEPTH || nodes > MAX_MATERIALIZED_TYPE_NODES {
                        let (resource, maximum, observed) = if depth >= MAX_TYPE_DEPTH {
                            ("prepared type depth", MAX_TYPE_DEPTH - 1, depth)
                        } else {
                            ("prepared type nodes", MAX_MATERIALIZED_TYPE_NODES, nodes)
                        };
                        return Err(crate::package::diagnostics::limit(
                            resource,
                            maximum as u64,
                            observed as u64,
                            Some(at),
                        ));
                    }
                    match ty {
                        InlineType::Named {
                            declaration,
                            arguments,
                            opaque,
                        } => {
                            if matches!(declaration.module, ModuleIdentity::Core { .. }) {
                                core(declaration, arguments.len(), *opaque, work, at)?;
                            } else {
                                visit(
                                    Reference::Nominal(declaration, arguments.len(), *opaque),
                                    work,
                                )?;
                            }
                            frames[length] = Some(Frame::Arguments(arguments.iter(), depth + 1));
                            length += 1;
                        }
                        InlineType::Parameter {
                            owner: actual,
                            ordinal,
                        } => {
                            work.keys(actual, owner)?;
                            if actual != owner || *ordinal >= generics {
                                return Err(invalid(
                                    "An imported type parameter needs its original declaration and ordinal.",
                                    at,
                                ));
                            }
                        }
                        InlineType::Function {
                            parameters,
                            result,
                            effects,
                        } => {
                            for effect in effects {
                                work.step(effect.len())?;
                            }
                            frames[length] = Some(Frame::Type(result, depth + 1));
                            frames[length + 1] =
                                Some(Frame::Parameters(parameters.iter(), depth + 1));
                            length += 2;
                        }
                        InlineType::Validated {
                            value,
                            rule,
                            fingerprint,
                        } => {
                            work.step(fingerprint.len())?;
                            visit(Reference::Rule(rule, fingerprint), work)?;
                            frames[length] = Some(Frame::Type(value, depth + 1));
                            length += 1;
                        }
                        InlineType::Opaque { .. } => {
                            return Err(invalid(
                                "Imported headers need resolved canonical types.",
                                at,
                            ));
                        }
                    }
                }
            }
        }
    }
    budget.release(WORKSPACE);
    Ok(())
}
fn core(
    key: &SymbolKey,
    arity: usize,
    opaque: bool,
    work: &mut Work,
    at: Span,
) -> Result<(), Diagnostic> {
    work.keys(key, key)?;
    let ModuleIdentity::Core { catalog_digest } = &key.module else {
        unreachable!()
    };
    let [name] = key.name.as_slice() else {
        return Err(invalid("A Core type needs its canonical name.", at));
    };
    let count = if matches!(
        name.as_str(),
        "Int" | "Number" | "String" | "Bool" | "Unit" | "Never"
    ) {
        Some(0)
    } else {
        builtin_arity(name)
    };
    let hidden = matches!(name.as_str(), "Set" | "Dictionary" | "Selector" | "Json")
        || rava_core::resources::shape(name).is_some_and(|s| s.kind == "opaque");
    if catalog_digest != rava_stdlib::CORE_CATALOG_DIGEST
        || count != Some(arity)
        || key.kind != export::core_kind(name)
        || name.starts_with("$Validated:")
        || opaque != hidden
    {
        return Err(invalid(
            "The imported Core type needs its exact catalog, arity and representation.",
            at,
        ));
    }
    Ok(())
}
pub(super) fn validate(
    value: &AdmittedHeader<'_>,
    entries: &[PreparedHeader<'_>],
    budget: &mut Budget,
    work: &mut Work,
) -> Result<(), Diagnostic> {
    let at = value.declaration_span();
    header(value, budget, work, |reference, work| {
        let target = &entries[find(entries, reference.key(), work, at)?];
        let form = target.form.as_ref().ok_or_else(|| {
            invalid(
                "Every required imported identity needs its projected checked form.",
                at,
            )
        })?;
        match reference {
            Reference::Nominal(_, arity, opaque) => {
                let (count, hidden) = match form.kind() {
                    HeaderKind::Nominal(n) => (
                        n.generics.len(),
                        matches!(target.key.module, ModuleIdentity::Standard { .. })
                            && !form.public(),
                    ),
                    HeaderKind::Alias(_)
                        if rava_core::standard::CARRIERS.iter().any(|carrier| {
                            matches!(&target.key.module, ModuleIdentity::Standard { bundle_digest, domain }
                                if bundle_digest == rava_stdlib::BUNDLE_DIGEST && domain == carrier.domain)
                                && target.key.name == [carrier.alias]
                        }) =>
                    {
                        (0, true)
                    }
                    _ => {
                        return Err(invalid(
                            "A named type needs its exact checked nominal declaration.",
                            at,
                        ));
                    }
                };
                if arity != count || opaque != hidden {
                    return Err(invalid(
                        "The imported nominal differs from its checked arity or representation visibility.",
                        at,
                    ));
                }
            }
            Reference::Rule(_, fingerprint) => {
                let HeaderKind::Rule(rule) = form.kind() else {
                    return Err(invalid("Validation needs a checked rule header.", at));
                };
                work.step(fingerprint.len() + rule.fingerprint.len())?;
                if fingerprint != rule.fingerprint {
                    return Err(invalid(
                        "The imported validation must bind this exact checked rule definition.",
                        at,
                    ));
                }
            }
            Reference::Operation(_) => {
                if target.family.is_none() {
                    return Err(invalid(
                        "The imported operation needs its completed family.",
                        at,
                    ));
                }
            }
        }
        Ok(())
    })
}
pub(super) fn equal(
    a: &InlineType,
    b: &InlineType,
    budget: &mut Budget,
    work: &mut Work,
) -> Result<bool, Diagnostic> {
    let before = budget.used();
    budget.reserve(2 * size_of::<Vec<u8>>())?;
    let a = budget.key(a)?;
    let b = budget.key(b)?;
    work.step(a.len().saturating_add(b.len()))?;
    let equal = a == b;
    drop(b);
    drop(a);
    budget.release(budget.used() - before);
    Ok(equal)
}
