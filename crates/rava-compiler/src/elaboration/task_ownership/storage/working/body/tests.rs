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
            "task-body-λ.rava",
            "# λ\r\nnew cell\n".as_bytes(),
            SourceLimit::default(),
        )
        .unwrap()
        .as_ref()
        .clone()
}
fn site_at(source: &SourceSnapshot, start: usize) -> CellSite {
    CellSite {
        allocation: site(source.span(start..start).unwrap()),
        calls: Vec::new(),
        owner: 23,
        context: None,
    }
}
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
fn value_bytes(value: &Value<'_, '_>) -> usize {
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
            .map(|(name, child)| name.capacity() + value_bytes(child))
            .sum::<usize>()
        + value.items.capacity() * size_of::<Value<'_, '_>>()
        + value.items.iter().map(value_bytes).sum::<usize>()
        + value.closures.capacity() * size_of::<Closure<'_, '_>>()
        + value
            .closures
            .iter()
            .map(|closure| {
                environment_bytes(&closure.captures)
                    + closure.generic_facts.capacity() * size_of::<Value<'_, '_>>()
                    + closure.generic_facts.iter().map(value_bytes).sum::<usize>()
            })
            .sum::<usize>()
}
fn environment_bytes(value: &Environment<'_, '_>) -> usize {
    tree::<usize, Value<'_, '_>>(value.len()) + value.values().map(value_bytes).sum::<usize>()
}
fn arena_bytes(arena: &TransferScratch<'_, '_>) -> usize {
    size_of::<TransferScratch<'_, '_>>()
        + arena.slots.capacity() * size_of::<Slot<'_, '_>>()
        + arena.free.capacity() * size_of::<usize>()
        + arena
            .slots
            .iter()
            .filter_map(|slot| slot.owner.as_ref())
            .map(|owner| match owner.value() {
                Owner::Value(value) => value_bytes(value),
                Owner::Environment(value) => environment_bytes(value),
                Owner::Store(value) => {
                    tree::<CellSite, CellState<'_, '_>>(value.len())
                        + value
                            .iter()
                            .map(|(site, state)| {
                                site.calls.capacity() * size_of::<Site>()
                                    + value_bytes(&state.contents)
                            })
                            .sum::<usize>()
                }
                Owner::Generics(value) => {
                    value.capacity() * size_of::<Value<'_, '_>>()
                        + value.iter().map(value_bytes).sum::<usize>()
                }
            })
            .sum::<usize>()
}
#[test]
fn strong_clear_uses_actual_unique_target_and_repeated_allocation_keeps_multiplicity() {
    let source = source();
    let at = source.span(6..14).unwrap();
    let external = 4096;
    let mut cursor = Cursor::default();
    let mut arena = TransferScratch::new(external, at).unwrap();
    let store = arena
        .insert_store(&CellStore::new(), external, at, &mut cursor.session())
        .unwrap();
    let local = arena
        .insert_value(
            &Value {
                local: true,
                ..Value::default()
            },
            external,
            at,
            &mut cursor.session(),
        )
        .unwrap();
    let safe = arena
        .insert_value(&Value::default(), external, at, &mut cursor.session())
        .unwrap();
    let site = site_at(&source, 6);
    let handle = arena
        .create_cell(
            store,
            local,
            &site,
            false,
            external,
            at,
            &mut cursor.session(),
        )
        .unwrap();
    arena
        .write_cell(store, handle, safe, external, at, &mut cursor.session())
        .unwrap();
    assert!(!arena.store(store, at).unwrap()[&site].contents.local);
    let again = arena
        .create_cell(
            store,
            local,
            &site,
            true,
            external,
            at,
            &mut cursor.session(),
        )
        .unwrap();
    let another = arena
        .create_cell(
            store,
            safe,
            &site,
            false,
            external,
            at,
            &mut cursor.session(),
        )
        .unwrap();
    assert!(arena.store(store, at).unwrap()[&site].multiple);
    arena
        .write_cell(store, again, safe, external, at, &mut cursor.session())
        .unwrap();
    let read = arena
        .read_cell(store, handle, safe, external, at, &mut cursor.session())
        .unwrap();
    assert!(arena.value(read, at).unwrap().local);
    assert_eq!(arena.metadata_bytes(), arena_bytes(&arena));
    assert!(cursor.peak >= external + arena.metadata_bytes());
    for id in [store, local, safe, handle, again, another, read] {
        arena
            .remove(id, external, at, &mut cursor.session())
            .unwrap();
    }
    assert_eq!(arena.metadata_bytes(), arena_bytes(&arena));
}
#[test]
fn two_targets_force_weak_write_and_missing_target_refuses_without_changing_store() {
    let source = source();
    let at = source.span(6..14).unwrap();
    let external = 4096;
    let mut cursor = Cursor::default();
    let mut arena = TransferScratch::new(external, at).unwrap();
    let store = arena
        .insert_store(&CellStore::new(), external, at, &mut cursor.session())
        .unwrap();
    let local = arena
        .insert_value(
            &Value {
                local: true,
                ..Value::default()
            },
            external,
            at,
            &mut cursor.session(),
        )
        .unwrap();
    let safe = arena
        .insert_value(&Value::default(), external, at, &mut cursor.session())
        .unwrap();
    let left = site_at(&source, 6);
    let right = site_at(&source, 7);
    let a = arena
        .create_cell(
            store,
            local,
            &left,
            false,
            external,
            at,
            &mut cursor.session(),
        )
        .unwrap();
    let b = arena
        .create_cell(
            store,
            local,
            &right,
            false,
            external,
            at,
            &mut cursor.session(),
        )
        .unwrap();
    let aliases = arena
        .join(a, b, external, at, &mut cursor.session())
        .unwrap();
    arena
        .write_cell(store, aliases, safe, external, at, &mut cursor.session())
        .unwrap();
    assert!(
        arena
            .store(store, at)
            .unwrap()
            .values()
            .all(|state| state.contents.local && !state.multiple)
    );
    let invalid = arena
        .insert_value(
            &Value {
                cells: BTreeSet::from([site_at(&source, 8)]),
                ..Value::default()
            },
            external,
            at,
            &mut cursor.session(),
        )
        .unwrap();
    let old = std::ptr::from_ref(arena.store(store, at).unwrap().values().next().unwrap());
    let retained = arena.metadata_bytes();
    let work = cursor.work;
    let error = arena
        .write_cell(store, invalid, safe, external, at, &mut cursor.session())
        .unwrap_err();
    assert_eq!(error.code, "E_METADATA");
    error.explanation.as_ref().unwrap().validate().unwrap();
    assert!(
        error
            .labels
            .iter()
            .all(|label| source.slice(label.span).is_ok())
    );
    assert_eq!(
        old,
        std::ptr::from_ref(arena.store(store, at).unwrap().values().next().unwrap())
    );
    assert_eq!(retained, arena.metadata_bytes());
    assert!(cursor.work > work);
    assert_eq!(arena.metadata_bytes(), arena_bytes(&arena));
}
fn exact_fixture(external: usize, attempt: bool) -> (usize, usize) {
    let source = source();
    let at = source.span(6..14).unwrap();
    let mut cursor = Cursor::default();
    let mut arena = TransferScratch::new(external, at).unwrap();
    let store = arena
        .insert_store(&CellStore::new(), external, at, &mut cursor.session())
        .unwrap();
    let value = arena
        .insert_value(
            &Value {
                local: true,
                fields: BTreeMap::from([(
                    "λ".into(),
                    Value {
                        local: true,
                        ..Value::default()
                    },
                )]),
                ..Value::default()
            },
            external,
            at,
            &mut cursor.session(),
        )
        .unwrap();
    let before = arena.metadata_bytes();
    let pointer = std::ptr::from_ref(arena.store(store, at).unwrap());
    let result = arena.create_cell(
        store,
        value,
        &site_at(&source, 6),
        false,
        external,
        at,
        &mut cursor.session(),
    );
    if attempt {
        assert!(result.is_ok());
        assert_eq!(arena.metadata_bytes(), arena_bytes(&arena));
    } else {
        let error = result.err().unwrap();
        assert_eq!(error.code, "E_LIMIT");
        error.explanation.as_ref().unwrap().validate().unwrap();
        assert_eq!(before, arena.metadata_bytes());
        assert_eq!(pointer, std::ptr::from_ref(arena.store(store, at).unwrap()));
        assert!(arena.store(store, at).unwrap().is_empty());
    }
    (cursor.peak - external, cursor.work)
}
#[test]
fn cell_creation_admits_store_and_handle_together_at_exact_nonzero_peak() {
    let (peak, work) = exact_fixture(4096, true);
    let (exact, exact_work) = exact_fixture(MAXIMUM - peak, true);
    assert_eq!(exact, peak);
    assert_eq!(exact_work, work);
    exact_fixture(MAXIMUM - peak + 1, false);
}
#[test]
fn pruning_removes_only_scalar_structure_and_keeps_local_descendants() {
    let source = source();
    let at = source.span(6..14).unwrap();
    let external = 4096;
    let mut cursor = Cursor::default();
    let mut arena = TransferScratch::new(external, at).unwrap();
    let value = Value {
        items: vec![
            Value::default(),
            Value {
                items: vec![Value::default()],
                ..Value::default()
            },
        ],
        fields: BTreeMap::from([
            ("safe".into(), Value::default()),
            (
                "local".into(),
                Value {
                    local: true,
                    items: vec![Value::default()],
                    ..Value::default()
                },
            ),
        ]),
        ..Value::default()
    };
    let owner = arena
        .insert_value(&value, external, at, &mut cursor.session())
        .unwrap();
    arena
        .prune(owner, external, at, &mut cursor.session())
        .unwrap();
    let value = arena.value(owner, at).unwrap();
    assert!(value.items.is_empty());
    assert_eq!(value.fields.len(), 1);
    assert!(value.fields["local"].local && value.fields["local"].items.is_empty());
    assert!(arena.metadata_bytes() >= arena_bytes(&arena));
}
