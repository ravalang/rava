use super::{
    super::tests::{at, cell, nested, source, validate},
    *,
};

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

// Independent pinned B=6 backing inventory, using actual vector/string
// capacities. This does not call the production arena or tree receipt helpers.
fn tree<K, V>(count: usize) -> usize {
    if count == 0 {
        return 0;
    }
    let alignment = align_of::<K>()
        .max(align_of::<V>())
        .max(align_of::<usize>());
    let node = 13 * size_of::<usize>() + 4 + 11 * (size_of::<K>() + size_of::<V>()) + 6 * alignment;
    (1 + (count - 1) / 5) * node
}
fn value_backing(value: &Value<'_, '_>) -> usize {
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
            .map(|(name, value)| name.capacity() + value_backing(value))
            .sum::<usize>()
        + value.items.capacity() * size_of::<Value<'_, '_>>()
        + value.items.iter().map(value_backing).sum::<usize>()
        + value.closures.capacity() * size_of::<Closure<'_, '_>>()
        + value
            .closures
            .iter()
            .map(|closure| {
                environment_backing(&closure.captures) + generic_backing(&closure.generic_facts)
            })
            .sum::<usize>()
}
fn environment_backing(value: &Environment<'_, '_>) -> usize {
    tree::<usize, Value<'_, '_>>(value.len()) + value.values().map(value_backing).sum::<usize>()
}
fn store_backing(value: &CellStore<'_, '_>) -> usize {
    tree::<CellSite, CellState<'_, '_>>(value.len())
        + value
            .iter()
            .map(|(site, state)| {
                site.calls.capacity() * size_of::<Site>() + value_backing(&state.contents)
            })
            .sum::<usize>()
}
fn generic_backing(value: &GenericFacts<'_, '_>) -> usize {
    value.capacity() * size_of::<Value<'_, '_>>() + value.iter().map(value_backing).sum::<usize>()
}
fn measured(arena: &TransferScratch<'_, '_>) -> usize {
    size_of::<TransferScratch<'_, '_>>()
        + arena.slots.capacity() * size_of::<Slot<'_, '_>>()
        + arena.free.capacity() * size_of::<usize>()
        + arena
            .slots
            .iter()
            .filter_map(|slot| slot.owner.as_ref())
            .map(|owner| match owner.value() {
                Owner::Value(value) => value_backing(value),
                Owner::Environment(value) => environment_backing(value),
                Owner::Store(value) => store_backing(value),
                Owner::Generics(value) => generic_backing(value),
            })
            .sum::<usize>()
}
impl TransferScratch<'_, '_> {
    pub(in crate::elaboration::task_ownership) fn measured_metadata_for_test(&self) -> usize {
        measured(self)
    }
}
fn reference(error: &Diagnostic, source: &rava_source::SourceSnapshot) {
    error.explanation.as_ref().unwrap().validate().unwrap();
    assert!(
        error
            .labels
            .iter()
            .all(|label| source.slice(label.span).is_ok())
    );
    assert_ne!(error.code, "E_LIMIT");
}
fn budget_facts(error: &Diagnostic, observed: usize) {
    use rava_source::diagnostic::FactValue;
    assert!(
        error
            .explanation
            .as_ref()
            .unwrap()
            .facts
            .iter()
            .any(|fact| matches!(
                    &fact.value,
            FactValue::Budget { maximum: Some(maximum), observed: Some(actual), .. }
                        if *maximum == MAXIMUM as u64 && *actual == observed as u64
                ))
    );
}

