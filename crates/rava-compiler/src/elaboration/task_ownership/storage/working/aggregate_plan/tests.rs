use super::{
    super::super::tests::{cell, nested},
    *,
};
use rava_source::{SourceSnapshot, diagnostic::FactValue};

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
    rava_source::SourceStore::default()
        .add(
            "aggregate-ação.rava",
            "# pré😸\r\ndef main() ret Int =\r\n  return 42\r\n".as_bytes(),
            rava_source::SourceLimit::default(),
        )
        .unwrap()
        .as_ref()
        .clone()
}
fn at(source: &SourceSnapshot) -> Span {
    let start = source.text().find("def").unwrap();
    source.span(start..start + 3).unwrap()
}
fn child_at(source: &SourceSnapshot) -> Span {
    let start = source.text().find("42").unwrap();
    source.span(start..start + 2).unwrap()
}
fn expr(kind: Kind, at: Span) -> Expr {
    Expr {
        ty: Ty::Int,
        kind,
        span: at,
        exits: BTreeSet::new(),
    }
}
fn binding(id: usize, at: Span) -> Expr {
    expr(
        Kind::Binding(Binding {
            id,
            name: "retained".into(),
            ty: Ty::Int,
            span: at,
            parameter: None,
            incomplete: false,
        }),
        at,
    )
}
fn literal(at: Span) -> Expr {
    expr(Kind::Literal(ast::ExprKind::Integer("42".into())), at)
}
fn project(id: usize, name: &str, at: Span) -> Expr {
    expr(
        Kind::Project(Box::new(binding(id, at)), name.into(), at),
        at,
    )
}

// Independent pinned B=6 container inventory and actual Vec/String capacities.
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
                environment_bytes(&closure.captures) + generics_bytes(&closure.generic_facts)
            })
            .sum::<usize>()
}
fn environment_bytes(environment: &Environment<'_, '_>) -> usize {
    tree::<usize, Value<'_, '_>>(environment.len())
        + environment.values().map(value_bytes).sum::<usize>()
}
fn generics_bytes(values: &GenericFacts<'_, '_>) -> usize {
    values.capacity() * size_of::<Value<'_, '_>>() + values.iter().map(value_bytes).sum::<usize>()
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
                Owner::Value(value) => value_bytes(value),
                Owner::Environment(environment) => environment_bytes(environment),
                Owner::Generics(values) => generics_bytes(values),
                Owner::Store(store) => {
                    tree::<CellSite, CellState<'_, '_>>(store.len())
                        + store
                            .iter()
                            .map(|(site, state)| {
                                site.calls.capacity() * size_of::<Site>()
                                    + value_bytes(&state.contents)
                            })
                            .sum::<usize>()
                }
            })
            .sum::<usize>()
}
fn receipt(arena: &TransferScratch<'_, '_>) -> (usize, usize, usize, usize, usize) {
    (
        arena.metadata_bytes(),
        arena.slots.len(),
        arena.slots.capacity(),
        arena.free.len(),
        arena.free.capacity(),
    )
}
fn validate(error: &Diagnostic, at: Span, maximum: usize, observed: usize) {
    assert_eq!(error.code, "E_LIMIT");
    assert!(error.labels.iter().all(|label| label.span == at));
    let explanation = error.explanation.as_ref().unwrap();
    explanation.validate().unwrap();
    assert!(explanation.facts.iter().any(|fact| matches!(&fact.value, FactValue::Budget {
        maximum: Some(limit), observed: Some(actual), .. } if *limit == maximum as u64 && *actual == observed as u64)));
}
fn external(environment: &Environment<'_, '_>) -> usize {
    8192 + size_of::<Environment<'_, '_>>() + environment_bytes(environment)
}

