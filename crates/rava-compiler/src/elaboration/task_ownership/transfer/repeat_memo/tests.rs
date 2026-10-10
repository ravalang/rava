use super::*;
use crate::elaboration::task_ownership::transfer::tests::{checked, input, local_roots};

const PROGRAM: &str = "def main() ret Int requires [Task] =\n  let result be repeat with value be 0\n    finish with value\n  return result\ndef first with any T(value of T) ret T =\n  return value\ndef second with any T(value of T) ret T =\n  return value\n";

fn begin<'roots, 'a, 'm>(
    roots: &'roots [TaskFunction<'a, 'm>],
    baseline: usize,
    at: Span,
) -> Transfer<'roots, 'a, 'm, 'a> {
    let fixed = fixed_workspace();
    let worklist = TaskWorklist::new(baseline + fixed, at).unwrap();
    let arena = TransferScratch::new(baseline + fixed + worklist.metadata_bytes(), at).unwrap();
    let mut pass = Transfer {
        roots,
        store: None,
        worklist,
        arena,
        baseline,
        fixed,
        dynamic: 0,
        observations: Vec::new(),
        memo: Vec::new(),
        empty_types: Vec::new(),
        literal_runs: Vec::new(),
        repeats: Vec::new(),
        aggregate_orders: Vec::new(),
        ordinary_repeats: false,
        key: None,
        function: None,
        generic: None,
        replay: false,
    };
    pass.seed(at).unwrap();
    let scratch = pass.scratch();
    let key = pass.worklist.next(scratch, at).unwrap().unwrap();
    pass.key = Some(key);
    pass.function = Some(pass.worklist.view(key).unwrap().function());
    let scratch = pass.scratch();
    let facts = pass
        .worklist
        .copy_incoming_generics(key, scratch, at)
        .unwrap();
    pass.generic = Some(pass.adopt_generics(facts, at).unwrap());
    pass
}

fn repeat<'a, 'm>(root: TaskFunction<'a, 'm>) -> &'a Expr {
    let Statement::Let(_, expression) = &root.body().body[0] else {
        panic!("repeat fixture")
    };
    assert!(matches!(expression.kind, Kind::Repeat { .. }));
    expression
}

fn outcome<'a, 'm>(
    pass: &mut Transfer<'_, 'a, 'm, '_>,
    at: Span,
    value: &Value<'a, 'm>,
) -> Outcome {
    let external = pass.external();
    let value = pass
        .arena
        .insert_value(value, external, at, &mut pass.worklist.storage_session())
        .unwrap();
    Outcome {
        exit: Exit::Local,
        value,
        state: State {
            environment: pass.empty_environment(at).unwrap(),
            cells: pass.empty_store(at).unwrap(),
            repeated: false,
        },
    }
}

fn output<'a, 'm>(pass: &mut Transfer<'_, 'a, 'm, '_>, at: Span) -> Flow {
    let mut flow = Flow::default();
    for exit in [Exit::Local, Exit::Return, Exit::Yield(91), Exit::Next(92)] {
        let value = Value {
            fields: BTreeMap::from([(
                "captured-λ".repeat(80),
                Value {
                    local: true,
                    ..Value::default()
                },
            )]),
            ..Value::default()
        };
        let mut one = outcome(pass, at, &value);
        one.exit = exit;
        pass.flow_add(&mut flow, one, at).unwrap();
    }
    flow
}

