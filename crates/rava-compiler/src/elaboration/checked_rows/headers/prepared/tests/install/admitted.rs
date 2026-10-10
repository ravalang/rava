use super::*;
use crate::elaboration::checked_rows::headers::projection::HeaderMembers;

#[test]
fn admitted_receiving_types_match_the_raw_oracle_and_preserve_exact_work_boundaries() {
    with_imports(|imports, calls, retained| {
        let mut budget = budget(imports, retained);
        let identities = predeclare(
            &imports.semantic,
            imports.store,
            calls,
            17,
            713,
            &mut budget,
            &mut imports.work,
        )
        .unwrap();
        let context = identities
            .rebinding(&mut budget, &mut imports.work)
            .unwrap();
        let store_bytes = imports.store.metadata_bytes();
        for name in ["Node", "keep", "accept"] {
            let row = identity(&identities, name);
            let form = match row.header.kind() {
                HeaderKind::Nominal(value) => {
                    let HeaderMembers::Record(fields) = &value.members else {
                        panic!()
                    };
                    &fields[0].ty
                }
                HeaderKind::Function(value) => &value.result,
                _ => panic!(),
            };
            let at = row.header.declaration_span();
            let parameters = &identities.parameters[row.parameters.clone()];
            let mut raw_work = 0;
            let raw = context
                .rebind_with_work(
                    form,
                    row.header.key(),
                    parameters,
                    at,
                    budget.used(),
                    &mut |count| {
                        raw_work += count;
                        Ok(())
                    },
                )
                .unwrap();
            let mut used = 0;
            let admitted = row
                .header
                .admitted_type(form, at, &mut |count| {
                    used += count;
                    Ok(())
                })
                .unwrap();
            let rebound = context
                .rebind_admitted_with_work(
                    admitted,
                    row.header.key(),
                    parameters,
                    at,
                    budget.used(),
                    &mut |count| {
                        used += count;
                        Ok(())
                    },
                )
                .unwrap();
            assert_eq!(rebound.value(), raw.value());
            assert_eq!(
                (rebound.metadata_bytes(), rebound.peak_metadata_bytes()),
                (raw.metadata_bytes(), raw.peak_metadata_bytes())
            );
            assert!(used > 0 && used < raw_work);
            let value = rebound.value().clone();
            for short in [0, 1] {
                let mut remaining = used - short;
                let mut charge = |count| {
                    if count > remaining {
                        return Err(crate::package::diagnostics::limit(
                            "admitted type work",
                            (used - short) as u64,
                            used as u64,
                            Some(at),
                        ));
                    }
                    remaining -= count;
                    Ok(())
                };
                let result = row
                    .header
                    .admitted_type(form, at, &mut charge)
                    .and_then(|admitted| {
                        context.rebind_admitted_with_work(
                            admitted,
                            row.header.key(),
                            parameters,
                            at,
                            budget.used(),
                            &mut charge,
                        )
                    });
                if short == 0 {
                    assert_eq!(result.unwrap().value(), &value);
                } else {
                    let error = result.err().unwrap();
                    assert_eq!((error.code, error.labels[0].span), ("E_LIMIT", at));
                    error.explanation.as_ref().unwrap().validate().unwrap();
                }
                assert_eq!(imports.store.metadata_bytes(), store_bytes);
            }
            if name == "keep" {
                let wrong_owner = identity(&identities, "Node").header.key();
                let raw = context
                    .rebind_with_work(
                        form,
                        wrong_owner,
                        parameters,
                        at,
                        budget.used(),
                        &mut |_| Ok(()),
                    )
                    .err()
                    .unwrap();
                let admitted = row.header.admitted_type(form, at, &mut |_| Ok(())).unwrap();
                let actual = context
                    .rebind_admitted_with_work(
                        admitted,
                        wrong_owner,
                        parameters,
                        at,
                        budget.used(),
                        &mut |_| Ok(()),
                    )
                    .err()
                    .unwrap();
                assert_eq!(
                    (actual.code, actual.message, actual.labels[0].span),
                    (raw.code, raw.message, raw.labels[0].span)
                );
            }
        }
    });
}
