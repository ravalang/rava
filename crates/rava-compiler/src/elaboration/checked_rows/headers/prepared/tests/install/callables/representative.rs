//! Exact scoped reuse retains the ordinary admission and refusal authorities.
use super::*;
use crate::elaboration::checked_rows::{
    headers::slots::{admit_prepared_callable, prepare_representative},
    store::CheckedRowStore,
};

#[test]
fn prepared_first_member_matches_the_full_ordinary_callable_and_removed_query_work() {
    with_source(CALLABLE_SOURCE, |imports, calls, retained| {
        let store_bytes = imports.store.metadata_bytes();
        let imports_bytes = imports.metadata_bytes();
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
        budget.reserve(workspace_bytes()).unwrap();
        let projection = context
            .receiving_projection(budget.span(), budget.used(), &mut |count| {
                imports.work.step(count)
            })
            .unwrap();
        budget.reserve(projection.peak_metadata_bytes()).unwrap();
        budget.release(projection.peak_metadata_bytes() - projection.metadata_bytes());
        let mut count = 0;
        for index in 0..identities.rows.len() {
            let Some(view) = identities
                .callable_identity(index, budget.span(), &mut |count| imports.work.step(count))
                .unwrap()
            else {
                continue;
            };
            count += 1;
            let representative =
                prepare_representative(&view, imports.store, &mut |count| imports.work.step(count))
                    .unwrap();
            let at = view.header().declaration_span();
            let token = &imports.store.members(view.family(), at).unwrap()[0];
            let mut query_steps = 0;
            let original = imports
                .store
                .function_with_work(token, at, &mut |count| {
                    query_steps += count;
                    imports.work.step(count)
                })
                .unwrap();
            assert!(std::ptr::eq(
                original.function(),
                representative.member().function()
            ));
            let signature = signature_for_test(
                &view,
                &context,
                imports.store,
                &mut budget,
                &mut imports.work,
            )
            .unwrap();
            let mut raw_steps = 0;
            let raw = admit_callable(
                signature,
                &view,
                calls.source_ownership().unwrap().unwrap(),
                &projection,
                imports.store,
                &mut budget,
                &mut |count| {
                    raw_steps += count;
                    imports.work.step(count)
                },
            )
            .unwrap();
            let signature = signature_for_test(
                &view,
                &context,
                imports.store,
                &mut budget,
                &mut imports.work,
            )
            .unwrap();
            let mut prepared_steps = 0;
            let prepared = admit_prepared_callable(
                signature,
                &view,
                calls.source_ownership().unwrap().unwrap(),
                &projection,
                imports.store,
                &representative,
                &mut budget,
                &mut |count| {
                    prepared_steps += count;
                    imports.work.step(count)
                },
            )
            .unwrap();
            assert_eq!(raw_steps - prepared_steps, query_steps - 3);
            assert_eq!(raw.ordinal(), prepared.ordinal());
            let (raw_signature, raw_slot) = raw.into_parts();
            let (prepared_signature, prepared_slot) = prepared.into_parts();
            assert_eq!(
                format!("{raw_signature:?}"),
                format!("{prepared_signature:?}")
            );
            assert!(Arc::ptr_eq(
                &raw_signature.origins,
                &prepared_signature.origins
            ));
            assert_eq!(
                raw_slot.origin().declaration,
                prepared_slot.origin().declaration
            );
            assert_eq!(raw_slot.origin().source, prepared_slot.origin().source);
            assert_eq!(
                raw_slot.origin().declaration_span,
                prepared_slot.origin().declaration_span
            );
            assert_eq!(
                raw_slot.origin().derivation,
                prepared_slot.origin().derivation
            );
            assert_eq!(raw_slot.origin().rigids, prepared_slot.origin().rigids);
            assert!(std::ptr::eq(
                imports.store.members(raw_slot.family(), at).unwrap(),
                imports.store.members(prepared_slot.family(), at).unwrap(),
            ));
        }
        assert_eq!(count, 6);
        assert_eq!(imports.store.metadata_bytes(), store_bytes);
        assert_eq!(imports.metadata_bytes(), imports_bytes);
    });
}

