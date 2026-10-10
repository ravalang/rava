use super::{tests::*, *};

fn sample(source: &rava_source::SourceSnapshot, bits: usize) -> Value<'static, 'static> {
    let leaf = Value {
        local: bits & 1 != 0,
        cells: BTreeSet::from([cell(source, bits % 3)]),
        ..Value::default()
    };
    Value {
        local: bits & 2 != 0,
        fields: BTreeMap::from([(format!("field {}", bits % 2), leaf.clone())]),
        items: if bits & 4 == 0 {
            vec![leaf.clone()]
        } else {
            vec![leaf.clone(), leaf]
        },
        ..Value::default()
    }
}

#[test]
fn admitted_joins_match_existing_directional_joins() {
    let source = source();
    for a in 0..16 {
        for b in 0..16 {
            let left = sample(&source, a);
            let right = sample(&source, b);
            let mut expected = left.clone();
            expected.join(right.clone());
            let actual = join_value(&left, &right, 4096, at(&source)).unwrap();
            assert!(actual.value() == &expected);
            assert!(
                *equal_value(&expected, actual.value(), 8192, at(&source))
                    .unwrap()
                    .value()
            );
            let stable = join_value(actual.value(), &right, 8192, at(&source)).unwrap();
            assert!(stable.value() == actual.value());
        }
    }
}

#[test]
fn right_only_map_children_deduplicate_but_sequence_interiors_stay_intact() {
    let source = source();
    let leaf = Value {
        local: true,
        ..Value::default()
    };
    let duplicated = Value {
        items: vec![leaf.clone(), leaf],
        ..Value::default()
    };
    let branch = Value {
        fields: BTreeMap::from([("nested".into(), duplicated.clone())]),
        ..Value::default()
    };
    let value = Value {
        fields: BTreeMap::from([("field".into(), branch.clone())]),
        items: vec![duplicated.clone()],
        ..Value::default()
    };
    let empty = Value::default();
    let left = join_value(&value, &empty, 4096, at(&source)).unwrap();
    let right = join_value(&empty, &value, 4096, at(&source)).unwrap();
    assert_eq!(left.value().fields["field"].fields["nested"].items.len(), 2);
    assert_eq!(
        right.value().fields["field"].fields["nested"].items.len(),
        1
    );
    assert_eq!(right.value().items[0].items.len(), 2);
    let env = Environment::from([(7, branch.clone())]);
    let joined = join_environment(&Environment::new(), &env, 4096, at(&source)).unwrap();
    assert_eq!(joined.value()[&7].fields["nested"].items.len(), 1);
    let copied = join_environment(&env, &Environment::new(), 4096, at(&source)).unwrap();
    assert!(copied.value() == &env);
    let store = CellStore::from([(
        cell(&source, 0),
        CellState {
            contents: branch,
            multiple: true,
        },
    )]);
    let joined = join_store(&CellStore::new(), &store, 4096, at(&source)).unwrap();
    assert_eq!(
        joined.value().values().next().unwrap().contents.fields["nested"]
            .items
            .len(),
        1
    );
    assert!(joined.value().values().next().unwrap().multiple);
}

#[test]
fn environments_and_stores_join_keys_cells_and_multiplicity() {
    let source = source();
    let left = Environment::from([(0, sample(&source, 3)), (1, sample(&source, 7))]);
    let right = Environment::from([(1, sample(&source, 9)), (2, sample(&source, 4))]);
    let mut expected = left.clone();
    for (key, value) in &right {
        expected.entry(*key).or_default().join(value.clone());
    }
    let joined = join_environment(&left, &right, 4096, at(&source)).unwrap();
    assert!(joined.value() == &expected);
    assert_eq!(
        joined.metadata_bytes(),
        size_of::<AdmittedTask<Environment<'_, '_>>>() + environment_backing(joined.value())
    );
    assert!(
        *equal_environment(joined.value(), &expected, 4096, at(&source))
            .unwrap()
            .value()
    );
    let left = CellStore::from([
        (
            cell(&source, 0),
            CellState {
                contents: sample(&source, 3),
                multiple: false,
            },
        ),
        (
            cell(&source, 1),
            CellState {
                contents: sample(&source, 6),
                multiple: false,
            },
        ),
    ]);
    let mut key = cell(&source, 0);
    key.calls = vec![site(at(&source)); 2];
    let right = CellStore::from([
        (
            cell(&source, 0),
            CellState {
                contents: sample(&source, 4),
                multiple: true,
            },
        ),
        (
            key,
            CellState {
                contents: sample(&source, 8),
                multiple: false,
            },
        ),
    ]);
    let mut expected = left.clone();
    join_stores(&mut expected, right.clone());
    let joined = join_store(&left, &right, 4096, at(&source)).unwrap();
    assert!(joined.value() == &expected);
    assert_eq!(
        joined.metadata_bytes(),
        size_of::<AdmittedTask<CellStore<'_, '_>>>() + store_backing(joined.value())
    );
    assert!(
        *equal_store(joined.value(), &expected, 4096, at(&source))
            .unwrap()
            .value()
    );
    assert!(
        !*equal_store(joined.value(), &left, 4096, at(&source))
            .unwrap()
            .value()
    );
}