#[test]
fn complete_outcomes_are_reused_with_independent_value_and_state_owners() {
    let source = input(PROGRAM);
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let roots = local_roots(&checker);
    let expression = repeat(roots[0]);
    let at = expression.span;
    let mut pass = begin(&roots, 4096, at);
    let initial = outcome(&mut pass, at, &Value::default());
    let mut snapshot = Some(pass.copy_outcome(&initial, at).unwrap());
    let flow = output(&mut pass, at);
    pass.retain_repeat(expression, 2, &mut snapshot, &flow)
        .unwrap();
    assert!(snapshot.is_none());
    let mut cached = pass
        .cached_repeat(expression, 2, &initial)
        .unwrap()
        .unwrap();
    assert_eq!(cached.outcomes.len(), 4);
    for (index, copied) in cached.outcomes.drain(..).enumerate() {
        let original = &pass.repeats[0].flow.outcomes[index];
        assert_eq!(copied.exit, original.exit);
        assert!(copied.value != original.value);
        assert!(copied.state.environment != original.state.environment);
        assert!(copied.state.cells != original.state.cells);
        assert!(
            pass.arena.value(copied.value, at).unwrap()
                == pass.arena.value(original.value, at).unwrap()
        );
        pass.drop_outcome(copied, at).unwrap();
    }
    pass.drop_vector(cached.outcomes);
    let second = pass
        .cached_repeat(expression, 2, &initial)
        .unwrap()
        .unwrap();
    assert_eq!(second.outcomes.len(), 4);
}

#[test]
fn every_input_identity_and_checked_depth_participates_in_reuse() {
    let source = input(PROGRAM);
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let roots = local_roots(&checker);
    let expression = repeat(roots[0]);
    let at = expression.span;
    for variant in 0..9 {
        let duplicate = expression.clone();
        let mut pass = begin(&roots, 4096, at);
        let mut initial = outcome(&mut pass, at, &Value::default());
        let mut snapshot = Some(pass.copy_outcome(&initial, at).unwrap());
        pass.retain_repeat(expression, 2, &mut snapshot, &Flow::default())
            .unwrap();
        let mut query = expression;
        let mut depth = 2;
        match variant {
            0 => depth = 3,
            1 => query = &duplicate,
            2 => initial.state.repeated = true,
            3 => {
                initial.value = outcome(
                    &mut pass,
                    at,
                    &Value {
                        local: true,
                        ..Value::default()
                    },
                )
                .value
            }
            4 => {
                let value = pass.unit(at).unwrap();
                pass.bind(initial.state.environment, 99, value, at).unwrap();
            }
            5 => {
                let cells = BTreeMap::from([(
                    CellSite {
                        allocation: site(at),
                        calls: Vec::new(),
                        owner: 0,
                        context: pass.key,
                    },
                    CellState::default(),
                )]);
                let external = pass.external();
                initial.state.cells = pass
                    .arena
                    .insert_store(&cells, external, at, &mut pass.worklist.storage_session())
                    .unwrap();
            }
            6 => pass.function = Some(roots[1]),
            7 => {
                let external = pass.external();
                pass.generic = Some(
                    pass.arena
                        .insert_generics(
                            &vec![Value::default()],
                            external,
                            at,
                            &mut pass.worklist.storage_session(),
                        )
                        .unwrap(),
                );
            }
            _ => pass.key.as_mut().unwrap().invocation.0 += 1,
        }
        assert!(
            pass.cached_repeat(query, depth, &initial)
                .unwrap()
                .is_none(),
            "identity field {variant}"
        );
    }
}