#[test]
fn typed_slots_join_replace_and_consume_complete_owned_receipts() {
    let source = source();
    let at = at(&source);
    let a = Value {
        local: true,
        fields: BTreeMap::from([("payload-λ".into(), nested(3))]),
        ..Value::default()
    };
    let b = Value {
        cells: BTreeSet::from([cell(&source, 7)]),
        ..Value::default()
    };
    let env = Environment::from([(5, a.clone()), (71, b.clone())]);
    let store = CellStore::from([(
        cell(&source, 3),
        CellState {
            contents: b.clone(),
            multiple: true,
        },
    )]);
    let facts = vec![a.clone(), Value::default(), b.clone()];
    let mut external = 4096
        + value_backing(&a)
        + value_backing(&b)
        + environment_backing(&env)
        + store_backing(&store)
        + generic_backing(&facts);
    let mut arena = TransferScratch::new(external, at).unwrap();
    let mut cursor = Cursor::default();
    let left = arena
        .insert_value(&a, external, at, &mut cursor.session())
        .unwrap();
    let right = arena
        .insert_value(&b, external, at, &mut cursor.session())
        .unwrap();
    let e = arena
        .insert_environment(&env, external, at, &mut cursor.session())
        .unwrap();
    let s = arena
        .insert_store(&store, external, at, &mut cursor.session())
        .unwrap();
    let g = arena
        .insert_generics(&facts, external, at, &mut cursor.session())
        .unwrap();
    assert_eq!(arena.metadata_bytes(), measured(&arena));
    assert!(arena.value(left, at).unwrap() == &a);
    assert!(arena.environment(e, at).unwrap() == &env);
    assert!(arena.store(s, at).unwrap() == &store);
    assert!(arena.generics(g, at).unwrap() == &facts);
    let joined = arena
        .join(left, right, external, at, &mut cursor.session())
        .unwrap();
    assert!(arena.value(joined, at).unwrap().local);
    assert_eq!(arena.value(joined, at).unwrap().cells.len(), 1);
    assert!(arena.value(left, at).unwrap() == &a);
    arena
        .replace(left, right, external, at, &mut cursor.session())
        .unwrap();
    assert!(arena.value(left, at).unwrap() == &b);
    arena
        .replace_join(left, left, joined, external, at, &mut cursor.session())
        .unwrap();
    assert!(arena.value(left, at).unwrap() == arena.value(joined, at).unwrap());
    for id in [e, s, g] {
        let copy = arena.copy(id, external, at, &mut cursor.session()).unwrap();
        let merged = arena
            .join(id, copy, external, at, &mut cursor.session())
            .unwrap();
        arena
            .replace(id, merged, external, at, &mut cursor.session())
            .unwrap();
        arena
            .remove(copy, external, at, &mut cursor.session())
            .unwrap();
        arena
            .remove(merged, external, at, &mut cursor.session())
            .unwrap();
    }
    assert_eq!(arena.metadata_bytes(), measured(&arena));
    let value = arena
        .take_value(left, external, at, &mut cursor.session())
        .unwrap();
    assert!(value.value().local && value.value().cells.len() == 1);
    assert_eq!(
        value.metadata_bytes(),
        size_of::<AdmittedTask<Value<'_, '_>>>() + value_backing(value.value())
    );
    external += value.metadata_bytes();
    let environment = arena
        .take_environment(e, external, at, &mut cursor.session())
        .unwrap();
    assert!(environment.value() == &env);
    assert_eq!(
        environment.metadata_bytes(),
        size_of::<AdmittedTask<Environment<'_, '_>>>() + environment_backing(environment.value())
    );
    external += environment.metadata_bytes();
    let cells = arena
        .take_store(s, external, at, &mut cursor.session())
        .unwrap();
    assert!(cells.value() == &store);
    assert_eq!(
        cells.metadata_bytes(),
        size_of::<AdmittedTask<CellStore<'_, '_>>>() + store_backing(cells.value())
    );
    external += cells.metadata_bytes();
    let generics = arena
        .take_generics(g, external, at, &mut cursor.session())
        .unwrap();
    assert!(generics.value() == &facts && generics.value()[1].empty());
    assert_eq!(
        generics.metadata_bytes(),
        size_of::<AdmittedTask<GenericFacts<'_, '_>>>() + generic_backing(generics.value())
    );
    assert_eq!(arena.metadata_bytes(), measured(&arena));
    for id in [left, e, s, g] {
        reference(&arena.value(id, at).err().unwrap(), &source);
    }
    assert!(cursor.peak > external + arena.metadata_bytes());
}

