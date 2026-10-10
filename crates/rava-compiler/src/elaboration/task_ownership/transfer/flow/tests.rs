use super::*;
use crate::elaboration::task_ownership::transfer::tests::{checked, input, local_roots, transfer};

const PROGRAM: &str = "def main() ret Unit requires [Task] =\n  return ()\ndef first with any T(value of T) ret T =\n  return value\ndef second with any T(value of T) ret T =\n  return value\n";

fn value<'a, 'm>(
    pass: &mut Transfer<'_, 'a, 'm, '_>,
    input: &Value<'a, 'm>,
    at: Span,
) -> ScratchId {
    let external = pass.external();
    pass.arena
        .insert_value(input, external, at, &mut pass.worklist.storage_session())
        .unwrap()
}

fn outcome<'a, 'm>(
    pass: &mut Transfer<'_, 'a, 'm, '_>,
    exit: Exit,
    side: usize,
    width: usize,
    at: Span,
) -> Outcome {
    let environment = pass.empty_environment(at).unwrap();
    let scalar = pass.unit(at).unwrap();
    for ordinal in 0..width {
        pass.bind(environment, side * 1000 + ordinal, scalar, at)
            .unwrap();
    }
    pass.remove(scalar, at).unwrap();
    let contents = value(
        pass,
        &Value {
            local: true,
            ..Value::default()
        },
        at,
    );
    let cells = pass.empty_store(at).unwrap();
    let allocation = CellSite {
        allocation: site(at),
        calls: vec![site(at); side],
        owner: side,
        context: None,
    };
    let external = pass.external();
    let handle = pass
        .arena
        .create_cell(
            cells,
            contents,
            &allocation,
            side != 0,
            external,
            at,
            &mut pass.worklist.storage_session(),
        )
        .unwrap();
    pass.remove(contents, at).unwrap();
    Outcome {
        exit,
        value: handle,
        state: State {
            environment,
            cells,
            repeated: side != 0,
        },
    }
}

fn pair<'a, 'm>(
    pass: &mut Transfer<'_, 'a, 'm, '_>,
    exit: Exit,
    width: usize,
    at: Span,
) -> (Flow, Outcome) {
    let left = outcome(pass, exit, 0, width, at);
    let right = outcome(pass, exit, 1, width, at);
    let mut flow = Flow::default();
    pass.flow_add(&mut flow, left, at).unwrap();
    (flow, right)
}

fn inventory(pass: &Transfer<'_, '_, '_, '_>) {
    assert_eq!(
        pass.arena.metadata_bytes(),
        pass.arena.measured_metadata_for_test()
    );
}

fn validate(error: &Diagnostic, at: Span) {
    error.explanation.as_ref().unwrap().validate().unwrap();
    assert!(error.labels.iter().all(|label| label.span == at));
}

fn budget(error: &Diagnostic, maximum: usize, observed: usize) {
    assert!(
        error
            .explanation
            .as_ref()
            .unwrap()
            .facts
            .iter()
            .any(|fact| {
                matches!(&fact.value,
            rava_source::diagnostic::FactValue::Budget {
                maximum: Some(actual_maximum), observed: Some(actual_observed), ..
            } if *actual_maximum == maximum as u64 && *actual_observed == observed as u64)
            })
    );
}