#[test]
fn equal_formal_membership_with_reversed_encounters_is_a_cache_miss() {
    let source = input(PROGRAM);
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let roots = local_roots(&checker);
    let expression = repeat(roots[0]);
    let at = expression.span;
    let atoms: Vec<_> = roots[1..]
        .iter()
        .map(|function| FormalGeneric {
            function: *function,
            ordinal: 0,
            rigid: function.body().signature.rigids[0],
        })
        .collect();
    let value = Value {
        formals: FormalSet {
            membership: atoms.iter().map(|atom| atom.key()).collect(),
            encounter: atoms.clone(),
        },
        ..Value::default()
    };
    let mut reversed = value.clone();
    reversed.formals.encounter.reverse();
    assert!(value == reversed);
    fn wrap<'a, 'm>(
        value: Value<'a, 'm>,
        placement: usize,
        function: TaskFunction<'a, 'm>,
    ) -> Value<'a, 'm> {
        match placement {
            0 => value,
            1 => Value {
                fields: BTreeMap::from([("inner".into(), value)]),
                ..Value::default()
            },
            2 => Value {
                items: vec![value],
                ..Value::default()
            },
            _ => Value {
                closures: vec![Closure {
                    function,
                    captures: if placement == 3 {
                        BTreeMap::from([(99, value.clone())])
                    } else {
                        BTreeMap::new()
                    },
                    generic_facts: if placement == 4 {
                        vec![value]
                    } else {
                        vec![Value::default()]
                    },
                }],
                ..Value::default()
            },
        }
    }
    for placement in 0..5 {
        let mut pass = begin(&roots, 4096, at);
        let initial = outcome(&mut pass, at, &wrap(value.clone(), placement, roots[1]));
        let mut snapshot = Some(pass.copy_outcome(&initial, at).unwrap());
        pass.retain_repeat(expression, 2, &mut snapshot, &Flow::default())
            .unwrap();
        let different = outcome(&mut pass, at, &wrap(reversed.clone(), placement, roots[1]));
        assert!(pass.same(initial.value, different.value, 0, at).unwrap());
        assert!(
            pass.cached_repeat(expression, 2, &different)
                .unwrap()
                .is_none(),
            "placement {placement}"
        );
    }
}

#[test]
fn pure_body_eligibility_checks_hidden_calls_and_nested_control() {
    for (body, eligible) in [
        (
            "    when value\n      is 0 then\n        finish with value\n      otherwise\n        next with value + 1",
            true,
        ),
        ("    finish with call identity(value:value)", false),
        (
            "    let nested be repeat with next be 0\n      finish with next\n    finish with nested",
            false,
        ),
        (
            "    let closure be function() ret Int =\n      return value\n    finish with value",
            false,
        ),
        (
            "    when value\n      is 0 then\n        finish with value\n      otherwise\n        finish with call identity(value:value)",
            false,
        ),
    ] {
        let text = format!(
            "def main() ret Int requires [Task] =\n  let result be repeat with value be 0\n{body}\n  return result\ndef identity(value of Int) ret Int =\n  return value\n"
        );
        let source = input(&text);
        let module = ast::parse(&source).unwrap();
        let checker = checked(&module);
        let roots = local_roots(&checker);
        let expression = repeat(roots[0]);
        let Kind::Repeat { body, .. } = &expression.kind else {
            unreachable!()
        };
        let mut pass = begin(&roots, 4096, expression.span);
        assert_eq!(
            pass.pure_repeat(body, 2, expression.span).unwrap(),
            eligible
        );
        assert!(!pass.pure_repeat(body, 513, expression.span).unwrap());
    }
}

#[test]
fn publication_work_refusal_preserves_previous_memos_and_the_initial_snapshot() {
    let source = input(PROGRAM);
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let roots = local_roots(&checker);
    let expression = repeat(roots[0]);
    let at = expression.span;
    let mut cost = 0;
    for attempt in 0..3 {
        let mut pass = begin(&roots, 4096, at);
        let original = outcome(&mut pass, at, &Value::default());
        let mut old_input = Some(pass.copy_outcome(&original, at).unwrap());
        pass.retain_repeat(expression, 2, &mut old_input, &Flow::default())
            .unwrap();
        let old_value = pass.repeats[0].input.value;
        let mut snapshot = Some(pass.copy_outcome(&original, at).unwrap());
        let saved_value = snapshot.as_ref().unwrap().value;
        let flow = output(&mut pass, at);
        if attempt > 0 {
            *pass.worklist.storage_session().work = MAX_WORK - cost + usize::from(attempt == 2);
        }
        let before = pass.worklist.work();
        let result = pass.retain_repeat(expression, 2, &mut snapshot, &flow);
        if attempt == 0 {
            result.unwrap();
            cost = pass.worklist.work() - before;
        } else if attempt == 1 {
            result.unwrap();
            assert_eq!(pass.worklist.work(), MAX_WORK);
        } else {
            let error = result.err().unwrap();
            assert_eq!(error.code, "E_LIMIT");
            assert_eq!(pass.repeats.len(), 1);
            assert!(pass.repeats[0].input.value == old_value);
            assert!(snapshot.as_ref().unwrap().value == saved_value);
            assert!(pass.arena.value(saved_value, at).is_ok());
            assert!(
                error
                    .labels
                    .iter()
                    .all(|label| source.slice(label.span).is_ok())
            );
        }
    }
}

