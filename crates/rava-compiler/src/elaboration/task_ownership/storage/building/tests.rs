use super::{
    super::tests::{cell, nested},
    *,
};
use crate::elaboration::task_ownership::storage::{shared::Session, working::TransferScratch};

#[derive(Default)]
struct Cursor {
    work: usize,
    peak: usize,
}
impl Cursor {
    fn session(&mut self) -> Session<'_> {
        Session {
            work: &mut self.work,
            peak: &mut self.peak,
        }
    }
}
fn original() -> (rava_source::SourceSnapshot, Span) {
    let source = rava_source::SourceStore::default().add(
        "builder-ação.rava",
        "# pré😸\r\ndef carry with any T, U(first of T, second of U) ret T =\r\n  return first\r\n".as_bytes(),
        rava_source::SourceLimit::default(),
    ).unwrap().as_ref().clone();
    let start = source.text().rfind("first").unwrap();
    let at = source.span(start..start + 5).unwrap();
    (source, at)
}
fn checked(module: &ast::Module) -> Checker<'_> {
    let mut checker = Checker::new(module).unwrap();
    checker.check_all().unwrap();
    checker
}
fn function<'a, 'm>(checker: &'a Checker<'m>, at: Span) -> TaskFunction<'a, 'm> {
    TaskFunction::new(CheckedRowView::new(checker), checker.names["carry"], at).unwrap()
}
fn reference(error: &Diagnostic, at: Span) {
    assert_eq!(error.code, "E_METADATA");
    assert!(error.labels.iter().any(|v| v.span == at));
    error.explanation.as_ref().unwrap().validate().unwrap();
}
fn limit(error: &Diagnostic, maximum: usize, observed: usize, at: Span) {
    assert_eq!(error.code, "E_LIMIT");
    assert!(error.labels.iter().any(|v| v.span == at));
    let explanation = error.explanation.as_ref().unwrap();
    explanation.validate().unwrap();
    assert!(explanation.facts.iter().any(|fact| matches!(fact.value,
        FactValue::Budget { maximum: m, observed: o, .. }
        if m == Some(maximum as u64) && o == Some(observed as u64)
    )));
}
// Independent pinned B=6 inventory with actual retained Vec/String capacities.
fn tree<K, V>(count: usize) -> usize {
    if count == 0 {
        return 0;
    }
    let align = align_of::<K>()
        .max(align_of::<V>())
        .max(align_of::<usize>());
    (1 + (count - 1) / 5)
        * (13 * size_of::<usize>() + 4 + 11 * (size_of::<K>() + size_of::<V>()) + 6 * align)
}
fn backing(value: &Value<'_, '_>) -> usize {
    tree::<FormalKey, ()>(value.formals.membership.len())
        + value.formals.encounter.capacity() * size_of::<FormalGeneric<'_, '_>>()
        + tree::<CellSite, ()>(value.cells.len())
        + value
            .cells
            .iter()
            .map(|s| s.calls.capacity() * size_of::<Site>())
            .sum::<usize>()
        + tree::<String, Value<'_, '_>>(value.fields.len())
        + value
            .fields
            .iter()
            .map(|(n, v)| n.capacity() + backing(v))
            .sum::<usize>()
        + value.items.capacity() * size_of::<Value<'_, '_>>()
        + value.items.iter().map(backing).sum::<usize>()
        + value.closures.capacity() * size_of::<Closure<'_, '_>>()
        + value
            .closures
            .iter()
            .map(|c| {
                tree::<usize, Value<'_, '_>>(c.captures.len())
                    + c.captures.values().map(backing).sum::<usize>()
                    + generics_backing(&c.generic_facts)
            })
            .sum::<usize>()
}
fn generics_backing(values: &GenericFacts<'_, '_>) -> usize {
    values.capacity() * size_of::<Value<'_, '_>>() + values.iter().map(backing).sum::<usize>()
}
fn assemble<'a, 'm>(
    builder: &mut ValueBuilder<'_, 'a, 'm>,
    input: &Value<'a, 'm>,
) -> Result<(), Diagnostic> {
    let mut root = builder.empty(0)?;
    let mut field = Some(builder.copy(input, 1)?);
    builder.field(&mut root, "payload-é", &mut field)?;
    for index in 0..17 {
        let mut child = Some(if index == 0 {
            builder.empty(1)?
        } else {
            builder.local(1)?
        });
        builder.item(&mut root, &mut child)?;
        assert!(child.is_none());
    }
    let partial = builder.local(0)?;
    builder.discard_value(partial)?;
    builder.complete_value(root)
}