#[test]
fn retained_projection_batch_keeps_present_empty_absent_and_independent_backing() {
    let source = source();
    let at = at(&source);
    let child_at = child_at(&source);
    let parent = Value {
        local: true,
        cells: BTreeSet::from([cell(&source, 7)]),
        fields: BTreeMap::from([
            ("present".into(), Value::default()),
            ("payload-λ".into(), nested(3)),
            ("unused".into(), nested(6)),
        ]),
        ..Value::default()
    };
    let environment = Environment::from([(7, parent.clone()), (99, nested(2))]);
    let expression = expr(
        Kind::Record(vec![
            ("z".into(), project(7, "payload-λ", child_at)),
            ("empty".into(), project(7, "present", child_at)),
            ("absent".into(), project(7, "missing", child_at)),
            ("a".into(), binding(7, child_at)),
            ("repeat".into(), project(7, "payload-λ", child_at)),
            (
                "scalar".into(),
                expr(
                    Kind::Binary(
                        ast::Binary::Add,
                        Box::new(binding(7, child_at)),
                        Box::new(literal(child_at)),
                    ),
                    child_at,
                ),
            ),
        ]),
        at,
    );
    let external = external(&environment);
    let mut cursor = Cursor::default();
    let mut arena = TransferScratch::new(external, at).unwrap();
    let environment_id = arena
        .insert_environment(&environment, external, at, &mut cursor.session())
        .unwrap();
    let input_pointer = arena.environment(environment_id, at).unwrap()[&7].fields["payload-λ"]
        .items
        .as_ptr();
    let before = arena
        .slots
        .iter()
        .filter(|slot| slot.owner.is_some())
        .count();
    let output = arena
        .pure_aggregate(
            environment_id,
            &expression,
            0,
            external,
            at,
            &mut cursor.session(),
        )
        .unwrap()
        .unwrap();
    let value = arena.value(output, at).unwrap();
    assert!(value.fields["z"] == parent.fields["payload-λ"]);
    assert!(value.fields["repeat"] == parent.fields["payload-λ"]);
    assert!(!value.fields["empty"].local && value.fields["empty"].empty());
    assert!(value.fields["absent"].local && value.fields["absent"].cells.is_empty());
    assert!(value.fields["a"] == parent);
    assert!(value.fields["scalar"].empty());
    assert_ne!(value.fields["z"].items.as_ptr(), input_pointer);
    assert_ne!(
        value.fields["z"].items.as_ptr(),
        value.fields["repeat"].items.as_ptr()
    );
    assert_eq!(
        arena.environment(environment_id, at).unwrap()[&7].fields["payload-λ"]
            .items
            .as_ptr(),
        input_pointer
    );
    assert!(*arena.environment(environment_id, at).unwrap() == environment);
    assert_eq!(
        arena
            .slots
            .iter()
            .filter(|slot| slot.owner.is_some())
            .count(),
        before + 1
    );
    assert_eq!(arena.metadata_bytes(), measured(&arena));
}

#[test]
fn nested_aggregate_shapes_keep_default_list_slots_and_authored_pair_fields() {
    let source = source();
    let at = at(&source);
    let environment = Environment::from([(4, nested(2))]);
    let expression = expr(
        Kind::Record(vec![(
            "nested".into(),
            expr(
                Kind::List(vec![
                    literal(at),
                    expr(
                        Kind::Pair(Box::new(binding(4, at)), Box::new(literal(at))),
                        at,
                    ),
                    expr(
                        Kind::Construct {
                            case: 17,
                            payload: Some(Box::new(literal(at))),
                        },
                        at,
                    ),
                ]),
                at,
            ),
        )]),
        at,
    );
    let external = external(&environment);
    let mut cursor = Cursor::default();
    let mut arena = TransferScratch::new(external, at).unwrap();
    let input = arena
        .insert_environment(&environment, external, at, &mut cursor.session())
        .unwrap();
    let output = arena
        .pure_aggregate(input, &expression, 0, external, at, &mut cursor.session())
        .unwrap()
        .unwrap();
    let items = &arena.value(output, at).unwrap().fields["nested"].items;
    assert_eq!(items.len(), 3);
    assert!(items[0].empty());
    assert!(items[1].fields["left"] == environment[&4]);
    assert!(items[1].fields["right"].empty());
    assert_eq!(items[2].items.len(), 1);
    assert!(items[2].items[0].empty());
    assert_eq!(arena.metadata_bytes(), measured(&arena));
}