#[test]
fn publication_metadata_admits_exact_peak_and_preserves_inputs_one_byte_short() {
    let source = input(PROGRAM);
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let roots = local_roots(&checker);
    let expression = repeat(roots[0]);
    let at = expression.span;
    let mut peak = 0;
    for attempt in 0..3 {
        let mut pass = begin(&roots, 4096, at);
        let original = outcome(&mut pass, at, &Value::default());
        let mut snapshot = Some(pass.copy_outcome(&original, at).unwrap());
        let saved = snapshot.as_ref().unwrap().value;
        let flow = output(&mut pass, at);
        // Model caller-retained scratch only after preparing unchanged inputs.
        // Both arena and worklist admission include this same dynamic storage.
        let padding = if attempt > 0 {
            vec![0u8; MAXIMUM - peak + usize::from(attempt == 2)]
        } else {
            Vec::new()
        };
        pass.dynamic += padding.capacity();
        *pass.worklist.storage_session().peak = pass.all_live();
        let result = pass.retain_repeat(expression, 2, &mut snapshot, &flow);
        std::hint::black_box(&padding);
        if attempt == 0 {
            result.unwrap();
            peak = pass.worklist.peak_metadata_bytes();
        } else if attempt == 1 {
            result.unwrap();
            assert_eq!(pass.worklist.peak_metadata_bytes(), MAXIMUM);
        } else {
            let error = result.err().unwrap();
            assert_eq!(error.code, "E_LIMIT");
            assert!(pass.repeats.is_empty());
            assert!(snapshot.as_ref().unwrap().value == saved);
            assert!(pass.arena.value(saved, at).unwrap() == &Value::default());
            assert!(
                error
                    .labels
                    .iter()
                    .all(|label| source.slice(label.span).is_ok())
            );
        }
    }
}

#[test]
fn propagated_initial_failure_keeps_both_exits_and_bypasses_complete_loop_reuse() {
    let source = input(
        "def main(input of Outcome of Int because String) ret Outcome of Int because String requires [Task] =\n  let result be repeat with value be input?\n    finish with value\n  return perfect with result\n",
    );
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let roots = local_roots(&checker);
    let at = roots[0].body().span;
    let mut pass = begin(&roots, 4096, at);
    for _ in 0..2 {
        let key = pass.key.unwrap();
        let scratch = pass.scratch();
        let incoming = pass.worklist.copy_incoming(key, scratch, at).unwrap();
        let external = pass.external() + incoming.metadata_bytes();
        let environment = pass
            .arena
            .adopt_environment(
                &mut Some(incoming),
                external,
                at,
                &mut pass.worklist.storage_session(),
            )
            .unwrap();
        let state = State {
            environment,
            cells: pass.empty_store(at).unwrap(),
            repeated: false,
        };
        let mut flow = pass.execute(&roots[0].body().body[..1], state, at).unwrap();
        assert_eq!(flow.outcomes.len(), 2);
        assert!(flow.outcomes.iter().any(|one| one.exit == Exit::Return));
        assert!(flow.outcomes.iter().any(|one| one.exit == Exit::Local));
        let left = &flow.outcomes[0];
        let right = &flow.outcomes[1];
        assert!(left.value != right.value);
        assert!(left.state.environment != right.state.environment);
        assert!(left.state.cells != right.state.cells);
        assert!(pass.repeats.is_empty());
        for one in flow.outcomes.drain(..) {
            pass.drop_outcome(one, at).unwrap();
        }
        pass.drop_vector(flow.outcomes);
    }
}