#[test]
fn assembly_keeps_exact_formals_cells_closures_and_actual_retained_backing() {
    let (source, at) = original();
    let bytes = source.text().as_bytes().to_vec();
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let function = function(&checker, at);
    let mut cursor = Cursor::default();
    let formal = cursor.session().formal(function, 1, 8192, at).unwrap();
    let input = Value {
        local: true,
        formals: formal.value().formals.clone(),
        cells: BTreeSet::from([cell(&source, 7)]),
        fields: BTreeMap::from([(
            "élément".into(),
            Value {
                local: true,
                ..Value::default()
            },
        )]),
        closures: vec![Closure {
            function,
            captures: Environment::from([(17, formal.value().clone())]),
            generic_facts: vec![Value::default(), formal.value().clone()],
        }],
        ..Value::default()
    };
    let before = input.clone();
    let retained = 8192 + formal.metadata_bytes() + backing(&input);
    let output = cursor
        .session()
        .build_value(retained, at, |b| assemble(b, &input))
        .unwrap();
    assert!(output.value().fields["payload-é"] == input);
    assert_eq!(output.value().items.len(), 17);
    assert!(output.value().items[0].empty());
    assert!(output.value().items[1..].iter().all(|v| v.local));
    assert!(input == before);
    assert_eq!(
        output.metadata_bytes(),
        size_of::<AdmittedTask<Value<'_, '_>>>() + backing(output.value())
    );
    assert!(output.peak_metadata_bytes() > output.metadata_bytes());
    assert!(cursor.peak >= retained + output.peak_metadata_bytes());
    assert_eq!(source.text().as_bytes(), bytes);
}

#[test]
fn empty_disposal_releases_only_completed_children_and_keeps_meaningful_owners() {
    let (source, at) = original();
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let function = function(&checker, at);
    let mut cursor = Cursor::default();
    let result = cursor
        .session()
        .build_value(4096, at, |builder| {
            let mut root = builder.empty(0)?;
            let before = builder.budget.used;
            let mut scalar = Some(builder.empty(1)?);
            let nodes = builder.budget.values;
            assert!(builder.dispose_if_empty(&mut scalar)?);
            assert!(scalar.is_none());
            assert_eq!(builder.budget.used, before);
            assert_eq!(builder.budget.values, nodes);
            let mut formal = Some(builder.formal(function, 1, 1)?);
            let pointer = std::ptr::from_ref(&formal.as_ref().unwrap().value);
            assert!(!builder.dispose_if_empty(&mut formal)?);
            assert_eq!(pointer, std::ptr::from_ref(&formal.as_ref().unwrap().value));
            builder.field(&mut root, "generic", &mut formal)?;
            let mut local = Some(builder.local(1)?);
            assert!(!builder.dispose_if_empty(&mut local)?);
            builder.item(&mut root, &mut local)?;
            builder.complete_value(root)
        })
        .unwrap();
    assert_eq!(
        result.value().fields["generic"].formals.encounter[0].ordinal,
        1
    );
    assert!(result.value().items[0].local);
    assert_eq!(result.backing_bytes(), backing(result.value()));
}

#[test]
fn empty_disposal_exact_work_and_pre_take_refusal_preserve_child_and_poison() {
    let (_, at) = original();
    let mut measured = Cursor::default();
    measured
        .session()
        .build_value(4096, at, |builder| {
            let root = builder.empty(0)?;
            let mut child = Some(builder.empty(1)?);
            builder.dispose_if_empty(&mut child)?;
            builder.complete_value(root)
        })
        .unwrap();
    let work = measured.work;
    let mut exact = Cursor {
        work: MAX_WORK - work,
        peak: 0,
    };
    exact
        .session()
        .build_value(4096, at, |builder| {
            let root = builder.empty(0)?;
            let mut child = Some(builder.empty(1)?);
            assert!(builder.dispose_if_empty(&mut child)?);
            builder.complete_value(root)
        })
        .unwrap();
    assert_eq!(exact.work, MAX_WORK);
    let mut rejected = Cursor::default();
    let error = rejected
        .session()
        .build_value(4096, at, |builder| {
            let root = builder.empty(0)?;
            let mut child = Some(builder.empty(1)?);
            let pointer = std::ptr::from_ref(&child.as_ref().unwrap().value);
            let bytes = builder.budget.used;
            let nodes = builder.budget.values;
            builder.budget.work = MAX_WORK - (14 + 2) + 1;
            let error = builder.dispose_if_empty(&mut child).err().unwrap();
            limit(&error, MAX_WORK, MAX_WORK + 1, at);
            assert_eq!(pointer, std::ptr::from_ref(&child.as_ref().unwrap().value));
            assert_eq!((builder.budget.used, builder.budget.values), (bytes, nodes));
            assert!(builder.poisoned);
            drop(child);
            drop(root);
            Err(error)
        })
        .err()
        .unwrap();
    limit(&error, MAX_WORK, MAX_WORK + 1, at);
}

