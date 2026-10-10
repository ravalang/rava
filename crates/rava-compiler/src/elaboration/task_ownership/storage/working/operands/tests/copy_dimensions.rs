use super::*;

fn copy_fixture(source: &rava_source::SourceSnapshot) -> Fixture {
    let at = at(source);
    let value = Value {
        fields: BTreeMap::from([("copy-ação".into(), nested(5))]),
        items: vec![nested(3), Value::default()],
        cells: BTreeSet::from([cell(source, 7)]),
        ..Value::default()
    };
    let input = Environment::from([(4, nested(3)), (31, value.clone()), (77, Value::default())]);
    let external = EXTERNAL
        + size_of_val(&input)
        + environment_backing(&input)
        + size_of_val(&value)
        + value_backing(&value);
    let mut arena = TransferScratch::new(external, at).unwrap();
    let mut cursor = Cursor::default();
    let environment = arena
        .insert_environment(&input, external, at, &mut cursor.session())
        .unwrap();
    let value = arena
        .insert_value(&value, external, at, &mut cursor.session())
        .unwrap();
    arena
        .bind(environment, 4, value, external, at, &mut cursor.session())
        .unwrap();
    assert_dimensions(&arena, environment, at);
    Fixture {
        arena,
        cursor: Cursor::default(),
        environment,
        value,
    }
}

#[test]
fn environment_copy_preserves_exact_closure_generic_cell_and_empty_dimensions_independently() {
    let source = rava_source::SourceStore::default()
        .add(
            "copy-ação.rava",
            b"def carry with any T(value of T) ret T =\r\n  return value\r\n",
            rava_source::SourceLimit::default(),
        )
        .unwrap();
    let at = at(&source);
    let module = ast::parse(&source).unwrap();
    let mut checker = Checker::new(&module).unwrap();
    checker.check_all().unwrap();
    let function =
        TaskFunction::new(CheckedRowView::new(&checker), checker.names["carry"], at).unwrap();
    let formal = super::super::super::super::formal(function, 0, EXTERNAL, at).unwrap();
    let cell_value = Value {
        cells: BTreeSet::from([cell(&source, 3)]),
        ..Value::default()
    };
    let mut root_cell = cell(&source, 9);
    root_cell.calls.push(site(at));
    let value = Value {
        local: true,
        formals: formal.value().formals.clone(),
        fields: BTreeMap::from([("owned-λ".into(), nested(2))]),
        items: vec![cell_value.clone(), Value::default()],
        cells: BTreeSet::from([root_cell]),
        closures: vec![Closure {
            function,
            captures: Environment::from([(1, cell_value.clone()), (2, Value::default())]),
            generic_facts: vec![Value::default(), cell_value.clone(), formal.value().clone()],
        }],
    };
    let external = EXTERNAL
        + formal.metadata_bytes()
        + size_of_val(&value)
        + value_backing(&value)
        + size_of_val(&cell_value)
        + value_backing(&cell_value);
    let mut arena = TransferScratch::new(external, at).unwrap();
    let mut cursor = Cursor::default();
    let original = arena
        .insert_environment(&Environment::new(), external, at, &mut cursor.session())
        .unwrap();
    let assigned = arena
        .insert_value(&value, external, at, &mut cursor.session())
        .unwrap();
    let empty = arena
        .insert_value(&Value::default(), external, at, &mut cursor.session())
        .unwrap();
    for (binding, assigned) in [(4, assigned), (77, empty)] {
        arena
            .bind(
                original,
                binding,
                assigned,
                external,
                at,
                &mut cursor.session(),
            )
            .unwrap();
    }
    let copied = arena
        .copy(original, external, at, &mut cursor.session())
        .unwrap();
    assert_dimensions(&arena, original, at);
    assert_dimensions(&arena, copied, at);
    assert_eq!(
        arena.slots[copied.index]
            .environment_dimensions
            .unwrap()
            .sites,
        4
    );
    {
        let old = arena.environment(original, at).unwrap();
        let new = arena.environment(copied, at).unwrap();
        assert!(old == new);
        assert!(new[&77].empty());
        assert!(!new.contains_key(&78));
        let old = &old[&4];
        let new = &new[&4];
        assert_ne!(old.items.as_ptr(), new.items.as_ptr());
        assert_ne!(old.closures.as_ptr(), new.closures.as_ptr());
        assert_ne!(
            old.formals.encounter.as_ptr(),
            new.formals.encounter.as_ptr()
        );
        assert_ne!(
            old.fields.first_key_value().unwrap().0.as_ptr(),
            new.fields.first_key_value().unwrap().0.as_ptr()
        );
        assert_ne!(
            old.cells.first().unwrap().calls.as_ptr(),
            new.cells.first().unwrap().calls.as_ptr()
        );
        let old = &old.closures[0];
        let new = &new.closures[0];
        assert_ne!(old.generic_facts.as_ptr(), new.generic_facts.as_ptr());
        assert!(!std::ptr::eq(&old.captures[&1], &new.captures[&1]));
        assert!(new.captures[&2].empty());
        assert!(new.generic_facts[0].empty());
        assert!(new.function.key() == function.key());
    }
    arena
        .bind(original, 4, empty, external, at, &mut cursor.session())
        .unwrap();
    assert!(arena.environment(copied, at).unwrap()[&4] == value);
    arena
        .bind(copied, 77, assigned, external, at, &mut cursor.session())
        .unwrap();
    assert!(arena.environment(original, at).unwrap()[&77].empty());
    assert_eq!(
        arena.slots[original.index]
            .environment_dimensions
            .unwrap()
            .sites,
        0
    );
    assert_eq!(
        arena.slots[copied.index]
            .environment_dimensions
            .unwrap()
            .sites,
        8
    );
    for id in [original, copied] {
        assert_dimensions(&arena, id, at);
        assert_eq!(
            arena.owner(id, at).unwrap().backing_bytes(),
            environment_backing(arena.environment(id, at).unwrap())
        );
    }
    assert_eq!(arena.metadata_bytes(), measured(&arena));
}