#[test]
fn unsupported_short_circuit_or_missing_binding_falls_back_before_later_depth() {
    let source = source();
    let at = at(&source);
    let environment = Environment::from([(4, nested(2))]);
    let late = (0..514).fold(literal(at), |child, _| {
        expr(Kind::Unary(ast::Unary::Negate, Box::new(child)), at)
    });
    let unsupported = expr(
        Kind::Call {
            target: Target::Local(Box::new(literal(at))),
            arguments: vec![],
        },
        at,
    );
    let cases = [
        expr(Kind::List(vec![unsupported, late]), at),
        expr(
            Kind::List(vec![expr(
                Kind::Binary(
                    ast::Binary::And,
                    Box::new(literal(at)),
                    Box::new(literal(at)),
                ),
                at,
            )]),
            at,
        ),
        expr(Kind::List(vec![binding(999, at)]), at),
        expr(Kind::List(vec![expr(Kind::Missing(0), at)]), at),
    ];
    let external = external(&environment);
    let mut cursor = Cursor::default();
    let mut arena = TransferScratch::new(external, at).unwrap();
    let input = arena
        .insert_environment(&environment, external, at, &mut cursor.session())
        .unwrap();
    let before = receipt(&arena);
    let pointer = arena.environment(input, at).unwrap()[&4].items.as_ptr();
    for expression in cases {
        let work = cursor.work;
        assert!(
            arena
                .pure_aggregate(input, &expression, 0, external, at, &mut cursor.session())
                .unwrap()
                .is_none()
        );
        assert!(cursor.work > work);
        assert_eq!(receipt(&arena), before);
        assert_eq!(
            arena.environment(input, at).unwrap()[&4].items.as_ptr(),
            pointer
        );
        assert_eq!(arena.metadata_bytes(), measured(&arena));
    }
}

#[test]
fn pure_child_ir_depth_and_late_value_depth_refusals_keep_inputs_and_spans() {
    let source = source();
    let at = at(&source);
    let child_at = child_at(&source);
    let environment = Environment::from([(4, nested(128))]);
    let external = external(&environment);
    let mut cursor = Cursor::default();
    let mut arena = TransferScratch::new(external, at).unwrap();
    let input = arena
        .insert_environment(&environment, external, at, &mut cursor.session())
        .unwrap();
    let before = receipt(&arena);
    let pointer = arena.environment(input, at).unwrap()[&4].items.as_ptr();
    let expression = expr(Kind::List(vec![literal(at), binding(4, child_at)]), at);
    let error = arena
        .pure_aggregate(input, &expression, 0, external, at, &mut cursor.session())
        .err()
        .unwrap();
    validate(&error, at, 128, 129);
    assert_eq!(receipt(&arena), before);
    assert_eq!(
        arena.environment(input, at).unwrap()[&4].items.as_ptr(),
        pointer
    );
    let expression = expr(
        Kind::List(vec![expr(
            Kind::Unary(ast::Unary::Negate, Box::new(literal(child_at))),
            at,
        )]),
        at,
    );
    let error = arena
        .pure_aggregate(input, &expression, 511, external, at, &mut cursor.session())
        .err()
        .unwrap();
    validate(&error, child_at, 512, 513);
    assert_eq!(receipt(&arena), before);
    assert_eq!(arena.metadata_bytes(), measured(&arena));
}

#[test]
fn duplicate_field_refusal_preserves_original_arena_and_retained_children() {
    let source = source();
    let at = at(&source);
    let environment = Environment::from([(4, nested(2))]);
    let expression = expr(
        Kind::Record(vec![
            ("same".into(), binding(4, at)),
            ("same".into(), binding(4, at)),
        ]),
        at,
    );
    let external = external(&environment);
    let mut cursor = Cursor::default();
    let mut arena = TransferScratch::new(external, at).unwrap();
    let input = arena
        .insert_environment(&environment, external, at, &mut cursor.session())
        .unwrap();
    let before = receipt(&arena);
    let pointer = arena.environment(input, at).unwrap()[&4].items.as_ptr();
    let error = arena
        .pure_aggregate(input, &expression, 0, external, at, &mut cursor.session())
        .err()
        .unwrap();
    assert_eq!(error.code, "E_METADATA");
    assert!(error.message.contains("unique name"));
    assert!(error.labels.iter().all(|label| label.span == at));
    error.explanation.as_ref().unwrap().validate().unwrap();
    assert_eq!(receipt(&arena), before);
    assert_eq!(
        arena.environment(input, at).unwrap()[&4].items.as_ptr(),
        pointer
    );
}