#[test]
fn consuming_field_item_ordinal_and_arena_adoption_preserve_child_pointers() {
    let (_source, at) = original();
    let input = nested(3);
    let mut cursor = Cursor::default();
    let mut pointer = std::ptr::null();
    let result = cursor
        .session()
        .build_value(8192, at, |b| {
            let mut root = b.empty(0)?;
            let mut child = Some(b.copy(&input, 17)?);
            pointer = child.as_ref().unwrap().value.items.as_ptr();
            b.field(&mut root, "value", &mut child)?;
            assert!(child.is_none());
            assert_eq!(root.value.fields["value"].items.as_ptr(), pointer);
            b.complete_value(root)
        })
        .unwrap();
    assert_eq!(result.value().fields["value"].items.as_ptr(), pointer);
    let mut arena = TransferScratch::new(8192, at).unwrap();
    let mut result = Some(result);
    let id = arena
        .adopt_value(&mut result, 8192, at, &mut cursor.session())
        .unwrap();
    assert!(result.is_none());
    let taken = arena
        .take_value(id, 8192, at, &mut cursor.session())
        .unwrap();
    assert_eq!(taken.value().fields["value"].items.as_ptr(), pointer);

    let mut pointers = Vec::new();
    let facts = cursor
        .session()
        .build_generic_facts(8192, at, |b| {
            let mut facts = b.generics()?;
            for _ in 0..19 {
                let mut root = b.empty(0)?;
                let mut item = Some(b.copy(&input, 1)?);
                let pointer = item.as_ref().unwrap().value.items.as_ptr();
                b.item(&mut root, &mut item)?;
                assert!(item.is_none());
                pointers.push(pointer);
                let mut root = Some(root);
                b.ordinal(&mut facts, &mut root)?;
                assert!(root.is_none());
            }
            b.complete_generics(facts)
        })
        .unwrap();
    for (fact, pointer) in facts.value().iter().zip(pointers) {
        assert_eq!(fact.items[0].items.as_ptr(), pointer);
    }
    assert_eq!(
        facts.metadata_bytes(),
        size_of::<AdmittedTask<GenericFacts<'_, '_>>>() + generics_backing(facts.value())
    );
}

#[test]
fn generic_ordinals_keep_empty_scalars_and_exact_declaration_owned_leaves() {
    let (source, at) = original();
    let module = ast::parse(&source).unwrap();
    let a = checked(&module);
    let b = checked(&module);
    let first = function(&a, at);
    let second = function(&b, at);
    let mut cursor = Cursor::default();
    let facts = cursor
        .session()
        .build_generic_facts(8192, at, |builder| {
            let partial = builder.generics()?;
            builder.discard_generics(partial)?;
            let mut facts = builder.generics()?;
            for (owner, ordinal) in [(first, 1), (second, 0)] {
                let mut child = Some(builder.formal(owner, ordinal, 0)?);
                builder.ordinal(&mut facts, &mut child)?;
            }
            let mut scalar = Some(builder.empty(0)?);
            builder.ordinal(&mut facts, &mut scalar)?;
            builder.complete_generics(facts)
        })
        .unwrap();
    assert_eq!(facts.value().len(), 3);
    assert!(facts.value()[2].empty());
    assert!(facts.value()[0].formals.encounter[0].function == first);
    assert_eq!(facts.value()[0].formals.encounter[0].ordinal, 1);
    assert!(facts.value()[1].formals.encounter[0].function == second);
    assert_eq!(
        facts.metadata_bytes(),
        size_of::<AdmittedTask<GenericFacts<'_, '_>>>() + generics_backing(facts.value())
    );
    let error = cursor
        .session()
        .build_value(8192, at, |builder| {
            let value = builder.formal(first, 2, 0)?;
            builder.complete_value(value)
        })
        .err()
        .unwrap();
    reference(&error, at);
}

#[test]
fn missing_wrong_repeated_dropped_and_poisoned_completion_never_publish() {
    let (_source, at) = original();
    let mut cursor = Cursor::default();
    for case in 0..9 {
        let result = cursor.session().build_value(8192, at, |b| match case {
            0 => Ok(()),
            1 => {
                let facts = b.generics()?;
                b.complete_generics(facts)
            }
            2 => {
                let dropped = b.empty(0)?;
                drop(dropped);
                let value = b.empty(0)?;
                b.complete_value(value)
            }
            3 => {
                let dropped = b.generics()?;
                drop(dropped);
                let value = b.empty(0)?;
                b.complete_value(value)
            }
            4 => {
                {
                    let _unreleased = b.reserve_temporary(7)?;
                }
                let value = b.empty(0)?;
                b.complete_value(value)
            }
            5 => {
                let value = b.empty(0)?;
                b.complete_value(value)?;
                assert!(b.empty(0).is_err());
                Ok(())
            }
            6 => {
                let value = b.empty(0)?;
                let extra = b.empty(0)?;
                assert!(b.complete_value(value).is_err());
                assert!(b.complete_value(extra).is_err());
                Ok(())
            }
            7 => {
                let _error = b.reference("The adapter needs its exact retained type owner.");
                Ok(())
            }
            _ => {
                let _error = b.allocation();
                Ok(())
            }
        });
        reference(&result.err().unwrap(), at);
    }
    let expected = interface_concepts::reference_failure("caller", "Exact caller refusal.", at);
    let pointer = expected.message.as_ptr();
    let error = cursor
        .session()
        .build_value(8192, at, |_| Err(expected))
        .err()
        .unwrap();
    assert_eq!(error.message.as_ptr(), pointer);
    assert!(cursor.work > 0 && cursor.peak > 8192);
}

