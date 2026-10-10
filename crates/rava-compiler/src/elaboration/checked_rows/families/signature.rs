//! Compare checked operation signatures in their original generic ownership.
use super::*;

pub(super) fn compare(
    left: CheckedFunctionRef<'_>,
    right: CheckedFunctionRef<'_>,
    left_row: Option<&str>,
    right_row: Option<&str>,
    budget: &mut Budget,
) -> Result<(), Diagnostic> {
    let a = &left.function().signature;
    let b = &right.function().signature;
    let mismatch = |component: &str, expected: &str, observed: &str| {
        crate::package::diagnostics::interface_mismatch(
            clipped(
                left.origin()
                    .declaration
                    .name
                    .last()
                    .map(String::as_str)
                    .unwrap_or("operation"),
                512,
            ),
            clipped(left_row.unwrap_or("fixed source"), 128),
            clipped(right_row.unwrap_or("fixed source"), 128),
            component,
            clipped(expected, 4096),
            clipped(observed, 4096),
            left.origin().declaration_span,
            right.origin().declaration_span,
        )
    };
    for (component, expected, observed) in [
        ("parameter count", a.parameters.len(), b.parameters.len()),
        ("generic parameter count", a.rigids.len(), b.rigids.len()),
        (
            "required effects",
            usize::from(a.effects),
            usize::from(b.effects),
        ),
    ] {
        if expected != observed {
            budget.reserve(32 * 1024)?;
            return Err(mismatch(
                component,
                &expected.to_string(),
                &observed.to_string(),
            ));
        }
    }
    for ((a_label, a_type), (b_label, b_type)) in a.parameters.iter().zip(&b.parameters) {
        if a_label != b_label {
            budget.reserve(32 * 1024)?;
            return Err(mismatch("parameter label", a_label, b_label));
        }
        types(
            left,
            a_type,
            right,
            b_type,
            "parameter type",
            budget,
            &mismatch,
        )?;
    }
    types(
        left,
        &a.result,
        right,
        &b.result,
        "result type",
        budget,
        &mismatch,
    )?;

    let before = budget.used();
    budget.reserve(2 * size_of::<Vec<(usize, Requirement)>>())?;
    let a_constraints = constraints(a, budget, left.origin().declaration_span)?;
    let b_constraints = constraints(b, budget, right.origin().declaration_span)?;
    if a_constraints != b_constraints {
        budget.reserve(32 * 1024)?;
        let differing = a_constraints
            .iter()
            .find(|v| b_constraints.binary_search(v).is_err())
            .or_else(|| {
                b_constraints
                    .iter()
                    .find(|v| a_constraints.binary_search(v).is_err())
            })
            .expect("different sorted constraint sets");
        let component = format!(
            "generic parameter {} requirement {:?}",
            differing.0 + 1,
            differing.1
        );
        return Err(mismatch(
            &component,
            if a_constraints.binary_search(differing).is_ok() {
                "required"
            } else {
                "absent"
            },
            if b_constraints.binary_search(differing).is_ok() {
                "required"
            } else {
                "absent"
            },
        ));
    }
    drop(b_constraints);
    drop(a_constraints);
    budget.release(budget.used() - before);
    Ok(())
}

fn constraints(
    signature: &Signature,
    budget: &mut Budget,
    at: Span,
) -> Result<Vec<(usize, Requirement)>, Diagnostic> {
    let mut result = budget.vector(signature.constraints.len())?;
    for (ty, requirement) in &signature.constraints {
        let Ty::Rigid { id, .. } = ty else {
            return Err(invalid(
                "A checked generic requirement needs its original parameter identity.",
                at,
            ));
        };
        let ordinal = signature
            .rigids
            .iter()
            .position(|candidate| candidate == id)
            .ok_or_else(|| {
                invalid(
                    "The requirement's parameter must belong to this checked signature.",
                    at,
                )
            })?;
        result.push((ordinal, *requirement));
    }
    result.sort_unstable();
    result.dedup();
    Ok(result)
}

fn types(
    left: CheckedFunctionRef<'_>,
    a: &Ty,
    right: CheckedFunctionRef<'_>,
    b: &Ty,
    component: &str,
    budget: &mut Budget,
    mismatch: &impl Fn(&str, &str, &str) -> Diagnostic,
) -> Result<(), Diagnostic> {
    let before = budget.used();
    let a = left.canonical_type(a, left.origin().declaration_span, budget.used())?;
    budget.reserve(a.peak_metadata_bytes())?;
    budget.release(a.peak_metadata_bytes() - a.metadata_bytes());
    let b = right.canonical_type(b, right.origin().declaration_span, budget.used())?;
    budget.reserve(b.peak_metadata_bytes())?;
    budget.release(b.peak_metadata_bytes() - b.metadata_bytes());
    if a.value() != b.value() {
        budget.reserve(2 * size_of::<Vec<u8>>())?;
        let expected = budget.key(a.value())?;
        let observed = budget.key(b.value())?;
        budget.reserve(32 * 1024)?;
        return Err(mismatch(
            component,
            std::str::from_utf8(&expected).expect("canonical type UTF-8"),
            std::str::from_utf8(&observed).expect("canonical type UTF-8"),
        ));
    }
    drop(b);
    drop(a);
    budget.release(budget.used() - before);
    Ok(())
}