#[test]
fn duplicate_return_preserves_one_environment_and_complete_value_and_cell_joins() {
    let source = input(PROGRAM);
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let roots = local_roots(&checker);
    let at = roots[0].body().span;
    for exit in [
        Exit::Return,
        Exit::Local,
        Exit::Yield(11),
        Exit::Next(12),
        Exit::Finish(13),
        Exit::Skip(14),
        Exit::Stop(15),
    ] {
        let mut pass = transfer(&roots, at);
        let (mut flow, right) = pair(&mut pass, exit, 3, at);
        let old_environment = flow.outcomes[0].state.environment;
        let old_value = flow.outcomes[0].value;
        let old_cells = flow.outcomes[0].state.cells;
        let incoming_environment = right.state.environment;
        pass.flow_add(&mut flow, right, at).unwrap();
        assert_eq!(flow.outcomes.len(), 1);
        let joined = &flow.outcomes[0];
        assert_eq!(joined.exit, exit);
        assert!(joined.state.repeated);
        assert_eq!(pass.arena.value(joined.value, at).unwrap().cells.len(), 2);
        let store = pass.arena.store(joined.state.cells, at).unwrap();
        assert_eq!(store.len(), 2);
        assert!(store.values().all(|cell| cell.contents.local));
        assert!(store.values().any(|cell| cell.multiple));
        let environment = pass
            .arena
            .environment(joined.state.environment, at)
            .unwrap();
        if exit == Exit::Return {
            assert!(joined.state.environment == old_environment);
            assert_eq!(environment.keys().copied().collect::<Vec<_>>(), [0, 1, 2]);
        } else {
            assert!(joined.state.environment != old_environment);
            assert_eq!(environment.len(), 6);
            assert!(environment.contains_key(&1002));
            assert!(pass.arena.environment(old_environment, at).is_err());
        }
        assert!(pass.arena.environment(incoming_environment, at).is_err());
        assert!(pass.arena.value(old_value, at).is_err());
        assert!(pass.arena.store(old_cells, at).is_err());
        inventory(&pass);
        let copied = if exit == Exit::Return {
            let copied = pass.copy_outcome(&flow.outcomes[0], at).unwrap();
            assert!(copied.state.environment != old_environment);
            assert!(
                pass.arena
                    .environment(copied.state.environment, at)
                    .unwrap()
                    == pass.arena.environment(old_environment, at).unwrap()
            );
            Some(copied)
        } else {
            None
        };
        pass.drop_outcome(flow.outcomes.pop().unwrap(), at).unwrap();
        if let Some(copied) = copied {
            // Repeat memo's copy_outcome path must retain a merged Return's
            // nonempty representative after the original outcome is retired.
            assert_eq!(
                pass.arena
                    .environment(copied.state.environment, at)
                    .unwrap()
                    .len(),
                3
            );
            assert_eq!(pass.arena.value(copied.value, at).unwrap().cells.len(), 2);
            assert_eq!(pass.arena.store(copied.state.cells, at).unwrap().len(), 2);
            pass.drop_outcome(copied, at).unwrap();
        }
        pass.drop_vector(flow.outcomes);
        inventory(&pass);
    }
}

#[test]
fn returned_closures_keep_owned_captures_cells_and_ordered_generic_provenance() {
    let source = input(PROGRAM);
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let roots = local_roots(&checker);
    let at = roots[0].body().span;
    let mut pass = transfer(&roots, at);
    let (mut flow, mut right) = pair(&mut pass, Exit::Return, 2, at);
    let atoms = [
        FormalGeneric {
            function: roots[1],
            ordinal: 0,
            rigid: roots[1].body().signature.rigids[0],
        },
        FormalGeneric {
            function: roots[2],
            ordinal: 0,
            rigid: roots[2].body().signature.rigids[0],
        },
    ];
    for (ordinal, output) in [&mut flow.outcomes[0], &mut right].into_iter().enumerate() {
        let captures = pass.empty_environment(at).unwrap();
        pass.bind(captures, 77, output.value, at).unwrap();
        let facts = vec![Value {
            formals: FormalSet {
                membership: atoms.iter().map(|atom| atom.key()).collect(),
                encounter: if ordinal == 0 {
                    atoms.to_vec()
                } else {
                    atoms.into_iter().rev().collect()
                },
            },
            ..Value::default()
        }];
        let external = pass.external();
        let generics = pass
            .arena
            .insert_generics(&facts, external, at, &mut pass.worklist.storage_session())
            .unwrap();
        let external = pass.external();
        let closure = pass
            .arena
            .closure(
                roots[1],
                captures,
                generics,
                external,
                at,
                &mut pass.worklist.storage_session(),
            )
            .unwrap();
        pass.remove(output.value, at).unwrap();
        output.value = closure;
        pass.remove(captures, at).unwrap();
        pass.remove(generics, at).unwrap();
    }
    pass.flow_add(&mut flow, right, at).unwrap();
    let joined = flow.outcomes.pop().unwrap();
    pass.remove(joined.state.environment, at).unwrap();
    let returned = pass.arena.value(joined.value, at).unwrap();
    assert_eq!(returned.closures.len(), 2);
    for (ordinal, closure) in returned.closures.iter().enumerate() {
        assert!(closure.function == roots[1]);
        assert_eq!(closure.captures[&77].cells.len(), 1);
        assert_eq!(
            closure.captures[&77].cells.iter().next().unwrap().owner,
            ordinal
        );
        let expected: Vec<_> = if ordinal == 0 {
            atoms.to_vec()
        } else {
            atoms.into_iter().rev().collect()
        };
        assert!(closure.generic_facts[0].formals.encounter == expected);
    }
    assert_eq!(pass.arena.store(joined.state.cells, at).unwrap().len(), 2);
    let copied = pass.copy(joined.value, at).unwrap();
    pass.remove(joined.value, at).unwrap();
    assert_eq!(pass.arena.value(copied, at).unwrap().closures.len(), 2);
    pass.remove(copied, at).unwrap();
    pass.remove(joined.state.cells, at).unwrap();
    pass.drop_vector(flow.outcomes);
    inventory(&pass);
}