#[test]
fn freed_slot_reuse_rejects_stale_generation_and_wrong_kind() {
    let source = source();
    let at = at(&source);
    let external = 8192;
    let mut arena = TransferScratch::new(external, at).unwrap();
    let mut cursor = Cursor::default();
    let old = arena
        .insert_value(&nested(5), external, at, &mut cursor.session())
        .unwrap();
    arena
        .remove(old, external, at, &mut cursor.session())
        .unwrap();
    let released = arena.metadata_bytes();
    assert_eq!(released, measured(&arena));
    let fresh = arena
        .insert_value(&Value::default(), external, at, &mut cursor.session())
        .unwrap();
    assert_eq!(fresh.index, old.index);
    assert_eq!(fresh.generation, old.generation + 1);
    reference(&arena.value(old, at).err().unwrap(), &source);
    assert!(arena.value(fresh, at).unwrap().empty());
    let before = cursor.work;
    reference(
        &arena
            .copy(old, external, at, &mut cursor.session())
            .err()
            .unwrap(),
        &source,
    );
    assert_eq!(cursor.work, before + 3);
    reference(&arena.environment(fresh, at).err().unwrap(), &source);
    let before = cursor.work;
    reference(
        &arena
            .take_store(fresh, external, at, &mut cursor.session())
            .err()
            .unwrap(),
        &source,
    );
    assert_eq!(cursor.work, before + 4);
    assert_eq!(arena.metadata_bytes(), released);
    assert_eq!(arena.free.len(), 0);
    assert_eq!(arena.slots.len(), 1);
    assert!(arena.value(fresh, at).unwrap().empty());
    arena
        .remove(fresh, external, at, &mut cursor.session())
        .unwrap();
    arena.slots[fresh.index].generation = usize::MAX;
    let before = (
        arena.metadata_bytes(),
        arena.slots.capacity(),
        arena.free.capacity(),
    );
    reference(
        &arena
            .insert_value(&Value::default(), external, at, &mut cursor.session())
            .err()
            .unwrap(),
        &source,
    );
    assert_eq!(
        before,
        (
            arena.metadata_bytes(),
            arena.slots.capacity(),
            arena.free.capacity()
        )
    );
    assert_eq!(arena.free.as_slice(), [fresh.index]);
}

fn four_slots<'a, 'm>(
    value: &Value<'a, 'm>,
    external: usize,
    at: Span,
    cursor: &mut Cursor,
) -> (TransferScratch<'a, 'm>, ScratchId) {
    let mut arena = TransferScratch::new(external, at).unwrap();
    let first = arena
        .insert_value(value, external, at, &mut cursor.session())
        .unwrap();
    for _ in 0..3 {
        arena
            .insert_value(&Value::default(), external, at, &mut cursor.session())
            .unwrap();
    }
    assert_eq!((arena.slots.len(), arena.slots.capacity()), (4, 4));
    (arena, first)
}
#[test]
fn exact_peak_and_one_byte_short_retain_large_prior_owner_and_actual_carriers() {
    let source = source();
    let at = at(&source);
    let value = Value {
        fields: (0..24)
            .map(|i| (format!("{}-λ-{i}", "field".repeat(12)), nested(5)))
            .collect(),
        ..Value::default()
    };
    let external = 1731;
    let mut cursor = Cursor::default();
    let (mut arena, first) = four_slots(&value, external, at, &mut cursor);
    cursor.peak = external + arena.metadata_bytes();
    let before_work = cursor.work;
    let fifth = arena
        .copy(first, external, at, &mut cursor.session())
        .unwrap();
    let operation_work = cursor.work - before_work;
    let peak = cursor.peak - external;
    let retained = arena.metadata_bytes();
    assert!(arena.value(fifth, at).unwrap() == &value);
    assert_eq!(retained, measured(&arena));
    assert!(peak > retained);
    assert_eq!(arena.slots.capacity(), 8);
    for _ in 0..3 {
        let exact = MAXIMUM - peak;
        let mut cursor = Cursor::default();
        let (mut arena, first) = four_slots(&value, external, at, &mut cursor);
        cursor.peak = exact + arena.metadata_bytes();
        let before = cursor.work;
        arena.copy(first, exact, at, &mut cursor.session()).unwrap();
        assert_eq!(cursor.work - before, operation_work);
        assert_eq!(cursor.peak, MAXIMUM);
        assert_eq!(arena.metadata_bytes(), retained);
        let mut cursor = Cursor::default();
        let (mut arena, first) = four_slots(&value, external, at, &mut cursor);
        let before = (
            arena.metadata_bytes(),
            arena.slots.len(),
            arena.slots.capacity(),
            arena.free.capacity(),
        );
        cursor.peak = 0;
        let error = arena
            .copy(first, exact + 1, at, &mut cursor.session())
            .err()
            .unwrap();
        validate(&error, &source);
        budget_facts(&error, MAXIMUM + 1);
        assert_eq!(
            before,
            (
                arena.metadata_bytes(),
                arena.slots.len(),
                arena.slots.capacity(),
                arena.free.capacity()
            )
        );
        assert_eq!(arena.metadata_bytes(), measured(&arena));
        assert!(arena.value(first, at).unwrap() == &value);
        assert!(cursor.work > 0 && cursor.peak > exact);
    }
}

