//! Exact bookkeeping and fallback checks for retained Empty proofs.
use super::*;

#[test]
fn retained_publication_avoids_only_the_redundant_local_record() {
    local(GENERICS, |view, source, retained| {
        for mode in [
            "retained",
            "none",
            "zero",
            "full",
            "unavailable",
            "existing",
        ] {
            let mut entries = Vec::with_capacity(if mode == "zero" { 0 } else { 1 });
            let catalog = CanonicalHead::Catalog("Index");
            if mode == "full" || mode == "existing" {
                entries.push(RetainedEmpty {
                    view,
                    head: CanonicalHead::Catalog(if mode == "full" { "Other" } else { "Index" })
                        .retained()
                        .unwrap(),
                    profile: EmptyProfile {
                        type_levels: 127,
                        value_levels: 128,
                        nodes: 16384,
                    },
                });
            }
            let previous = entries.first().map(|entry| profile(*entry));
            let result = Cursor::default()
                .session()
                .build_value(
                    retained + cache_bytes(&entries) + workspace_bytes(),
                    at(source),
                    |builder| {
                        let mut proofs = if mode == "none" {
                            EmptyProofs::new(true, builder)?
                        } else {
                            EmptyProofs::with_retained(view, &mut entries, builder)?
                        };
                        if mode == "existing" {
                            assert!(proofs.lookup("Index", catalog, 1, 1, builder)?.is_none());
                        }
                        let pending = proofs.begin(0, 0, 0, builder)?;
                        let value = builder.empty(0)?;
                        proofs.finish(
                            pending,
                            "Index",
                            if mode == "unavailable" {
                                CanonicalHead::Unavailable
                            } else {
                                catalog
                            },
                            &value,
                            builder,
                        )?;
                        assert_eq!(
                            proofs.entries.values.len(),
                            usize::from(mode != "retained"),
                            "{mode}"
                        );
                        if mode == "existing" {
                            // A newly completed local profile must not bypass the retained
                            // conservative placement check or overwrite the old profile.
                            assert!(proofs.lookup("Index", catalog, 1, 1, builder)?.is_none());
                        }
                        proofs.release(builder)?;
                        builder.complete_value(value)
                    },
                )
                .unwrap();
            assert!(result.value().empty());
            if let Some(previous) = previous {
                assert_eq!(entries.first().map(|entry| profile(*entry)), Some(previous));
            }
            assert_eq!(
                entries.len(),
                usize::from(matches!(mode, "retained" | "full" | "existing")),
                "{mode}"
            );
        }
    });
}

#[test]
fn nested_depth_maxima_propagate_through_an_ineligible_child_before_return() {
    local(GENERICS, |_, source, retained| {
        for cut_child in [false, true] {
            let result = Cursor::default()
                .session()
                .build_value(retained + workspace_bytes(), at(source), |builder| {
                    let mut proofs = EmptyProofs::new(true, builder)?;
                    let root = proofs.begin(0, 2, 3, builder)?;
                    proofs.type_depth(4, builder)?;
                    proofs.value_depth(5, builder)?;
                    let child = proofs.begin(1, 6, 7, builder)?;
                    let grandchild = proofs.begin(2, 8, 9, builder)?;
                    proofs.type_depth(37, builder)?;
                    proofs.value_depth(41, builder)?;
                    let value = builder.empty(0)?;
                    proofs.finish(
                        grandchild,
                        "Grandchild",
                        CanonicalHead::Unavailable,
                        &value,
                        builder,
                    )?;
                    assert_eq!(
                        proofs
                            .pending
                            .values
                            .last()
                            .map(|p| (p.type_max, p.value_max)),
                        Some((37, 41))
                    );
                    if cut_child {
                        proofs.cut(1, builder)?;
                    }
                    proofs.finish(child, "Child", CanonicalHead::Unavailable, &value, builder)?;
                    assert_eq!(
                        proofs
                            .pending
                            .values
                            .last()
                            .map(|p| (p.type_max, p.value_max, p.eligible)),
                        Some((37, 41, true))
                    );
                    proofs.finish(root, "Root", CanonicalHead::Unavailable, &value, builder)?;
                    let profile = proofs
                        .entries
                        .values
                        .iter()
                        .find(|entry| entry.name == "Root")
                        .unwrap()
                        .profile;
                    assert_eq!((profile.type_levels, profile.value_levels), (35, 38));
                    assert_eq!(
                        proofs
                            .entries
                            .values
                            .iter()
                            .any(|entry| entry.name == "Child"),
                        !cut_child
                    );
                    proofs.release(builder)?;
                    builder.complete_value(value)
                })
                .unwrap();
            assert!(result.value().empty());
        }
    });
}