#[test]
fn duplicate_return_validates_both_environment_owners_after_value_admission() {
    let source = input(PROGRAM);
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let roots = local_roots(&checker);
    let at = roots[0].body().span;
    for incoming in [false, true] {
        for stale in [false, true] {
            for value_refuses in [false, true] {
                let mut pass = transfer(&roots, at);
                let (mut flow, mut right) = pair(&mut pass, Exit::Return, 1, at);
                let target = if incoming {
                    &mut right
                } else {
                    &mut flow.outcomes[0]
                };
                pass.remove(target.state.environment, at).unwrap();
                if !stale {
                    target.state.environment = pass.unit(at).unwrap();
                }
                let old_value = flow.outcomes[0].value;
                if value_refuses {
                    *pass.worklist.storage_session().work = MAX_WORK - 1;
                }
                let error = pass.flow_add(&mut flow, right, at).unwrap_err();
                assert_eq!(error.code == "E_LIMIT", value_refuses);
                if value_refuses {
                    budget(&error, MAX_WORK, pass.worklist.work());
                }
                assert!(flow.outcomes[0].value == old_value);
                assert!(pass.arena.value(old_value, at).is_ok());
                validate(&error, at);
                inventory(&pass);
            }
        }
    }
}

#[test]
fn every_work_refusal_keeps_exact_arena_receipts_and_live_replacement_environment() {
    let source = input(PROGRAM);
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let roots = local_roots(&checker);
    let at = roots[0].body().span;
    let mut measured = transfer(&roots, at);
    let (mut flow, right) = pair(&mut measured, Exit::Return, 2, at);
    let before = measured.worklist.work();
    measured.flow_add(&mut flow, right, at).unwrap();
    let needed = measured.worklist.work() - before;
    let mut before_replacement = 0;
    let mut after_replacement = 0;
    for available in 0..=needed {
        let mut pass = transfer(&roots, at);
        let (mut flow, right) = pair(&mut pass, Exit::Return, 2, at);
        let previous = &flow.outcomes[0];
        let old_value = previous.value;
        let old_cells = previous.state.cells;
        let old_environment = previous.state.environment;
        let input_value = right.value;
        let input_cells = right.state.cells;
        let input_environment = right.state.environment;
        *pass.worklist.storage_session().work = MAX_WORK - available;
        let result = pass.flow_add(&mut flow, right, at);
        inventory(&pass);
        assert!(flow.outcomes[0].state.environment == old_environment);
        assert_eq!(
            pass.arena.environment(old_environment, at).unwrap().len(),
            2
        );
        if available == needed {
            result.unwrap();
            assert_eq!(pass.worklist.work(), MAX_WORK);
        } else {
            let error = result.unwrap_err();
            assert_eq!(error.code, "E_LIMIT");
            assert!(pass.worklist.work() > MAX_WORK);
            validate(&error, at);
            budget(&error, MAX_WORK, pass.worklist.work());
            if flow.outcomes[0].value == old_value {
                before_replacement += 1;
                assert!(flow.outcomes[0].state.cells == old_cells);
                for id in [old_value, input_value] {
                    assert!(pass.arena.value(id, at).is_ok());
                }
                for id in [old_cells, input_cells] {
                    assert!(pass.arena.store(id, at).is_ok());
                }
                assert!(pass.arena.environment(input_environment, at).is_ok());
            } else {
                after_replacement += 1;
                assert_eq!(
                    pass.arena
                        .value(flow.outcomes[0].value, at)
                        .unwrap()
                        .cells
                        .len(),
                    2
                );
                assert_eq!(
                    pass.arena
                        .store(flow.outcomes[0].state.cells, at)
                        .unwrap()
                        .len(),
                    2
                );
            }
        }
    }
    assert!(before_replacement > 0);
    assert!(after_replacement > 0);
}