fn shared_assembly<'a, 'm>(
    builder: &mut ValueBuilder<'_, 'a, 'm>,
    input: &Value<'a, 'm>,
    facade: bool,
) -> Result<(), Diagnostic> {
    let borrowed = if facade {
        builder.with_shared_work(|charge| {
            for count in [3, 1, 17] {
                charge(count)?;
            }
            Ok(input)
        })?
    } else {
        for count in [3, 1, 17] {
            builder.charge(count)?;
        }
        input
    };
    assert!(std::ptr::eq(borrowed, input));
    let value = builder.copy(borrowed, 0)?;
    builder.complete_value(value)
}

#[test]
fn shared_work_checks_once_and_keeps_external_borrows_and_exact_receipts() {
    let (_source, at) = original();
    let input = nested(3);
    let mut cursor = Cursor::default();
    let ordinary = cursor
        .session()
        .build_value(8192, at, |b| shared_assembly(b, &input, false))
        .unwrap();
    let shared = cursor
        .session()
        .build_value(8192, at, |b| shared_assembly(b, &input, true))
        .unwrap();
    assert!(ordinary.value() == shared.value());
    assert_eq!(ordinary.metadata_bytes(), shared.metadata_bytes());
    assert_eq!(ordinary.peak_metadata_bytes(), shared.peak_metadata_bytes());
    // All three API charges remain; two repeated unfinished/poisoned checks end.
    assert_eq!(ordinary.work(), shared.work() + 4);

    for short in [0, 1] {
        let retained = MAXIMUM - shared.peak_metadata_bytes() + short;
        let mut cursor = Cursor::default();
        let result = cursor
            .session()
            .build_value(retained, at, |b| shared_assembly(b, &input, true));
        if short == 0 {
            let result = result.unwrap();
            assert!(result.value() == shared.value());
            assert_eq!(result.metadata_bytes(), shared.metadata_bytes());
            assert_eq!(cursor.peak, MAXIMUM);
        } else {
            limit(&result.err().unwrap(), MAXIMUM, MAXIMUM + 1, at);
            assert!(cursor.peak <= MAXIMUM);
        }
        let mut cursor = Cursor {
            work: MAX_WORK - shared.work() + short,
            peak: 0,
        };
        let result = cursor
            .session()
            .build_value(8192, at, |b| shared_assembly(b, &input, true));
        assert_eq!(cursor.work, MAX_WORK + short);
        if short == 0 {
            assert!(result.unwrap().value() == shared.value());
        } else {
            limit(&result.err().unwrap(), MAX_WORK, MAX_WORK + 1, at);
        }
    }
}

#[test]
fn shared_work_refusal_poison_is_sticky_even_when_the_callback_error_is_swallowed() {
    let (_source, at) = original();
    let input = nested(2);
    for swallowed in [false, true] {
        let mut cursor = Cursor::default();
        let error = cursor
            .session()
            .build_value(8192, at, |b| {
                let root = b.copy(&input, 0)?;
                let pointer = root.value.items.as_ptr();
                let owners = (b.values, b.generics, b.temporaries, b.budget.used);
                let nodes = (b.budget.values, b.budget.sites);
                b.budget.work = MAX_WORK - 2 - 3 + 1;
                let mut caught = None;
                let result = b.with_shared_work(|charge| match charge(3) {
                    Ok(()) => unreachable!("one-step-short shared charge"),
                    Err(error) if swallowed => {
                        caught = Some(error);
                        Ok(())
                    }
                    Err(error) => Err(error),
                });
                let error = if swallowed {
                    result.unwrap();
                    caught.unwrap()
                } else {
                    result.unwrap_err()
                };
                limit(&error, MAX_WORK, MAX_WORK + 1, at);
                assert!(b.poisoned);
                assert_eq!(root.value.items.as_ptr(), pointer);
                assert!(root.value == input);
                assert_eq!((b.values, b.generics, b.temporaries, b.budget.used), owners);
                assert_eq!((b.budget.values, b.budget.sites), nodes);
                assert!(b.complete_value(root).is_err());
                Err(error)
            })
            .err()
            .unwrap();
        limit(&error, MAX_WORK, MAX_WORK + 1, at);
    }

    let expected = interface_concepts::reference_failure("caller", "Exact shared refusal.", at);
    let pointer = expected.message.as_ptr();
    let error = Cursor::default()
        .session()
        .build_value(8192, at, |b| {
            let root = b.copy(&input, 0)?;
            let owners = (b.values, b.budget.used);
            let error = b.with_shared_work::<()>(|_| Err(expected)).unwrap_err();
            assert_eq!(error.message.as_ptr(), pointer);
            assert!(b.poisoned);
            assert_eq!((b.values, b.budget.used), owners);
            reference(&b.complete_value(root).unwrap_err(), at);
            Err(error)
        })
        .err()
        .unwrap();
    assert_eq!(error.message.as_ptr(), pointer);
}