#[test]
fn environment_copy_never_infers_unknown_or_nonenvironment_dimensions_or_caches_joins() {
    let source = source();
    let at = at(&source);
    let mut fixture = copy_fixture(&source);
    let Fixture {
        arena,
        cursor,
        environment,
        value,
    } = &mut fixture;
    let unknown = arena
        .insert_environment(&Environment::new(), EXTERNAL, at, &mut cursor.session())
        .unwrap();
    let store = arena
        .insert_store(&CellStore::new(), EXTERNAL, at, &mut cursor.session())
        .unwrap();
    let generics = arena
        .insert_generics(&vec![Value::default()], EXTERNAL, at, &mut cursor.session())
        .unwrap();
    for id in [unknown, *value, store, generics] {
        let copied = arena.copy(id, EXTERNAL, at, &mut cursor.session()).unwrap();
        assert_eq!(arena.slots[copied.index].environment_dimensions, None);
    }
    let copied = arena
        .copy(*environment, EXTERNAL, at, &mut cursor.session())
        .unwrap();
    assert_dimensions(arena, copied, at);
    let joined = arena
        .join(*environment, copied, EXTERNAL, at, &mut cursor.session())
        .unwrap();
    assert_eq!(arena.slots[joined.index].environment_dimensions, None);
    let joined_copy = arena
        .copy(joined, EXTERNAL, at, &mut cursor.session())
        .unwrap();
    assert_eq!(arena.slots[joined_copy.index].environment_dimensions, None);
    arena
        .replace_join(
            copied,
            *environment,
            joined,
            EXTERNAL,
            at,
            &mut cursor.session(),
        )
        .unwrap();
    assert_eq!(arena.slots[copied.index].environment_dimensions, None);
    assert_dimensions(arena, *environment, at);
    assert_eq!(arena.metadata_bytes(), measured(arena));
}

#[test]
fn environment_copy_rejects_stale_generation_and_preserves_proof_on_reused_destination() {
    let source = source();
    let at = at(&source);
    let mut fixture = copy_fixture(&source);
    let stale = fixture
        .arena
        .copy(
            fixture.environment,
            EXTERNAL,
            at,
            &mut fixture.cursor.session(),
        )
        .unwrap();
    fixture
        .arena
        .remove(stale, EXTERNAL, at, &mut fixture.cursor.session())
        .unwrap();
    let reused = fixture
        .arena
        .copy(
            fixture.environment,
            EXTERNAL,
            at,
            &mut fixture.cursor.session(),
        )
        .unwrap();
    assert_eq!(reused.index, stale.index);
    assert_ne!(reused.generation, stale.generation);
    assert_dimensions(&fixture.arena, reused, at);
    let before = inventory(&fixture);
    let cost_before = fixture.cursor.work;
    let error = fixture
        .arena
        .copy(stale, EXTERNAL, at, &mut fixture.cursor.session())
        .err()
        .unwrap();
    reference(&error, &source);
    assert!(error.labels.iter().any(|label| label.span == at));
    assert_eq!(fixture.cursor.work - cost_before, 3);
    assert_eq!(inventory(&fixture), before);
    assert_dimensions(&fixture.arena, fixture.environment, at);
    assert_dimensions(&fixture.arena, reused, at);
    fixture
        .arena
        .remove(reused, EXTERNAL, at, &mut fixture.cursor.session())
        .unwrap();
    let unknown = fixture
        .arena
        .insert_environment(
            &Environment::new(),
            EXTERNAL,
            at,
            &mut fixture.cursor.session(),
        )
        .unwrap();
    assert_eq!(unknown.index, reused.index);
    assert_ne!(unknown.generation, reused.generation);
    let copied = fixture
        .arena
        .copy(unknown, EXTERNAL, at, &mut fixture.cursor.session())
        .unwrap();
    assert_eq!(
        fixture.arena.slots[copied.index].environment_dimensions,
        None
    );
}

