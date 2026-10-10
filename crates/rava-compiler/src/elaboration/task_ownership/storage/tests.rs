use super::*;
use rava_source::{SourceLimit, SourceSnapshot, SourceStore};

#[test]
fn long_field_prefixes_charge_each_comparison_and_copy_at_exact_and_short_work() {
    let source = source();
    let at = at(&source);
    let prefix = "λ".repeat(512);
    let input = Value {
        fields: BTreeMap::from([
            (
                format!("{prefix}a"),
                Value {
                    local: true,
                    ..Value::default()
                },
            ),
            (
                format!("{prefix}b"),
                Value {
                    local: true,
                    ..Value::default()
                },
            ),
        ]),
        ..Value::default()
    };
    let retained = 4096 + size_of::<Value<'_, '_>>() + backing(&input);
    let pointers = input
        .fields
        .keys()
        .map(|name| name.as_ptr())
        .collect::<Vec<_>>();
    for operation in 0..3 {
        let mut work = 0;
        let mut peak = 0;
        let mut session = shared::Session {
            work: &mut work,
            peak: &mut peak,
        };
        match operation {
            0 => {
                session.copy_value(&input, retained, at).unwrap();
            }
            1 => {
                assert!(
                    *session
                        .equal_value(&input, &input, retained, at)
                        .unwrap()
                        .value()
                );
            }
            _ => {
                session.join_value(&input, &input, retained, at).unwrap();
            }
        }
        let cost = work;
        assert!(cost >= 2 * prefix.len());
        for short in [0, 1] {
            let mut work = MAX_WORK - cost + short;
            let mut peak = 0;
            let mut session = shared::Session {
                work: &mut work,
                peak: &mut peak,
            };
            let result = match operation {
                0 => session.copy_value(&input, retained, at).map(|_| ()),
                1 => session
                    .equal_value(&input, &input, retained, at)
                    .map(|_| ()),
                _ => session.join_value(&input, &input, retained, at).map(|_| ()),
            };
            if short == 0 {
                result.unwrap();
            } else {
                validate(&result.err().unwrap(), &source);
            }
            assert_eq!(work, MAX_WORK + short);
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

#[test]
fn byte_prefix_refusal_precedes_the_next_key_and_search_allowances_cover_small_maps() {
    let source = source();
    let at = at(&source);
    let left = "λ".repeat(2048);
    let right = left.clone() + "tail";
    let mut budget = Budget::new::<bool>(4096 + left.capacity() + right.capacity(), at).unwrap();
    budget.work = MAX_WORK - 2;
    let error = equality::text_order(&left, &right, &mut budget)
        .err()
        .unwrap();
    validate(&error, &source);
    assert_eq!(budget.work, MAX_WORK + 3);
    for count in [0, 1, 10, 11, 12, 70, 71] {
        let comparisons = crate::package::interface::admission::btree_comparisons(count);
        for (kind, cost) in [
            (0, 1 + comparisons),
            (1, 1 + comparisons * 1025),
            (2, 1 + comparisons * (10 + 4 * 64)),
        ] {
            for short in [0, 1] {
                let mut budget = Budget::new::<bool>(4096, at).unwrap();
                budget.work = MAX_WORK - cost + short;
                let result = match kind {
                    0 => budget.numeric_lookup(count),
                    1 => budget.string_lookup(count, 512),
                    _ => budget.site_lookup(count, 64),
                };
                if short == 0 {
                    result.unwrap();
                } else {
                    validate(&result.err().unwrap(), &source);
                }
                assert_eq!(budget.work, MAX_WORK + short);
            }
        }
    }
}

pub(super) fn source() -> SourceSnapshot {
    SourceStore::default()
        .add(
            "task-storage-λ.rava",
            b"def main() ret Int =\r\n  return 42\r\n",
            SourceLimit::default(),
        )
        .unwrap()
        .as_ref()
        .clone()
}
pub(super) fn at(source: &SourceSnapshot) -> Span {
    source.span(0..3).unwrap()
}
pub(super) fn cell(source: &SourceSnapshot, ordinal: usize) -> CellSite {
    CellSite {
        allocation: site(at(source)),
        calls: vec![],
        owner: ordinal,
        context: None,
    }
}
pub(super) fn nested(depth: usize) -> Value<'static, 'static> {
    let mut value = Value {
        local: true,
        ..Value::default()
    };
    for _ in 0..depth {
        value = Value {
            items: vec![value],
            ..Value::default()
        };
    }
    value
}
pub(super) fn validate(error: &Diagnostic, source: &SourceSnapshot) {
    assert_eq!(error.code, "E_LIMIT");
    error.explanation.as_ref().unwrap().validate().unwrap();
    assert!(
        error
            .labels
            .iter()
            .all(|label| source.slice(label.span).is_ok())
    );
}
pub(super) fn backing(value: &Value<'_, '_>) -> usize {
    tree_bytes::<FormalKey, ()>(value.formals.membership.len())
        + value.formals.encounter.capacity() * size_of::<FormalGeneric<'_, '_>>()
        + tree_bytes::<CellSite, ()>(value.cells.len())
        + value
            .cells
            .iter()
            .map(|key| key.calls.capacity() * size_of::<Site>())
            .sum::<usize>()
        + tree_bytes::<String, Value<'_, '_>>(value.fields.len())
        + value
            .fields
            .iter()
            .map(|(name, value)| name.capacity() + backing(value))
            .sum::<usize>()
        + value.items.capacity() * size_of::<Value<'_, '_>>()
        + value.items.iter().map(backing).sum::<usize>()
        + value.closures.capacity() * size_of::<Closure<'_, '_>>()
        + value
            .closures
            .iter()
            .map(|closure| {
                environment_backing(&closure.captures) + generic_backing(&closure.generic_facts)
            })
            .sum::<usize>()
}
pub(super) fn generic_backing(facts: &GenericFacts<'_, '_>) -> usize {
    facts.capacity() * size_of::<Value<'_, '_>>() + facts.iter().map(backing).sum::<usize>()
}
pub(super) fn environment_backing(env: &Environment<'_, '_>) -> usize {
    tree_bytes::<usize, Value<'_, '_>>(env.len()) + env.values().map(backing).sum::<usize>()
}
pub(super) fn store_backing(store: &CellStore<'_, '_>) -> usize {
    tree_bytes::<CellSite, CellState<'_, '_>>(store.len())
        + store
            .iter()
            .map(|(site, state)| {
                site.calls.capacity() * size_of::<Site>() + backing(&state.contents)
            })
            .sum::<usize>()
}
#[test]
fn nested_closures_preserve_distinct_checked_owners_and_owned_capacity() {
    let source = source();
    let module = ast::parse(&source).unwrap();
    let mut first = Checker::new(&module).unwrap();
    first.check_all().unwrap();
    let mut second = Checker::new(&module).unwrap();
    second.check_all().unwrap();
    let a = TaskFunction::new(
        CheckedRowView::new(&first),
        first.names["main"],
        at(&source),
    )
    .unwrap();
    let b = TaskFunction::new(
        CheckedRowView::new(&second),
        second.names["main"],
        at(&source),
    )
    .unwrap();
    let leaf = Value {
        local: true,
        cells: BTreeSet::from([cell(&source, 3)]),
        ..Value::default()
    };
    let mut field = String::with_capacity(512);
    field.push_str("original field");
    let mut input = Value {
        fields: BTreeMap::from([(field, leaf.clone())]),
        items: Vec::with_capacity(128),
        closures: vec![
            Closure {
                function: a,
                captures: Environment::from([(42, leaf.clone())]),
                generic_facts: Vec::new(),
            },
            Closure {
                function: b,
                captures: Environment::new(),
                generic_facts: Vec::new(),
            },
        ],
        ..Value::default()
    };
    input.items.push(leaf);
    input.closures.reserve_exact(128);
    let snapshot = input.clone();
    let copied = value(&input, 4096, at(&source)).unwrap();
    assert!(copied.value() == &input && input == snapshot);
    assert!(copied.value().closures[0].function == a);
    assert!(copied.value().closures[1].function == b);
    assert!(copied.value().closures[0].function != copied.value().closures[1].function);
    assert_eq!(
        copied.metadata_bytes(),
        size_of::<AdmittedTask<Value<'_, '_>>>() + backing(copied.value())
    );
    assert!(copied.value().items.capacity() < input.items.capacity());
    assert!(copied.value().closures.capacity() < input.closures.capacity());
    assert!(
        copied
            .value()
            .fields
            .first_key_value()
            .unwrap()
            .0
            .capacity()
            < 512
    );
    assert!(copied.peak_metadata_bytes() > copied.metadata_bytes());
    assert!(copied.work() >= 7);
}
#[test]
fn environments_and_cyclic_cell_identities_keep_content_and_multiplicity() {
    let source = source();
    let a = cell(&source, 1);
    let mut b = cell(&source, 2);
    b.calls = vec![site(at(&source)); 2];
    let left = Value {
        cells: BTreeSet::from([a.clone()]),
        ..Value::default()
    };
    let right = Value {
        cells: BTreeSet::from([b.clone()]),
        ..Value::default()
    };
    let env = Environment::from([(0, left.clone()), (999, right.clone())]);
    let input = CellStore::from([
        (
            a,
            CellState {
                contents: right,
                multiple: false,
            },
        ),
        (
            b,
            CellState {
                contents: left,
                multiple: true,
            },
        ),
    ]);
    let e = environment(&env, 8192, at(&source)).unwrap();
    let s = store(&input, 8192 + e.metadata_bytes(), at(&source)).unwrap();
    assert!(e.value() == &env && s.value() == &input);
    assert_eq!(
        e.metadata_bytes(),
        size_of::<AdmittedTask<Environment<'_, '_>>>() + environment_backing(e.value())
    );
    assert_eq!(
        s.metadata_bytes(),
        size_of::<AdmittedTask<CellStore<'_, '_>>>() + store_backing(s.value())
    );
    assert!(s.work() > e.work());
}
#[test]
fn exact_peak_and_one_byte_short_include_earlier_large_children() {
    let source = source();
    let input = Value {
        fields: (0..24)
            .map(|i| (format!("{} {i}", "field".repeat(16)), nested(5)))
            .collect(),
        ..Value::default()
    };
    let copy = value(&input, 1731, at(&source)).unwrap();
    let bytes = copy.metadata_bytes();
    let peak = copy.peak_metadata_bytes();
    let work = copy.work();
    drop(copy);
    let exact = MAXIMUM - peak;
    for _ in 0..3 {
        let copy = value(&input, exact, at(&source)).unwrap();
        assert!(copy.value() == &input);
        assert_eq!(
            (
                copy.metadata_bytes(),
                copy.peak_metadata_bytes(),
                copy.work()
            ),
            (bytes, peak, work)
        );
        drop(copy);
        let error = value(&input, exact + 1, at(&source)).err().unwrap();
        validate(&error, &source);
        assert!(error.explanation.as_ref().unwrap().facts.iter().any(|fact| matches!(&fact.value,
            FactValue::Budget { maximum: Some(limit), observed: Some(actual), .. } if *limit == MAXIMUM as u64 && *actual == MAXIMUM as u64 + 1)));
    }
    let env = Environment::from([(1, input)]);
    let copy = environment(&env, 1731, at(&source)).unwrap();
    let exact = MAXIMUM - copy.peak_metadata_bytes();
    drop(copy);
    assert!(environment(&env, exact, at(&source)).is_ok());
    validate(
        &environment(&env, exact + 1, at(&source)).err().unwrap(),
        &source,
    );
    let input = CellStore::from([(
        cell(&source, 0),
        CellState {
            contents: env[&1].clone(),
            multiple: true,
        },
    )]);
    let copy = store(&input, 1731, at(&source)).unwrap();
    let exact = MAXIMUM - copy.peak_metadata_bytes();
    drop(copy);
    assert!(store(&input, exact, at(&source)).is_ok());
    validate(
        &store(&input, exact + 1, at(&source)).err().unwrap(),
        &source,
    );
}
#[test]
fn empty_containers_retain_only_the_inline_result() {
    let source = source();
    let v = value(&Value::default(), 0, at(&source)).unwrap();
    let e = environment(&Environment::new(), v.metadata_bytes(), at(&source)).unwrap();
    let s = store(
        &CellStore::new(),
        v.metadata_bytes() + e.metadata_bytes(),
        at(&source),
    )
    .unwrap();
    assert_eq!(v.metadata_bytes(), size_of::<AdmittedTask<Value<'_, '_>>>());
    assert_eq!(
        e.metadata_bytes(),
        size_of::<AdmittedTask<Environment<'_, '_>>>()
    );
    assert_eq!(
        s.metadata_bytes(),
        size_of::<AdmittedTask<CellStore<'_, '_>>>()
    );
    // The scalar root also counts formal-union setup and its input validation.
    assert_eq!((v.work(), e.work(), s.work()), (3, 0, 0));
}
#[test]
fn iterative_copy_enforces_depth_before_growing_an_unadmitted_child() {
    let source = source();
    let admitted = nested(MAX_TYPE_DEPTH);
    let copy = value(&admitted, 0, at(&source)).unwrap();
    assert!(copy.value() == &admitted);
    // Every node enters and validates its formal header; each item edge is
    // visited by count and build. The root has the same three node visits.
    assert_eq!(copy.work(), 5 * MAX_TYPE_DEPTH + 3);
    let too_deep = nested(MAX_TYPE_DEPTH + 1);
    validate(&value(&too_deep, 0, at(&source)).err().unwrap(), &source);
    assert!(value(&admitted, 0, at(&source)).is_ok());
}
#[test]
fn aggregate_node_and_cell_site_counts_span_every_environment_entry() {
    let source = source();
    let mut input = Value {
        items: vec![Value::default(); MAX_MATERIALIZED_TYPE_NODES - 1],
        ..Value::default()
    };
    assert!(value(&input, 0, at(&source)).is_ok());
    input.items.push(Value::default());
    validate(&value(&input, 0, at(&source)).err().unwrap(), &source);
    let part = Value {
        items: vec![Value::default(); MAX_MATERIALIZED_TYPE_NODES / 2],
        ..Value::default()
    };
    let env = Environment::from([(0, part.clone()), (1, part)]);
    validate(&environment(&env, 0, at(&source)).err().unwrap(), &source);
    // Cell key insertion has its own shared-work bound. Exercise the
    // independent cumulative site bound through the admitted site copier.
    let inventory: Vec<_> = (0..MAX_MATERIALIZED_TYPE_NODES)
        .map(|i| cell(&source, i))
        .collect();
    let mut work = 0;
    let mut peak = 0;
    let mut session = shared::Session {
        work: &mut work,
        peak: &mut peak,
    };
    let copied = session
        .run(4096, at(&source), |budget| {
            let mut values = budget.vector(inventory.len())?;
            for site in &inventory {
                values.push(budget.site(site)?);
            }
            Ok(values)
        })
        .unwrap();
    assert!(copied.value() == &inventory);
    let mut work = 0;
    let mut session = shared::Session {
        work: &mut work,
        peak: &mut peak,
    };
    let error = session
        .run(4096, at(&source), |budget| {
            let mut values = budget.vector(inventory.len() + 1)?;
            for site in &inventory {
                values.push(budget.site(site)?);
            }
            values.push(budget.site(&cell(&source, MAX_MATERIALIZED_TYPE_NODES))?);
            Ok(values)
        })
        .err()
        .unwrap();
    validate(&error, &source);
    assert!(error.explanation.as_ref().unwrap().facts.iter().any(|fact| matches!(
        &fact.value, FactValue::Budget { name, maximum: Some(maximum), observed: Some(observed) }
        if name == "task capture cell sites" && *maximum == MAX_MATERIALIZED_TYPE_NODES as u64
            && *observed == MAX_MATERIALIZED_TYPE_NODES as u64 + 1
    )));
}
#[test]
fn call_provenance_counts_toward_the_shared_work_and_depth_bounds() {
    let source = source();
    let mut key = cell(&source, 0);
    key.calls = vec![site(at(&source)); 64];
    let mut input = Value {
        cells: BTreeSet::from([key.clone()]),
        ..Value::default()
    };
    let scalar = Value {
        cells: BTreeSet::from([cell(&source, 0)]),
        ..Value::default()
    };
    let fixed = value(&scalar, 0, at(&source)).unwrap().work();
    // The same admitted root/search/site controls plus sixty-four call copies.
    assert_eq!(value(&input, 0, at(&source)).unwrap().work(), fixed + 64);
    key.calls.push(site(at(&source)));
    input.cells = BTreeSet::from([key]);
    validate(&value(&input, 0, at(&source)).err().unwrap(), &source);
    input.cells = (0..2000)
        .map(|i| {
            let mut key = cell(&source, i);
            key.calls = vec![site(at(&source)); 64];
            key
        })
        .collect();
    let error = value(&input, 0, at(&source)).err().unwrap();
    validate(&error, &source);
    assert!(error.explanation.as_ref().unwrap().facts.iter().any(|fact| matches!(&fact.value,
        FactValue::Budget { name, maximum: Some(maximum), .. } if name == "task capture analysis steps" && *maximum == MAX_WORK as u64)));
}