#[test]
fn shared_work_never_invokes_queries_after_poison_or_completion() {
    let (_source, at) = original();
    for completed in [false, true] {
        let error = Cursor::default()
            .session()
            .build_value(8192, at, |b| {
                let root = b.empty(0)?;
                if completed {
                    b.complete_value(root)?;
                } else {
                    b.reference("The retained caller refused this operation.");
                    drop(root);
                }
                let mut invoked = false;
                let before = b.budget.work;
                let error = b
                    .with_shared_work(|_| {
                        invoked = true;
                        Ok(())
                    })
                    .unwrap_err();
                assert!(!invoked);
                assert!(b.poisoned);
                assert_eq!(b.budget.work, before + 2);
                Err(error)
            })
            .err()
            .unwrap();
        reference(&error, at);
    }
}

#[test]
fn copy_and_attachment_preserve_value_depth_and_the_ordinary_zero_offset_work() {
    let (_source, at) = original();
    let mut cursor = Cursor::default();
    for depth in [0, 1, 64, 128] {
        let input = nested(depth);
        let ordinary = cursor.session().copy_value(&input, 8192, at).unwrap();
        let built = cursor
            .session()
            .build_value(8192, at, |b| {
                let value = b.copy(&input, 0)?;
                assert_eq!(value.height, depth);
                b.complete_value(value)
            })
            .unwrap();
        assert!(built.value() == ordinary.value());
        assert_eq!(built.work(), ordinary.work() + 2 * depth + 14);
    }
    let mut cursor = Cursor::default();
    let input = nested(127);
    cursor
        .session()
        .build_value(8192, at, |b| {
            let mut root = b.empty(0)?;
            let mut child = Some(b.copy(&input, 0)?);
            b.item(&mut root, &mut child)?;
            assert_eq!(root.height, 128);
            b.complete_value(root)
        })
        .unwrap();
    let input = nested(128);
    let error = cursor
        .session()
        .build_value(8192, at, |b| {
            let mut root = b.empty(0)?;
            let mut child = Some(b.copy(&input, 0)?);
            let pointer = child.as_ref().unwrap().value.items.as_ptr();
            let error = b.item(&mut root, &mut child).unwrap_err();
            assert!(root.value.items.is_empty());
            assert_eq!(child.as_ref().unwrap().value.items.as_ptr(), pointer);
            Err(error)
        })
        .err()
        .unwrap();
    limit(&error, 128, 129, at);
    let error = cursor
        .session()
        .build_value(8192, at, |b| {
            let value = b.copy(&input, 1)?;
            b.complete_value(value)
        })
        .err()
        .unwrap();
    limit(&error, 128, 129, at);
    let mut cursor = Cursor::default();
    for depth in [128, 129] {
        let result = cursor.session().build_value(8192, at, |b| {
            let value = b.local(depth)?;
            b.complete_value(value)
        });
        if depth == 128 {
            assert!(result.is_ok());
        } else {
            limit(&result.err().unwrap(), 128, 129, at);
        }
    }
}

#[test]
fn materialized_type_nodes_keep_separate_depth_and_share_the_full_generic_node_limit() {
    let (_source, at) = original();
    for depth in [127, 128] {
        let mut cursor = Cursor::default();
        let result = cursor.session().build_value(8192, at, |b| {
            b.type_node(depth)?;
            let value = b.empty(0)?;
            b.complete_value(value)
        });
        if depth == 127 {
            assert!(result.is_ok());
        } else {
            limit(&result.err().unwrap(), 127, 128, at);
        }
    }
    let mut cursor = Cursor::default();
    let error = cursor
        .session()
        .build_generic_facts(8192, at, |b| {
            for _ in 0..MAX_MATERIALIZED_TYPE_NODES - 2 {
                b.type_node(0)?;
            }
            let mut facts = b.generics()?;
            for _ in 0..3 {
                let mut child = Some(b.empty(0)?);
                b.ordinal(&mut facts, &mut child)?;
            }
            b.complete_generics(facts)
        })
        .err()
        .unwrap();
    limit(
        &error,
        MAX_MATERIALIZED_TYPE_NODES,
        MAX_MATERIALIZED_TYPE_NODES + 1,
        at,
    );
    assert!(cursor.work < MAX_WORK);
}

#[test]
fn exact_and_one_byte_short_metadata_and_work_keep_the_persistent_session() {
    let (_source, at) = original();
    let input = nested(4);
    let mut measured = Cursor::default();
    let expected = measured
        .session()
        .build_value(8192, at, |b| assemble(b, &input))
        .unwrap();
    let peak = expected.peak_metadata_bytes();
    let work = expected.work();
    for _ in 0..2 {
        for short in [0, 1] {
            let retained = MAXIMUM - peak + short;
            let mut cursor = Cursor { work: 713, peak: 0 };
            let result = cursor
                .session()
                .build_value(retained, at, |b| assemble(b, &input));
            if short == 0 {
                let result = result.unwrap();
                assert!(result.value() == expected.value());
                assert_eq!(result.metadata_bytes(), expected.metadata_bytes());
                assert_eq!(result.peak_metadata_bytes(), peak);
                assert_eq!(cursor.work, 713 + work);
                assert_eq!(cursor.peak, MAXIMUM);
            } else {
                limit(&result.err().unwrap(), MAXIMUM, MAXIMUM + 1, at);
                assert!(cursor.work > 713);
                assert!(cursor.peak <= MAXIMUM);
            }
            let mut cursor = Cursor {
                work: MAX_WORK - work + short,
                peak: 0,
            };
            let result = cursor
                .session()
                .build_value(8192, at, |b| assemble(b, &input));
            assert_eq!(cursor.work, MAX_WORK + short);
            if short == 0 {
                assert!(result.unwrap().value() == expected.value());
            } else {
                limit(&result.err().unwrap(), MAX_WORK, MAX_WORK + 1, at);
            }
        }
    }
}

