use super::*;
use rava_source::identity::InlineParameter;

pub(super) fn concrete(
    checker: &Checker<'_>,
    ty: &Ty,
    ledger: &Ledger,
    at: Span,
    depth: usize,
) -> Result<bool, Diagnostic> {
    ledger.step(4, at)?;
    if depth >= MAX_TYPE_DEPTH {
        return Err(type_diagnostics::limit(
            "affine actual type levels",
            MAX_TYPE_DEPTH - 1,
            depth,
            "R052",
            at,
        ));
    }
    Ok(match ty {
        Ty::Rigid { .. } => false,
        Ty::Var(id) => match checker
            .solver
            .retained_variables()
            .get(*id)
            .and_then(Option::as_ref)
        {
            Some(value) => concrete(checker, value, ledger, at, depth + 1)?,
            None => false,
        },
        Ty::Named(_, args) => {
            let mut all = true;
            for arg in args {
                if !concrete(checker, arg, ledger, at, depth + 1)? {
                    all = false;
                    break;
                }
            }
            all
        }
        Ty::Function(parameters, result, _) => {
            let mut all = concrete(checker, result, ledger, at, depth + 1)?;
            for (_, arg) in parameters {
                if !concrete(checker, arg, ledger, at, depth + 1)? {
                    all = false;
                    break;
                }
            }
            all
        }
        _ => true,
    })
}
pub(super) fn actuals(
    c: &Context<'_, '_, '_>,
    owner: &SymbolKey,
    arguments: &[Ty],
    ledger: &Ledger,
    at: Span,
) -> Result<Actuals, Diagnostic> {
    let (values, buffer) = ledger.vector(arguments.len())?;
    let mut result = Actuals {
        values,
        _buffer: buffer,
    };
    for argument in arguments {
        ledger.step(3, at)?;
        let paths = paths(c, argument, at)?;
        let before = ledger.used();
        let specialization = c.specialization.as_ref().expect("affine caller");
        let mut form = export::row_work::concept_result_admitted_with_work(
            c.checker,
            argument,
            specialization.owner,
            &specialization.signature.rigids,
            at,
            &mut ledger.budget.borrow_mut(),
            &mut |steps| ledger.step(steps, at),
        )?;
        substitute(&mut form, c, ledger, at, 0)?;
        validate(&form, ledger, at, 0)?;
        ledger.step(2, at)?;
        form.encoded_len(65_536).map_err(|_| {
            invalid(
                at,
                "A concrete affine actual retains the complete finite canonical type identity.",
            )
        })?;
        let mut receipt = ledger.retained_since(before);
        let (display, display_receipt) = c.display_type(argument, at)?;
        receipt.absorb(display_receipt);
        result.values.push(Actual {
            form,
            paths,
            display,
            _receipt: receipt,
        });
    }
    let _ = owner;
    Ok(result)
}
fn substitute(
    form: &mut InlineType,
    c: &Context<'_, '_, '_>,
    ledger: &Ledger,
    at: Span,
    depth: usize,
) -> Result<(), Diagnostic> {
    ledger.step(3, at)?;
    if depth > 128 {
        return Err(type_diagnostics::limit(
            "affine canonical type levels",
            128,
            depth,
            "R052",
            at,
        ));
    }
    match form {
        InlineType::Parameter { owner, ordinal } => {
            let spec = c.specialization.as_ref().unwrap();
            if crate::package::local::LinkedSymbols::compare_key_with_work(
                owner,
                spec.owner,
                &mut |n| ledger.step(n, at),
            )? != std::cmp::Ordering::Equal
            {
                return Err(invalid(
                    at,
                    "An affine parameter retains its exact caller declaration owner.",
                ));
            }
            let actual = spec.actuals.get(*ordinal).ok_or_else(|| {
                invalid(
                    at,
                    "An affine parameter needs its declaration-ordered caller actual.",
                )
            })?;
            validate(&actual.form, ledger, at, depth)?;
            *form = crate::metadata::admission::copy(Some(ledger), &actual.form)?;
        }
        InlineType::Named { arguments, .. } => {
            for argument in arguments {
                substitute(argument, c, ledger, at, depth + 1)?;
            }
        }
        InlineType::Function {
            parameters, result, ..
        } => {
            for parameter in parameters {
                substitute(&mut parameter.ty, c, ledger, at, depth + 1)?;
            }
            substitute(result, c, ledger, at, depth + 1)?;
        }
        InlineType::Validated { value, .. } => substitute(value, c, ledger, at, depth + 1)?,
        InlineType::Opaque { .. } => {
            return Err(invalid(
                at,
                "A concrete affine actual needs its exact determined source type.",
            ));
        }
    }
    Ok(())
}
fn validate(form: &InlineType, ledger: &Ledger, at: Span, depth: usize) -> Result<(), Diagnostic> {
    // Admit canonical wrappers, both encoding passes and an owned copy.
    // Dynamic text below includes worst-case JSON escaping and measurement.
    ledger.step(256, at)?;
    if depth > 128 {
        return Err(type_diagnostics::limit(
            "affine canonical type levels",
            128,
            depth,
            "R052",
            at,
        ));
    }
    match form {
        InlineType::Named {
            declaration,
            arguments,
            ..
        } => {
            key(declaration, ledger, at)?;
            for argument in arguments {
                validate(argument, ledger, at, depth + 1)?;
            }
        }
        InlineType::Function {
            parameters,
            result,
            effects,
        } => {
            for InlineParameter { label, ty } in parameters {
                ledger.step(label.len().saturating_mul(20) + 8, at)?;
                validate(ty, ledger, at, depth + 1)?;
            }
            validate(result, ledger, at, depth + 1)?;
            for effect in effects {
                ledger.step(effect.len().saturating_mul(20) + 8, at)?;
            }
        }
        InlineType::Validated {
            value,
            rule,
            fingerprint,
        } => {
            validate(value, ledger, at, depth + 1)?;
            key(rule, ledger, at)?;
            ledger.step(fingerprint.len().saturating_mul(20) + 8, at)?;
        }
        InlineType::Parameter { .. } | InlineType::Opaque { .. } => {
            return Err(invalid(
                at,
                "A concrete affine identity contains no unresolved formal or opaque slot.",
            ));
        }
    }
    Ok(())
}
fn key(key: &SymbolKey, ledger: &Ledger, at: Span) -> Result<(), Diagnostic> {
    use rava_source::identity::ModuleIdentity;
    ledger.step(256, at)?;
    let text = |text: &str| ledger.step(text.len().saturating_mul(20) + 8, at);
    match &key.module {
        ModuleIdentity::Standalone { domain } => {
            if let Some(domain) = domain {
                text(domain)?;
            }
        }
        ModuleIdentity::Project { domain } => text(domain)?,
        ModuleIdentity::Local { instance, domain }
        | ModuleIdentity::Published { instance, domain } => {
            text(instance)?;
            text(domain)?;
        }
        ModuleIdentity::Standard {
            bundle_digest,
            domain,
        } => {
            text(bundle_digest)?;
            text(domain)?;
        }
        ModuleIdentity::Core { catalog_digest } => text(catalog_digest)?,
    }
    for name in &key.name {
        ledger.step(2, at)?;
        text(name)?;
    }
    Ok(())
}
pub(super) fn equal(
    a: &InlineType,
    b: &InlineType,
    ledger: &Ledger,
    at: Span,
    depth: usize,
) -> Result<bool, Diagnostic> {
    ledger.step(4, at)?;
    if depth > 128 {
        return Err(type_diagnostics::limit(
            "affine canonical type levels",
            128,
            depth,
            "R052",
            at,
        ));
    }
    let keys = |a: &SymbolKey, b: &SymbolKey| -> Result<bool, Diagnostic> {
        Ok(
            crate::package::local::LinkedSymbols::compare_key_with_work(a, b, &mut |n| {
                ledger.step(n, at)
            })? == std::cmp::Ordering::Equal,
        )
    };
    Ok(match (a, b) {
        (
            InlineType::Named {
                declaration: a,
                arguments: x,
                opaque: p,
            },
            InlineType::Named {
                declaration: b,
                arguments: y,
                opaque: q,
            },
        ) => {
            if p != q || x.len() != y.len() || !keys(a, b)? {
                false
            } else {
                let mut same = true;
                for (a, b) in x.iter().zip(y) {
                    if !equal(a, b, ledger, at, depth + 1)? {
                        same = false;
                        break;
                    }
                }
                same
            }
        }
        (
            InlineType::Function {
                parameters: a,
                result: x,
                effects: p,
            },
            InlineType::Function {
                parameters: b,
                result: y,
                effects: q,
            },
        ) => {
            if a.len() != b.len() || p.len() != q.len() {
                false
            } else {
                let mut same = true;
                for (a, b) in p.iter().zip(q) {
                    if !ledger.text_equal(a, b, at)? {
                        same = false;
                        break;
                    }
                }
                for (a, b) in a.iter().zip(b) {
                    if !ledger.text_equal(&a.label, &b.label, at)?
                        || !equal(&a.ty, &b.ty, ledger, at, depth + 1)?
                    {
                        same = false;
                        break;
                    }
                }
                same && equal(x, y, ledger, at, depth + 1)?
            }
        }
        (
            InlineType::Validated {
                value: a,
                rule: x,
                fingerprint: p,
            },
            InlineType::Validated {
                value: b,
                rule: y,
                fingerprint: q,
            },
        ) => keys(x, y)? && ledger.text_equal(p, q, at)? && equal(a, b, ledger, at, depth + 1)?,
        (
            InlineType::Parameter {
                owner: a,
                ordinal: x,
            },
            InlineType::Parameter {
                owner: b,
                ordinal: y,
            },
        ) => x == y && keys(a, b)?,
        (InlineType::Opaque { token: a }, InlineType::Opaque { token: b }) => a == b,
        _ => false,
    })
}