#[test]
fn late_cell_join_refusal_preserves_prior_flow_and_both_complete_inputs() {
    let source = input(PROGRAM);
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let roots = local_roots(&checker);
    let at = roots[0].body().span;
    let mut measured = transfer(&roots, at);
    let (flow, right) = pair(&mut measured, Exit::Return, 2, at);
    let before = measured.worklist.work();
    measured.charge(1, at).unwrap();
    measured
        .join(flow.outcomes[0].value, right.value, at)
        .unwrap();
    measured.charge(1, at).unwrap();
    measured.charge(12, at).unwrap();
    measured
        .arena
        .environment(flow.outcomes[0].state.environment, at)
        .unwrap();
    measured
        .arena
        .environment(right.state.environment, at)
        .unwrap();
    measured
        .join(flow.outcomes[0].state.cells, right.state.cells, at)
        .unwrap();
    let through_cells = measured.worklist.work() - before;

    let mut pass = transfer(&roots, at);
    let (mut flow, right) = pair(&mut pass, Exit::Return, 2, at);
    let previous = &flow.outcomes[0];
    let ids = [
        previous.value,
        previous.state.environment,
        previous.state.cells,
        right.value,
        right.state.environment,
        right.state.cells,
    ];
    *pass.worklist.storage_session().work = MAX_WORK - through_cells + 1;
    let error = pass.flow_add(&mut flow, right, at).unwrap_err();
    assert_eq!(error.code, "E_LIMIT");
    validate(&error, at);
    budget(&error, MAX_WORK, pass.worklist.work());
    assert!(flow.outcomes[0].value == ids[0]);
    assert!(flow.outcomes[0].state.environment == ids[1]);
    assert!(flow.outcomes[0].state.cells == ids[2]);
    assert!(!flow.outcomes[0].state.repeated);
    for offset in [0, 3] {
        assert!(pass.arena.value(ids[offset], at).is_ok());
        assert!(pass.arena.environment(ids[offset + 1], at).is_ok());
        assert!(pass.arena.store(ids[offset + 2], at).is_ok());
    }
    inventory(&pass);
}

#[test]
fn propagated_returns_cross_nested_destinations_and_still_finish_fresh_replay() {
    let source = input(
        "def main(value of Outcome of Int because String) ret Outcome of Int because String requires [Task] =\n  let first be value?\n  let result be repeat with step be first\n    when step\n      is 0 then\n        for each item in [0,1]\n          let inner be value?\n          perform ()\n        finish with step\n      otherwise\n        let outer be value?\n        finish with outer\n  let last be value?\n  return perfect with (result+last)\n",
    );
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let roots = local_roots(&checker);
    let at = roots[0].body().span;
    let mut pass = transfer(&roots, at);
    pass.seed(at).unwrap();
    pass.settle(at).unwrap();
    assert!(pass.replay);
    assert!(pass.worklist.settled());
    for key in pass.worklist.discovery_keys() {
        let view = pass.worklist.view(key).unwrap();
        let result = view.result().unwrap();
        assert!(result.normal_exit);
        assert!(!result.returned.contains_local());
        assert!(result.cells.is_empty());
    }
    assert!(pass.conclusions(at).unwrap().obligations().is_empty());
    inventory(&pass);
}

#[test]
fn return_merge_admits_exact_and_one_byte_short_complete_metadata() {
    let source = input(PROGRAM);
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let roots = local_roots(&checker);
    let at = roots[0].body().span;
    let mut measured = transfer(&roots, at);
    let (mut flow, right) = pair(&mut measured, Exit::Return, 2, at);
    *measured.worklist.storage_session().peak = measured.all_live();
    measured.flow_add(&mut flow, right, at).unwrap();
    let peak = measured.worklist.peak_metadata_bytes();
    for short in [false, true] {
        let mut pass = transfer(&roots, at);
        let (mut flow, right) = pair(&mut pass, Exit::Return, 2, at);
        let environment = flow.outcomes[0].state.environment;
        let padding = vec![0u8; MAXIMUM - peak + usize::from(short)];
        pass.reserve(padding.capacity(), at).unwrap();
        let result = pass.flow_add(&mut flow, right, at);
        if short {
            let error = result.unwrap_err();
            assert_eq!(error.code, "E_LIMIT");
            validate(&error, at);
            budget(&error, MAXIMUM, MAXIMUM + 1);
        } else {
            result.unwrap();
            assert_eq!(pass.worklist.peak_metadata_bytes(), MAXIMUM);
        }
        assert!(flow.outcomes[0].state.environment == environment);
        assert!(pass.arena.environment(environment, at).is_ok());
        inventory(&pass);
        let bytes = padding.capacity();
        drop(padding);
        pass.release(bytes);
    }
}

#[test]
fn return_environment_work_is_constant_while_live_destinations_still_join_bindings() {
    let source = input(PROGRAM);
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let roots = local_roots(&checker);
    let at = roots[0].body().span;
    let mut work = [[0; 2]; 2];
    for (kind, exit) in [Exit::Return, Exit::Local].into_iter().enumerate() {
        for (size, width) in [1, 24].into_iter().enumerate() {
            let mut pass = transfer(&roots, at);
            let (mut flow, right) = pair(&mut pass, exit, width, at);
            let before = pass.worklist.work();
            pass.flow_add(&mut flow, right, at).unwrap();
            work[kind][size] = pass.worklist.work() - before;
            inventory(&pass);
        }
    }
    assert_eq!(work[0][0], work[0][1]);
    assert!(work[1][1] > work[1][0]);
    assert!(work[0][1] < work[1][1]);
}