fn exact_run(extra: usize, work: usize) -> (Cursor, Result<(), Diagnostic>, Span) {
    let source = source();
    let at = at(&source);
    let environment = Environment::from([(4, nested(3))]);
    let expression = expr(
        Kind::Record(vec![
            ("first-é".into(), binding(4, at)),
            ("last".into(), project(4, "absent", at)),
        ]),
        at,
    );
    let external = external(&environment) + extra;
    let mut cursor = Cursor::default();
    let mut arena = TransferScratch::new(external, at).unwrap();
    let input = arena
        .insert_environment(&environment, external, at, &mut cursor.session())
        .unwrap();
    let before = receipt(&arena);
    let pointer = arena.environment(input, at).unwrap()[&4].items.as_ptr();
    cursor.work = work;
    let result = arena.pure_aggregate(input, &expression, 0, external, at, &mut cursor.session());
    let result = match result {
        Ok(Some(output)) => {
            assert!(arena.value(output, at).unwrap().fields["first-é"] == environment[&4]);
            assert_eq!(arena.metadata_bytes(), measured(&arena));
            Ok(())
        }
        Ok(None) => panic!("pure fixture"),
        Err(error) => {
            assert_eq!(receipt(&arena), before);
            assert_eq!(
                arena.environment(input, at).unwrap()[&4].items.as_ptr(),
                pointer
            );
            Err(error)
        }
    };
    (cursor, result, at)
}

#[test]
fn exact_and_one_short_plan_candidate_publication_preserve_actual_receipts() {
    let (measured, result, _) = exact_run(0, 0);
    result.unwrap();
    for short in [0, 1] {
        let (cursor, result, actual_at) = exact_run(MAXIMUM - measured.peak + short, 0);
        if short == 0 {
            result.unwrap();
            assert_eq!(cursor.peak, MAXIMUM);
        } else {
            validate(&result.err().unwrap(), actual_at, MAXIMUM, MAXIMUM + 1);
            assert!(cursor.peak <= MAXIMUM);
        }
        let (cursor, result, actual_at) = exact_run(0, MAX_WORK - measured.work + short);
        assert_eq!(cursor.work, MAX_WORK + short);
        if short == 0 {
            result.unwrap();
        } else {
            validate(&result.err().unwrap(), actual_at, MAX_WORK, MAX_WORK + 1);
        }
    }
}

#[test]
fn earlier_nested_completion_refuses_before_later_ir_visit_like_ordinary_assembly() {
    let source = source();
    let at = at(&source);
    let child_at = child_at(&source);
    let start = source.text().find("return").unwrap();
    let earlier = source.span(start..start + 6).unwrap();
    let environment = Environment::from([(4, nested(128))]);
    let external = external(&environment);
    let mut cursor = Cursor::default();
    let mut oracle = TransferScratch::new(external, at).unwrap();
    let input = oracle
        .insert_environment(&environment, external, at, &mut cursor.session())
        .unwrap();
    let value = oracle
        .copy_binding(input, 4, external, earlier, &mut cursor.session())
        .unwrap()
        .unwrap();
    let ordinary = oracle
        .aggregate_operands(&[value], |_| None, external, earlier, &mut cursor.session())
        .err()
        .unwrap();
    validate(&ordinary, earlier, 128, 129);
    let late = expr(
        Kind::Unary(
            ast::Unary::Negate,
            Box::new(expr(
                Kind::Unary(ast::Unary::Negate, Box::new(literal(child_at))),
                child_at,
            )),
        ),
        child_at,
    );
    let expression = expr(
        Kind::List(vec![
            expr(Kind::List(vec![binding(4, earlier)]), earlier),
            late,
        ]),
        at,
    );
    let mut arena = TransferScratch::new(external, at).unwrap();
    let input = arena
        .insert_environment(&environment, external, at, &mut cursor.session())
        .unwrap();
    let before = receipt(&arena);
    let pointer = arena.environment(input, at).unwrap()[&4].items.as_ptr();
    let error = arena
        .pure_aggregate(input, &expression, 510, external, at, &mut cursor.session())
        .err()
        .unwrap();
    validate(&error, earlier, 128, 129);
    assert_eq!(error.code, ordinary.code);
    assert_eq!(error.labels, ordinary.labels);
    assert_eq!(receipt(&arena), before);
    assert_eq!(
        arena.environment(input, at).unwrap()[&4].items.as_ptr(),
        pointer
    );
    // A direct first Binding waits for the outer aggregate to assemble, so the
    // later reached IR visit still wins in this second ordinary-order case.
    let expression = expr(
        Kind::List(vec![
            binding(4, earlier),
            expr(
                Kind::Unary(ast::Unary::Negate, Box::new(literal(child_at))),
                child_at,
            ),
        ]),
        at,
    );
    let error = arena
        .pure_aggregate(input, &expression, 511, external, at, &mut cursor.session())
        .err()
        .unwrap();
    validate(&error, child_at, 512, 513);
    assert_eq!(receipt(&arena), before);
}