#[test]
fn independent_equal_identity_and_foreign_store_refuse_before_member_reuse() {
    with_imports(|imports, calls, retained| {
        let store_bytes = imports.store.metadata_bytes();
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
        budget.reserve(workspace_bytes()).unwrap();
        let index = row(&identities, "keep");
        let view = identities
            .callable_identity(index, budget.span(), &mut |count| imports.work.step(count))
            .unwrap()
            .unwrap();
        let equal = identities
            .callable_identity(index, budget.span(), &mut |count| imports.work.step(count))
            .unwrap()
            .unwrap();
        assert!(!std::ptr::eq(&view, &equal));
        assert_eq!(view.header().key(), equal.header().key());
        assert_eq!(view.ordinal(), equal.ordinal());
        let at = view.header().declaration_span();
        let representative =
            prepare_representative(&view, imports.store, &mut |count| imports.work.step(count))
                .unwrap();
        let original = representative.member().function();
        let foreign = CheckedRowStore::new(budget.used(), at).unwrap();
        budget.reserve(foreign.peak_metadata_bytes()).unwrap();
        budget.release(foreign.peak_metadata_bytes() - foreign.metadata_bytes());
        for (identity, store) in [(&equal, imports.store), (&view, &foreign)] {
            let before = budget.used();
            let mut steps = 0;
            let error = representative
                .member_for_test(identity, store, &mut |count| {
                    steps += count;
                    imports.work.step(count)
                })
                .err()
                .unwrap();
            assert_eq!(steps, 3);
            assert_eq!(error.code, "E_METADATA");
            assert!(error.labels.iter().any(|label| label.span == at));
            error.explanation.as_ref().unwrap().validate().unwrap();
            assert!(std::ptr::eq(original, representative.member().function()));
            assert_eq!(budget.used(), before);
        }
        assert!(std::ptr::eq(
            original,
            representative
                .member_for_test(&view, imports.store, &mut |count| imports.work.step(count))
                .unwrap()
                .function(),
        ));
        assert_eq!(imports.store.metadata_bytes(), store_bytes);
    });
}

#[test]
fn representative_query_and_binding_keep_exact_short_callback_boundaries() {
    with_imports(|imports, calls, retained| {
        let store_bytes = imports.store.metadata_bytes();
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
        budget.reserve(workspace_bytes()).unwrap();
        let view = identities
            .callable_identity(row(&identities, "keep"), budget.span(), &mut |count| {
                imports.work.step(count)
            })
            .unwrap()
            .unwrap();
        let at = view.header().declaration_span();
        let mut needed = 0;
        let original = prepare_representative(&view, imports.store, &mut |count| {
            needed += count;
            imports.work.step(count)
        })
        .unwrap();
        assert!(needed > 3);
        for shortage in [0usize, 1] {
            let marker = crate::package::diagnostics::limit(
                "representative callback boundary",
                (needed - shortage) as u64,
                needed as u64,
                Some(at),
            );
            let message = marker.message.as_ptr();
            let mut marker = Some(marker);
            let mut performed = 0;
            let result = prepare_representative(&view, imports.store, &mut |count| {
                imports.work.step(count)?;
                performed += count;
                if performed > needed - shortage {
                    Err(marker.take().unwrap())
                } else {
                    Ok(())
                }
            });
            if shortage == 0 {
                assert!(std::ptr::eq(
                    result.unwrap().member().function(),
                    original.member().function()
                ));
                assert!(marker.is_some());
            } else {
                let error = result.err().unwrap();
                assert_eq!(error.message.as_ptr(), message);
                assert!(error.labels.iter().any(|label| label.span == at));
                assert!(marker.is_none());
            }
            assert_eq!(performed, needed);
        }
        for allowance in [2usize, 3] {
            let marker = crate::package::diagnostics::limit(
                "representative binding boundary",
                allowance as u64,
                3,
                Some(at),
            );
            let message = marker.message.as_ptr();
            let mut marker = Some(marker);
            let mut performed = 0;
            let result = original.member_for_test(&view, imports.store, &mut |count| {
                imports.work.step(count)?;
                performed += count;
                if performed > allowance {
                    Err(marker.take().unwrap())
                } else {
                    Ok(())
                }
            });
            assert_eq!(performed, 3);
            if allowance == 3 {
                assert!(std::ptr::eq(
                    result.unwrap().function(),
                    original.member().function()
                ));
            } else {
                assert_eq!(result.err().unwrap().message.as_ptr(), message);
            }
        }
        assert_eq!(imports.store.metadata_bytes(), store_bytes);
    });
}