// Both placement paths keep a previously copied, proved destination alive.
fn placement_fixture(source: &rava_source::SourceSnapshot, reuse: bool) -> (Fixture, ScratchId) {
    let at = at(source);
    let mut fixture = copy_fixture(source);
    let prior = fixture
        .arena
        .copy(
            fixture.environment,
            EXTERNAL,
            at,
            &mut fixture.cursor.session(),
        )
        .unwrap();
    let filler = fixture
        .arena
        .insert_value(
            &Value::default(),
            EXTERNAL,
            at,
            &mut fixture.cursor.session(),
        )
        .unwrap();
    assert_eq!(fixture.arena.slots.len(), fixture.arena.slots.capacity());
    if reuse {
        fixture
            .arena
            .remove(filler, EXTERNAL, at, &mut fixture.cursor.session())
            .unwrap();
    }
    fixture.cursor = Cursor::default();
    (fixture, prior)
}

type SlotState = (
    usize,
    Option<EnvironmentDimensions>,
    Option<(usize, usize, usize)>,
);
fn slot_state(arena: &TransferScratch<'_, '_>) -> Vec<SlotState> {
    arena
        .slots
        .iter()
        .map(|slot| {
            (
                slot.generation,
                slot.environment_dimensions,
                slot.owner.as_ref().map(|owner| {
                    (
                        owner.metadata_bytes(),
                        owner.peak_metadata_bytes(),
                        owner.work(),
                    )
                }),
            )
        })
        .collect()
}

#[test]
fn environment_copy_exact_and_one_short_limits_keep_source_prior_destination_and_generations() {
    let source = source();
    let at = at(&source);
    for reuse in [false, true] {
        let (mut probe, _) = placement_fixture(&source, reuse);
        probe
            .arena
            .copy(probe.environment, EXTERNAL, at, &mut probe.cursor.session())
            .unwrap();
        let cost = probe.cursor.work;
        let additional = probe.cursor.peak - EXTERNAL;
        drop(probe);
        for memory in [false, true] {
            for short in [0, 1] {
                let (mut fixture, prior) = placement_fixture(&source, reuse);
                let snapshot = Snapshot::new(&fixture, at);
                let prior_value = fixture.arena.environment(prior, at).unwrap().clone();
                let slots = slot_state(&fixture.arena);
                let free = fixture.arena.free.clone();
                let before = inventory(&fixture);
                let base = EXTERNAL
                    + snapshot.bytes()
                    + size_of_val(&prior_value)
                    + environment_backing(&prior_value)
                    + size_of_val(&slots)
                    + slots.capacity() * size_of::<SlotState>()
                    + size_of_val(&free)
                    + free.capacity() * size_of::<usize>()
                    + size_of::<Vec<u8>>();
                let padding = live_padding(if memory {
                    MAXIMUM - additional + short - base
                } else {
                    0
                });
                if !memory {
                    fixture.cursor.work = MAX_WORK - cost + short;
                }
                let result = fixture.arena.copy(
                    fixture.environment,
                    base + padding.capacity(),
                    at,
                    &mut fixture.cursor.session(),
                );
                std::hint::black_box((&padding, &snapshot, &prior_value, &slots, &free));
                if short == 0 {
                    let copied = result.unwrap();
                    assert_dimensions(&fixture.arena, copied, at);
                    if memory {
                        assert_eq!(fixture.cursor.peak, MAXIMUM);
                    } else {
                        assert_eq!(fixture.cursor.work, MAX_WORK);
                    }
                } else {
                    let error = result.err().unwrap();
                    validate(&error, &source);
                    assert!(error.labels.iter().any(|label| label.span == at));
                    let maximum = if memory { MAXIMUM } else { MAX_WORK };
                    budget_facts(&error, maximum, maximum + 1);
                    unchanged(&fixture, before, &snapshot, at);
                    assert_eq!(slot_state(&fixture.arena), slots);
                    assert_eq!(fixture.arena.free, free);
                    assert!(
                        fixture.cursor.peak
                            > base + padding.capacity() + fixture.arena.metadata_bytes()
                    );
                    if !memory {
                        assert_eq!(fixture.cursor.work, MAX_WORK + 1);
                    }
                }
                assert!(fixture.arena.environment(prior, at).unwrap() == &prior_value);
                assert_dimensions(&fixture.arena, prior, at);
                assert_dimensions(&fixture.arena, fixture.environment, at);
                assert_eq!(fixture.arena.metadata_bytes(), measured(&fixture.arena));
            }
        }
    }
}

