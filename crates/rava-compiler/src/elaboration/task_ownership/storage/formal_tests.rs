use super::{tests::*, *};

fn generic_source() -> rava_source::SourceSnapshot {
    rava_source::SourceStore::default()
        .add(
            "task-formals-λ.rava",
            b"def carry with any T, U(first of T, second of U) ret T =\r\n  return first\r\n",
            rava_source::SourceLimit::default(),
        )
        .unwrap()
        .as_ref()
        .clone()
}
fn checked(module: &ast::Module) -> Checker<'_> {
    let mut checker = Checker::new(module).unwrap();
    checker.check_all().unwrap();
    checker
}
fn function<'a, 'm>(
    checker: &'a Checker<'m>,
    source: &rava_source::SourceSnapshot,
) -> TaskFunction<'a, 'm> {
    TaskFunction::new(
        CheckedRowView::new(checker),
        checker.names["carry"],
        at(source),
    )
    .unwrap()
}
fn measured_formal_backing(set: &FormalSet<'_, '_>) -> usize {
    let count = set.membership.len();
    let tree = if count == 0 {
        0
    } else {
        // Independent Rust 1.96 B=6 storage inventory: eleven four-word keys,
        // root/parent edges, length and alignment, five occupied non-root slots.
        let node = 13 * size_of::<usize>()
            + 4
            + 11 * size_of::<FormalKey>()
            + 6 * align_of::<FormalKey>().max(align_of::<usize>());
        (1 + (count - 1) / 5) * node
    };
    tree + set.encounter.capacity() * size_of::<FormalGeneric<'_, '_>>()
}

#[test]
fn symbolic_scalar_survives_projection_elements_and_pruning() {
    let source = generic_source();
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let function = function(&checker, &source);
    let atom = formal(function, 0, 8192, at(&source)).unwrap();
    assert!(!atom.value().empty());
    assert!(!atom.value().contains_local());
    assert!(Value::default().empty());
    let mut aggregate = Value {
        formals: atom.value().formals.clone(),
        fields: BTreeMap::from([
            ("generic".into(), atom.value().clone()),
            ("scalar".into(), Value::default()),
        ]),
        items: vec![Value::default(), atom.value().clone()],
        ..Value::default()
    };
    aggregate.prune();
    assert_eq!(aggregate.fields.len(), 1);
    assert_eq!(aggregate.items.len(), 1);
    for projected in [
        aggregate.field("generic"),
        aggregate.field("unknown"),
        aggregate.element(),
    ] {
        assert!(projected.formals == atom.value().formals);
        assert!(!projected.empty());
        assert!(!projected.contains_local());
    }
    aggregate.join(Value {
        local: true,
        ..Value::default()
    });
    assert!(aggregate.contains_local());
    assert!(!aggregate.formals.empty());
}

#[test]
fn exact_declaration_atoms_union_in_encounter_order_and_compare_by_membership() {
    let source = generic_source();
    let module = ast::parse(&source).unwrap();
    let first = checked(&module);
    let second = checked(&module);
    let a = function(&first, &source);
    let b = function(&second, &source);
    assert!(a != b);
    assert_eq!(a.body().signature.rigids, b.body().signature.rigids);
    let a0 = formal(a, 0, 4096, at(&source)).unwrap();
    let a1 = formal(a, 1, 4096, at(&source)).unwrap();
    let b0 = formal(b, 0, 4096, at(&source)).unwrap();
    let ab = join_value(a0.value(), b0.value(), 8192, at(&source)).unwrap();
    let all = join_value(ab.value(), a1.value(), 16384, at(&source)).unwrap();
    let expected = [
        a0.value().formals.encounter[0],
        b0.value().formals.encounter[0],
        a1.value().formals.encounter[0],
    ];
    assert!(all.value().formals.encounter.as_slice() == expected);
    assert_eq!(all.value().formals.membership.len(), 3);
    assert_eq!(
        all.metadata_bytes(),
        size_of::<AdmittedTask<Value<'_, '_>>>() + measured_formal_backing(&all.value().formals)
    );
    let mut reversed = all.value().clone();
    reversed.formals.encounter.reverse();
    assert!(reversed == *all.value());
    assert!(
        *equal_value(all.value(), &reversed, 8192, at(&source))
            .unwrap()
            .value()
    );
    let ordinary = value(all.value(), 8192, at(&source)).unwrap();
    let reordered = value(&reversed, 8192, at(&source)).unwrap();
    assert_eq!(ordinary.work(), reordered.work());
    assert!(ordinary.value().formals.encounter.as_slice() == expected);
    assert!(reordered.value().formals.encounter == reversed.formals.encounter);
    let stable = join_value(all.value(), a0.value(), 8192, at(&source)).unwrap();
    assert!(stable.value() == all.value());
    assert!(stable.value().formals.encounter.as_slice() == expected);
}

