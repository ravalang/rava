use super::*;
use crate::elaboration::{builtin_arity, export, narrative};
use rava_source::{SourceLimit, SourceStore};

fn oracle(name: &str) -> Option<Facts> {
    builtin_arity(name).map(|arity| Facts {
        arity,
        kind: export::core_kind(name),
        opaque: narrative::private_carrier(&Ty::named(name, vec![]))
            || rava_core::resources::shape(name).is_some_and(|shape| shape.kind == "opaque"),
    })
}

#[test]
fn all_compiled_resources_and_fixed_vocabulary_match_ordinary_core_facts() {
    let names = rava_core::resources::SHAPES
        .iter()
        .map(|shape| shape.name)
        .chain(FALLBACK.iter().map(|(name, _, _)| *name))
        .chain([
            "$Validated:",
            "$Validated:accept λ",
            "Int",
            "Number",
            "String",
            "Bool",
            "Unit",
            "Never",
            "",
            "TaskAuthoritx",
            "UnknownCoreType",
            "🌱🌱🌱",
        ]);
    for name in names {
        // Owned bytes exercise the comparisons independently of the static
        // catalog pointer equality fast path.
        let name = name.to_owned();
        let mut used = 0usize;
        let actual = query(&name, &mut |count| {
            used += count;
            Ok(())
        })
        .unwrap();
        assert_eq!(actual, oracle(&name), "{name}");
        assert!(used > 0 && used < 1_000_000, "{name}: {used}");
    }
    for prefix in ["TaskAuthority", "$Validated", "Unknown"] {
        let name = format!("{prefix}{}", "λ".repeat(1_024));
        assert_eq!(query(&name, &mut |_| Ok(())).unwrap(), oracle(&name));
    }
}

#[test]
fn resource_precedence_and_all_private_carriers_keep_the_exact_ordinary_representation() {
    for name in [
        "TaskAuthority",
        "TaskEvent",
        "TaskStop",
        "Codec",
        "Set",
        "Dictionary",
        "Selector",
        "Json",
    ] {
        let value = query(name, &mut |_| Ok(())).unwrap().unwrap();
        assert_eq!(Some(value), oracle(name));
        if let Some(shape) = rava_core::resources::shape(name) {
            assert_eq!(value.arity, shape.generics.len());
        }
    }
    for name in ["Set", "Dictionary", "Selector", "Json"] {
        assert!(query(name, &mut |_| Ok(())).unwrap().unwrap().opaque);
    }
}

#[test]
fn indexed_resources_keep_strict_unique_order_and_every_original_shape_pointer() {
    let shapes = crate::elaboration::resources::semantic_shapes();
    let mut seen = vec![false; shapes.len()];
    for &ordinal in &RESOURCE_ORDINALS {
        assert!(!seen[ordinal]);
        seen[ordinal] = true;
        let original = &shapes[ordinal];
        let name = original.name.to_owned();
        let ordinary = shapes.iter().find(|shape| shape.name == name).unwrap();
        let actual = resource(&name, &mut |_| Ok(())).unwrap().unwrap();
        assert!(std::ptr::eq(actual, ordinary));
    }
    assert!(seen.into_iter().all(|present| present));
    for pair in RESOURCE_ORDINALS.windows(2) {
        assert!(shapes[pair[0]].name < shapes[pair[1]].name);
    }
}

#[test]
fn indexed_resource_first_interior_last_and_missing_keep_exact_shared_work_boundaries() {
    let source = SourceStore::default()
        .add(
            "indexed-core-λ.rava",
            b"domain App\r\n",
            SourceLimit::default(),
        )
        .unwrap();
    let at = source.span(0..0).unwrap();
    let shapes = crate::elaboration::resources::semantic_shapes();
    let names = [
        shapes[RESOURCE_ORDINALS[0]].name.to_owned(),
        shapes[RESOURCE_ORDINALS[RESOURCE_ORDINALS.len() / 2]]
            .name
            .to_owned(),
        shapes[*RESOURCE_ORDINALS.last().unwrap()].name.to_owned(),
        format!("{}?", shapes[RESOURCE_ORDINALS[0]].name),
        format!(
            "{}{}",
            shapes[*RESOURCE_ORDINALS.last().unwrap()].name,
            "λ".repeat(1_024)
        ),
        "".into(),
    ];
    for name in names {
        let expected = shapes.iter().find(|shape| shape.name == name);
        let pointer = name.as_ptr();
        let mut measured = 0usize;
        let actual = resource(&name, &mut |count| {
            measured += count;
            Ok(())
        })
        .unwrap();
        assert_eq!(
            actual.map(|shape| shape.name),
            expected.map(|shape| shape.name)
        );
        for shortage in [0usize, 1] {
            let allowance = measured - shortage;
            let prior = 1_000_000 - allowance;
            let mut used = prior;
            let result = resource(&name, &mut |count| {
                used += count;
                if used > 1_000_000 {
                    Err(crate::package::diagnostics::limit(
                        "prepared import work",
                        1_000_000,
                        used as u64,
                        Some(at),
                    ))
                } else {
                    Ok(())
                }
            });
            assert_eq!(name.as_ptr(), pointer);
            if shortage == 0 {
                let value = result.unwrap();
                assert_eq!(used, 1_000_000);
                assert!(match (value, expected) {
                    (Some(value), Some(expected)) => std::ptr::eq(value, expected),
                    (None, None) => true,
                    _ => false,
                });
            } else {
                let error = result.err().unwrap();
                assert_eq!(error.code, "E_LIMIT");
                assert_eq!(used, 1_000_001);
                assert!(error.labels.iter().any(|label| label.span == at));
                error.explanation.as_ref().unwrap().validate().unwrap();
            }
        }
    }
}