#[test]
fn environment_copy_repeated_copy_then_bind_has_counted_inventory_savings() {
    let source = source();
    let at = at(&source);
    for binding in [4, 99] {
        let mut measurements = Vec::new();
        for preserve in [false, true] {
            let mut fixture = copy_fixture(&source);
            let mut copy_work = 0;
            let mut bind_work = 0;
            let mut expected_saved = 0;
            for _ in 0..6 {
                let input = fixture.arena.environment(fixture.environment, at).unwrap();
                let mut budget =
                    Budget::new::<()>(EXTERNAL + fixture.arena.metadata_bytes(), at).unwrap();
                for (&id, value) in input {
                    if id != binding {
                        bind_inventory(value, &mut budget).unwrap();
                    }
                }
                expected_saved += budget.work + 2 * input.len();
                let before = fixture.cursor.work;
                let copied = if preserve {
                    fixture.arena.copy(
                        fixture.environment,
                        EXTERNAL,
                        at,
                        &mut fixture.cursor.session(),
                    )
                } else {
                    // Execute the pre-change full-copy path, including its
                    // original charges, to measure net savings after the new
                    // proof-transfer work as well as avoided bind inventory.
                    fixture.arena.transact(
                        EXTERNAL,
                        at,
                        &mut fixture.cursor.session(),
                        |arena, tx| {
                            tx.tick(3)?;
                            let owner = arena.owner(fixture.environment, at)?.value();
                            let candidate = tx.candidate(|budget| copy(owner, budget))?;
                            arena.publish(candidate, tx)
                        },
                    )
                }
                .unwrap();
                copy_work += fixture.cursor.work - before;
                if preserve {
                    assert_dimensions(&fixture.arena, copied, at);
                } else {
                    assert_eq!(
                        fixture.arena.slots[copied.index].environment_dimensions,
                        None
                    );
                }
                let before = fixture.cursor.work;
                fixture
                    .arena
                    .bind(
                        copied,
                        binding,
                        fixture.value,
                        EXTERNAL,
                        at,
                        &mut fixture.cursor.session(),
                    )
                    .unwrap();
                bind_work += fixture.cursor.work - before;
                assert_dimensions(&fixture.arena, copied, at);
                fixture
                    .arena
                    .remove(
                        fixture.environment,
                        EXTERNAL,
                        at,
                        &mut fixture.cursor.session(),
                    )
                    .unwrap();
                fixture.environment = copied;
            }
            assert_eq!(fixture.arena.metadata_bytes(), measured(&fixture.arena));
            measurements.push((copy_work, bind_work, expected_saved));
        }
        let (cold_copy, cold_bind, expected_saved) = measurements[0];
        let (warm_copy, warm_bind, warm_saved) = measurements[1];
        assert_eq!(warm_copy - cold_copy, 6 * 10);
        assert_eq!(expected_saved, warm_saved);
        assert!(expected_saved > 0);
        assert_eq!(cold_bind - warm_bind, expected_saved);
        let net_saved = (cold_copy + cold_bind) - (warm_copy + warm_bind);
        assert_eq!(net_saved, expected_saved - 6 * 10);
        assert!(net_saved > 0);
        eprintln!(
            "copy→bind binding {binding}: 6 copies old {cold_copy}, new {warm_copy}; binds old {cold_bind}, new {warm_bind}; inventory saved {expected_saved}, net saved {net_saved}"
        );
    }
}