#[test]
fn closure_generic_facts_preserve_ordinals_without_runtime_capture() {
    let source = generic_source();
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let function = function(&checker, &source);
    let a = formal(function, 0, 4096, at(&source)).unwrap();
    let b = formal(function, 1, 4096, at(&source)).unwrap();
    let mut facts = Vec::with_capacity(97);
    facts.extend([a.value().clone(), Value::default()]);
    let mut input = Value {
        fields: BTreeMap::from([("payload".into(), b.value().clone())]),
        closures: vec![Closure {
            function,
            captures: Environment::from([(9, a.value().clone())]),
            generic_facts: facts,
        }],
        ..Value::default()
    };
    input.prune();
    assert_eq!(input.closures[0].generic_facts.len(), 2);
    assert!(input.closures[0].generic_facts[1].empty());
    let copied = value(&input, 8192, at(&source)).unwrap();
    assert!(copied.value() == &input);
    assert!(copied.value().closures[0].generic_facts.capacity() < 97);
    assert_eq!(
        copied.metadata_bytes(),
        size_of::<AdmittedTask<Value<'_, '_>>>() + backing(copied.value())
    );
    assert!(
        *equal_value(copied.value(), &input, 8192, at(&source))
            .unwrap()
            .value()
    );
    let phantom = Value {
        closures: vec![Closure {
            function,
            captures: Environment::new(),
            generic_facts: vec![
                Value {
                    local: true,
                    ..Value::default()
                },
                b.value().clone(),
            ],
        }],
        ..Value::default()
    };
    assert!(!phantom.contains_local());
    let mut different = input.clone();
    different.closures[0].generic_facts[0] = b.value().clone();
    assert!(
        !*equal_value(&input, &different, 8192, at(&source))
            .unwrap()
            .value()
    );
    let joined = join_value(&input, &different, 8192, at(&source)).unwrap();
    assert_eq!(joined.value().closures.len(), 2);
}

#[test]
fn generic_fact_vectors_join_only_matching_ordinals_and_refuse_wrong_arity() {
    let source = generic_source();
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let function = function(&checker, &source);
    let a = formal(function, 0, 4096, at(&source)).unwrap();
    let b = formal(function, 1, 4096, at(&source)).unwrap();
    let left = vec![a.value().clone(), Value::default()];
    let right = vec![
        Value {
            local: true,
            ..Value::default()
        },
        b.value().clone(),
    ];
    let snapshot = left.clone();
    let joined = join_generic_facts(&left, &right, 8192, at(&source)).unwrap();
    assert_eq!(joined.value().len(), 2);
    assert!(joined.value()[0].local);
    assert!(joined.value()[0].formals == a.value().formals);
    assert!(joined.value()[1].formals == b.value().formals);
    assert_eq!(
        joined.metadata_bytes(),
        size_of::<AdmittedTask<GenericFacts<'_, '_>>>() + generic_backing(joined.value())
    );
    let copy = generic_facts(joined.value(), 8192, at(&source)).unwrap();
    assert!(
        *equal_generic_facts(copy.value(), joined.value(), 8192, at(&source))
            .unwrap()
            .value()
    );
    assert!(
        !*equal_generic_facts(&left, &right, 8192, at(&source))
            .unwrap()
            .value()
    );
    let error = join_generic_facts(&left, &vec![Value::default()], 8192, at(&source))
        .err()
        .unwrap();
    error.explanation.as_ref().unwrap().validate().unwrap();
    assert!(source.slice(error.labels[0].span).is_ok());
    assert!(left == snapshot);
}

