//! Receiving round-trips and original alternatives use the same finite forms.
use super::*;
use crate::elaboration::{MAX_MATERIALIZED_TYPE_NODES, MAX_TYPE_DEPTH};
use rava_source::identity::InlineParameter;

mod borrowed;

enum Form {
    Receiving(ReceivingRowType),
    Original(AdmittedRowType),
    Primitive(&'static str),
}
impl Form {
    fn value(&self) -> Option<&InlineType> {
        match self {
            Self::Receiving(value) => Some(value.value()),
            Self::Original(value) => Some(value.value()),
            Self::Primitive(_) => None,
        }
    }
    fn bytes(&self) -> usize {
        match self {
            Self::Receiving(value) => value.metadata_bytes(),
            Self::Original(value) => value.metadata_bytes(),
            Self::Primitive(_) => 0,
        }
    }
    fn peak(&self) -> usize {
        match self {
            Self::Receiving(value) => value.peak_metadata_bytes(),
            Self::Original(value) => value.peak_metadata_bytes(),
            Self::Primitive(_) => 0,
        }
    }
}
#[derive(Clone, Copy)]
enum Expected<'a> {
    Inline(&'a InlineType),
    Bool,
}
#[derive(Clone, Copy)]
enum Fields<'a> {
    Function(&'a HeaderSignature<'a>),
    Rule(&'a InlineType),
    Initializer(&'a InlineType),
}
impl<'a> Fields<'a> {
    fn new(header: &'a AdmittedHeader<'_>) -> Self {
        match header.kind() {
            HeaderKind::Function(value) => Self::Function(value),
            HeaderKind::Rule(value) => Self::Rule(&value.subject),
            HeaderKind::Constant(value) => Self::Initializer(value),
            _ => unreachable!("sealed callable header"),
        }
    }
    fn count(self) -> usize {
        match self {
            Self::Function(value) => value.parameters.len(),
            Self::Rule(_) => 1,
            Self::Initializer(_) => 0,
        }
    }
    fn effects(self) -> u16 {
        match self {
            Self::Function(value) => value.effects,
            _ => 0,
        }
    }
    fn generics(self) -> &'a [String] {
        match self {
            Self::Function(value) => value.generics,
            _ => &[],
        }
    }
    fn constraints(self) -> &'a [(InlineType, Requirement)] {
        match self {
            Self::Function(value) => &value.constraints,
            _ => &[],
        }
    }
    fn parameter(self, index: usize) -> (&'a str, Expected<'a>) {
        match self {
            Self::Function(value) => (
                value.parameters[index].label,
                Expected::Inline(&value.parameters[index].ty),
            ),
            Self::Rule(value) => ("value", Expected::Inline(value)),
            Self::Initializer(_) => unreachable!("initializer has no parameters"),
        }
    }
    fn result(self) -> Expected<'a> {
        match self {
            Self::Function(value) => Expected::Inline(&value.result),
            Self::Rule(_) => Expected::Bool,
            Self::Initializer(value) => Expected::Inline(value),
        }
    }
}

