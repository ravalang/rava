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
            "prune-ação.rava",
            "# pré😸\r\ndef carry with any T(value of T) ret T =\r\n  return value\r\n".as_bytes(),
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
fn postorder_pruning_preserves_ordinary_facts_owned_descendants_and_generic_ordinals() {
    let source = source();
    let at = at(&source);
    let module = ast::parse(&source).unwrap();
    let mut checker = Checker::new(&module).unwrap();
    checker.check_all().unwrap();
    let function =
        TaskFunction::new(CheckedRowView::new(&checker), checker.names["carry"], at).unwrap();
    let formal = super::super::super::formal(function, 0, 8192, at).unwrap();
    let value = Value {
        fields: BTreeMap::from([
            ("empty-λ".into(), nested(4, false)),
            (
                "keep".into(),
                Value {
                    local: true,
                    fields: BTreeMap::from([("owned payload".into(), nested(3, true))]),
                    items: vec![Value::default()],
                    ..Value::default()
                },
            ),
        ]),
        items: vec![Value::default(), formal.value().clone()],
        closures: vec![Closure {
            function,
            captures: Environment::from([(31, nested(3, false)), (41, nested(2, true))]),
            generic_facts: vec![nested(2, false)],
        }],
        ..Value::default()
    };
    let mut expected = value.clone();
    expected.prune();
    let external = 16384
        + 2 * size_of::<Value<'_, '_>>()
        + backing(&value)
        + backing(&expected)
        + formal.metadata_bytes();
    let mut arena = TransferScratch::new(external, at).unwrap();
    let mut cursor = Cursor::default();
    let id = arena
        .insert_value(&value, external, at, &mut cursor.session())
        .unwrap();
    assert_eq!(arena.metadata_bytes(), measured(&arena));
    let original_receipt = arena.metadata_bytes();
    let pointer = arena.value(id, at).unwrap().fields["keep"]
        .fields
        .get_key_value("owned payload")
        .unwrap()
        .0
        .as_ptr();
    arena
        .prune(id, external, at, &mut cursor.session())
        .unwrap();
    assert!(arena.value(id, at).unwrap() == &expected);
    let pruned = arena.value(id, at).unwrap();
    assert_eq!(pruned.closures[0].generic_facts.len(), 1);
    assert!(pruned.closures[0].generic_facts[0].empty());
    assert_eq!(
        pointer,
        pruned.fields["keep"]
            .fields
            .get_key_value("owned payload")
            .unwrap()
            .0
            .as_ptr()
    );
    assert_eq!(arena.metadata_bytes(), original_receipt);
    assert!(arena.metadata_bytes() >= measured(&arena));
    arena
        .prune(id, external, at, &mut cursor.session())
        .unwrap();
    assert!(arena.value(id, at).unwrap() == &expected);
    assert_eq!(arena.metadata_bytes(), original_receipt);
    arena
        .remove(id, external, at, &mut cursor.session())
        .unwrap();
    assert_eq!(arena.metadata_bytes(), measured(&arena));
}

#[test]
fn emptied_scalar_maps_drop_their_payload_and_keep_the_receipt_until_teardown() {
    let source = source();
    let at = at(&source);
    let value = nested(5, false);
    let external = 8192 + size_of::<Value<'_, '_>>() + backing(&value);
    let mut cursor = Cursor::default();
    let mut arena = TransferScratch::new(external, at).unwrap();
    let id = arena
        .insert_value(&value, external, at, &mut cursor.session())
        .unwrap();
    let receipt = arena.metadata_bytes();
    arena
        .prune(id, external, at, &mut cursor.session())
        .unwrap();
    assert!(arena.value(id, at).unwrap().empty());
    assert!(arena.value(id, at).unwrap().fields.is_empty());
    assert_eq!(arena.metadata_bytes(), receipt);
    assert!(arena.metadata_bytes() > measured(&arena));
    arena
        .remove(id, external, at, &mut cursor.session())
        .unwrap();
    assert_eq!(arena.metadata_bytes(), measured(&arena));
}

fn fixture(source: &SourceSnapshot) -> (TransferScratch<'static, 'static>, Cursor, ScratchId) {
    let at = at(source);
    let value = Value {
        fields: BTreeMap::from([
            ("earlier-λ".into(), nested(48, false)),
            ("later-λ".into(), nested(32, true)),
        ]),
        items: vec![nested(24, false), Value::default()],
        ..Value::default()
    };
    let external = 8192 + size_of::<Value<'_, '_>>() + backing(&value);
    let mut arena = TransferScratch::new(external, at).unwrap();
    let mut cursor = Cursor::default();
    let id = arena
        .insert_value(&value, external, at, &mut cursor.session())
        .unwrap();
    (arena, cursor, id)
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

#[test]
fn exact_and_short_prune_plans_admit_every_path_before_mutation() {
    let source = source();
    let at = at(&source);
    let (mut probe, mut cursor, id) = fixture(&source);
    cursor.peak = 0;
    let work = cursor.work;
    probe.prune(id, 8192, at, &mut cursor.session()).unwrap();
    let peak = cursor.peak - 8192;
    let cost = cursor.work - work;
    assert!(peak > 0 && peak < MAXIMUM && cost > 0 && cost < MAX_WORK);
    for metadata in [false, true] {
        for short in [false, true] {
            let (mut arena, mut cursor, id) = fixture(&source);
            let snapshot = arena.value(id, at).unwrap().clone();
            let snapshot_bytes = size_of::<Value<'_, '_>>() + backing(&snapshot);
            let previous = inventory(&arena);
            let pointer = arena
                .value(id, at)
                .unwrap()
                .fields
                .get_key_value("earlier-λ")
                .unwrap()
                .0
                .as_ptr();
            let external = if metadata {
                MAXIMUM - peak + usize::from(short)
            } else {
                8192 + snapshot_bytes
            };
            assert!(external >= 8192 + snapshot_bytes);
            cursor.peak = 0;
            if !metadata {
                cursor.work = MAX_WORK - cost + usize::from(short);
            }
            let before_work = cursor.work;
            let result = arena.prune(id, external, at, &mut cursor.session());
            if short {
                let error = result.unwrap_err();
                validate(&error, &source);
                assert_eq!(inventory(&arena), previous);
                assert!(arena.value(id, at).unwrap() == &snapshot);
                assert_eq!(
                    pointer,
                    arena
                        .value(id, at)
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
                result.unwrap();
                let mut expected = snapshot;
                expected.prune();
                assert!(arena.value(id, at).unwrap() == &expected);
                assert_eq!(arena.metadata_bytes(), previous.0);
                if metadata {
                    assert_eq!(cursor.peak, MAXIMUM);
                } else {
                    assert_eq!(cursor.work, MAX_WORK);
                }
            }
        }
    }
}