#[test]
fn late_work_refusal_leaves_slot_and_free_vector_capacities_unchanged() {
    let source = source();
    let at = at(&source);
    let external = 8192;
    let mut cursor = Cursor::default();
    let (mut arena, first) = four_slots(&Value::default(), external, at, &mut cursor);
    let before = cursor.work;
    arena
        .insert_value(&Value::default(), external, at, &mut cursor.session())
        .unwrap();
    let cost = cursor.work - before;
    assert_eq!(cost, 10);
    let mut cursor = Cursor::default();
    let (mut arena, first_again) = four_slots(&Value::default(), external, at, &mut cursor);
    assert_eq!(first.index, first_again.index);
    let before = (
        arena.metadata_bytes(),
        arena.slots.len(),
        arena.slots.capacity(),
        arena.free.capacity(),
    );
    cursor.work = MAX_WORK - (cost - 1);
    cursor.peak = 0;
    let error = arena
        .insert_value(&Value::default(), external, at, &mut cursor.session())
        .err()
        .unwrap();
    validate(&error, &source);
    assert_eq!(cursor.work, MAX_WORK + 1);
    assert_eq!(
        before,
        (
            arena.metadata_bytes(),
            arena.slots.len(),
            arena.slots.capacity(),
            arena.free.capacity()
        )
    );
    assert!(arena.value(first_again, at).unwrap().empty());
    assert!(cursor.peak > external + arena.metadata_bytes());
    cursor.work = MAX_WORK - 3;
    let error = arena
        .remove(first_again, external, at, &mut cursor.session())
        .err()
        .unwrap();
    validate(&error, &source);
    assert_eq!(cursor.work, MAX_WORK + 1);
    assert_eq!(
        before,
        (
            arena.metadata_bytes(),
            arena.slots.len(),
            arena.slots.capacity(),
            arena.free.capacity()
        )
    );
    assert!(arena.value(first_again, at).unwrap().empty());
    assert!(arena.free.is_empty());
}