#[test]
fn immutable_order_reuses_only_syntax_and_resolves_fresh_inputs_and_depths() {
    let source = source();
    let at = at(&source);
    let child_at = child_at(&source);
    let first = Environment::from([(
        4,
        Value {
            local: true,
            fields: BTreeMap::from([("value".into(), Value::default())]),
            ..Value::default()
        },
    )]);
    let second = Environment::from([(
        4,
        Value {
            fields: BTreeMap::from([("value".into(), nested(2))]),
            ..Value::default()
        },
    )]);
    let missing = Environment::from([(999, nested(1))]);
    let expression = expr(
        Kind::Record(vec![
            ("projection".into(), project(4, "value", child_at)),
            ("bound".into(), binding(4, child_at)),
        ]),
        at,
    );
    let external = external(&first)
        + environment_bytes(&second)
        + environment_bytes(&missing)
        + 2 * size_of::<Environment<'_, '_>>();
    let mut cursor = Cursor::default();
    let mut arena = TransferScratch::new(external, at).unwrap();
    let first_id = arena
        .insert_environment(&first, external, at, &mut cursor.session())
        .unwrap();
    let second_id = arena
        .insert_environment(&second, external, at, &mut cursor.session())
        .unwrap();
    let missing_id = arena
        .insert_environment(&missing, external, at, &mut cursor.session())
        .unwrap();
    let order = cursor
        .session()
        .aggregate_order(&expression, external + arena.metadata_bytes(), at)
        .unwrap();
    assert!(order.value().eligible());
    assert!(std::ptr::eq(order.value().expression(), &expression));
    assert_eq!(
        order.metadata_bytes(),
        size_of::<AdmittedTask<AggregateOrder<'_>>>()
            + order.value().operands.capacity() * size_of::<Operand<'_>>()
            + order.value().requests.capacity() * size_of::<usize>()
    );
    let pointers = (
        order.value().operands.as_ptr(),
        order.value().requests.as_ptr(),
    );
    let external = external + order.metadata_bytes();
    let a = arena
        .pure_aggregate_ordered(
            first_id,
            order.value(),
            0,
            external,
            at,
            &mut cursor.session(),
        )
        .unwrap()
        .unwrap();
    let b = arena
        .pure_aggregate_ordered(
            second_id,
            order.value(),
            0,
            external,
            at,
            &mut cursor.session(),
        )
        .unwrap()
        .unwrap();
    assert!(arena.value(a, at).unwrap().fields["projection"].empty());
    assert!(arena.value(b, at).unwrap().fields["projection"] == second[&4].fields["value"]);
    assert!(arena.value(a, at).unwrap().fields["bound"] == first[&4]);
    assert!(arena.value(b, at).unwrap().fields["bound"] == second[&4]);
    assert_ne!(
        arena.value(b, at).unwrap().fields["projection"]
            .items
            .as_ptr(),
        arena.environment(second_id, at).unwrap()[&4].fields["value"]
            .items
            .as_ptr()
    );
    let before = receipt(&arena);
    assert!(
        arena
            .pure_aggregate_ordered(
                missing_id,
                order.value(),
                0,
                external,
                at,
                &mut cursor.session()
            )
            .unwrap()
            .is_none()
    );
    let error = arena
        .pure_aggregate_ordered(
            first_id,
            order.value(),
            511,
            external,
            at,
            &mut cursor.session(),
        )
        .err()
        .unwrap();
    validate(&error, child_at, 512, 513);
    assert_eq!(receipt(&arena), before);
    assert_eq!(
        pointers,
        (
            order.value().operands.as_ptr(),
            order.value().requests.as_ptr()
        )
    );
    assert_eq!(arena.metadata_bytes(), measured(&arena));
}