pub(super) fn receiving(
    signature: &Signature,
    identity: &CallableIdentityRef<'_, '_>,
    projection: &ReceivingProjection<'_, '_, '_>,
    budget: &mut Budget,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<(), Diagnostic> {
    let component = signature_forms(
        signature,
        identity,
        identity.header().declaration_span(),
        true,
        None,
        budget,
        charge,
        |ty, expected, at, budget, charge| match expected {
            Expected::Inline(expected) => projection.equal_with_work(
                ty,
                expected,
                identity.header().key(),
                &signature.rigids,
                at,
                budget,
                charge,
            ),
            Expected::Bool => {
                charge(2)?;
                Ok(matches!(ty, Ty::Bool))
            }
        },
        |ty, at, retained, charge| {
            projection
                .project_with_work(
                    ty,
                    identity.header().key(),
                    &signature.rigids,
                    at,
                    retained,
                    charge,
                )
                .map(Form::Receiving)
        },
    )?;
    if let Some(component) = component {
        return Err(invalid(
            &format!("The receiving signature differs from its prepared {component}."),
            identity.header().declaration_span(),
        ));
    }
    Ok(())
}
pub(super) fn original(
    member: CheckedFunctionRef<'_>,
    identity: &CallableIdentityRef<'_, '_>,
    budget: &mut Budget,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<Option<&'static str>, Diagnostic> {
    signature_forms(
        &member.function().signature,
        identity,
        member.origin().declaration_span,
        false,
        Some(member),
        budget,
        charge,
        |ty, expected, at, _, charge| borrowed::equal(member, ty, expected, at, charge),
        |ty, at, retained, charge| {
            charge(1)?;
            if let Some(name) = primitive(ty) {
                return Ok(Form::Primitive(name));
            }
            member
                .canonical_type_with_work(ty, at, retained, charge)
                .map(Form::Original)
        },
    )
}

type Project<'a> = dyn FnMut(
        &Ty,
        Span,
        usize,
        &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<Form, Diagnostic>
    + 'a;
type Compare<'a> = dyn FnMut(
        &Ty,
        Expected<'_>,
        Span,
        &mut Budget,
        &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<bool, Diagnostic>
    + 'a;
#[allow(clippy::too_many_arguments)] // Exact projection authority and original fallback span stay explicit.
fn signature_forms(
    signature: &Signature,
    identity: &CallableIdentityRef<'_, '_>,
    default_at: Span,
    receiving: bool,
    original: Option<CheckedFunctionRef<'_>>,
    budget: &mut Budget,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    mut compare: impl FnMut(
        &Ty,
        Expected<'_>,
        Span,
        &mut Budget,
        &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<bool, Diagnostic>,
    mut project: impl FnMut(
        &Ty,
        Span,
        usize,
        &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<Form, Diagnostic>,
) -> Result<Option<&'static str>, Diagnostic> {
    charge(10)?;
    let fields = Fields::new(identity.header());
    if signature.parameters.len() != fields.count() {
        return Ok(Some("parameter count"));
    }
    if signature.effects != fields.effects() {
        return Ok(Some("required effects"));
    }
    if signature.rigids.len() != fields.generics().len()
        || signature.generic_names.len() != fields.generics().len()
    {
        return Ok(Some("generic parameter count"));
    }
    for (actual, expected) in signature.generic_names.iter().zip(fields.generics()) {
        if text_compare(actual, expected, charge)? != Ordering::Equal {
            return Ok(Some("generic parameter name"));
        }
    }
    for (index, (label, ty)) in signature.parameters.iter().enumerate() {
        charge(3)?;
        let (expected_label, expected) = fields.parameter(index);
        if text_compare(label, expected_label, charge)? != Ordering::Equal {
            return Ok(Some("parameter label"));
        }
        let at = parameter_span(signature, label, default_at, charge)?;
        if !project_equal(ty, expected, at, budget, charge, &mut compare, &mut project)? {
            return Ok(Some("parameter type"));
        }
    }
    charge(3)?;
    let at = signature.origins.result.unwrap_or(default_at);
    if !project_equal(
        &signature.result,
        fields.result(),
        at,
        budget,
        charge,
        &mut compare,
        &mut project,
    )? {
        return Ok(Some("result type"));
    }
    if receiving {
        charge(2)?;
        if signature.constraints.len() != fields.constraints().len() {
            return Ok(Some("generic requirements"));
        }
        for (index, ((ty, requirement), (expected, required))) in signature
            .constraints
            .iter()
            .zip(fields.constraints())
            .enumerate()
        {
            charge(4)?;
            if requirement != required {
                return Ok(Some("generic requirements"));
            }
            let at = signature
                .origins
                .constraints
                .get(index)
                .copied()
                .unwrap_or(default_at);
            if !project_equal(
                ty,
                Expected::Inline(expected),
                at,
                budget,
                charge,
                &mut compare,
                &mut project,
            )? {
                return Ok(Some("generic requirement type"));
            }
        }
        return Ok(None);
    }
    // Ordinary family equality treats requirements as an ordinal/requirement
    // set. Representative order remains in the actual receiving signature.
    let before = budget.used();
    let mut expected = budget.vector(fields.constraints().len())?;
    let mut actual = budget.vector(signature.constraints.len())?;
    for (ty, requirement) in fields.constraints() {
        charge(3)?;
        expected.push((constraint_ordinal(ty, identity, charge)?, *requirement));
    }
    for (index, (ty, requirement)) in signature.constraints.iter().enumerate() {
        charge(4)?;
        let at = signature
            .origins
            .constraints
            .get(index)
            .copied()
            .unwrap_or(default_at);
        let ordinal = if let Some(ordinal) = original
            .map(|member| borrowed::ordinal(member, ty, at, charge))
            .transpose()?
            .flatten()
        {
            charge(2)?;
            if ordinal >= identity.rigids().len()
                || key_compare(
                    &original
                        .expect("original requirement member")
                        .origin()
                        .declaration,
                    identity.header().key(),
                    charge,
                )? != Ordering::Equal
            {
                return Err(invalid(
                    "A checked requirement belongs to this complete generic declaration.",
                    identity.header().declaration_span(),
                ));
            }
            ordinal
        } else {
            let form = project(ty, at, budget.used(), charge)?;
            retain(&form, budget)?;
            let value = form.value().ok_or_else(|| {
                invalid(
                    "A checked requirement retains its declaration-owned parameter ordinal.",
                    at,
                )
            })?;
            let ordinal = constraint_ordinal(value, identity, charge)?;
            let bytes = form.bytes();
            drop(form);
            budget.release(bytes);
            ordinal
        };
        actual.push((ordinal, *requirement));
    }
    normalize(&mut expected, charge)?;
    normalize(&mut actual, charge)?;
    charge(2 + 8 * expected.len().min(actual.len()))?;
    let same = expected == actual;
    drop(actual);
    drop(expected);
    budget.release(budget.used() - before);
    Ok((!same).then_some("generic requirements"))
}
fn constraint_ordinal(
    value: &InlineType,
    identity: &CallableIdentityRef<'_, '_>,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<usize, Diagnostic> {
    charge(3)?;
    let InlineType::Parameter { owner, ordinal } = value else {
        return Err(invalid(
            "A checked requirement retains its declaration-owned parameter ordinal.",
            identity.header().declaration_span(),
        ));
    };
    if *ordinal >= identity.rigids().len()
        || key_compare(owner, identity.header().key(), charge)? != Ordering::Equal
    {
        return Err(invalid(
            "A checked requirement belongs to this complete generic declaration.",
            identity.header().declaration_span(),
        ));
    }
    Ok(*ordinal)
}
fn normalize(
    values: &mut Vec<(usize, Requirement)>,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<(), Diagnostic> {
    LinkedSymbols::sort_with_work(values, &mut |count| charge(count), |left, right, charge| {
        charge(3)?;
        Ok(left.cmp(right))
    })?;
    charge(values.len().saturating_mul(12).saturating_add(2))?;
    values.dedup();
    Ok(())
}
fn parameter_span(
    signature: &Signature,
    label: &str,
    at: Span,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<Span, Diagnostic> {
    charge(3 + usize::BITS as usize)?;
    let comparisons =
        crate::package::interface::admission::btree_comparisons(signature.origins.parameters.len());
    charge(comparisons.saturating_mul(label.len().saturating_mul(2).saturating_add(2)))?;
    Ok(signature
        .origins
        .parameters
        .get(label)
        .copied()
        .unwrap_or(at))
}
fn retain(value: &Form, budget: &mut Budget) -> Result<(), Diagnostic> {
    budget.reserve(value.peak())?;
    budget.release(value.peak() - value.bytes());
    Ok(())
}
#[allow(clippy::too_many_arguments)] // Borrowed original authority and owned fallback share both cursors.
fn project_equal(
    ty: &Ty,
    expected: Expected<'_>,
    at: Span,
    budget: &mut Budget,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    compare: &mut Compare<'_>,
    project: &mut Project<'_>,
) -> Result<bool, Diagnostic> {
    if compare(ty, expected, at, budget, charge)? {
        return Ok(true);
    }
    let value = project(ty, at, budget.used(), charge)?;
    retain(&value, budget)?;
    let equal = match (&value, expected) {
        (Form::Primitive(name), Expected::Inline(expected)) => {
            primitive_form(expected, name, charge)?
        }
        (Form::Primitive(name), Expected::Bool) => {
            charge(1)?;
            *name == "Bool"
        }
        (_, Expected::Inline(expected)) => equal(
            value.value().expect("owned canonical form"),
            expected,
            at,
            charge,
        )?,
        (_, Expected::Bool) => bool_form(value.value().expect("owned canonical form"), charge)?,
    };
    let bytes = value.bytes();
    drop(value);
    budget.release(bytes);
    Ok(equal)
}
fn bool_form(
    value: &InlineType,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<bool, Diagnostic> {
    primitive_form(value, "Bool", charge)
}
fn primitive(ty: &Ty) -> Option<&'static str> {
    match ty {
        Ty::Int => Some("Int"),
        Ty::Number => Some("Number"),
        Ty::String => Some("String"),
        Ty::Bool => Some("Bool"),
        Ty::Unit => Some("Unit"),
        Ty::Never => Some("Never"),
        _ => None,
    }
}
fn primitive_form(
    value: &InlineType,
    name: &str,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<bool, Diagnostic> {
    charge(8)?;
    let InlineType::Named {
        declaration,
        arguments,
        opaque,
    } = value
    else {
        return Ok(false);
    };
    let ModuleIdentity::Core { catalog_digest } = &declaration.module else {
        return Ok(false);
    };
    Ok(!*opaque
        && arguments.is_empty()
        && declaration.kind == SymbolKind::Builtin
        && declaration.name.len() == 1
        && text_compare(catalog_digest, rava_stdlib::CORE_CATALOG_DIGEST, charge)?
            == Ordering::Equal
        && text_compare(&declaration.name[0], name, charge)? == Ordering::Equal)
}
fn text_compare(
    left: &str,
    right: &str,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<Ordering, Diagnostic> {
    LinkedSymbols::compare_text_with_work(left, right, &mut |count| charge(count))
}
fn key_compare(
    left: &SymbolKey,
    right: &SymbolKey,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<Ordering, Diagnostic> {
    LinkedSymbols::compare_key_with_work(left, right, &mut |count| charge(count))
}

enum Frame<'a> {
    Pair(&'a InlineType, &'a InlineType, usize),
    Arguments(
        std::iter::Zip<std::slice::Iter<'a, InlineType>, std::slice::Iter<'a, InlineType>>,
        usize,
    ),
    Parameters(
        std::iter::Zip<
            std::slice::Iter<'a, InlineParameter>,
            std::slice::Iter<'a, InlineParameter>,
        >,
        usize,
    ),
}
const FRAMES: usize = 3 * MAX_TYPE_DEPTH + 3;
fn equal(
    left: &InlineType,
    right: &InlineType,
    at: Span,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<bool, Diagnostic> {
    let mut frames: [Option<Frame<'_>>; FRAMES] = [const { None }; FRAMES];
    frames[0] = Some(Frame::Pair(left, right, 0));
    let (mut length, mut nodes) = (1, 0usize);
    loop {
        charge(4)?;
        if length == 0 {
            return Ok(true);
        }
        length -= 1;
        match frames[length]
            .take()
            .expect("admitted canonical comparison frame")
        {
            Frame::Arguments(mut values, depth) => {
                if let Some((left, right)) = values.next() {
                    frames[length] = Some(Frame::Arguments(values, depth));
                    frames[length + 1] = Some(Frame::Pair(left, right, depth));
                    length += 2;
                }
            }
            Frame::Parameters(mut values, depth) => {
                if let Some((left, right)) = values.next() {
                    if text_compare(&left.label, &right.label, charge)? != Ordering::Equal {
                        return Ok(false);
                    }
                    frames[length] = Some(Frame::Parameters(values, depth));
                    frames[length + 1] = Some(Frame::Pair(&left.ty, &right.ty, depth));
                    length += 2;
                }
            }
            Frame::Pair(left, right, depth) => {
                charge(5)?;
                nodes += 1;
                if depth >= MAX_TYPE_DEPTH || nodes > MAX_MATERIALIZED_TYPE_NODES {
                    return Err(invalid(
                        "A callable canonical comparison retains the finite checked type bounds.",
                        at,
                    ));
                }
                match (left, right) {
                    (
                        InlineType::Named {
                            declaration: a,
                            arguments: aa,
                            opaque: ao,
                        },
                        InlineType::Named {
                            declaration: b,
                            arguments: ba,
                            opaque: bo,
                        },
                    ) => {
                        if ao != bo
                            || aa.len() != ba.len()
                            || key_compare(a, b, charge)? != Ordering::Equal
                        {
                            return Ok(false);
                        }
                        frames[length] = Some(Frame::Arguments(aa.iter().zip(ba), depth + 1));
                        length += 1;
                    }
                    (
                        InlineType::Parameter {
                            owner: a,
                            ordinal: ao,
                        },
                        InlineType::Parameter {
                            owner: b,
                            ordinal: bo,
                        },
                    ) => {
                        if ao != bo || key_compare(a, b, charge)? != Ordering::Equal {
                            return Ok(false);
                        }
                    }
                    (
                        InlineType::Function {
                            parameters: a,
                            result: ar,
                            effects: ae,
                        },
                        InlineType::Function {
                            parameters: b,
                            result: br,
                            effects: be,
                        },
                    ) => {
                        if a.len() != b.len() || ae.len() != be.len() {
                            return Ok(false);
                        }
                        for (a, b) in ae.iter().zip(be) {
                            if text_compare(a, b, charge)? != Ordering::Equal {
                                return Ok(false);
                            }
                        }
                        frames[length] = Some(Frame::Pair(ar, br, depth + 1));
                        frames[length + 1] = Some(Frame::Parameters(a.iter().zip(b), depth + 1));
                        length += 2;
                    }
                    (
                        InlineType::Validated {
                            value: a,
                            rule: ak,
                            fingerprint: af,
                        },
                        InlineType::Validated {
                            value: b,
                            rule: bk,
                            fingerprint: bf,
                        },
                    ) => {
                        if key_compare(ak, bk, charge)? != Ordering::Equal
                            || text_compare(af, bf, charge)? != Ordering::Equal
                        {
                            return Ok(false);
                        }
                        frames[length] = Some(Frame::Pair(a, b, depth + 1));
                        length += 1;
                    }
                    (InlineType::Opaque { token: a }, InlineType::Opaque { token: b }) => {
                        if a != b {
                            return Ok(false);
                        }
                    }
                    _ => return Ok(false),
                }
            }
        }
    }
}
type Workspace<'a> = (
    [Option<Frame<'a>>; FRAMES],
    Form,
    Fields<'a>,
    Expected<'a>,
    Vec<(usize, Requirement)>,
    Vec<(usize, Requirement)>,
    &'a Signature,
    Option<CheckedFunctionRef<'a>>,
    &'a mut Project<'a>,
    &'a mut Compare<'a>,
    &'a ReceivingProjection<'a, 'a, 'a>,
    &'a SymbolKey,
    &'a [usize],
    &'a mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    [usize; 12],
    Span,
    Result<Form, Diagnostic>,
    Result<bool, Diagnostic>,
    Result<Option<&'static str>, Diagnostic>,
);
pub(super) fn workspace_bytes() -> usize {
    size_of::<Workspace<'_>>() + borrowed::workspace_bytes()
}

#[cfg(test)]
mod primitive_tests {
    use super::*;
    use crate::elaboration::checked_rows::test_support::snapshot;
    use crate::elaboration::{Checker, export};

    #[test]
    fn borrowed_primitives_match_the_original_projector_and_exact_work() {
        let source = snapshot(
            "primitive-comparison.rava",
            "def main() ret Int =\n  return 0\n",
        );
        let module = crate::elaboration::ast::parse(&source).unwrap();
        let checker = Checker::new(&module).unwrap();
        let at = source.span(0..0).unwrap();
        let owner = SymbolKey {
            module: ModuleIdentity::Standalone { domain: None },
            kind: SymbolKind::Function,
            name: vec!["main".into()],
        };
        let types = [
            Ty::Int,
            Ty::Number,
            Ty::String,
            Ty::Bool,
            Ty::Unit,
            Ty::Never,
        ];
        for ty in &types {
            let form = export::concept_result(&checker, ty, &owner, &[], at).unwrap();
            for other in &types {
                let name = primitive(other).unwrap();
                let mut work = 0;
                let same = primitive_form(&form, name, &mut |n| {
                    work += n;
                    Ok(())
                })
                .unwrap();
                assert_eq!(same, ty == other);
                assert!(work > 0);
                for allowance in [work, work - 1] {
                    let mut remaining = allowance;
                    let result = primitive_form(&form, name, &mut |n| {
                        if n > remaining {
                            return Err(Diagnostic::at(
                                "E_LIMIT",
                                "R065",
                                "primitive comparison work",
                                at,
                            ));
                        }
                        remaining -= n;
                        Ok(())
                    });
                    assert_eq!(result.is_ok(), allowance == work);
                    if let Ok(value) = result {
                        assert_eq!(value, same);
                        assert_eq!(remaining, 0);
                    } else {
                        assert_eq!(result.err().unwrap().labels[0].span, at);
                    }
                }
            }
            for change in 0..6 {
                let mut wrong = form.clone();
                let InlineType::Named {
                    declaration,
                    arguments,
                    opaque,
                } = &mut wrong
                else {
                    panic!("primitive named form")
                };
                match change {
                    0 => declaration.module = ModuleIdentity::Standalone { domain: None },
                    1 => {
                        declaration.module = ModuleIdentity::Core {
                            catalog_digest: "0".repeat(64),
                        }
                    }
                    2 => declaration.kind = SymbolKind::Record,
                    3 => declaration.name.push("extra".into()),
                    4 => arguments.push(form.clone()),
                    _ => *opaque = true,
                }
                assert!(!primitive_form(&wrong, primitive(ty).unwrap(), &mut |_| Ok(())).unwrap());
            }
        }
        assert!(primitive(&Ty::named("List", vec![Ty::Int])).is_none());
    }
}