#[test]
fn consuming_transfer_admits_header_before_removal_and_never_clones_backing() {
    let source = source();
    let at = at(&source);
    let external = 1271;
    let mut cursor = Cursor::default();
    let mut arena = TransferScratch::new(external, at).unwrap();
    let value = Value {
        items: vec![nested(4)],
        ..Value::default()
    };
    let id = arena
        .insert_value(&value, external, at, &mut cursor.session())
        .unwrap();
    let buffer = arena.value(id, at).unwrap().items.as_ptr();
    let before = arena.metadata_bytes();
    cursor.peak = 0;
    let taken = arena
        .take_value(id, external, at, &mut cursor.session())
        .unwrap();
    let peak = taken.peak_metadata_bytes();
    assert_eq!(taken.value().items.as_ptr(), buffer);
    assert_eq!(
        taken.metadata_bytes(),
        size_of::<AdmittedTask<Value<'_, '_>>>() + value_backing(taken.value())
    );
    assert_eq!(
        arena.metadata_bytes(),
        before - taken.backing_bytes() + arena.free.capacity() * size_of::<usize>()
    );
    assert_eq!(arena.metadata_bytes(), measured(&arena));
    assert_eq!(cursor.peak, external + peak);
    assert_eq!(taken.work(), 5);
    drop(taken);
    let exact = MAXIMUM - peak;
    let mut cursor = Cursor::default();
    let mut arena = TransferScratch::new(external, at).unwrap();
    let id = arena
        .insert_value(&value, external, at, &mut cursor.session())
        .unwrap();
    cursor.peak = 0;
    let taken = arena
        .take_value(id, exact, at, &mut cursor.session())
        .unwrap();
    assert_eq!(cursor.peak, MAXIMUM);
    assert_eq!(taken.peak_metadata_bytes(), peak);
    drop(taken);
    let mut cursor = Cursor::default();
    let mut arena = TransferScratch::new(external, at).unwrap();
    let id = arena
        .insert_value(&value, external, at, &mut cursor.session())
        .unwrap();
    let before = (arena.metadata_bytes(), arena.free.capacity());
    let buffer = arena.value(id, at).unwrap().items.as_ptr();
    cursor.peak = 0;
    let error = arena
        .take_value(id, exact + 1, at, &mut cursor.session())
        .err()
        .unwrap();
    validate(&error, &source);
    budget_facts(&error, MAXIMUM + 1);
    assert_eq!(before, (arena.metadata_bytes(), arena.free.capacity()));
    assert_eq!(arena.value(id, at).unwrap().items.as_ptr(), buffer);
    assert!(arena.free.is_empty());
}

