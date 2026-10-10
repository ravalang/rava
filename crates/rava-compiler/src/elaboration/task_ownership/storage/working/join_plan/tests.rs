use super::*;
use rava_source::{SourceLimit, SourceSnapshot, SourceStore};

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
fn source() -> SourceSnapshot {
    SourceStore::default()
        .add(
            "join-ação.rava",
            "# pré😸\r\ndef carry with any T, U(first of T, second of U) ret T =\r\n  return first\r\n"
                .as_bytes(),
            SourceLimit::default(),
        )
        .unwrap()
        .as_ref()
        .clone()
}
fn at(source: &SourceSnapshot) -> Span {
    let start = source.text().find("def").unwrap();
    source.span(start..start + 3).unwrap()
}
fn nested(depth: usize, local: bool) -> Value<'static, 'static> {
    let mut value = Value {
        local,
        ..Value::default()
    };
    for _ in 0..depth {
        value = Value {
            fields: BTreeMap::from([("nested-λ".into(), value)]),
            ..Value::default()
        };
    }
    value
}

// Independent pinned B=6 backing inventory, plus actual String/Vec capacities.
fn tree<K, V>(count: usize) -> usize {
    if count == 0 {
        return 0;
    }
    let alignment = align_of::<K>()
        .max(align_of::<V>())
        .max(align_of::<usize>());
    (1 + (count - 1) / 5)
        * (13 * size_of::<usize>() + 4 + 11 * (size_of::<K>() + size_of::<V>()) + 6 * alignment)
}
fn backing(value: &Value<'_, '_>) -> usize {
    tree::<FormalKey, ()>(value.formals.membership.len())
        + value.formals.encounter.capacity() * size_of::<FormalGeneric<'_, '_>>()
        + tree::<CellSite, ()>(value.cells.len())
        + value
            .cells
            .iter()
            .map(|site| site.calls.capacity() * size_of::<Site>())
            .sum::<usize>()
        + tree::<String, Value<'_, '_>>(value.fields.len())
        + value
            .fields
            .iter()
            .map(|(name, child)| name.capacity() + backing(child))
            .sum::<usize>()
        + value.items.capacity() * size_of::<Value<'_, '_>>()
        + value.items.iter().map(backing).sum::<usize>()
        + value.closures.capacity() * size_of::<Closure<'_, '_>>()
        + value
            .closures
            .iter()
            .map(|closure| {
                tree::<usize, Value<'_, '_>>(closure.captures.len())
                    + closure.captures.values().map(backing).sum::<usize>()
                    + closure.generic_facts.capacity() * size_of::<Value<'_, '_>>()
                    + closure.generic_facts.iter().map(backing).sum::<usize>()
            })
            .sum::<usize>()
}
fn measured(arena: &TransferScratch<'_, '_>) -> usize {
    size_of::<TransferScratch<'_, '_>>()
        + arena.slots.capacity() * size_of::<Slot<'_, '_>>()
        + arena.free.capacity() * size_of::<usize>()
        + arena
            .slots
            .iter()
            .filter_map(|slot| slot.owner.as_ref())
            .map(|owner| {
                let Owner::Value(value) = owner.value() else {
                    panic!("fixture Value")
                };
                backing(value)
            })
            .sum::<usize>()
}
fn inventory(arena: &TransferScratch<'_, '_>) -> (usize, usize, usize, usize, usize) {
    (
        arena.metadata_bytes(),
        arena.slots.len(),
        arena.slots.capacity(),
        arena.free.len(),
        arena.free.capacity(),
    )
}
fn fixture(
    source: &SourceSnapshot,
) -> (
    TransferScratch<'static, 'static>,
    Cursor,
    ScratchId,
    ScratchId,
) {
    let left = Value {
        fields: BTreeMap::from([
            ("earlier-λ".into(), nested(32, true)),
            ("later-λ".into(), nested(40, false)),
        ]),
        ..Value::default()
    };
    let right = Value {
        fields: BTreeMap::from([
            ("earlier-λ".into(), nested(32, true)),
            ("later-λ".into(), nested(40, true)),
            ("new-λ".into(), nested(3, true)),
        ]),
        ..Value::default()
    };
    let external = 8192 + 2 * size_of::<Value<'_, '_>>() + backing(&left) + backing(&right);
    let mut arena = TransferScratch::new(external, at(source)).unwrap();
    let mut cursor = Cursor::default();
    let left = arena
        .insert_value(&left, external, at(source), &mut cursor.session())
        .unwrap();
    let right = arena
        .insert_value(&right, external, at(source), &mut cursor.session())
        .unwrap();
    assert_eq!(arena.metadata_bytes(), measured(&arena));
    (arena, cursor, left, right)
}
fn validate(error: &Diagnostic, source: &SourceSnapshot) {
    assert_eq!(error.code, "E_LIMIT");
    error.explanation.as_ref().unwrap().validate().unwrap();
    assert!(
        error
            .labels
            .iter()
            .all(|label| source.slice(label.span).is_ok())
    );
}