#[test]
fn container_fallbacks_avoid_repeated_full_resource_visits() {
    for name in ["List", "Outcome"] {
        let name = name.to_owned();
        let mut indexed = 0usize;
        assert!(
            resource(&name, &mut |count| {
                indexed += count;
                Ok(())
            })
            .unwrap()
            .is_none()
        );
        let mut ordinary_scan = 0usize;
        for shape in crate::elaboration::resources::semantic_shapes() {
            ordinary_scan += 2;
            let order = LinkedSymbols::compare_text_with_work(shape.name, &name, &mut |count| {
                ordinary_scan += count;
                Ok(())
            })
            .unwrap();
            assert_ne!(order, Ordering::Equal);
        }
        assert!(indexed < ordinary_scan, "{name}: {indexed}/{ordinary_scan}");
        assert_eq!(query(&name, &mut |_| Ok(())).unwrap(), oracle(&name));
    }
}

#[test]
fn complete_indexed_workspace_admits_exactly_and_refuses_before_querying() {
    use crate::package::interface::admission::{Budget, MAXIMUM};
    let source = SourceStore::default()
        .add(
            "core-workspace.rava",
            b"domain App\n",
            SourceLimit::default(),
        )
        .unwrap();
    let at = source.span(0..0).unwrap();
    let workspace = workspace_bytes();
    let name = "TaskAuthority".to_owned();
    let pointer = name.as_ptr();
    let caller = MAXIMUM - workspace;
    for shortage in [0usize, 1] {
        let mut budget = Budget::package(MAXIMUM, at, "indexed Core facts workspace bytes");
        budget.reserve(caller + shortage).unwrap();
        let before = budget.used();
        let result = budget.reserve(workspace);
        assert_eq!(name.as_ptr(), pointer);
        if shortage == 0 {
            result.unwrap();
            assert_eq!(budget.used(), MAXIMUM);
            assert_eq!(query(&name, &mut |_| Ok(())).unwrap(), oracle(&name));
            budget.release(workspace);
            assert_eq!(budget.used(), caller);
        } else {
            let error = result.err().unwrap();
            assert_eq!(budget.used(), before);
            assert_eq!(error.code, "E_LIMIT");
            assert!(error.labels.iter().any(|label| label.span == at));
            error.explanation.as_ref().unwrap().validate().unwrap();
        }
    }
}

#[test]
fn complete_queries_admit_exact_and_one_step_short_shared_work_with_original_spans() {
    let source = SourceStore::default()
        .add("core-facts-λ.rava", b"domain App\n", SourceLimit::default())
        .unwrap();
    let at = source.span(0..0).unwrap();
    for name in [
        "TaskAuthority",
        "List",
        "Nat",
        "Selector",
        "$Validated:accept λ",
        "🌱🌱🌱",
    ] {
        let name = name.to_owned();
        let pointer = name.as_ptr();
        let mut measured = 0;
        let expected = query(&name, &mut |count| {
            measured += count;
            Ok(())
        })
        .unwrap();
        for shortage in [0, 1] {
            let allowance = measured - shortage;
            // Preserve a prior caller's work on the same fixed cursor.
            let prior = 1_000_000 - allowance;
            let mut used = prior;
            let result = query(&name, &mut |count| {
                used += count;
                if used > 1_000_000 {
                    Err(crate::package::diagnostics::limit(
                        "prepared import work",
                        1_000_000,
                        used as u64,
                        Some(at),
                    ))
                } else {
                    Ok(())
                }
            });
            assert_eq!(name.as_ptr(), pointer);
            if shortage == 0 {
                assert_eq!(result.unwrap(), expected);
                assert_eq!(used, 1_000_000);
            } else {
                let error = result.err().unwrap();
                assert_eq!(error.code, "E_LIMIT");
                assert_eq!(used, 1_000_001);
                assert!(error.labels.iter().any(|label| label.span == at));
                error.explanation.as_ref().unwrap().validate().unwrap();
            }
        }
    }
}

#[test]
fn a_shared_prefix_refuses_before_the_next_byte_pair() {
    let source = SourceStore::default()
        .add("core-prefix.rava", b"domain App\n", SourceLimit::default())
        .unwrap();
    let at = source.span(0..0).unwrap();
    let shapes = crate::elaboration::resources::semantic_shapes();
    let first = &shapes[RESOURCE_ORDINALS[RESOURCE_ORDINALS.len() / 2]];
    let mut query_name = first.name.to_owned();
    let last = query_name.pop().unwrap();
    let prefix = query_name.len();
    query_name.push(if last == 'x' { 'y' } else { 'x' });
    let pointer = query_name.as_ptr();
    let allowance = 2 + 3 + 6 + 3 + 2 * prefix;
    let mut used = 0;
    let mut calls = 0;
    let error = query(&query_name, &mut |count| {
        calls += 1;
        used += count;
        if used > allowance {
            Err(crate::package::diagnostics::limit(
                "prepared import work",
                allowance as u64,
                used as u64,
                Some(at),
            ))
        } else {
            Ok(())
        }
    })
    .err()
    .unwrap();
    assert_eq!(calls, 4 + prefix + 1);
    assert_eq!(used, allowance + 2);
    assert_eq!(query_name.as_ptr(), pointer);
    assert_eq!(error.code, "E_LIMIT");
    assert!(error.labels.iter().any(|label| label.span == at));
}
