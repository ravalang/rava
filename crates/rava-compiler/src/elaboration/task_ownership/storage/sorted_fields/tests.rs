use super::super::{
    shared::Session,
    tests::{at, cell, nested, source, validate},
};
use super::*;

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
fn fixture(source: &rava_source::SourceSnapshot, count: usize) -> Value<'static, 'static> {
    Value {
        fields: (0..count)
            .map(|index| {
                let mut name = String::with_capacity(96);
                name.push_str(&format!("lane-λ-{index:03}"));
                (
                    name,
                    Value {
                        local: index % 2 == 0,
                        cells: if index % 3 == 0 {
                            BTreeSet::from([cell(source, index)])
                        } else {
                            BTreeSet::new()
                        },
                        items: vec![Value::default(), nested(index % 4)],
                        ..Value::default()
                    },
                )
            })
            .collect(),
        ..Value::default()
    }
}

#[test]
fn sorted_copy_and_directional_merge_preserve_facts_and_complete_owned_backing() {
    let source = source();
    let at = at(&source);
    for count in [0, 1, 17, 21, 49] {
        let input = fixture(&source, count);
        let right = Value {
            fields: BTreeMap::from([
                (
                    "lane-λ-000".into(),
                    Value {
                        local: true,
                        ..Value::default()
                    },
                ),
                (
                    "tail-λ".into(),
                    Value {
                        items: vec![Value::default()],
                        ..Value::default()
                    },
                ),
            ]),
            ..Value::default()
        };
        let retained = 8192 + 2 * size_of::<Value<'_, '_>>() + backing(&input) + backing(&right);
        let copied = super::super::value(&input, retained, at).unwrap();
        assert!(copied.value() == &input);
        assert_eq!(
            copied.metadata_bytes(),
            size_of::<AdmittedTask<Value<'_, '_>>>() + backing(copied.value())
        );
        for (name, child) in &copied.value().fields {
            let (original_name, _) = input.fields.get_key_value(name).unwrap();
            assert_ne!(name.as_ptr(), original_name.as_ptr());
            assert_eq!(child.items.len(), 2);
            assert!(child.items[0].empty());
        }
        let mut expected = input.clone();
        expected.join(right.clone());
        let joined = super::super::join_value(&input, &right, retained, at).unwrap();
        assert!(joined.value() == &expected);
        assert_eq!(
            joined.metadata_bytes(),
            size_of::<AdmittedTask<Value<'_, '_>>>() + backing(joined.value())
        );
    }
}

#[test]
fn sorted_later_child_exact_and_short_admission_preserves_all_input_owners() {
    let source = source();
    let at = at(&source);
    let mut input = fixture(&source, 21);
    input.fields.insert(
        "zz-later-λ".into(),
        Value {
            fields: BTreeMap::from([("deep-child".into(), nested(24))]),
            ..Value::default()
        },
    );
    let right = Value {
        fields: BTreeMap::from([("lane-λ-020".into(), nested(8))]),
        ..Value::default()
    };
    let retained = 8192 + 2 * size_of::<Value<'_, '_>>() + backing(&input) + backing(&right);
    let pointers = input
        .fields
        .keys()
        .map(|name| name.as_ptr())
        .collect::<Vec<_>>();
    let snapshot = input.clone();
    for joined in [false, true] {
        let mut work = 0;
        let mut peak = 0;
        let mut session = Session {
            work: &mut work,
            peak: &mut peak,
        };
        if joined {
            session.join_value(&input, &right, retained, at).unwrap();
        } else {
            session.copy_value(&input, retained, at).unwrap();
        }
        let cost = work;
        let additional_peak = peak - retained;
        assert!(cost > 0 && cost < MAX_WORK && additional_peak > 0 && additional_peak < MAXIMUM);
        for metadata in [false, true] {
            for short in [0, 1] {
                let external = if metadata {
                    MAXIMUM - additional_peak + short
                } else {
                    retained
                };
                assert!(external >= retained);
                let mut work = if metadata { 0 } else { MAX_WORK - cost + short };
                let before = work;
                let mut peak = 0;
                let mut session = Session {
                    work: &mut work,
                    peak: &mut peak,
                };
                let result = if joined {
                    session.join_value(&input, &right, external, at)
                } else {
                    session.copy_value(&input, external, at)
                };
                if short == 0 {
                    result.unwrap();
                    if metadata {
                        assert_eq!(peak, MAXIMUM);
                    } else {
                        assert_eq!(work, MAX_WORK);
                    }
                } else {
                    validate(&result.err().unwrap(), &source);
                    assert!(work > before);
                    if !metadata {
                        assert_eq!(work, MAX_WORK + 1);
                    }
                }
                assert!(input == snapshot);
                assert!(
                    input
                        .fields
                        .keys()
                        .zip(&pointers)
                        .all(|(name, pointer)| name.as_ptr() == *pointer)
                );
            }
        }
    }
}