#[test]
fn record_delta_matches_ordinary_join_and_preserves_unchanged_owners() {
    let source = source();
    let at = at(&source);
    let (mut arena, mut cursor, left, right) = fixture(&source);
    let mut expected = arena.value(left, at).unwrap().clone();
    let original_right = arena.value(right, at).unwrap().clone();
    expected.join(original_right.clone());
    let external =
        8192 + 2 * size_of::<Value<'_, '_>>() + backing(&expected) + backing(&original_right);
    let pointer = arena.value(left, at).unwrap().fields["earlier-λ"]
        .fields
        .get_key_value("nested-λ")
        .unwrap()
        .0
        .as_ptr();
    let old_key = arena
        .value(left, at)
        .unwrap()
        .fields
        .get_key_value("later-λ")
        .unwrap()
        .0
        .as_ptr();
    let previous = inventory(&arena);
    assert!(
        arena
            .join_value_in_place(left, right, external, at, &mut cursor.session())
            .unwrap()
    );
    assert!(arena.value(left, at).unwrap() == &expected);
    assert!(arena.value(right, at).unwrap() == &original_right);
    assert_eq!(inventory(&arena).1, previous.1);
    assert_eq!(inventory(&arena).2, previous.2);
    assert_eq!(inventory(&arena).3, previous.3);
    assert_eq!(inventory(&arena).4, previous.4);
    assert_eq!(
        pointer,
        arena.value(left, at).unwrap().fields["earlier-λ"]
            .fields
            .get_key_value("nested-λ")
            .unwrap()
            .0
            .as_ptr()
    );
    assert_eq!(
        old_key,
        arena
            .value(left, at)
            .unwrap()
            .fields
            .get_key_value("later-λ")
            .unwrap()
            .0
            .as_ptr()
    );
    assert!(arena.metadata_bytes() >= measured(&arena));
    let stable_receipt = arena.metadata_bytes();
    assert!(
        !arena
            .join_value_in_place(left, right, external, at, &mut cursor.session())
            .unwrap()
    );
    assert_eq!(arena.metadata_bytes(), stable_receipt);
    arena
        .remove(right, external, at, &mut cursor.session())
        .unwrap();
    assert!(arena.value(left, at).unwrap() == &expected);
    arena
        .remove(left, external, at, &mut cursor.session())
        .unwrap();
    assert_eq!(arena.metadata_bytes(), measured(&arena));
}