#[test]
fn admitted_candidate_adoption_moves_backing_once_and_retains_it_on_refusal() {
    let source = source();
    let at = at(&source);
    let value = Value {
        items: vec![nested(3)],
        ..Value::default()
    };
    let external = 8192 + value_backing(&value);
    let mut cursor = Cursor::default();
    let mut arena = TransferScratch::new(external, at).unwrap();
    let mut pending = Some(
        cursor
            .session()
            .copy_value(&value, external + arena.metadata_bytes(), at)
            .unwrap(),
    );
    let pending_bytes = pending.as_ref().unwrap().metadata_bytes();
    let pending_backing = pending.as_ref().unwrap().backing_bytes();
    let pending_buffer = pending.as_ref().unwrap().value().items.as_ptr();
    let live = external + pending_bytes;
    cursor.peak = 0;
    let before_work = cursor.work;
    let id = arena
        .adopt_value(&mut pending, live, at, &mut cursor.session())
        .unwrap();
    let peak = cursor.peak - live;
    assert!(pending.is_none());
    assert_eq!(arena.value(id, at).unwrap().items.as_ptr(), pending_buffer);
    assert_eq!(
        arena.metadata_bytes(),
        size_of::<TransferScratch<'_, '_>>()
            + arena.slots.capacity() * size_of::<Slot<'_, '_>>()
            + pending_backing
    );
    assert_eq!(arena.metadata_bytes(), measured(&arena));
    assert_eq!(cursor.work - before_work, 4);

    for short in [false, true] {
        let mut cursor = Cursor::default();
        let mut arena = TransferScratch::new(external, at).unwrap();
        let mut pending = Some(
            cursor
                .session()
                .copy_value(&value, external + arena.metadata_bytes(), at)
                .unwrap(),
        );
        let buffer = pending.as_ref().unwrap().value().items.as_ptr();
        let before = (
            arena.metadata_bytes(),
            arena.slots.capacity(),
            pending.as_ref().unwrap().metadata_bytes(),
        );
        cursor.peak = 0;
        let exact = MAXIMUM - peak + usize::from(short);
        let result = arena.adopt_value(&mut pending, exact, at, &mut cursor.session());
        if short {
            let error = result.err().unwrap();
            validate(&error, &source);
            budget_facts(&error, MAXIMUM + 1);
            assert_eq!(
                before,
                (
                    arena.metadata_bytes(),
                    arena.slots.capacity(),
                    pending.as_ref().unwrap().metadata_bytes()
                )
            );
            assert_eq!(pending.as_ref().unwrap().value().items.as_ptr(), buffer);
            assert!(arena.slots.is_empty() && arena.free.is_empty());
        } else {
            let id = result.unwrap();
            assert!(pending.is_none());
            assert_eq!(arena.value(id, at).unwrap().items.as_ptr(), buffer);
            assert_eq!(cursor.peak, MAXIMUM);
            assert_eq!(arena.metadata_bytes(), measured(&arena));
        }
    }

    let env = Environment::from([(19, value.clone())]);
    let cells = CellStore::from([(
        cell(&source, 11),
        CellState {
            contents: value.clone(),
            multiple: false,
        },
    )]);
    let facts = vec![Value::default(), value.clone()];
    let external =
        8192 + environment_backing(&env) + store_backing(&cells) + generic_backing(&facts);
    let mut cursor = Cursor::default();
    let mut arena = TransferScratch::new(external, at).unwrap();
    let mut e = Some(
        cursor
            .session()
            .run(external + arena.metadata_bytes(), at, |budget| {
                build_environment(&env, &Environment::new(), budget)
            })
            .unwrap(),
    );
    let buffer = e.as_ref().unwrap().value().first_key_value().unwrap().0 as *const usize;
    let live = external + e.as_ref().unwrap().metadata_bytes();
    let id = arena
        .adopt_environment(&mut e, live, at, &mut cursor.session())
        .unwrap();
    assert!(e.is_none());
    assert_eq!(
        arena
            .environment(id, at)
            .unwrap()
            .first_key_value()
            .unwrap()
            .0 as *const usize,
        buffer
    );
    let mut s = Some(
        cursor
            .session()
            .run(external + arena.metadata_bytes(), at, |budget| {
                build_store(&cells, &CellStore::new(), budget)
            })
            .unwrap(),
    );
    let buffer = s.as_ref().unwrap().value().first_key_value().unwrap().0 as *const CellSite;
    let live = external + s.as_ref().unwrap().metadata_bytes();
    let id = arena
        .adopt_store(&mut s, live, at, &mut cursor.session())
        .unwrap();
    assert!(s.is_none());
    assert_eq!(
        arena.store(id, at).unwrap().first_key_value().unwrap().0 as *const CellSite,
        buffer
    );
    let mut g = Some(
        cursor
            .session()
            .copy_generic_facts(&facts, external + arena.metadata_bytes(), at)
            .unwrap(),
    );
    let buffer = g.as_ref().unwrap().value().as_ptr();
    let live = external + g.as_ref().unwrap().metadata_bytes();
    let id = arena
        .adopt_generics(&mut g, live, at, &mut cursor.session())
        .unwrap();
    assert!(g.is_none());
    assert_eq!(arena.generics(id, at).unwrap().as_ptr(), buffer);
    assert!(arena.generics(id, at).unwrap()[0].empty());
    assert_eq!(arena.metadata_bytes(), measured(&arena));
}