#[test]
fn field_refusal_before_child_take_preserves_parents_children_and_exact_error() {
    let (_source, at) = original();
    let input = nested(2);
    let name = "résumé-".repeat(2048);
    let mut measured = Cursor::default();
    let expected = measured
        .session()
        .build_value(8192, at, |b| {
            let mut root = b.empty(0)?;
            let mut child = Some(b.copy(&input, 1)?);
            b.field(&mut root, &name, &mut child)?;
            b.complete_value(root)
        })
        .unwrap();
    let peak = expected.peak_metadata_bytes();
    let mut cursor = Cursor::default();
    let error = cursor
        .session()
        .build_value(MAXIMUM - peak + 1, at, |b| {
            let mut root = b.empty(0)?;
            let mut child = Some(b.copy(&input, 1)?);
            let pointer = child.as_ref().unwrap().value.items.as_ptr();
            let owners = (root.bytes, root.height, b.values, b.budget.used);
            let error = b.field(&mut root, &name, &mut child).unwrap_err();
            assert!(root.value.fields.is_empty());
            assert_eq!(child.as_ref().unwrap().value.items.as_ptr(), pointer);
            assert!(child.as_ref().unwrap().value == input);
            assert_eq!((root.bytes, root.height, b.values, b.budget.used), owners);
            Err(error)
        })
        .err()
        .unwrap();
    limit(&error, MAXIMUM, MAXIMUM + 1, at);

    let mut cursor = Cursor::default();
    let error = cursor
        .session()
        .build_value(8192, at, |b| {
            let mut root = b.empty(0)?;
            let mut first = Some(b.local(1)?);
            b.field(&mut root, "duplicate", &mut first)?;
            let mut next = Some(b.copy(&input, 1)?);
            let pointer = next.as_ref().unwrap().value.items.as_ptr();
            let owners = (root.bytes, root.height, b.values, b.budget.used);
            let error = b.field(&mut root, "duplicate", &mut next).unwrap_err();
            assert_eq!(root.value.fields.len(), 1);
            assert!(root.value.fields["duplicate"].local);
            assert_eq!(next.as_ref().unwrap().value.items.as_ptr(), pointer);
            assert_eq!((root.bytes, root.height, b.values, b.budget.used), owners);
            Err(error)
        })
        .err()
        .unwrap();
    reference(&error, at);
}

#[test]
fn duplicate_field_exact_and_short_metadata_preserve_every_live_owner() {
    let (_source, at) = original();
    let input = nested(2);
    let mut peak = 0;
    let operation = |b: &mut ValueBuilder<'_, '_, '_>, measured: &mut usize| {
        let mut root = b.empty(0)?;
        let mut first = Some(b.local(1)?);
        b.field(&mut root, "duplicate-é", &mut first)?;
        let mut child = Some(b.copy(&input, 1)?);
        let pointer = child.as_ref().unwrap().value.items.as_ptr();
        let owners = (root.bytes, root.height, b.values, b.budget.used);
        let error = b.field(&mut root, "duplicate-é", &mut child).unwrap_err();
        assert_eq!(root.value.fields.len(), 1);
        assert!(root.value.fields["duplicate-é"].local);
        assert_eq!(child.as_ref().unwrap().value.items.as_ptr(), pointer);
        assert!(child.as_ref().unwrap().value == input);
        assert_eq!((root.bytes, root.height, b.values, b.budget.used), owners);
        assert!(b.poisoned);
        *measured = b.budget.peak;
        Err(error)
    };
    let error = Cursor::default()
        .session()
        .build_value(8192, at, |b| operation(b, &mut peak))
        .err()
        .unwrap();
    reference(&error, at);
    assert!(error.message.contains("unique name"));
    for short in [0, 1] {
        let mut cursor = Cursor::default();
        let error = cursor
            .session()
            .build_value(MAXIMUM - peak + short, at, |b| operation(b, &mut 0))
            .err()
            .unwrap();
        if short == 0 {
            reference(&error, at);
            assert!(error.message.contains("unique name"));
            assert_eq!(cursor.peak, MAXIMUM);
        } else {
            limit(&error, MAXIMUM, MAXIMUM + 1, at);
            assert!(cursor.peak <= MAXIMUM);
        }
    }
}