#[test]
fn nested_formal_and_closure_encounters_reach_a_fixed_point_without_reordering() {
    let source = source();
    let at = at(&source);
    let module = ast::parse(&source).unwrap();
    let mut checker = Checker::new(&module).unwrap();
    checker.check_all().unwrap();
    let function =
        TaskFunction::new(CheckedRowView::new(&checker), checker.names["carry"], at).unwrap();
    let a = super::super::super::formal(function, 0, 8192, at).unwrap();
    let b = super::super::super::formal(function, 1, 8192, at).unwrap();
    let mut ordered = a.value().clone();
    ordered.join(b.value().clone());
    let mut reversed = ordered.clone();
    reversed.formals.encounter.reverse();
    let leaf = Value {
        local: true,
        formals: ordered.formals.clone(),
        fields: BTreeMap::from([("nested".into(), ordered.clone())]),
        items: vec![ordered.clone(), ordered.clone()],
        closures: vec![Closure {
            function,
            captures: Environment::from([(17, ordered.clone())]),
            generic_facts: vec![ordered.clone(), Value::default()],
        }],
        ..Value::default()
    };
    let mut reversed_leaf = leaf.clone();
    reversed_leaf.formals = reversed.formals.clone();
    reversed_leaf.fields.get_mut("nested").unwrap().formals = reversed.formals.clone();
    reversed_leaf.items[0].formals = reversed.formals.clone();
    reversed_leaf.items[1].formals = reversed.formals.clone();
    reversed_leaf.closures[0]
        .captures
        .get_mut(&17)
        .unwrap()
        .formals = reversed.formals.clone();
    reversed_leaf.closures[0].generic_facts[0].formals = reversed.formals.clone();
    let left = Value {
        fields: BTreeMap::from([("owned".into(), leaf)]),
        ..Value::default()
    };
    let right = Value {
        fields: BTreeMap::from([("owned".into(), reversed_leaf)]),
        ..Value::default()
    };
    let external = 16384
        + 2 * size_of::<Value<'_, '_>>()
        + backing(&left)
        + backing(&right)
        + a.metadata_bytes()
        + b.metadata_bytes();
    let mut arena = TransferScratch::new(external, at).unwrap();
    let mut cursor = Cursor::default();
    let left_id = arena
        .insert_value(&left, external, at, &mut cursor.session())
        .unwrap();
    let right_id = arena
        .insert_value(&right, external, at, &mut cursor.session())
        .unwrap();
    let before = inventory(&arena);
    let pointer = arena.value(left_id, at).unwrap().fields["owned"]
        .formals
        .encounter
        .as_ptr();
    assert!(
        !arena
            .join_value_in_place(left_id, right_id, external, at, &mut cursor.session())
            .unwrap()
    );
    assert_eq!(inventory(&arena), before);
    let joined = &arena.value(left_id, at).unwrap().fields["owned"];
    assert_eq!(pointer, joined.formals.encounter.as_ptr());
    let expected = ordered.formals.encounter.as_slice();
    assert!(joined.formals.encounter.as_slice() == expected);
    assert!(joined.fields["nested"].formals.encounter.as_slice() == expected);
    assert!(joined.items[0].formals.encounter.as_slice() == expected);
    assert!(joined.items[1].formals.encounter.as_slice() == expected);
    assert!(
        joined.closures[0].captures[&17]
            .formals
            .encounter
            .as_slice()
            == expected
    );
    assert!(
        joined.closures[0].generic_facts[0]
            .formals
            .encounter
            .as_slice()
            == expected
    );
    assert_eq!(joined.closures[0].generic_facts.len(), 2);
    assert!(joined.closures[0].generic_facts[1].empty());
    // A strict subset is another ordered-reuse miss with no semantic growth.
    let subset = Value {
        fields: BTreeMap::from([("owned".into(), a.value().clone())]),
        ..Value::default()
    };
    let subset_external = external + size_of::<Value<'_, '_>>() + backing(&subset);
    let subset_id = arena
        .insert_value(&subset, subset_external, at, &mut cursor.session())
        .unwrap();
    let before = inventory(&arena);
    assert!(
        !arena
            .join_value_in_place(
                left_id,
                subset_id,
                subset_external,
                at,
                &mut cursor.session()
            )
            .unwrap()
    );
    assert_eq!(inventory(&arena), before);
}

#[test]
fn complete_fallback_preserves_mixed_headers_cells_and_directional_sequences() {
    let source = source();
    let at = at(&source);
    let site = super::super::super::tests::cell(&source, 7);
    let left = Value {
        local: true,
        cells: BTreeSet::from([site.clone()]),
        fields: BTreeMap::from([("left".into(), nested(2, true))]),
        items: vec![nested(1, true), nested(1, true)],
        ..Value::default()
    };
    let right = Value {
        fields: BTreeMap::from([("right".into(), nested(3, true))]),
        items: vec![nested(1, true), nested(2, true)],
        ..Value::default()
    };
    let mut expected = left.clone();
    expected.join(right.clone());
    let external = 8192
        + 3 * size_of::<Value<'_, '_>>()
        + backing(&left)
        + backing(&right)
        + backing(&expected);
    let mut cursor = Cursor::default();
    let mut arena = TransferScratch::new(external, at).unwrap();
    let left_id = arena
        .insert_value(&left, external, at, &mut cursor.session())
        .unwrap();
    let right_id = arena
        .insert_value(&right, external, at, &mut cursor.session())
        .unwrap();
    assert!(
        arena
            .join_value_in_place(left_id, right_id, external, at, &mut cursor.session())
            .unwrap()
    );
    assert!(arena.value(left_id, at).unwrap() == &expected);
    assert!(arena.value(right_id, at).unwrap() == &right);
    assert_eq!(arena.value(left_id, at).unwrap().items.len(), 3);
    assert!(arena.value(left_id, at).unwrap().cells.contains(&site));
    assert_eq!(arena.metadata_bytes(), measured(&arena));
    assert!(
        !arena
            .join_value_in_place(left_id, right_id, external, at, &mut cursor.session())
            .unwrap()
    );
    assert!(arena.value(left_id, at).unwrap() == &expected);
    let before = inventory(&arena);
    assert!(
        !arena
            .join_value_in_place(left_id, left_id, external, at, &mut cursor.session())
            .unwrap()
    );
    assert_eq!(inventory(&arena), before);
}