#[test]
fn malformed_depth_and_mixed_kind_refusals_preserve_live_owners() {
    let source = source();
    let at = at(&source);
    let external = 8192;
    let mut arena = TransferScratch::new(external, at).unwrap();
    let mut cursor = Cursor::default();
    let v = arena
        .insert_value(&nested(2), external, at, &mut cursor.session())
        .unwrap();
    let e = arena
        .insert_environment(&Environment::new(), external, at, &mut cursor.session())
        .unwrap();
    let before = (
        arena.metadata_bytes(),
        arena.slots.len(),
        arena.slots.capacity(),
        arena.free.capacity(),
    );
    reference(
        &arena
            .join(v, e, external, at, &mut cursor.session())
            .err()
            .unwrap(),
        &source,
    );
    reference(
        &arena
            .replace(v, e, external, at, &mut cursor.session())
            .err()
            .unwrap(),
        &source,
    );
    let error = arena
        .insert_value(
            &nested(MAX_TYPE_DEPTH + 1),
            external,
            at,
            &mut cursor.session(),
        )
        .err()
        .unwrap();
    validate(&error, &source);
    assert_eq!(
        before,
        (
            arena.metadata_bytes(),
            arena.slots.len(),
            arena.slots.capacity(),
            arena.free.capacity()
        )
    );
    assert!(arena.value(v, at).unwrap() == &nested(2));
    assert!(arena.environment(e, at).unwrap().is_empty());
    assert_eq!(arena.metadata_bytes(), measured(&arena));
    assert!(cursor.work > MAX_TYPE_DEPTH && cursor.peak > external + arena.metadata_bytes());
}

#[test]
fn formal_and_generic_ordinal_authority_survives_arena_moves_and_slot_reuse() {
    let source = rava_source::SourceStore::default()
        .add(
            "task-arena-λ.rava",
            b"def carry with any T, U(first of T, second of U) ret T =\r\n  return first\r\n",
            rava_source::SourceLimit::default(),
        )
        .unwrap()
        .as_ref()
        .clone();
    let at = at(&source);
    let module = ast::parse(&source).unwrap();
    let mut checker = Checker::new(&module).unwrap();
    checker.check_all().unwrap();
    let function =
        TaskFunction::new(CheckedRowView::new(&checker), checker.names["carry"], at).unwrap();
    let first = super::super::formal(function, 0, 8192, at).unwrap();
    let second = super::super::formal(function, 1, 8192, at).unwrap();
    let facts = vec![
        first.value().clone(),
        Value::default(),
        second.value().clone(),
    ];
    let external =
        8192 + first.metadata_bytes() + second.metadata_bytes() + generic_backing(&facts);
    let mut arena = TransferScratch::new(external, at).unwrap();
    let mut cursor = Cursor::default();
    let g = arena
        .insert_generics(&facts, external, at, &mut cursor.session())
        .unwrap();
    let copy = arena.copy(g, external, at, &mut cursor.session()).unwrap();
    arena
        .replace_join(g, g, copy, external, at, &mut cursor.session())
        .unwrap();
    arena
        .remove(copy, external, at, &mut cursor.session())
        .unwrap();
    let reused = arena
        .insert_value(first.value(), external, at, &mut cursor.session())
        .unwrap();
    assert_eq!(copy.index, reused.index);
    assert_ne!(copy.generation, reused.generation);
    let borrowed = arena.generics(g, at).unwrap();
    assert_eq!(borrowed.len(), 3);
    assert!(borrowed[1].empty());
    assert!(borrowed[0].formals.encounter[0].function == function);
    assert_eq!(borrowed[0].formals.encounter[0].ordinal, 0);
    assert_eq!(borrowed[2].formals.encounter[0].ordinal, 1);
    assert_eq!(arena.metadata_bytes(), measured(&arena));
    let buffer = borrowed.as_ptr();
    let output = arena
        .take_generics(g, external, at, &mut cursor.session())
        .unwrap();
    assert_eq!(output.value().as_ptr(), buffer);
    assert_eq!(
        output.metadata_bytes(),
        size_of::<AdmittedTask<GenericFacts<'_, '_>>>() + generic_backing(output.value())
    );
    assert!(output.value()[0].formals == first.value().formals);
    assert!(output.value()[2].formals == second.value().formals);
    assert_eq!(arena.metadata_bytes(), measured(&arena));
}