#[test]
fn negative_order_keeps_ordinary_fallback_before_any_execution_depth_guard() {
    let source = source();
    let at = at(&source);
    let environment = Environment::from([(4, nested(2))]);
    let expression = expr(
        Kind::List(vec![expr(
            Kind::Call {
                target: Target::Local(Box::new(literal(at))),
                arguments: vec![],
            },
            at,
        )]),
        at,
    );
    let external = external(&environment);
    let mut cursor = Cursor::default();
    let mut arena = TransferScratch::new(external, at).unwrap();
    let input = arena
        .insert_environment(&environment, external, at, &mut cursor.session())
        .unwrap();
    let order = cursor
        .session()
        .aggregate_order(&expression, external + arena.metadata_bytes(), at)
        .unwrap();
    assert!(!order.value().eligible());
    assert!(order.value().operands.is_empty() && order.value().requests.is_empty());
    assert_eq!(
        order.metadata_bytes(),
        size_of::<AdmittedTask<AggregateOrder<'_>>>()
    );
    let before = receipt(&arena);
    for depth in [0, 513] {
        assert!(
            arena
                .pure_aggregate_ordered(
                    input,
                    order.value(),
                    depth,
                    external + order.metadata_bytes(),
                    at,
                    &mut cursor.session()
                )
                .unwrap()
                .is_none()
        );
        assert_eq!(receipt(&arena), before);
    }
}

#[test]
fn duplicate_completion_admits_its_child_before_name_and_precedes_later_embeddings_and_ir() {
    let source = source();
    let at = at(&source);
    let late_at = child_at(&source);
    let start = source.text().find("return").unwrap();
    let completed = source.span(start..start + 6).unwrap();
    let environment = Environment::from([(4, nested(1)), (5, nested(128))]);
    let external = external(&environment);
    for second in [4, 5] {
        let mut cursor = Cursor::default();
        let mut oracle = TransferScratch::new(external, at).unwrap();
        let input = oracle
            .insert_environment(&environment, external, at, &mut cursor.session())
            .unwrap();
        let mut children = Vec::new();
        for binding in [4, second, 5] {
            children.push(
                oracle
                    .copy_binding(input, binding, external, completed, &mut cursor.session())
                    .unwrap()
                    .unwrap(),
            );
        }
        let names = ["duplicate", "duplicate", "later"];
        let ordinary = oracle
            .aggregate_operands(
                &children,
                |index| Some(names[index]),
                external,
                completed,
                &mut cursor.session(),
            )
            .err()
            .unwrap();
        if second == 4 {
            assert_eq!(ordinary.code, "E_METADATA");
        } else {
            validate(&ordinary, completed, 128, 129);
        }
        let late = expr(
            Kind::Unary(
                ast::Unary::Negate,
                Box::new(expr(
                    Kind::Unary(ast::Unary::Negate, Box::new(literal(late_at))),
                    late_at,
                )),
            ),
            late_at,
        );
        let expression = expr(
            Kind::List(vec![
                expr(
                    Kind::Record(vec![
                        ("duplicate".into(), binding(4, completed)),
                        ("duplicate".into(), binding(second, completed)),
                        ("later".into(), binding(5, completed)),
                    ]),
                    completed,
                ),
                late,
            ]),
            at,
        );
        let mut arena = TransferScratch::new(external, at).unwrap();
        let input = arena
            .insert_environment(&environment, external, at, &mut cursor.session())
            .unwrap();
        let before = receipt(&arena);
        let pointers = (
            arena.environment(input, at).unwrap()[&4].items.as_ptr(),
            arena.environment(input, at).unwrap()[&5].items.as_ptr(),
        );
        let error = arena
            .pure_aggregate(input, &expression, 510, external, at, &mut cursor.session())
            .err()
            .unwrap();
        assert_eq!(error.code, ordinary.code);
        assert_eq!(error.labels, ordinary.labels);
        if second == 4 {
            assert!(error.message.contains("unique name"));
        } else {
            validate(&error, completed, 128, 129);
        }
        assert_eq!(receipt(&arena), before);
        assert_eq!(
            pointers,
            (
                arena.environment(input, at).unwrap()[&4].items.as_ptr(),
                arena.environment(input, at).unwrap()[&5].items.as_ptr()
            )
        );
        assert_eq!(arena.metadata_bytes(), measured(&arena));
    }
}