#[test]
fn field_publication_admits_one_search_and_keeps_exact_success_and_work_refusal() {
    let (_source, at) = original();
    let mut cursor = Cursor::default();
    let output = cursor
        .session()
        .build_value(8192, at, |b| {
            let mut root = b.empty(0)?;
            for name in ["left-é", "right", "third"] {
                let mut child = Some(b.local(1)?);
                let count = root.value.fields.len();
                let before = b.budget.work;
                b.field(&mut root, name, &mut child)?;
                assert!(child.is_none());
                // One pinned comparison inventory replaces two tree searches.
                let comparisons = crate::package::interface::admission::btree_comparisons(count);
                let search = 1 + comparisons * (2 * name.len() + 1);
                assert_eq!(b.budget.work - before, 2 + 3 + 1 + name.len() + search + 8);
                assert!(root.value.fields[name].local);
            }
            b.complete_value(root)
        })
        .unwrap();
    assert_eq!(output.value().fields.len(), 3);
    assert_eq!(
        output.metadata_bytes(),
        size_of::<AdmittedTask<Value<'_, '_>>>() + backing(output.value())
    );

    let input = nested(2);
    let name = "long-é".repeat(16);
    let mut measured = Cursor::default();
    let expected = measured
        .session()
        .build_value(8192, at, |b| {
            let mut root = b.empty(0)?;
            let mut child = Some(b.copy(&input, 1)?);
            b.field(&mut root, &name, &mut child)?;
            b.complete_value(root)
        })
        .unwrap();
    for short in [0, 1] {
        let mut cursor = Cursor {
            work: MAX_WORK - expected.work() + short,
            peak: 0,
        };
        let result = cursor.session().build_value(8192, at, |b| {
            let mut root = b.empty(0)?;
            let mut child = Some(b.copy(&input, 1)?);
            b.field(&mut root, &name, &mut child)?;
            b.complete_value(root)
        });
        assert_eq!(cursor.work, MAX_WORK + short);
        if short == 0 {
            assert!(result.unwrap().value() == expected.value());
        } else {
            limit(&result.err().unwrap(), MAX_WORK, MAX_WORK + 1, at);
        }
    }
}

#[test]
fn temporary_reconciliation_and_consuming_transfer_count_only_live_backing() {
    let (_source, at) = original();
    let mut cursor = Cursor::default();
    let output = cursor
        .session()
        .build_value(8192, at, |b| {
            let mut parent_charge = b.reserve_temporary(size_of::<Vec<u8>>())?;
            let mut parent = Vec::with_capacity(1);
            b.reconcile_temporary(&mut parent_charge, parent.capacity() * size_of::<Vec<u8>>())?;
            let mut child_charge = b.reserve_temporary(97)?;
            let child = Vec::<u8>::with_capacity(97);
            b.reconcile_temporary(&mut child_charge, child.capacity())?;
            let pointer = child.as_ptr();
            let bytes = parent_charge.bytes + child_charge.bytes;
            let before = b.budget.used;
            parent.push(child);
            b.transfer_temporary(&mut parent_charge, child_charge)?;
            assert_eq!(parent[0].as_ptr(), pointer);
            assert_eq!(parent_charge.bytes, bytes);
            assert_eq!(b.budget.used, before - size_of::<TemporaryCharge<'_>>());
            drop(parent);
            b.release_temporary(parent_charge)?;
            let value = b.empty(0)?;
            b.complete_value(value)
        })
        .unwrap();
    assert!(output.value().empty());
    assert_eq!(
        output.metadata_bytes(),
        size_of::<AdmittedTask<Value<'_, '_>>>()
    );

    let mut cursor = Cursor::default();
    let error = cursor
        .session()
        .build_value(8192, at, |b| {
            let mut charge = b.reserve_temporary(7)?;
            let error = b.reconcile_temporary(&mut charge, MAXIMUM).unwrap_err();
            assert_eq!(charge.bytes, 7);
            Err(error)
        })
        .err()
        .unwrap();
    assert_eq!(error.code, "E_LIMIT");
    assert!(error.labels.iter().any(|v| v.span == at));
}

#[test]
fn insertion_search_work_refuses_before_taking_the_child() {
    let (_source, at) = original();
    let input = nested(2);
    let name = "prefix-é".repeat(32);
    let mut before_take = 0;
    let operation = |b: &mut ValueBuilder<'_, '_, '_>, record: &mut usize| {
        let mut root = b.empty(0)?;
        let mut first = Some(b.local(1)?);
        b.field(&mut root, "prior", &mut first)?;
        let mut child = Some(b.copy(&input, 1)?);
        b.field(&mut root, &name, &mut child)?;
        *record = b.budget.work - 8;
        b.complete_value(root)
    };
    Cursor::default()
        .session()
        .build_value(8192, at, |b| operation(b, &mut before_take))
        .unwrap();
    let mut cursor = Cursor {
        work: MAX_WORK - before_take + 1,
        peak: 0,
    };
    let error = cursor
        .session()
        .build_value(8192, at, |b| {
            let mut root = b.empty(0)?;
            let mut first = Some(b.local(1)?);
            b.field(&mut root, "prior", &mut first)?;
            let mut child = Some(b.copy(&input, 1)?);
            let pointer = child.as_ref().unwrap().value.items.as_ptr();
            let owners = (root.bytes, root.height, b.values, b.budget.used);
            let error = b.field(&mut root, &name, &mut child).unwrap_err();
            assert_eq!(root.value.fields.len(), 1);
            assert_eq!(child.as_ref().unwrap().value.items.as_ptr(), pointer);
            assert_eq!((root.bytes, root.height, b.values, b.budget.used), owners);
            Err(error)
        })
        .err()
        .unwrap();
    limit(&error, MAX_WORK, MAX_WORK + 1, at);
}