#[test]
fn untracked_child_depths_still_reach_the_nearest_active_proof() {
    local(GENERICS, |_, source, retained| {
        let result = Cursor::default()
            .session()
            .build_value(retained + workspace_bytes(), at(source), |builder| {
                let mut proofs = EmptyProofs::new(true, builder)?;
                let root = proofs.begin(0, 0, 0, builder)?;
                proofs.enabled = false;
                let child = proofs.begin(1, 1, 1, builder)?;
                assert!(child.is_none());
                proofs.type_depth(29, builder)?;
                proofs.value_depth(31, builder)?;
                let value = builder.empty(0)?;
                proofs.finish(child, "Child", CanonicalHead::Unavailable, &value, builder)?;
                proofs.enabled = true;
                proofs.finish(root, "Root", CanonicalHead::Unavailable, &value, builder)?;
                let profile = proofs.entries.values[0].profile;
                assert_eq!((profile.type_levels, profile.value_levels), (29, 31));
                proofs.release(builder)?;
                builder.complete_value(value)
            })
            .unwrap();
        assert!(result.value().empty());
    });
}

#[test]
fn every_short_work_boundary_preserves_completed_retained_entries() {
    local(GENERICS, |view, source, retained| {
        fn run<'a, 'm>(
            view: CheckedRowView<'a, 'm>,
            source: &SourceSnapshot,
            retained: usize,
            initial_work: usize,
            entries: &mut Vec<RetainedEmpty<'a, 'm>>,
        ) -> (Result<AdmittedTask<Value<'a, 'm>>, Diagnostic>, Cursor) {
            let mut cursor = Cursor {
                work: initial_work,
                peak: 0,
            };
            let result = cursor.session().build_value(
                retained + cache_bytes(entries) + workspace_bytes(),
                at(source),
                |builder| {
                    let mut proofs = EmptyProofs::with_retained(view, entries, builder)?;
                    let root = proofs.begin(0, 0, 0, builder)?;
                    let child = proofs.begin(1, 1, 1, builder)?;
                    proofs.type_depth(19, builder)?;
                    proofs.value_depth(23, builder)?;
                    let value = builder.empty(0)?;
                    proofs.finish(
                        child,
                        "Child",
                        CanonicalHead::Catalog("Child"),
                        &value,
                        builder,
                    )?;
                    proofs.finish(root, "Root", CanonicalHead::Unavailable, &value, builder)?;
                    proofs.release(builder)?;
                    builder.complete_value(value)
                },
            );
            (result, cursor)
        }
        let seed = RetainedEmpty {
            view,
            head: CanonicalHead::Catalog("Seed").retained().unwrap(),
            profile: EmptyProfile {
                type_levels: 1,
                value_levels: 1,
                nodes: 1,
            },
        };
        // Full capacity forces the local fallback publication path. Every new
        // work failure must preserve the completed old canonical proof.
        let fresh = || vec![seed];
        let (success, _) = run(view, source, retained, 0, &mut fresh());
        let success = success.unwrap();
        let work = success.work();
        drop(success);
        let (exact, _) = run(view, source, retained, TASK_MAX_WORK - work, &mut fresh());
        assert!(exact.is_ok());
        for short in 1..=work {
            let mut entries = fresh();
            let original = profile(entries[0]);
            let pointer = entries.as_ptr();
            let (result, cursor) = run(
                view,
                source,
                retained,
                TASK_MAX_WORK - work + short,
                &mut entries,
            );
            let error = result.err().expect("every work-short execution refuses");
            validate(&error, source, "E_LIMIT", at(source));
            assert!(cursor.work > TASK_MAX_WORK);
            assert!(cursor.peak >= retained);
            assert_eq!(entries.len(), 1);
            assert_eq!(profile(entries[0]), original);
            assert_eq!(entries.as_ptr(), pointer);
        }
    });
}