#[test]
fn joined_cell_context_is_copied_and_distinguishes_invocations_and_legacy_sites() {
    let source = generic_source();
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let function = function(&checker, &source);
    let t = formal(function, 0, 8192, at(&source)).unwrap();
    let u = formal(function, 1, 8192 + t.metadata_bytes(), at(&source)).unwrap();
    let generic_facts = vec![t.value().clone(), u.value().clone()];
    let baseline = 8192
        + t.metadata_bytes()
        + u.metadata_bytes()
        + size_of::<GenericFacts<'_, '_>>()
        + generic_backing(&generic_facts);
    let mut list = worklist::TaskWorklist::new(baseline, at(&source)).unwrap();
    let key = list
        .request_with_generics(
            function,
            &Environment::new(),
            &generic_facts,
            &CellStore::new(),
            None,
            at(&source),
            false,
            0,
        )
        .unwrap();
    let mut other = key;
    other.invocation.0 += 1;
    let legacy = cell(&source, key.function.row);
    let mut joined = legacy.clone();
    joined.context = Some(key);
    let mut separate = legacy.clone();
    separate.context = Some(other);
    let input = Value {
        cells: BTreeSet::from([legacy, joined, separate]),
        ..Value::default()
    };
    let copied = value(&input, 8192, at(&source)).unwrap();
    assert_eq!(copied.value().cells.len(), 3);
    assert!(copied.value() == &input);
    assert!(
        *equal_value(&input, copied.value(), 8192, at(&source))
            .unwrap()
            .value()
    );
    assert_eq!(
        copied.metadata_bytes(),
        size_of::<AdmittedTask<Value<'_, '_>>>() + backing(copied.value())
    );
}

#[test]
fn formal_capacity_and_nonzero_baseline_exact_peak_are_complete() {
    let source = generic_source();
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let function = function(&checker, &source);
    let atom = formal(function, 0, 1731, at(&source)).unwrap();
    let mut input = atom.value().clone();
    input.formals.encounter.reserve_exact(91);
    let measured = value(&input, 1731, at(&source)).unwrap();
    assert!(measured.value().formals.encounter.capacity() < input.formals.encounter.capacity());
    assert_eq!(
        measured.metadata_bytes(),
        size_of::<AdmittedTask<Value<'_, '_>>>()
            + measured_formal_backing(&measured.value().formals)
    );
    let (bytes, peak, work) = (
        measured.metadata_bytes(),
        measured.peak_metadata_bytes(),
        measured.work(),
    );
    drop(measured);
    let baseline = MAXIMUM - peak;
    let exact = value(&input, baseline, at(&source)).unwrap();
    assert_eq!(
        (
            exact.metadata_bytes(),
            exact.peak_metadata_bytes(),
            exact.work()
        ),
        (bytes, peak, work)
    );
    drop(exact);
    let error = value(&input, baseline + 1, at(&source)).err().unwrap();
    validate(&error, &source);
    assert!(
        error
            .explanation
            .as_ref()
            .unwrap()
            .facts
            .iter()
            .any(|fact| matches!(&fact.value,
        FactValue::Budget { maximum: Some(maximum), observed: Some(observed), .. }
        if *maximum == MAXIMUM as u64 && *observed == MAXIMUM as u64 + 1))
    );
    assert_eq!(input.formals.encounter.len(), 1);
}

#[test]
fn shared_formal_refusal_retains_exact_work_peak_and_checked_authority() {
    let source = generic_source();
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let function = function(&checker, &source);
    let measured = formal(function, 0, 4096, at(&source)).unwrap();
    let steps = measured.work();
    let mut work = MAX_WORK - steps;
    let mut peak = 4096;
    let mut session = shared::Session {
        work: &mut work,
        peak: &mut peak,
    };
    let exact = session.formal(function, 0, 4096, at(&source)).unwrap();
    assert!(exact.value() == measured.value());
    assert_eq!(work, MAX_WORK);
    assert_eq!(peak, 4096 + measured.peak_metadata_bytes());
    let mut work = MAX_WORK - steps + 1;
    let mut peak = 4096;
    let mut session = shared::Session {
        work: &mut work,
        peak: &mut peak,
    };
    let error = session
        .formal(function, 0, 4096, at(&source))
        .err()
        .unwrap();
    validate(&error, &source);
    assert_eq!(work, MAX_WORK + 1);
    assert!(peak > 4096);
    assert!(measured.value().formals.encounter[0].function == function);
    let error = formal(function, 2, 4096, at(&source)).err().unwrap();
    error.explanation.as_ref().unwrap().validate().unwrap();
    let mut malformed = measured.value().clone();
    malformed.formals.encounter[0].rigid = usize::MAX;
    let error = value(&malformed, 4096, at(&source)).err().unwrap();
    error.explanation.as_ref().unwrap().validate().unwrap();
    assert!(source.slice(error.labels[0].span).is_ok());
    let second = formal(function, 1, 4096, at(&source)).unwrap();
    let pair = join_value(measured.value(), second.value(), 4096, at(&source)).unwrap();
    let mut duplicate = pair.value().clone();
    duplicate.formals.encounter[1] = duplicate.formals.encounter[0];
    let error = value(&duplicate, 4096, at(&source)).err().unwrap();
    error.explanation.as_ref().unwrap().validate().unwrap();
    assert!(source.slice(error.labels[0].span).is_ok());
}