#[test]
fn projected_fragments_keep_selected_then_parent_formals_and_absent_locality() {
    let (source, at) = original();
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let function = function(&checker, at);
    let mut cursor = Cursor::default();
    let first = cursor.session().formal(function, 0, 8192, at).unwrap();
    let second = cursor.session().formal(function, 1, 8192, at).unwrap();
    let parent = Value {
        local: true,
        formals: second.value().formals.clone(),
        cells: BTreeSet::from([cell(&source, 7)]),
        ..Value::default()
    };
    let selected = Value {
        formals: first.value().formals.clone(),
        items: vec![nested(2)],
        ..Value::default()
    };
    let empty = Value::default();
    let parent_before = parent.clone();
    let selected_before = selected.clone();
    let retained = 8192
        + first.metadata_bytes()
        + second.metadata_bytes()
        + backing(&parent)
        + backing(&selected);
    for selection in [Some(&selected), Some(&empty), None] {
        let authority = cursor
            .session()
            .run(retained, at, |budget| {
                build_value(
                    Input::Project {
                        selected: selection,
                        parent: &parent,
                    },
                    budget,
                )
            })
            .unwrap();
        let output = cursor
            .session()
            .build_value(retained + authority.metadata_bytes(), at, |b| {
                let value = b.projected(&parent, selection, 0)?;
                b.complete_value(value)
            })
            .unwrap();
        assert!(output.value() == authority.value());
        let ordinals: Vec<_> = output
            .value()
            .formals
            .encounter
            .iter()
            .map(|v| v.ordinal)
            .collect();
        assert_eq!(
            ordinals,
            if selection.is_some_and(|v| !v.formals.encounter.is_empty()) {
                vec![0, 1]
            } else {
                vec![1]
            }
        );
        assert_eq!(output.value().local, selection.is_none());
        assert!(output.value().cells.is_empty());
        if selection.is_some_and(|v| !v.items.is_empty()) {
            assert_ne!(output.value().items.as_ptr(), selected.items.as_ptr());
        }
        assert_eq!(output.backing_bytes(), backing(output.value()));
        assert!(parent == parent_before && selected == selected_before);
    }
}

#[test]
fn authored_source_loan_restores_span_after_success_and_propagated_or_swallowed_refusal() {
    let (source, at) = original();
    let start = source.text().find("def").unwrap();
    let authored = source.span(start..start + 3).unwrap();
    let output = Cursor::default()
        .session()
        .build_value(8192, at, |b| {
            let mut root = b.empty(0)?;
            let mut child = Some(b.with_source(authored, |b| {
                assert_eq!(b.budget.at, authored);
                b.local(1)
            })?);
            assert_eq!(b.budget.at, at);
            b.item(&mut root, &mut child)?;
            b.complete_value(root)
        })
        .unwrap();
    assert!(output.value().items[0].local);
    for swallowed in [false, true] {
        let input = nested(128);
        let input_pointer = input.items.as_ptr();
        let error = Cursor::default()
            .session()
            .build_value(8192 + backing(&input), at, |b| {
                let root = b.local(0)?;
                let root_bytes = root.bytes;
                let result = b.with_source(authored, |b| {
                    let error = b.projected(&input, Some(&input), 1).err().unwrap();
                    limit(&error, 128, 129, authored);
                    if swallowed { Ok(()) } else { Err(error) }
                });
                assert_eq!(b.budget.at, at);
                assert!(b.poisoned);
                assert_eq!(root.bytes, root_bytes);
                assert_eq!(input.items.as_ptr(), input_pointer);
                if swallowed {
                    result?;
                    b.complete_value(root)
                } else {
                    drop(root);
                    result
                }
            })
            .err()
            .unwrap();
        if swallowed {
            reference(&error, at);
        } else {
            limit(&error, 128, 129, authored);
        }
    }
    let error = Cursor::default()
        .session()
        .build_value(8192, at, |b| {
            let root = b.local(0)?;
            let owners = (root.bytes, b.values, b.budget.used);
            b.budget.work = MAX_WORK - 1;
            let error = b.with_source(authored, |_| Ok(())).err().unwrap();
            limit(&error, MAX_WORK, MAX_WORK + 1, authored);
            assert_eq!(b.budget.at, at);
            assert!(b.poisoned);
            assert_eq!((root.bytes, b.values, b.budget.used), owners);
            drop(root);
            Err(error)
        })
        .err()
        .unwrap();
    limit(&error, MAX_WORK, MAX_WORK + 1, authored);
}