#[test]
fn exact_and_short_delta_plans_publish_after_all_later_fields_pass() {
    let source = source();
    let at = at(&source);
    let (mut probe, mut cursor, left, right) = fixture(&source);
    cursor.peak = 0;
    let work = cursor.work;
    assert!(
        probe
            .join_value_in_place(left, right, 8192, at, &mut cursor.session())
            .unwrap()
    );
    let peak = cursor.peak - 8192;
    let cost = cursor.work - work;
    assert!(peak > 0 && peak < MAXIMUM && cost > 0 && cost < MAX_WORK);
    for metadata in [false, true] {
        for short in [false, true] {
            let (mut arena, mut cursor, left, right) = fixture(&source);
            let snapshot_left = arena.value(left, at).unwrap().clone();
            let snapshot_right = arena.value(right, at).unwrap().clone();
            let snapshots =
                2 * size_of::<Value<'_, '_>>() + backing(&snapshot_left) + backing(&snapshot_right);
            let before = inventory(&arena);
            let pointer = arena
                .value(left, at)
                .unwrap()
                .fields
                .get_key_value("earlier-λ")
                .unwrap()
                .0
                .as_ptr();
            let external = if metadata {
                MAXIMUM - peak + usize::from(short)
            } else {
                8192 + snapshots
            };
            assert!(external >= 8192 + snapshots);
            cursor.peak = 0;
            if !metadata {
                cursor.work = MAX_WORK - cost + usize::from(short);
            }
            let before_work = cursor.work;
            let result =
                arena.join_value_in_place(left, right, external, at, &mut cursor.session());
            if short {
                let error = result.unwrap_err();
                validate(&error, &source);
                assert_eq!(inventory(&arena), before);
                assert!(arena.value(left, at).unwrap() == &snapshot_left);
                assert!(arena.value(right, at).unwrap() == &snapshot_right);
                assert_eq!(
                    pointer,
                    arena
                        .value(left, at)
                        .unwrap()
                        .fields
                        .get_key_value("earlier-λ")
                        .unwrap()
                        .0
                        .as_ptr()
                );
                assert!(cursor.work > before_work);
                if !metadata {
                    assert_eq!(cursor.work, MAX_WORK + 1);
                }
            } else {
                assert!(result.unwrap());
                let mut expected = snapshot_left;
                expected.join(snapshot_right.clone());
                assert!(arena.value(left, at).unwrap() == &expected);
                assert!(arena.value(right, at).unwrap() == &snapshot_right);
                assert!(arena.metadata_bytes() >= measured(&arena));
                if metadata {
                    assert_eq!(cursor.peak, MAXIMUM);
                } else {
                    assert_eq!(cursor.work, MAX_WORK);
                }
            }
        }
    }
}

#[test]
fn wrong_kinds_stale_and_later_depth_refusals_keep_both_original_owners() {
    let source = source();
    let at = at(&source);
    let mut cursor = Cursor::default();
    let mut arena = TransferScratch::new(8192, at).unwrap();
    let left = arena
        .insert_value(&nested(2, true), 8192, at, &mut cursor.session())
        .unwrap();
    let environment = arena
        .insert_environment(&Environment::new(), 8192, at, &mut cursor.session())
        .unwrap();
    let before = inventory(&arena);
    for (target, right) in [(environment, left), (left, environment)] {
        let error = arena
            .join_value_in_place(target, right, 8192, at, &mut cursor.session())
            .unwrap_err();
        assert_eq!(error.code, "E_METADATA");
        assert_eq!(inventory(&arena), before);
        assert!(
            error
                .labels
                .iter()
                .all(|label| source.slice(label.span).is_ok())
        );
    }
    arena
        .remove(environment, 8192, at, &mut cursor.session())
        .unwrap();
    let before = inventory(&arena);
    let error = arena
        .join_value_in_place(left, environment, 8192, at, &mut cursor.session())
        .unwrap_err();
    assert_eq!(error.code, "E_METADATA");
    assert_eq!(inventory(&arena), before);
    let first = Value {
        fields: BTreeMap::from([("first".into(), nested(1, true))]),
        ..Value::default()
    };
    let later = Value {
        fields: BTreeMap::from([("later".into(), nested(MAX_TYPE_DEPTH, true))]),
        ..Value::default()
    };
    // The right standalone value is admitted at depth zero. Moving it below a
    // new field would add a level, so use an already admitted deep leaf as a
    // direct child to exercise the private preparation boundary independently.
    let admitted_deep =
        super::super::super::value(&nested(MAX_TYPE_DEPTH, true), 8192, at).unwrap();
    let retained = 8192
        + admitted_deep.metadata_bytes()
        + 2 * size_of::<Value<'_, '_>>()
        + backing(&first)
        + backing(&later);
    let result = cursor
        .session()
        .run(retained, at, |budget| prepare(&first, &later, budget));
    let error = result.err().expect("later field depth refusal");
    validate(&error, &source);
    assert_eq!(inventory(&arena), before);
}
