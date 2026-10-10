//! Sealed views borrow genuine predeclarations without adding an owner.
use super::super::super::install::callable_identity_workspace_bytes;
use super::*;

fn row(identities: &Identities<'_, '_>, name: &str) -> usize {
    identities
        .rows
        .iter()
        .position(|row| row.header.key().name == [name])
        .unwrap()
}

#[test]
fn callable_views_keep_exact_rows_families_and_fresh_declared_order() {
    let source = format!(
        "{SOURCE}public def other with any Element(value of Element) ret Element =\n  return value\n"
    );
    with_source(&source, |imports, calls, retained| {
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
        let before = budget.used();
        let workspace = callable_identity_workspace_bytes();
        budget.reserve(workspace).unwrap();
        let keep_index = row(&identities, "keep");
        let other_index = row(&identities, "other");
        {
            let keep = identities
                .callable_identity(keep_index, budget.span(), &mut |count| {
                    imports.work.step(count)
                })
                .unwrap()
                .unwrap();
            let other = identities
                .callable_identity(other_index, budget.span(), &mut |count| {
                    imports.work.step(count)
                })
                .unwrap()
                .unwrap();
            for (index, view) in [(keep_index, &keep), (other_index, &other)] {
                let expected = &identities.rows[index];
                assert!(std::ptr::eq(view.header(), expected.header));
                assert!(std::ptr::eq(view.family(), expected.family.unwrap()));
                assert!(std::ptr::eq(view.name(), expected.name));
                assert!(std::ptr::eq(
                    view.parameters(),
                    &identities.parameters[expected.parameters.clone()]
                ));
                assert!(std::ptr::eq(
                    view.rigids(),
                    &identities.rigids[expected.parameters.clone()]
                ));
                assert_eq!(view.ordinal(), expected.ordinal.unwrap());
                assert_eq!(view.rigids().len(), 1);
                assert_eq!(view.rigids()[0].name.as_ref(), "Element");
                let member = imports
                    .store
                    .function(
                        &imports
                            .store
                            .members(view.family(), view.header().declaration_span())
                            .unwrap()[0],
                        view.header().declaration_span(),
                    )
                    .unwrap();
                let signature = &member.function().signature;
                assert_eq!(signature.generic_names, ["Element"]);
                let original = member.view().checker().generic_origins[&signature.rigids[0]];
                assert_eq!(view.rigids()[0].span, original);
                assert!(matches!(&view.parameters()[0], Ty::Rigid { id, name }
                if *id == view.rigids()[0].id && Arc::ptr_eq(name, &view.rigids()[0].name)));
            }
            assert_ne!(keep.ordinal(), other.ordinal());
            assert_ne!(keep.header().key(), other.header().key());
            assert_ne!(keep.rigids()[0].id, other.rigids()[0].id);
            assert!(
                identities
                    .callable_identity(row(&identities, "positive"), budget.span(), &mut |count| {
                        imports.work.step(count)
                    })
                    .unwrap()
                    .is_none()
            );
            assert!(
                identities
                    .callable_identity(row(&identities, "Node"), budget.span(), &mut |count| {
                        imports.work.step(count)
                    })
                    .unwrap()
                    .is_none()
            );
        }
        budget.release(workspace);
        assert_eq!(budget.used(), before);
        assert_eq!(imports.store.metadata_bytes(), store_bytes);
        assert_eq!(imports.metadata_bytes(), imports_bytes);
    });
}