#[test]
fn closure_deduplication_keeps_checked_rows_and_captures() {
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
    let captures = Environment::from([(1, sample(&source, 4))]);
    let closure = Closure {
        function: a,
        captures: captures.clone(),
        generic_facts: Vec::new(),
    };
    let left = Value {
        closures: vec![closure.clone(), closure.clone()],
        ..Value::default()
    };
    let right = Value {
        closures: vec![
            closure.clone(),
            Closure {
                function: b,
                captures: captures.clone(),
                generic_facts: Vec::new(),
            },
            Closure {
                function: b,
                captures,
                generic_facts: Vec::new(),
            },
            closure,
        ],
        ..Value::default()
    };
    let mut expected = left.clone();
    expected.join(right.clone());
    let joined = join_value(&left, &right, 4096, at(&source)).unwrap();
    assert!(joined.value() == &expected);
    assert_eq!(joined.value().closures.len(), 3);
    assert!(joined.value().closures[0].function == a && joined.value().closures[2].function == b);
    assert!(
        !*equal_value(&left, &right, 4096, at(&source))
            .unwrap()
            .value()
    );
    assert!(
        *equal_value(joined.value(), &expected, 4096, at(&source))
            .unwrap()
            .value()
    );
}

#[test]
fn complete_join_and_equality_receipts_reject_one_byte_short() {
    let source = source();
    let mut left = sample(&source, 4);
    left.fields
        .insert("earlier".repeat(4096), sample(&source, 7));
    let right = Value {
        fields: BTreeMap::from([("later".into(), nested(80))]),
        ..sample(&source, 9)
    };
    let prior_left = left.clone();
    let prior_right = right.clone();
    let measured = join_value(&left, &right, 4096, at(&source)).unwrap();
    assert_eq!(
        measured.metadata_bytes(),
        size_of::<AdmittedTask<Value<'_, '_>>>() + backing(measured.value())
    );
    let baseline = MAXIMUM - measured.peak_metadata_bytes();
    let exact = join_value(&left, &right, baseline, at(&source)).unwrap();
    assert!(exact.value() == measured.value());
    assert_eq!(exact.peak_metadata_bytes(), measured.peak_metadata_bytes());
    let error = match join_value(&left, &right, baseline + 1, at(&source)) {
        Err(error) => error,
        Ok(_) => panic!("short allowance accepted"),
    };
    validate(&error, &source);
    assert!(left == prior_left && right == prior_right);
    let same = equal_value(exact.value(), measured.value(), 4096, at(&source)).unwrap();
    assert!(*same.value());
    assert_eq!(same.metadata_bytes(), size_of::<AdmittedTask<bool>>());
    assert!(same.work() > 80);
    let exact = equal_value(
        exact.value(),
        measured.value(),
        MAXIMUM - same.peak_metadata_bytes(),
        at(&source),
    )
    .unwrap();
    assert!(*exact.value());
    let error = match equal_value(
        measured.value(),
        measured.value(),
        MAXIMUM - same.peak_metadata_bytes() + 1,
        at(&source),
    ) {
        Err(error) => error,
        Ok(_) => panic!("short equality allowance accepted"),
    };
    validate(&error, &source);
}

#[test]
fn equality_and_building_enforce_depth_before_descending() {
    let source = source();
    let accepted = nested(MAX_TYPE_DEPTH);
    assert!(
        *equal_value(&accepted, &accepted, 4096, at(&source))
            .unwrap()
            .value()
    );
    let joined = join_value(&Value::default(), &accepted, 4096, at(&source)).unwrap();
    assert!(joined.value() == &accepted);
    let rejected = nested(MAX_TYPE_DEPTH + 1);
    let error = match equal_value(&rejected, &rejected, 4096, at(&source)) {
        Err(error) => error,
        Ok(_) => panic!("deep equality accepted"),
    };
    validate(&error, &source);
    let error = match join_value(&Value::default(), &rejected, 4096, at(&source)) {
        Err(error) => error,
        Ok(_) => panic!("deep join accepted"),
    };
    validate(&error, &source);
}

#[test]
fn duplicate_search_charges_structural_comparison_work() {
    let source = source();
    let right = Value {
        items: (0..400)
            .map(|i| Value {
                cells: BTreeSet::from([cell(&source, i)]),
                ..Value::default()
            })
            .collect(),
        ..Value::default()
    };
    let original = right.clone();
    // Keep the original comparison workload and its available-work boundary.
    let mut work = MAX_WORK - 100_000;
    let mut peak = 0;
    let mut session = shared::Session {
        work: &mut work,
        peak: &mut peak,
    };
    let error = match session.join_value(&Value::default(), &right, 4096, at(&source)) {
        Err(error) => error,
        Ok(_) => panic!("unbounded duplicate search accepted"),
    };
    validate(&error, &source);
    assert!(error.message.contains("steps"));
    assert!(work > MAX_WORK);
    assert!(right == original);
}