#[test]
fn incomplete_callable_range_parameter_and_ordinal_refuse_at_the_original() {
    for change in 0..5 {
        with_imports(|imports, calls, retained| {
            let mut budget = budget(imports, retained);
            let mut identities = predeclare(
                &imports.semantic,
                imports.store,
                calls,
                17,
                713,
                &mut budget,
                &mut imports.work,
            )
            .unwrap();
            let index = row(&identities, "keep");
            let at = identities.rows[index].header.declaration_span();
            let generic = identities.rows[index].parameters.start;
            match change {
                0 => identities.rows[index].ordinal = None,
                1 => identities.rows[index].ordinal = Some(rava_core::MAX_FUNCTIONS),
                2 => identities.rows[index].parameters.end += 1,
                3 => identities.parameters[generic] = Ty::Var(0),
                _ => identities.rigids[generic].name = Arc::from("foreign"),
            }
            budget.reserve(callable_identity_workspace_bytes()).unwrap();
            let error = identities
                .callable_identity(index, at, &mut |count| imports.work.step(count))
                .err()
                .unwrap();
            assert_eq!(error.code, "E_METADATA");
            assert!(
                error.labels[0].span == at
                    || error.labels[0].span == identities.rigids[generic].span
            );
            error.explanation.as_ref().unwrap().validate().unwrap();
            let error = identities
                .callable_identity(identities.rows.len(), at, &mut |count| {
                    imports.work.step(count)
                })
                .err()
                .unwrap();
            assert_eq!(error.code, "E_METADATA");
            assert_eq!(error.labels[0].span, at);
        });
    }
}

#[test]
fn sealed_view_workspace_uses_the_complete_nonzero_baseline_at_exact_and_short_limits() {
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
        let baseline = budget.used();
        let workspace = callable_identity_workspace_bytes();
        let index = row(&identities, "keep");
        let at = identities.rows[index].header.declaration_span();
        assert!(baseline > 0 && workspace > size_of::<&Identities<'_, '_>>());
        for _ in 0..2 {
            for shortage in [0, 1] {
                let mut budget = Budget::package(
                    baseline + workspace - shortage,
                    at,
                    "sealed callable workspace bytes",
                );
                budget.reserve(baseline).unwrap();
                let before = imports.work.remaining();
                let admission = budget.reserve(workspace);
                if shortage == 0 {
                    admission.unwrap();
                    {
                        let view = identities
                            .callable_identity(index, at, &mut |count| imports.work.step(count))
                            .unwrap()
                            .unwrap();
                        assert!(std::ptr::eq(view.header(), identities.rows[index].header));
                        assert_eq!(budget.peak(), baseline + workspace);
                    }
                    budget.release(workspace);
                    assert_eq!(budget.used(), baseline);
                    assert!(imports.work.remaining() < before);
                } else {
                    let error = admission.unwrap_err();
                    assert_eq!(error.code, "E_LIMIT");
                    assert_eq!(error.labels[0].span, at);
                    assert_eq!(imports.work.remaining(), before);
                }
            }
        }
    });
}

#[test]
fn sealed_view_keeps_the_retained_work_cursor_at_exact_and_one_step_short() {
    for shortage in [0, 1] {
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
            budget.reserve(callable_identity_workspace_bytes()).unwrap();
            let index = row(&identities, "keep");
            let at = identities.rows[index].header.declaration_span();
            let before = imports.work.remaining();
            {
                let measured = identities
                    .callable_identity(index, at, &mut |count| imports.work.step(count))
                    .unwrap()
                    .unwrap();
                assert!(std::ptr::eq(
                    measured.header(),
                    identities.rows[index].header
                ));
            }
            let steps = before - imports.work.remaining();
            assert!(steps > 0 && steps < imports.work.remaining());
            imports
                .work
                .step(imports.work.remaining() - steps + shortage)
                .unwrap();
            let store_bytes = imports.store.metadata_bytes();
            let work_at = imports.originals[0].source.span(0..0).unwrap();
            let result =
                identities.callable_identity(index, at, &mut |count| imports.work.step(count));
            assert_eq!(result.is_ok(), shortage == 0);
            if let Err(error) = result {
                assert_eq!(error.code, "E_LIMIT");
                error.explanation.as_ref().unwrap().validate().unwrap();
                assert_eq!(error.labels[0].span, work_at);
            }
            assert_eq!(imports.work.remaining(), 0);
            assert_eq!(imports.work.step(1).err().unwrap().code, "E_LIMIT");
            assert_eq!(imports.store.metadata_bytes(), store_bytes);
        });
    }
}
